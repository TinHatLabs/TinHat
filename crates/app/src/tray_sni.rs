//! SniTray — the tray icon on Linux (2026-12-06): our own StatusNotifierItem + com.canonical.dbusmenu over
//! zbus, on a D-Bus connection of its own. No Qt platform theme is involved.
//!
//! Why not Qt's tray (`Qt.labs.platform` SystemTrayIcon, still used on Windows, TrayIcon.qml): on Linux Qt asks the
//! running platform theme for the tray, and KDE's theme (plasma-integration, every version to date) answers with a
//! KStatusNotifierItem, whose constructor builds a QMenu — a QWidget — so a QGuiApplication like ours aborts at start
//! ("QWidget: Cannot create a QWidget without QApplication"). That theme loads on Plasma natively and in the Flatpak
//! (the KDE runtime ships it). Here nothing can reach a QWidget: the icon is a D-Bus object we serve ourselves.
//!
//! What it does (the same QML surface as the Windows icon, so Main.qml's rules in tray_ctl.rs are unchanged):
//! - `available`: a StatusNotifier watcher owns `org.kde.StatusNotifierWatcher` and says a host is registered (KDE
//!   Plasma, GNOME with the AppIndicator extension, most panels). Live: re-checked whenever the watcher comes or goes
//!   or a host registers or unregisters. `reason` says why not, for Settings.
//! - `shown`: the icon is registered with the watcher RIGHT NOW. Main.qml hides the window on the X only while this is
//!   true (not merely `available`): a registration still pending, failed, or lost never hides the window into nothing.
//!   A failed registration is retried with a growing pause (2 s … 60 s) while the icon is wanted, and at once when the
//!   setting is turned back on.
//! - `visible` true + available: a connection of its own serves `/StatusNotifierItem` (org.kde.StatusNotifierItem) and
//!   `/MenuBar` (com.canonical.dbusmenu) and registers its unique bus name with the watcher, as Qt's own D-Bus tray
//!   does — so the Flatpak needs only `--talk-name=org.kde.StatusNotifierWatcher` (no own-name). `visible` false (the
//!   setting off): that connection is closed, which is the one way every watcher drops an item registered by unique
//!   name. A watcher that restarts gets the item again.
//! - The icon: the four tray PNGs (assets/appicon/tinhat-tray*.png, tools/tray/tray-icons.py) as ARGB32 pixmaps at
//!   64/32/22 px, decoded once with QImage; the tooltip line from tray_ctl.rs.
//! - The menu: Open Tin Hat · (in a call) Mute / Unmute · Quit Tin Hat. A click on the icon (Activate /
//!   SecondaryActivate) = open; the host shows the menu itself on the other button (ContextMenu is a no-op).
//! - `showMessage(title, body)`: the one-time notice as a freedesktop notification named "Tin Hat" with the app's
//!   desktop entry; its default action (a click on it) = open, like the icon.
//! Fail-safe: every bus step is a Result with a timeout and runs on the app's tokio runtime; any error = no icon,
//! `shown` false, `available` false and a reason. If the task itself ends (the session bus went away) the same.
//! Nothing on the GUI thread waits on the bus.

use core::pin::Pin;
use cxx_qt::CxxQtType;
#[cfg(target_os = "linux")]
use cxx_qt::Threading;
use cxx_qt_lib::QString;

#[cxx_qt::bridge]
pub mod qobject {
    extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name] // snake_case Rust -> camelCase QML
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(bool, visible)] //        QML: visible — show the icon (the setting "Keep running in the tray …")
        #[qproperty(bool, available)] //      QML: available — a tray host is there and the icon could be shown (live)
        #[qproperty(QString, reason)] //      QML: reason — why not available ("" when it is)
        #[qproperty(bool, shown)] //          QML: shown — the icon is registered with a watcher right now (live)
        #[qproperty(QString, icon_state)] //  QML: iconState — "idle" | "unread" | "call" | "call-muted" (tray_ctl.rs)
        #[qproperty(QString, tooltip)] //     QML: tooltip — the tooltip line (tray_ctl.rs)
        #[qproperty(bool, in_call)] //        QML: inCall — the menu shows the mute item
        #[qproperty(bool, mute_enabled)] //   QML: muteEnabled — false while a moderator holds the mute
        #[qproperty(QString, open_text)] //   QML: openText — the menu's labels (translated in QML)
        #[qproperty(QString, mute_text)] //   QML: muteText
        #[qproperty(QString, quit_text)] //   QML: quitText
        type SniTray = super::SniTrayRust;

        /// QML: start() — once: decode the icons, start watching for a tray host, show the icon when wanted.
        #[qinvokable]
        fn start(self: Pin<&mut SniTray>);
        /// QML: sync() — the properties changed: hand them to the D-Bus side (cheap; unchanged values send nothing).
        #[qinvokable]
        fn sync(self: Pin<&mut SniTray>);
        /// QML: showMessage(title, body) — a desktop notification from "Tin Hat"; a click on it emits messageClicked.
        #[qinvokable]
        fn show_message(self: Pin<&mut SniTray>, title: &QString, body: &QString);

        /// The icon was clicked (or middle-clicked).
        #[qsignal]
        fn activated(self: Pin<&mut SniTray>);
        /// The menu's Open Tin Hat.
        #[qsignal]
        fn open_clicked(self: Pin<&mut SniTray>);
        /// The menu's Mute / Unmute microphone.
        #[qsignal]
        fn mute_clicked(self: Pin<&mut SniTray>);
        /// The menu's Quit Tin Hat.
        #[qsignal]
        fn quit_clicked(self: Pin<&mut SniTray>);
        /// The notice from showMessage was clicked.
        #[qsignal]
        fn message_clicked(self: Pin<&mut SniTray>);
    }

    impl cxx_qt::Threading for SniTray {}
}

