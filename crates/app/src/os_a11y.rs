//! os_a11y.rs — the OS's "reduce motion" and "high contrast" settings, read at start AND followed live (12.3, UI
//! audit ws11). LowGpuController (lowgpu_ctl.rs) carries them to QML as `platformReducedMotion` /
//! `platformHighContrast`; AppCore combines them with the person's choice (Settings → Appearance → Reduce motion / High
//! contrast: Follow the system · On · Off, tinhat_widgets::lowgpu::FollowPref).
//!
//! - Linux (any desktop, also inside the Flatpak): the desktop settings portal (`org.freedesktop.portal.Settings` on
//!   the session bus — always reachable from a sandbox). The standard keys first (`org.freedesktop.appearance`
//!   `reduced-motion` / `contrast`, xdg-desktop-portal ≥ 1.19), then what the portal backends have served for years:
//!   GNOME's `org.gnome.desktop.interface` `enable-animations` and `org.gnome.desktop.a11y.interface` `high-contrast`
//!   (xdg-desktop-portal-gnome / -gtk), KDE's `org.kde.kdeglobals.KDE` `AnimationDurationFactor` (0 = "Instant",
//!   xdg-desktop-portal-kde). `SettingChanged` keeps them current. No portal = both off (the QML still reads KDE's
//!   animation speed through Kirigami.Units).
//! - Windows: "Animation effects" (SPI_GETCLIENTAREAANIMATION) and the contrast themes (SPI_GETHIGHCONTRAST), re-read
//!   whenever Windows broadcasts a settings change to our windows (video_bridge.cpp `ThA11yFilter`).
//!
//! One line per change goes to the log: `[a11y] OS: reduce motion on, high contrast off (portal …)`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// What the OS asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OsA11y {
    pub reduced_motion: bool,
    pub high_contrast: bool,
    /// The OS's light/dark preference: 0 none / unknown, 1 dark, 2 light (Linux: the portal's `color-scheme`;
    /// Windows: only while a contrast theme is on — that theme's window colour). Picks the high-contrast variant.
    pub scheme: u8,
}

// ---- the pure rules (tested below) ----------------------------------------------------------------------------------

/// A portal value as the rules see it.
#[derive(Clone, Debug, PartialEq)]
pub enum PVal {
    U(u32),
    B(bool),
    F(f64),
    S(String),
}