pub struct SniTrayRust {
    visible: bool,
    available: bool,
    reason: QString,
    shown: bool,
    icon_state: QString,
    tooltip: QString,
    in_call: bool,
    mute_enabled: bool,
    open_text: QString,
    mute_text: QString,
    quit_text: QString,
    started: bool,
}

impl Default for SniTrayRust {
    fn default() -> Self {
        Self {
            visible: false,
            available: false,
            reason: QString::from("starting"),
            shown: false,
            icon_state: QString::from("idle"),
            tooltip: QString::from("Tin Hat"),
            in_call: false,
            mute_enabled: true,
            open_text: QString::from("Open Tin Hat"),
            mute_text: QString::from("Mute microphone"),
            quit_text: QString::from("Quit Tin Hat"),
            started: false,
        }
    }
}

/// What the QML side wants shown (compared on every sync; equal = nothing sent).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Want {
    pub visible: bool,
    pub icon_state: String,
    pub tooltip: String,
    pub in_call: bool,
    pub mute_enabled: bool,
    pub open_text: String,
    pub mute_text: String,
    pub quit_text: String,
    /// how often the setting went from off to on (counted when sent, so a quick off → on that the D-Bus side reads as
    /// one change still restarts a failed registration's backoff)
    pub on_gen: u32,
}

/// What the D-Bus side reports back (queued to the GUI thread).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Activate,
    Open,
    Mute,
    Quit,
    MessageClicked,
    Available(bool, String),
    /// the icon is (not) registered with a watcher right now
    Shown(bool),
}

/// The pause before registration attempt `n` + 1 after `n` failed ones: 2 s, 4 s, 8 s … at most 60 s.
pub fn retry_delay(failed: u32) -> std::time::Duration {
    let secs = 2u64.saturating_mul(1u64 << failed.saturating_sub(1).min(5));
    std::time::Duration::from_secs(secs.min(60))
}

/// Is the item named in a watcher's StatusNotifierItemUnregistered ours? Watchers send "<bus name>/<path>" or the bare
/// bus name; ":1.7" must not match ":1.73/…".
pub fn is_our_item(unregistered: &str, our_name: &str) -> bool {
    !our_name.is_empty()
        && (unregistered == our_name || unregistered.split_once('/').is_some_and(|(n, _)| n == our_name))
}

/// GetGroupProperties: which ids to answer. An empty list means every item, the root (0) included.
pub fn group_ids(ids: &[i32]) -> Vec<i32> {
    if ids.is_empty() {
        std::iter::once(0).chain(MENU_IDS).collect()
    } else {
        ids.iter().copied().filter(|id| *id == 0 || MENU_IDS.contains(id)).collect()
    }
}

/// The value the GUI side sends next: `w`, with the off → on count carried on from `cur`.
pub fn next_want(cur: &Want, mut w: Want) -> Want {
    w.on_gen = cur.on_gen.wrapping_add(u32::from(w.visible && !cur.visible));
    w
}

/// dbusmenu GetLayout/GetGroupProperties property filter: an empty list asks for every property.
pub fn wants_prop(filter: &[String], name: &str) -> bool {
    filter.is_empty() || filter.iter().any(|f| f == name)
}

// ---- the menu (pure: what com.canonical.dbusmenu serves) ------------------------------------------------------------

pub const ID_OPEN: i32 = 1;
pub const ID_SEP_CALL: i32 = 2;
pub const ID_MUTE: i32 = 3;
pub const ID_SEP_QUIT: i32 = 4;
pub const ID_QUIT: i32 = 5;
pub const MENU_IDS: [i32; 5] = [ID_OPEN, ID_SEP_CALL, ID_MUTE, ID_SEP_QUIT, ID_QUIT];

/// One menu entry's dbusmenu properties, as plain values (the D-Bus side turns them into a{sv}).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prop {
    Str(&'static str, String),
    Bool(&'static str, bool),
}

/// A label for dbusmenu: '_' marks a mnemonic there, so a literal one is doubled.
pub fn menu_label(s: &str) -> String {
    s.replace('_', "__")
}

/// The properties of entry `id` for what is wanted now (None = no such entry).
pub fn menu_props(w: &Want, id: i32) -> Option<Vec<Prop>> {
    Some(match id {
        ID_OPEN => vec![Prop::Str("label", menu_label(&w.open_text))],
        ID_SEP_CALL => vec![Prop::Str("type", "separator".into()), Prop::Bool("visible", w.in_call)],
        ID_MUTE => vec![
            Prop::Str("label", menu_label(&w.mute_text)),
            Prop::Bool("visible", w.in_call),
            Prop::Bool("enabled", w.mute_enabled),
        ],
        ID_SEP_QUIT => vec![Prop::Str("type", "separator".into())],
        ID_QUIT => vec![Prop::Str("label", menu_label(&w.quit_text))],
        _ => return None,
    })
}

/// A click on menu entry `id` ("clicked" events only): what it asks for. The mute entry only while it is shown and
/// enabled (a host may still deliver a click on an entry it had drawn a moment before).
pub fn menu_event(w: &Want, id: i32, event_id: &str) -> Option<Event> {
    if event_id != "clicked" {
        return None;
    }
    match id {
        ID_OPEN => Some(Event::Open),
        ID_MUTE if w.in_call && w.mute_enabled => Some(Event::Mute),
        ID_QUIT => Some(Event::Quit),
        _ => None,
    }
}

/// Does a change from `a` to `b` change the menu (its layout revision goes up)?
pub fn menu_changed(a: &Want, b: &Want) -> bool {
    a.in_call != b.in_call
        || a.mute_enabled != b.mute_enabled
        || a.open_text != b.open_text
        || a.mute_text != b.mute_text
        || a.quit_text != b.quit_text
}

/// Is a tray host there? `watcher_owned`: org.kde.StatusNotifierWatcher has an owner; `host`: its
/// IsStatusNotifierHostRegistered (None = could not be read). Qt's own D-Bus tray asks the same two things.
pub fn availability(watcher_owned: bool, host: Option<bool>) -> (bool, &'static str) {
    if !watcher_owned {
        (false, "no-watcher")
    } else {
        match host {
            Some(true) => (true, ""),
            Some(false) => (false, "no-host"),
            None => (false, "watcher-unreadable"),
        }
    }
}

/// RGBA pixels (row-major, straight alpha) → one StatusNotifierItem pixmap's bytes: ARGB32 in network byte order.
pub fn argb_bytes(rgba: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() * 4);
    for p in rgba {
        out.extend_from_slice(&[p[3], p[0], p[1], p[2]]);
    }
    out
}

/// The icon sizes handed to the host (it picks the closest; KDE's panel draws 22-24 px, GNOME's 16-24 px).
pub const PIXMAP_SIZES: [i32; 3] = [64, 32, 22];

/// (width, height, ARGB32 bytes) per size, per icon state.
pub type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

static ICON_IDLE: &[u8] = include_bytes!("../assets/appicon/tinhat-tray.png");
static ICON_UNREAD: &[u8] = include_bytes!("../assets/appicon/tinhat-tray-unread.png");
static ICON_CALL: &[u8] = include_bytes!("../assets/appicon/tinhat-tray-call.png");
static ICON_MUTED: &[u8] = include_bytes!("../assets/appicon/tinhat-tray-muted.png");

/// The icon states and their PNGs (tray_ctl.rs icon_state's names).
pub const STATES: [&str; 4] = ["idle", "unread", "call", "call-muted"];

fn png_for(state: &str) -> &'static [u8] {
    match state {
        "unread" => ICON_UNREAD,
        "call" => ICON_CALL,
        "call-muted" => ICON_MUTED,
        _ => ICON_IDLE,
    }
}

/// Decode one state's PNG at every size (QImage; GUI thread). Empty on any failure (the host then shows a generic
/// icon; nothing else changes).
fn decode_pixmaps(state: &str) -> Pixmaps {
    use cxx_qt_lib::{AspectRatioMode, QImage, TransformationMode};
    let Some(img) = QImage::from_data(png_for(state), Some("PNG")) else {
        eprintln!("[tray] icon '{state}' could not be decoded");
        return Vec::new();
    };
    let mut out = Vec::new();
    for s in PIXMAP_SIZES {
        let im = if img.width() == s && img.height() == s {
            img.clone()
        } else {
            img.scaled(s, s, AspectRatioMode::KeepAspectRatio, TransformationMode::SmoothTransformation)
        };
        let (w, h) = (im.width(), im.height());
        if w <= 0 || h <= 0 {
            continue;
        }
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let c = im.pixel_color(x, y);
                px.push([c.red() as u8, c.green() as u8, c.blue() as u8, c.alpha() as u8]);
            }
        }
        out.push((w, h, argb_bytes(&px)));
    }
    out
}

impl qobject::SniTray {
    fn want(&self) -> Want {
        Want {
            visible: *self.visible(),
            icon_state: self.icon_state().to_string(),
            tooltip: self.tooltip().to_string(),
            in_call: *self.in_call(),
            mute_enabled: *self.mute_enabled(),
            open_text: self.open_text().to_string(),
            mute_text: self.mute_text().to_string(),
            quit_text: self.quit_text().to_string(),
            on_gen: 0,
        }
    }

    pub fn start(mut self: Pin<&mut Self>) {
        if self.rust().started {
            return;
        }
        self.as_mut().rust_mut().started = true;
        #[cfg(target_os = "linux")]
        {
            let icons: Vec<(String, Pixmaps)> = STATES.iter().map(|s| (s.to_string(), decode_pixmaps(s))).collect();
            let qt = self.qt_thread();
            let emit: linux::Emitter = std::sync::Arc::new(move |ev: Event| {
                let _ = qt.queue(move |mut o| match ev {
                    Event::Activate => o.as_mut().activated(),
                    Event::Open => o.as_mut().open_clicked(),
                    Event::Mute => o.as_mut().mute_clicked(),
                    Event::Quit => o.as_mut().quit_clicked(),
                    Event::MessageClicked => o.as_mut().message_clicked(),
                    Event::Available(on, why) => {
                        o.as_mut().set_reason(QString::from(&why));
                        o.as_mut().set_available(on);
                    }
                    Event::Shown(on) => o.as_mut().set_shown(on),
                });
            });
            let _ = NOTICE_EMIT.set(emit.clone());
            linux::start(self.want(), icons, emit);
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.as_mut().set_reason(QString::from("unsupported"));
            self.as_mut().set_available(false);
        }
    }

    pub fn sync(self: Pin<&mut Self>) {
        #[cfg(target_os = "linux")]
        linux::want(self.want());
    }