impl PVal {
    fn as_u32(&self) -> Option<u32> {
        match self {
            PVal::U(n) => Some(*n),
            PVal::S(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            PVal::B(b) => Some(*b),
            PVal::S(s) => match s.trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            PVal::F(f) => Some(*f),
            PVal::U(n) => Some(*n as f64),
            PVal::S(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

pub const NS_APPEARANCE: &str = "org.freedesktop.appearance";
pub const NS_GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
pub const NS_GNOME_A11Y: &str = "org.gnome.desktop.a11y.interface";
pub const NS_KDE: &str = "org.kde.kdeglobals.KDE";

/// The portal keys the app reads, in the order they are asked.
pub const PORTAL_KEYS: [(&str, &str); 6] = [
    (NS_APPEARANCE, "reduced-motion"),
    (NS_APPEARANCE, "contrast"),
    (NS_APPEARANCE, "color-scheme"),
    (NS_GNOME_INTERFACE, "enable-animations"),
    (NS_GNOME_A11Y, "high-contrast"),
    (NS_KDE, "AnimationDurationFactor"),
];

/// From the portal values (`(namespace, key)` → value; a missing key = the portal doesn't serve it): the standard key
/// wins when it is served; else GNOME's; else KDE's animation speed (0 = Instant = reduce motion). Plus which source
/// decided, for the log.
pub fn from_portal(v: &HashMap<(String, String), PVal>) -> (OsA11y, String) {
    let get = |ns: &str, k: &str| v.get(&(ns.to_string(), k.to_string()));
    let (reduced_motion, rm_src) = if let Some(n) = get(NS_APPEARANCE, "reduced-motion").and_then(PVal::as_u32) {
        (n == 1, "appearance")
    } else if let Some(b) = get(NS_GNOME_INTERFACE, "enable-animations").and_then(PVal::as_bool) {
        (!b, "gnome")
    } else if let Some(f) = get(NS_KDE, "AnimationDurationFactor").and_then(PVal::as_f64) {
        (f <= 0.0, "kde")
    } else {
        (false, "none")
    };
    let (high_contrast, hc_src) = if let Some(n) = get(NS_APPEARANCE, "contrast").and_then(PVal::as_u32) {
        (n == 1, "appearance")
    } else if let Some(b) = get(NS_GNOME_A11Y, "high-contrast").and_then(PVal::as_bool) {
        (b, "gnome")
    } else {
        (false, "none")
    };
    let scheme = match get(NS_APPEARANCE, "color-scheme").and_then(PVal::as_u32) {
        Some(n @ 1..=2) => n as u8,
        _ => 0,
    };
    (OsA11y { reduced_motion, high_contrast, scheme }, format!("portal: motion from {rm_src}, contrast from {hc_src}"))
}

/// The log line for a change.
pub fn log_text(s: OsA11y, source: &str) -> String {
    format!(
        "[a11y] OS: reduce motion {}, high contrast {}, colour scheme {} ({source})",
        if s.reduced_motion { "on" } else { "off" },
        if s.high_contrast { "on" } else { "off" },
        match s.scheme {
            1 => "dark",
            2 => "light",
            _ => "none",
        }
    )
}

// ---- the state + listeners --------------------------------------------------------------------------------------------

type Listener = Box<dyn Fn(OsA11y) + Send + 'static>;

struct Shared {
    now: OsA11y,
    known: bool,
    listeners: Vec<Listener>,
}

fn shared() -> &'static Mutex<Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Shared { now: OsA11y::default(), known: false, listeners: Vec::new() }))
}

/// What the OS asks for now (the last value read; both off before the first read).
pub fn current() -> OsA11y {
    shared().lock().unwrap_or_else(|p| p.into_inner()).now
}

fn set(next: OsA11y, source: &str) {
    let mut s = shared().lock().unwrap_or_else(|p| p.into_inner());
    if s.known && s.now == next {
        return;
    }
    s.known = true;
    s.now = next;
    eprintln!("{}", log_text(next, source));
    for l in &s.listeners {
        l(next);
    }
}

/// Call `f` on every change (on whatever thread noticed it — queue to the GUI thread yourself). Starts the watcher on
/// the first call. Returns what the OS asks for now: on Linux it waits up to `first_read` for the portal's first answer
/// (so the first frame is already right), on Windows the read is immediate.
pub fn watch(f: impl Fn(OsA11y) + Send + 'static, first_read: std::time::Duration) -> OsA11y {
    shared().lock().unwrap_or_else(|p| p.into_inner()).listeners.push(Box::new(f));
    start(first_read);
    current()
}

fn start(first_read: std::time::Duration) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    #[cfg(windows)]
    {
        let _ = first_read;
        windows_read();
        crate::video::os_a11y_watch_install();
    }
    #[cfg(not(windows))]
    {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        crate::bridge::runtime().spawn(async move {
            if let Err(e) = portal::run(tx).await {
                eprintln!("[a11y] no desktop settings portal ({e}): following only the app's own settings");
                set(OsA11y::default(), "no portal");
            }
        });
        let _ = rx.recv_timeout(first_read);
    }
}

#[cfg(windows)]
fn windows_read() {
    let hc = crate::video::platform_high_contrast();
    let s = OsA11y {
        reduced_motion: crate::video::platform_reduced_motion(),
        high_contrast: hc.is_some(),
        scheme: match hc {
            Some(true) => 2,
            Some(false) => 1,
            None => 0,
        },
    };
    set(s, "windows");
}

/// video_bridge.cpp's native event filter: Windows broadcast a settings / colour change — re-read (GUI thread).
#[cfg(windows)]
#[no_mangle]
pub extern "C" fn tinhat_os_a11y_changed() {
    windows_read();
}

#[cfg(not(windows))]
mod portal {
    use super::*;
    use futures_util::StreamExt;
    use zbus::zvariant::{OwnedValue, Value};

    fn pval(v: &Value<'_>) -> Option<PVal> {
        match v {
            Value::Value(inner) => pval(inner), // the old Read() wraps the value in one more variant
            Value::U32(n) => Some(PVal::U(*n)),
            Value::I32(n) if *n >= 0 => Some(PVal::U(*n as u32)),
            Value::U8(n) => Some(PVal::U(*n as u32)),
            Value::Bool(b) => Some(PVal::B(*b)),
            Value::F64(f) => Some(PVal::F(*f)),
            Value::Str(s) => Some(PVal::S(s.to_string())),
            _ => None,
        }
    }

    async fn read(p: &zbus::Proxy<'_>, ns: &str, key: &str) -> Option<PVal> {
        // ReadOne (portal ≥ 1.15) first; Read (every version) when the method is unknown
        let r: zbus::Result<OwnedValue> = p.call("ReadOne", &(ns, key)).await;
        let v = match r {
            Ok(v) => v,
            Err(zbus::Error::MethodError(name, _, _)) if name.as_str().ends_with("UnknownMethod") => {
                p.call::<_, _, OwnedValue>("Read", &(ns, key)).await.ok()?
            }
            Err(_) => return None, // NotFound: this portal doesn't serve the key
        };
        pval(&v)
    }

    pub async fn run(first: std::sync::mpsc::Sender<()>) -> Result<(), String> {
        let conn = zbus::Connection::session().await.map_err(|e| format!("session bus: {e}"))?;
        let p = zbus::Proxy::new(
            &conn,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .await
        .map_err(|e| format!("proxy: {e}"))?;
        // subscribe before the first read, so a change in between is not lost
        let mut changes = p.receive_signal("SettingChanged").await.map_err(|e| format!("SettingChanged: {e}"))?;
        let mut vals: HashMap<(String, String), PVal> = HashMap::new();
        for (ns, key) in PORTAL_KEYS {
            if let Some(v) = read(&p, ns, key).await {
                vals.insert((ns.to_string(), key.to_string()), v);
            }
        }
        let (s, src) = from_portal(&vals);
        set(s, &src);
        let _ = first.send(());
        while let Some(msg) = changes.next().await {
            let Ok((ns, key, val)) = msg.body().deserialize::<(String, String, OwnedValue)>() else { continue };
            if !PORTAL_KEYS.iter().any(|(n, k)| *n == ns && *k == key) {
                continue;
            }
            match pval(&val) {
                Some(v) => vals.insert((ns, key), v),
                None => vals.remove(&(ns, key)),
            };
            let (s, src) = from_portal(&vals);
            set(s, &src);
        }
        Err("the portal went away".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pairs: &[(&str, &str, PVal)]) -> HashMap<(String, String), PVal> {
        pairs.iter().map(|(n, k, v)| ((n.to_string(), k.to_string()), v.clone())).collect()
    }

    #[test]
    fn nothing_served_is_off() {
        let (s, src) = from_portal(&HashMap::new());
        assert_eq!(s, OsA11y::default());
        assert!(src.contains("motion from none") && src.contains("contrast from none"));
    }
    #[test]
    fn standard_keys() {
        let (s, _) = from_portal(&m(&[(NS_APPEARANCE, "reduced-motion", PVal::U(1)), (NS_APPEARANCE, "contrast", PVal::U(1))]));
        assert_eq!(s, OsA11y { reduced_motion: true, high_contrast: true, scheme: 0 });
        let (s, _) = from_portal(&m(&[(NS_APPEARANCE, "reduced-motion", PVal::U(0)), (NS_APPEARANCE, "contrast", PVal::U(0))]));
        assert_eq!(s, OsA11y::default());
    }
    #[test]
    fn colour_scheme() {
        for (v, want) in [(0, 0), (1, 1), (2, 2), (7, 0)] {
            let (s, _) = from_portal(&m(&[(NS_APPEARANCE, "color-scheme", PVal::U(v))]));
            assert_eq!(s.scheme, want);
        }
    }
    #[test]
    fn standard_key_wins_over_gnome() {
        let (s, src) = from_portal(&m(&[
            (NS_APPEARANCE, "reduced-motion", PVal::U(0)),
            (NS_GNOME_INTERFACE, "enable-animations", PVal::B(false)),
            (NS_APPEARANCE, "contrast", PVal::U(0)),
            (NS_GNOME_A11Y, "high-contrast", PVal::B(true)),
        ]));
        assert_eq!(s, OsA11y::default());
        assert!(src.contains("motion from appearance") && src.contains("contrast from appearance"));
    }
    #[test]
    fn gnome_keys() {
        let (s, src) = from_portal(&m(&[
            (NS_GNOME_INTERFACE, "enable-animations", PVal::B(false)),
            (NS_GNOME_A11Y, "high-contrast", PVal::B(true)),
        ]));
        assert_eq!(s, OsA11y { reduced_motion: true, high_contrast: true, scheme: 0 });
        assert!(src.contains("motion from gnome") && src.contains("contrast from gnome"));
        let (s, _) = from_portal(&m(&[(NS_GNOME_INTERFACE, "enable-animations", PVal::B(true))]));
        assert!(!s.reduced_motion);
    }
    #[test]
    fn kde_instant_is_reduced() {
        for (v, on) in [(PVal::S("0".into()), true), (PVal::F(0.0), true), (PVal::S("0.5".into()), false), (PVal::F(1.0), false)] {
            let (s, src) = from_portal(&m(&[(NS_KDE, "AnimationDurationFactor", v)]));
            assert_eq!(s.reduced_motion, on);
            assert!(src.contains("motion from kde"));
        }
    }
    #[test]
    fn unreadable_values_fall_through() {
        // a value of the wrong type is skipped, the next source decides
        let (s, src) = from_portal(&m(&[
            (NS_APPEARANCE, "reduced-motion", PVal::B(true)),
            (NS_GNOME_INTERFACE, "enable-animations", PVal::B(false)),
        ]));
        assert!(s.reduced_motion && src.contains("motion from gnome"));
    }
    #[test]
    fn log_line() {
        assert_eq!(
            log_text(OsA11y { reduced_motion: true, high_contrast: false, scheme: 1 }, "windows"),
            "[a11y] OS: reduce motion on, high contrast off, colour scheme dark (windows)"
        );
    }
}