    pub fn show_message(self: Pin<&mut Self>, title: &QString, body: &QString) {
        #[cfg(target_os = "linux")]
        linux::notice(title.to_string(), body.to_string());
        #[cfg(not(target_os = "linux"))]
        let _ = (title, body);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{availability, group_ids, is_our_item, menu_changed, menu_event, menu_props, next_want, retry_delay, wants_prop, Event, Pixmaps, Prop, Want, MENU_IDS};
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, StructureBuilder, Value};

    pub(super) type Emitter = Arc<dyn Fn(Event) + Send + Sync>;

    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const WATCHER_PATH: &str = "/StatusNotifierWatcher";
    const ITEM_PATH: &str = "/StatusNotifierItem";
    const MENU_PATH: &str = "/MenuBar";
    const NOTIF: &str = "org.freedesktop.Notifications";
    const NOTIF_PATH: &str = "/org/freedesktop/Notifications";
    /// No bus call may hang the tray's task longer than this.
    const STEP: Duration = Duration::from_secs(5);

    static WANT: OnceLock<tokio::sync::watch::Sender<Want>> = OnceLock::new();

    async fn step<T, E: std::fmt::Display>(what: &str, f: impl std::future::Future<Output = Result<T, E>>) -> Result<T, String> {
        match tokio::time::timeout(STEP, f).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(format!("{what}: {e}")),
            Err(_) => Err(format!("{what}: no answer in {} s", STEP.as_secs())),
        }
    }

    pub(super) fn start(first: Want, icons: Vec<(String, Pixmaps)>, emit: Emitter) {
        let (tx, rx) = tokio::sync::watch::channel(first);
        if WANT.set(tx).is_err() {
            return;
        }
        let icons: Arc<HashMap<String, Pixmaps>> = Arc::new(icons.into_iter().collect());
        crate::bridge::runtime().spawn(async move {
            // Ok = the app is going away (the QML side dropped its sender); anything else leaves no icon behind and
            // says so, so the X quits again instead of hiding the window into nothing
            if let Err(e) = run(rx, icons, emit.clone()).await {
                eprintln!("[tray] the tray stopped: {e}");
                emit(Event::Shown(false));
                emit(Event::Available(false, format!("error: {e}")));
            }
        });
    }

    pub(super) fn want(w: Want) {
        if let Some(tx) = WANT.get() {
            tx.send_if_modified(|cur| {
                let w = next_want(cur, w);
                if *cur == w {
                    false
                } else {
                    *cur = w;
                    true
                }
            });
        }
    }

    /// Is a tray host there now?
    async fn check(bus: &zbus::Connection) -> (bool, String) {
        let owned = match zbus::fdo::DBusProxy::new(bus).await {
            Ok(d) => match zbus::names::BusName::try_from(WATCHER) {
                Ok(n) => step("NameHasOwner", d.name_has_owner(n)).await.unwrap_or(false),
                Err(_) => false,
            },
            Err(_) => false,
        };
        let host = if owned {
            match step("watcher proxy", zbus::Proxy::new(bus, WATCHER, WATCHER_PATH, WATCHER)).await {
                Ok(p) => step("IsStatusNotifierHostRegistered", p.get_property::<bool>("IsStatusNotifierHostRegistered")).await.ok(),
                Err(_) => None,
            }
        } else {
            None
        };
        let (on, why) = availability(owned, host);
        (on, why.to_string())
    }

    async fn run(mut rx: tokio::sync::watch::Receiver<Want>, icons: Arc<HashMap<String, Pixmaps>>, emit: Emitter) -> Result<(), String> {
        let bus = crate::notify::connection().await.ok_or_else(|| "no session bus".to_string())?;
        let dbus = step("DBus proxy", zbus::fdo::DBusProxy::new(&bus)).await?;
        // subscribe BEFORE the first look, so a watcher arriving in between is a queued change, not a missed one
        let mut owners = step("NameOwnerChanged", dbus.receive_name_owner_changed_with_args(&[(0, WATCHER)])).await?;
        let watcher = step("watcher proxy", zbus::Proxy::new(&bus, WATCHER, WATCHER_PATH, WATCHER)).await?;
        let mut hosts_in = step("StatusNotifierHostRegistered", watcher.receive_signal("StatusNotifierHostRegistered")).await?;
        let mut hosts_out = step("StatusNotifierHostUnregistered", watcher.receive_signal("StatusNotifierHostUnregistered")).await?;
        // the watcher dropping OUR item (its connection broke, the watcher threw it out) while watcher and host stay
        let mut items_out = step("StatusNotifierItemUnregistered", watcher.receive_signal("StatusNotifierItemUnregistered")).await?;
        let mut avail = check(&bus).await;
        eprintln!("[tray] Linux tray (StatusNotifierItem): host {}", if avail.0 { "available".to_string() } else { format!("not available ({})", avail.1) });
        emit(Event::Available(avail.0, avail.1.clone()));
        let mut item: Option<ItemConn> = None;
        // a registration that failed: not retried before `retry_at` (2 s, 4 s … 60 s), at once when the host changes or
        // the setting is turned back on
        let mut failures: u32 = 0;
        let mut retry_at: Option<tokio::time::Instant> = None;
        let mut on_gen = rx.borrow().on_gen;
        let ended = loop {
            let w = rx.borrow_and_update().clone();
            if w.on_gen != on_gen {
                // the setting was turned back on (maybe off and on between two reads): a fresh start
                on_gen = w.on_gen;
                failures = 0;
                retry_at = None;
            }
            if w.visible && avail.0 && retry_at.is_none() {
                match item.as_mut() {
                    Some(i) => {
                        if let Err(e) = i.update(&w).await {
                            eprintln!("[tray] update failed: {e}");
                        }
                    }
                    None => match ItemConn::open(&w, icons.clone(), emit.clone()).await {
                        Ok(i) => {
                            eprintln!("[tray] icon shown ({} {ITEM_PATH})", i.name);
                            item = Some(i);
                            // always: an earlier failure may have left `available` false (also after an off → on)
                            emit(Event::Available(true, String::new()));
                            failures = 0;
                            emit(Event::Shown(true));
                        }
                        Err(e) => {
                            failures = failures.saturating_add(1);
                            let wait = retry_delay(failures);
                            eprintln!("[tray] the icon could not be shown: {e} (try {failures}; again in {} s)", wait.as_secs());
                            retry_at = Some(tokio::time::Instant::now() + wait);
                            emit(Event::Shown(false));
                            emit(Event::Available(false, format!("error: {e}")));
                        }
                    },
                }
            } else if let Some(i) = item.take() {
                eprintln!("[tray] icon removed");
                i.close().await;
                emit(Event::Shown(false));
            }
            let deadline = retry_at;
            let retry = async move {
                match deadline {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                r = rx.changed() => { if r.is_err() { break None; } }
                m = owners.next() => {
                    if m.is_none() { break Some("the watcher's name stream ended"); }
                    // the watcher came, went or changed hands: a fresh registration with the new one
                    if let Some(i) = item.take() {
                        i.close().await;
                        emit(Event::Shown(false));
                    }
                    failures = 0;
                    retry_at = None;
                    avail = check(&bus).await;
                    eprintln!("[tray] watcher changed: host {}", if avail.0 { "available".to_string() } else { format!("not available ({})", avail.1) });
                    emit(Event::Available(avail.0, avail.1.clone()));
                }
                m = hosts_in.next() => {
                    if m.is_none() { break Some("the host-registered stream ended"); }
                    retry_at = None;
                    let was = avail.0;
                    avail = check(&bus).await;
                    if avail.0 != was || failures > 0 {
                        eprintln!("[tray] a tray host registered: host {}", if avail.0 { "available".to_string() } else { format!("still not available ({})", avail.1) });
                        emit(Event::Available(avail.0, avail.1.clone()));
                    }
                    failures = 0;
                }
                m = hosts_out.next() => {
                    if m.is_none() { break Some("the host-unregistered stream ended"); }
                    // the last host may have gone (Plasma's panel restarting) while the watcher stays: ask again; with
                    // no host the loop's top takes the icon down and `shown` goes false (the X quits again)
                    avail = check(&bus).await;
                    eprintln!("[tray] a tray host unregistered: host {}", if avail.0 { "still available".to_string() } else { format!("not available ({})", avail.1) });
                    emit(Event::Available(avail.0, avail.1.clone()));
                    // another host may still be there: a waiting retry goes now, from the start of the backoff
                    failures = 0;
                    retry_at = None;
                }
                m = items_out.next() => {
                    let Some(m) = m else { break Some("the item-unregistered stream ended") };
                    let gone: String = m.body().deserialize::<String>().unwrap_or_default();
                    if item.as_ref().is_some_and(|i| is_our_item(&gone, &i.name)) {
                        eprintln!("[tray] the watcher dropped our icon ({gone}): registering it again");
                        if let Some(i) = item.take() {
                            i.close().await;
                        }
                        emit(Event::Shown(false));
                        failures = failures.saturating_add(1);
                        retry_at = Some(tokio::time::Instant::now() + retry_delay(failures));
                    }
                }
                _ = retry => {
                    retry_at = None;
                    eprintln!("[tray] trying the icon again (try {})", failures.saturating_add(1));
                }
            }
        };
        if let Some(i) = item.take() {
            i.close().await;
        }
        match ended {
            None => Ok(()),
            Some(why) => Err(why.to_string()),
        }
    }

    /// The icon's own connection (closed = the icon is gone from every host).
    struct ItemConn {
        conn: zbus::Connection,
        name: String,
        shown: Want,
        revision: u32,
    }

    impl ItemConn {
        async fn open(w: &Want, icons: Arc<HashMap<String, Pixmaps>>, emit: Emitter) -> Result<Self, String> {
            let item = Item { want: w.clone(), icons, emit: emit.clone() };
            let menu = Menu { want: w.clone(), revision: 1, emit };
            let conn = step(
                "item connection",
                async {
                    zbus::connection::Builder::session()?
                        .method_timeout(STEP)
                        .serve_at(ITEM_PATH, item)?
                        .serve_at(MENU_PATH, menu)?
                        .build()
                        .await
                },
            )
            .await?;
            let name = conn.unique_name().map(|n| n.to_string()).ok_or_else(|| "no unique bus name".to_string())?;
            let watcher = step("watcher proxy", zbus::Proxy::new(&conn, WATCHER, WATCHER_PATH, WATCHER)).await?;
            step("RegisterStatusNotifierItem", watcher.call_method("RegisterStatusNotifierItem", &(name.as_str(),))).await?;
            Ok(Self { conn, name, shown: w.clone(), revision: 1 })
        }

        async fn update(&mut self, w: &Want) -> Result<(), String> {
            if *w == self.shown {
                return Ok(());
            }
            let os = self.conn.object_server();
            let item = step("item iface", os.interface::<_, Item>(ITEM_PATH)).await?;
            {
                let mut g = item.get_mut().await;
                g.want = w.clone();
            }
            let em = item.signal_emitter();
            if w.icon_state != self.shown.icon_state {
                step("NewIcon", Item::new_icon(em)).await?;
            }
            if w.tooltip != self.shown.tooltip || w.icon_state != self.shown.icon_state {
                step("NewToolTip", Item::new_tool_tip(em)).await?;
            }
            if menu_changed(&self.shown, w) {
                let menu = step("menu iface", os.interface::<_, Menu>(MENU_PATH)).await?;
                self.revision = self.revision.wrapping_add(1).max(1);
                {
                    let mut g = menu.get_mut().await;
                    g.want = w.clone();
                    g.revision = self.revision;
                }
                let changed: Vec<(i32, HashMap<String, OwnedValue>)> = MENU_IDS.iter().map(|id| (*id, props_dict(w, *id, &[]))).collect();
                step("ItemsPropertiesUpdated", Menu::items_properties_updated(menu.signal_emitter(), changed, Vec::new())).await?;
                step("LayoutUpdated", Menu::layout_updated(menu.signal_emitter(), self.revision, 0)).await?;
            }
            self.shown = w.clone();
            Ok(())
        }

        async fn close(self) {
            let _ = tokio::time::timeout(STEP, self.conn.close()).await;
        }
    }

    struct Item {
        want: Want,
        icons: Arc<HashMap<String, Pixmaps>>,
        emit: Emitter,
    }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Item {
        fn activate(&self, _x: i32, _y: i32) {
            (self.emit)(Event::Activate);
        }
        fn secondary_activate(&self, _x: i32, _y: i32) {
            (self.emit)(Event::Activate);
        }
        /// Hosts draw our dbusmenu themselves; a host that asks us instead gets nothing (no QMenu here, by design).
        fn context_menu(&self, _x: i32, _y: i32) {}
        fn scroll(&self, _delta: i32, _orientation: String) {}

        #[zbus(property)]
        fn category(&self) -> String {
            "Communications".into()
        }
        #[zbus(property)]
        fn id(&self) -> String {
            "dev.tinhat.TinHat".into()
        }
        #[zbus(property)]
        fn title(&self) -> String {
            "Tin Hat".into()
        }
        #[zbus(property)]
        fn status(&self) -> String {
            "Active".into()
        }
        #[zbus(property)]
        fn window_id(&self) -> i32 {
            0
        }
        #[zbus(property)]
        fn icon_theme_path(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn menu(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(MENU_PATH).expect("static path")
        }
        #[zbus(property)]
        fn item_is_menu(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn icon_name(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn icon_pixmap(&self) -> Pixmaps {
            self.icons.get(&self.want.icon_state).or_else(|| self.icons.get("idle")).cloned().unwrap_or_default()
        }
        #[zbus(property)]
        fn overlay_icon_name(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn overlay_icon_pixmap(&self) -> Pixmaps {
            Vec::new()
        }
        #[zbus(property)]
        fn attention_icon_name(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn attention_icon_pixmap(&self) -> Pixmaps {
            Vec::new()
        }
        #[zbus(property)]
        fn attention_movie_name(&self) -> String {
            String::new()
        }
        /// (icon name, icon pixmaps, title, description): the line as on Windows, as the title.
        #[zbus(property)]
        fn tool_tip(&self) -> (String, Pixmaps, String, String) {
            (String::new(), Vec::new(), self.want.tooltip.clone(), String::new())
        }

        #[zbus(signal)]
        async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
        #[zbus(signal)]
        async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
        #[zbus(signal)]
        async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
        #[zbus(signal)]
        async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
    }

    struct Menu {
        want: Want,
        revision: u32,
        emit: Emitter,
    }

    /// Entry `id`'s properties as a{sv}, only those in `filter` (empty = all). Id 0 = the root.
    fn props_dict(w: &Want, id: i32, filter: &[String]) -> HashMap<String, OwnedValue> {
        let mut m = HashMap::new();
        let props = if id == 0 { vec![Prop::Str("children-display", "submenu".into())] } else { menu_props(w, id).unwrap_or_default() };
        for p in props {
            let (k, v) = match p {
                Prop::Str(k, s) => (k, OwnedValue::try_from(Value::from(s))),
                Prop::Bool(k, b) => (k, OwnedValue::try_from(Value::from(b))),
            };
            if !wants_prop(filter, k) {
                continue;
            }
            if let Ok(v) = v {
                m.insert(k.to_string(), v);
            }
        }
        m
    }

    /// One dbusmenu node: (id, properties, children) — `(ia{sv}av)`.
    type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

    fn leaf(w: &Want, id: i32, filter: &[String]) -> Option<OwnedValue> {
        let s = StructureBuilder::new()
            .add_field(id)
            .append_field(Value::from(props_dict(w, id, filter)))
            .append_field(Value::from(Vec::<OwnedValue>::new()))
            .build()
            .ok()?;
        OwnedValue::try_from(Value::from(s)).ok()
    }

    /// GetLayout: `depth` 0 = the node alone (no children), anything else (-1 = all) = the node and its entries (our
    /// menu is one level deep).
    fn layout(w: &Want, parent: i32, depth: i32, filter: &[String]) -> Option<Node> {
        if parent == 0 {
            let kids = if depth == 0 { Vec::new() } else { MENU_IDS.iter().filter_map(|id| leaf(w, *id, filter)).collect() };
            Some((0, props_dict(w, 0, filter), kids))
        } else if MENU_IDS.contains(&parent) {
            Some((parent, props_dict(w, parent, filter), Vec::new()))
        } else {
            None
        }
    }

    #[zbus::interface(name = "com.canonical.dbusmenu")]
    impl Menu {
        fn get_layout(&self, parent_id: i32, recursion_depth: i32, property_names: Vec<String>) -> zbus::fdo::Result<(u32, Node)> {
            layout(&self.want, parent_id, recursion_depth, &property_names)
                .map(|n| (self.revision, n))
                .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no menu item {parent_id}")))
        }
        fn get_group_properties(&self, ids: Vec<i32>, property_names: Vec<String>) -> Vec<(i32, HashMap<String, OwnedValue>)> {
            group_ids(&ids).into_iter().map(|id| (id, props_dict(&self.want, id, &property_names))).collect()
        }
        fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
            props_dict(&self.want, id, &[])
                .remove(&name)
                .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no property {name} on {id}")))
        }
        fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
            if let Some(ev) = menu_event(&self.want, id, &event_id) {
                (self.emit)(ev);
            }
        }
        fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
            let mut bad = Vec::new();
            for (id, event_id, _, _) in events {
                if !MENU_IDS.contains(&id) {
                    bad.push(id);
                } else if let Some(ev) = menu_event(&self.want, id, &event_id) {
                    (self.emit)(ev);
                }
            }
            bad
        }
        fn about_to_show(&self, _id: i32) -> bool {
            false
        }
        fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
            (Vec::new(), ids.into_iter().filter(|id| *id != 0 && !MENU_IDS.contains(id)).collect())
        }

        #[zbus(property)]
        fn version(&self) -> u32 {
            3
        }
        #[zbus(property)]
        fn text_direction(&self) -> String {
            "ltr".into()
        }
        #[zbus(property)]
        fn status(&self) -> String {
            "normal".into()
        }
        #[zbus(property)]
        fn icon_theme_path(&self) -> Vec<String> {
            Vec::new()
        }

        #[zbus(signal)]
        async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;
        /// `a(ia{sv})a(ias)`: for hosts that keep entries' properties apart from the layout (labels, visible, enabled)
        #[zbus(signal)]
        async fn items_properties_updated(
            emitter: &SignalEmitter<'_>,
            updated: Vec<(i32, HashMap<String, OwnedValue>)>,
            removed: Vec<(i32, Vec<String>)>,
        ) -> zbus::Result<()>;
    }

    /// The one-time notice: a notification named "Tin Hat" with the app's desktop entry; its default action (a click)
    /// opens the window. Best effort: a failure is logged, nothing else.
    pub(super) fn notice(title: String, body: String) {
        let emit = super::NOTICE_EMIT.get().cloned();
        crate::bridge::runtime().spawn(async move {
            let Some(bus) = crate::notify::connection().await else { return };
            let res: Result<(), String> = async {
                let p = step("notifications proxy", zbus::Proxy::new(&bus, NOTIF, NOTIF_PATH, NOTIF)).await?;
                let mut acts = step("ActionInvoked", p.receive_signal("ActionInvoked")).await?;
                let mut closed = step("NotificationClosed", p.receive_signal("NotificationClosed")).await?;
                let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
                hints.insert("desktop-entry", Value::from("dev.tinhat.TinHat"));
                let actions = vec!["default", "Open Tin Hat"];
                let reply = step(
                    "Notify",
                    p.call_method("Notify", &("Tin Hat", 0u32, "dev.tinhat.TinHat", title.as_str(), body.as_str(), actions, hints, -1i32)),
                )
                .await?;
                let id: u32 = reply.body().deserialize().map_err(|e| format!("Notify reply: {e}"))?;
                eprintln!("[tray] notice sent (id {id})");
                let until = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
                loop {
                    tokio::select! {
                        biased;
                        m = acts.next() => {
                            let Some(m) = m else { break };
                            if let Ok((nid, key)) = m.body().deserialize::<(u32, String)>() {
                                if nid == id && key == "default" {
                                    if let Some(e) = &emit { e(Event::MessageClicked); }
                                    break;
                                }
                            }
                        }
                        m = closed.next() => {
                            let Some(m) = m else { break };
                            if let Ok((nid, _)) = m.body().deserialize::<(u32, u32)>() {
                                if nid == id { break; }
                            }
                        }
                        _ = tokio::time::sleep_until(until) => break,
                    }
                }
                Ok(())
            }
            .await;
            if let Err(e) = res {
                eprintln!("[tray] notice failed: {e}");
            }
        });
    }
}

/// Where the notice's click goes (set by start()).
#[cfg(target_os = "linux")]
static NOTICE_EMIT: std::sync::OnceLock<linux::Emitter> = std::sync::OnceLock::new();

#[cfg(test)]
mod tests {
    use super::*;

    fn w(in_call: bool, mute_enabled: bool) -> Want {
        Want {
            visible: true,
            icon_state: "idle".into(),
            tooltip: "Tin Hat".into(),
            in_call,
            mute_enabled,
            open_text: "Open Tin Hat".into(),
            mute_text: "Mute microphone".into(),
            quit_text: "Quit Tin Hat".into(),
            on_gen: 0,
        }
    }

    #[test]
    fn the_menu_is_open_mute_in_a_call_and_quit() {
        let off = w(false, true);
        assert_eq!(menu_props(&off, ID_OPEN), Some(vec![Prop::Str("label", "Open Tin Hat".into())]));
        assert_eq!(menu_props(&off, ID_QUIT), Some(vec![Prop::Str("label", "Quit Tin Hat".into())]));
        // no call: the mute entry and its separator are hidden
        assert!(menu_props(&off, ID_MUTE).unwrap().contains(&Prop::Bool("visible", false)));
        assert!(menu_props(&off, ID_SEP_CALL).unwrap().contains(&Prop::Bool("visible", false)));
        let on = w(true, true);
        assert!(menu_props(&on, ID_MUTE).unwrap().contains(&Prop::Bool("visible", true)));
        assert!(menu_props(&on, ID_MUTE).unwrap().contains(&Prop::Bool("enabled", true)));
        // a moderator's mute: shown, not clickable
        assert!(menu_props(&w(true, false), ID_MUTE).unwrap().contains(&Prop::Bool("enabled", false)));
        assert_eq!(menu_props(&on, 0), None);
        assert_eq!(menu_props(&on, 99), None);
    }

    #[test]
    fn menu_clicks_map_to_actions_only_where_allowed() {
        let on = w(true, true);
        assert_eq!(menu_event(&on, ID_OPEN, "clicked"), Some(Event::Open));
        assert_eq!(menu_event(&on, ID_MUTE, "clicked"), Some(Event::Mute));
        assert_eq!(menu_event(&on, ID_QUIT, "clicked"), Some(Event::Quit));
        // hover / opened / closed events do nothing
        assert_eq!(menu_event(&on, ID_QUIT, "hovered"), None);
        assert_eq!(menu_event(&on, ID_OPEN, "opened"), None);
        // the mute entry outside a call or under a moderator's mute: a late click does nothing
        assert_eq!(menu_event(&w(false, true), ID_MUTE, "clicked"), None);
        assert_eq!(menu_event(&w(true, false), ID_MUTE, "clicked"), None);
        // separators and unknown ids
        assert_eq!(menu_event(&on, ID_SEP_CALL, "clicked"), None);
        assert_eq!(menu_event(&on, 42, "clicked"), None);
    }

    #[test]
    fn only_menu_changes_bump_the_layout() {
        let a = w(false, true);
        let mut b = a.clone();
        b.icon_state = "unread".into();
        b.tooltip = "Tin Hat · 3 unread".into();
        assert!(!menu_changed(&a, &b), "icon and tooltip are not the menu");
        assert!(menu_changed(&a, &w(true, true)));
        assert!(menu_changed(&w(true, true), &w(true, false)));
        let mut c = a.clone();
        c.mute_text = "Unmute microphone".into();
        assert!(menu_changed(&a, &c));
    }

    #[test]
    fn a_failed_registration_is_retried_sooner_then_later_never_past_a_minute() {
        let secs: Vec<u64> = (1..=8).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(secs, vec![2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(retry_delay(0).as_secs(), 2);
        assert_eq!(retry_delay(u32::MAX).as_secs(), 60);
    }

    #[test]
    fn a_property_filter_keeps_only_what_was_asked_for() {
        assert!(wants_prop(&[], "label"));
        let f = vec!["label".to_string()];
        assert!(wants_prop(&f, "label"));
        assert!(!wants_prop(&f, "visible"));
    }

    #[test]
    fn a_tray_needs_a_watcher_and_a_host() {
        assert_eq!(availability(false, None), (false, "no-watcher"));
        assert_eq!(availability(false, Some(true)), (false, "no-watcher"));
        assert_eq!(availability(true, Some(false)), (false, "no-host"));
        assert_eq!(availability(true, None), (false, "watcher-unreadable"));
        assert_eq!(availability(true, Some(true)), (true, ""));
    }

    #[test]
    fn pixmaps_are_argb_in_network_order_and_labels_escape_mnemonics() {
        assert_eq!(argb_bytes(&[[0x11, 0x22, 0x33, 0x44], [1, 2, 3, 255]]), vec![0x44, 0x11, 0x22, 0x33, 255, 1, 2, 3]);
        assert_eq!(menu_label("Open Tin_Hat"), "Open Tin__Hat");
        assert_eq!(menu_label("Quit Tin Hat"), "Quit Tin Hat");
    }

    #[test]
    fn only_our_own_item_counts_as_dropped() {
        assert!(is_our_item(":1.7/StatusNotifierItem", ":1.7"));
        assert!(is_our_item(":1.7", ":1.7"));
        assert!(!is_our_item(":1.73/StatusNotifierItem", ":1.7"));
        assert!(!is_our_item(":1.73", ":1.7"));
        assert!(!is_our_item("org.kde.StatusNotifierItem-12-1/StatusNotifierItem", ":1.7"));
        assert!(!is_our_item("", ""));
    }

    #[test]
    fn asking_for_every_group_property_includes_the_root() {
        assert_eq!(group_ids(&[]), vec![0, ID_OPEN, ID_SEP_CALL, ID_MUTE, ID_SEP_QUIT, ID_QUIT]);
        assert_eq!(group_ids(&[0]), vec![0]);
        assert_eq!(group_ids(&[ID_QUIT, 99, ID_OPEN]), vec![ID_QUIT, ID_OPEN]);
    }

    #[test]
    fn turning_the_tray_back_on_is_counted_even_when_read_once() {
        let off = Want { visible: false, ..w(false, true) };
        let on = w(false, true);
        let a = next_want(&Want::default(), on.clone());
        assert_eq!(a.on_gen, 1);
        let b = next_want(&a, off.clone());
        assert_eq!(b.on_gen, 1);
        let c = next_want(&b, on.clone());
        // off then on, even if the D-Bus side only ever reads `a` and `c`: they differ, so the backoff restarts
        assert_eq!(c.on_gen, 2);
        assert_ne!(a, c);
        // other changes while on don't count
        let d = next_want(&c, Want { tooltip: "Tin Hat · 2 unread".into(), ..on });
        assert_eq!(d.on_gen, 2);
    }
}
