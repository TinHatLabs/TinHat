//! TrayController — UI audit ws05 (2026-12-06): the tray icon and close-to-tray on Windows and Linux.
//!
//! The icon itself: on Windows Qt's (`Qt.labs.platform` SystemTrayIcon in TrayIcon.qml, the native notification-area
//! icon); on Linux our own StatusNotifierItem on the session bus (tray_sni.rs + SniTrayIcon.qml, 2026-12-06 —
//! Qt's Linux tray goes through the running platform theme, and KDE's builds a QWidget menu that aborts a
//! QGuiApplication at start). KDE Plasma, GNOME with the AppIndicator extension and most panels show it; it registers
//! under its connection's unique bus name, so a Flatpak needs only `--talk-name=org.kde.StatusNotifierWatcher`. Where
//! no StatusNotifier watcher runs (plain GNOME, some tiling setups) the tray is not available and nothing changes:
//! closing the window quits, as before. Main.qml reads that answer again at every close. The tray is created only
//! after the main window is on screen, under the start guard below. macOS: no tray (the Mac app has its own shell).
//!
//! The rules (pure, unit-tested here; Main.qml asks through the invokables):
//! - [`close_action`]: the window's ✕ hides it to the tray when the tray is shown and the person keeps "Keep running in
//!   the tray when I close the window" on (the default where a tray is available); a Quit (the tray menu, the sign-in
//!   screen, the installer's request) or a quit already confirmed always goes the quit way; the quit way in a call asks
//!   first (10.1 TH-SHELL-04), so a close never leaves a call silently. A hidden window keeps the call, the share and the
//!   notifications running. If the tray goes away while the window is hidden, launching Tin Hat again brings it back.
//! - [`icon_state`] / [`tooltip`]: the icon and its tooltip say "unread" (the corner badge, `nav.globalBadge`) and "in a
//!   call" (muted or not).
//! - The pref is `ui-close-to-tray` ("0" = off; anything else = on), the one-time notice `ui-close-to-tray-told`.
//!
//! A second launch while the app runs (hidden in the tray or not) used to print "already running" and stop: the window
//! stayed where it was, which a tray makes worse (nothing on screen at all). Now it leaves a show request in the
//! single-instance lock's folder ([`request_show`], main.rs) and the running app brings its window back
//! ([`take_show_request`], polled by Main.qml once a second). Only a timestamp is written; nothing is read from it.
//! The Windows installer's Repair / Uninstall helper leaves a quit request the same way ([`QUIT_REQUEST_FILE`]).

use core::pin::Pin;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use cxx_qt_lib::QString;

#[cxx_qt::bridge]
pub mod qobject {
    extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type TrayController = super::TrayControllerRust;

        /// QML: supported(os) — does this platform get a tray icon at all ("windows" / "linux" yes; "osx" … no).
        #[qinvokable]
        fn supported(self: &TrayController, os: &QString) -> bool;
        /// QML: keepInTray(pref) — the setting from its stored value (`ui-close-to-tray`; "" = never set = on).
        #[qinvokable]
        fn keep_in_tray(self: &TrayController, pref: &QString) -> bool;
        /// QML: closeAction(trayShown, keep, quitting, inCall, quitConfirmed) → "hide" | "confirm" | "quit".
        #[qinvokable]
        fn close_action(self: &TrayController, tray_shown: bool, keep: bool, quitting: bool, in_call: bool, quit_confirmed: bool) -> QString;
        /// QML: iconState(unreadBadge, inCall, micMuted) → "idle" | "unread" | "call" | "call-muted".
        #[qinvokable]
        fn icon_state(self: &TrayController, unread_badge: &QString, in_call: bool, mic_muted: bool) -> QString;
        /// QML: tooltip(unreadBadge, inCall, micMuted) — the icon's tooltip line.
        #[qinvokable]
        fn tooltip(self: &TrayController, unread_badge: &QString, in_call: bool, mic_muted: bool) -> QString;
        /// QML: takeShowRequest() — true once for each "show the window" a second launch asked for.
        #[qinvokable]
        fn take_show_request(self: Pin<&mut TrayController>) -> bool;
        /// QML: takeQuitRequest() — true once for each "quit" the Windows installer's helper asked for (tinhat-maint.ps1).
        #[qinvokable]
        fn take_quit_request(self: Pin<&mut TrayController>) -> bool;
        /// QML: guardBegin() — the tray's start guard: "" = go ahead and create the tray now (the marker says so until
        /// guardDone()); "guard" = the last start of this build died while creating the tray: no tray for this build.
        #[qinvokable]
        fn guard_begin(self: &TrayController) -> QString;
        /// QML: guardDone() — the tray was created, or failed without taking the app down.
        #[qinvokable]
        fn guard_done(self: &TrayController);
    }
}

#[derive(Default)]
pub struct TrayControllerRust {}

/// What closing the main window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// hide the window; Tin Hat keeps running in the tray (a call goes on)
    Hide,
    /// in a call: ask "Leave the call and quit?" first
    Confirm,
    /// quit the app
    Quit,
}

impl CloseAction {
    pub fn as_str(self) -> &'static str {
        match self {
            CloseAction::Hide => "hide",
            CloseAction::Confirm => "confirm",
            CloseAction::Quit => "quit",
        }
    }
}

/// Platforms with a tray icon (Qt's `Qt.platform.os` names).
pub fn supported(os: &str) -> bool {
    matches!(os, "windows" | "linux")
}

/// The stored setting: "0" = off; never set (or anything else) = on.
pub fn keep_in_tray(pref: &str) -> bool {
    pref.trim() != "0"
}

/// The window's close. `tray_shown` = the icon is in the tray right now (supported platform, the tray available, the
/// setting on); `quitting` = a Quit asked for this close; `in_call` = any call state (joined, joining, reconnecting,
/// hanging up); `quit_confirmed` = the person already said yes to "Leave the call and quit?" — a quit then, never a hide.
pub fn close_action(tray_shown: bool, keep: bool, quitting: bool, in_call: bool, quit_confirmed: bool) -> CloseAction {
    if tray_shown && keep && !quitting && !quit_confirmed {
        CloseAction::Hide
    } else if in_call && !quit_confirmed {
        CloseAction::Confirm
    } else {
        CloseAction::Quit
    }
}

/// Which icon the tray shows. A call wins over unread (the call is what needs the person now).
pub fn icon_state(unread_badge: &str, in_call: bool, mic_muted: bool) -> &'static str {
    if in_call {
        if mic_muted {
            "call-muted"
        } else {
            "call"
        }
    } else if !unread_badge.trim().is_empty() {
        "unread"
    } else {
        "idle"
    }
}

/// The icon's tooltip: "Tin Hat", "Tin Hat · 3 unread", "Tin Hat · In a call", "Tin Hat · In a call (muted) · 3 unread".
pub fn tooltip(unread_badge: &str, in_call: bool, mic_muted: bool) -> String {
    let mut t = String::from("Tin Hat");
    if in_call {
        t.push_str(if mic_muted { " · In a call (muted)" } else { " · In a call" });
    }
    let b = unread_badge.trim();
    if !b.is_empty() {
        t.push_str(&format!(" · {b} unread"));
    }
    t
}

// ---- the show request between a second launch and the running instance ----------------------------------------------

/// The file a second launch leaves next to the single-instance lock.
pub const SHOW_REQUEST_FILE: &str = "tinhat.show";
/// The file the Windows installer's helper (windows/tinhat-maint.ps1, Repair / Uninstall) leaves there before it sends
/// WM_CLOSE: with close-to-tray, WM_CLOSE only hides the window, and the helper would end the app by force 12 s later
/// (no clean call leave; the next start in safe mode). The app quits as from the tray's Quit (asking first in a call).
pub const QUIT_REQUEST_FILE: &str = "tinhat.quit";

static INSTANCE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// main.rs: this instance holds the lock in `dir`; a show request left there before we started is stale (dropped).
pub fn set_instance_dir(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(SHOW_REQUEST_FILE));
    let _ = std::fs::remove_file(dir.join(QUIT_REQUEST_FILE));
    let _ = INSTANCE_DIR.set(dir.to_path_buf());
}

/// A second launch: ask the instance holding the lock in `dir` to show its window, and wait up to `wait` for it to
/// take the request. true = it did (the window is coming up); false = nobody took it (an older build, a hung
/// instance): the caller says "already running" as before.
pub fn request_show(dir: &Path, wait: std::time::Duration) -> bool {
    let p = dir.join(SHOW_REQUEST_FILE);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    if std::fs::write(&p, stamp.to_string()).is_err() {
        return false;
    }
    let until = std::time::Instant::now() + wait;
    while std::time::Instant::now() < until {
        if !p.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // nobody took it: take it back, so a later start doesn't pop up for no reason
    let _ = std::fs::remove_file(&p);
    false
}

/// The running instance: was a show asked for since the last look? (Consumes it.)
pub fn take_show_request_in(dir: &Path) -> bool {
    std::fs::remove_file(dir.join(SHOW_REQUEST_FILE)).is_ok()
}

/// The running instance: did the installer's helper ask us to quit? (Consumes it.)
pub fn take_quit_request_in(dir: &Path) -> bool {
    std::fs::remove_file(dir.join(QUIT_REQUEST_FILE)).is_ok()
}

// ---- Linux tray (2026-12-06): the start guard ------------------------------------------------------------------------
// The tray is the one part of the start that loads a platform plugin of its own (Qt.labs.platform on Windows; before
// the tray also on Linux, where KDE's platform theme aborted the app at start). Whatever happens inside it must never
// stop Tin Hat from starting: a marker is written before the tray is created and marked ok after. A start that finds
// its own build's marker still "starting" knows the last start died there, and starts without a tray for this build
// (the X quits as in 12.2.4; Settings says why). A new build tries again. Worst case: one failed start, never a loop.

/// The marker's name in the prefs dir (settings::overlay_pref_*).
pub const GUARD_PREF: &str = "tray-guard";

/// This build, as the marker names it (version + build hash; dev builds share "dev").
pub fn guard_build() -> String {
    format!("{}+{}", env!("CARGO_PKG_VERSION"), option_env!("TINHAT_BUILD_HASH").unwrap_or("dev"))
}

/// May this start create the tray? `prev` = the marker ("<phase> <build> <unix s>", "" = none). No when the last
/// start of this same build died while creating it ("starting"), or was already turned off for that ("off").
pub fn guard_allows(prev: &str, build: &str) -> bool {
    let f: Vec<&str> = prev.split_whitespace().collect();
    let phase = f.first().copied().unwrap_or("");
    let was = f.get(1).copied().unwrap_or("");
    !(was == build && matches!(phase, "starting" | "off"))
}

pub fn guard_line(phase: &str, build: &str, now: u64) -> String {
    format!("{phase} {build} {now}")
}

fn guard_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl qobject::TrayController {
    fn guard_begin(&self) -> QString {
        let build = guard_build();
        let prev = crate::settings::overlay_pref_read(GUARD_PREF).unwrap_or_default();
        if guard_allows(&prev, &build) {
            crate::settings::overlay_pref_write(GUARD_PREF, &guard_line("starting", &build, guard_now()));
            QString::default()
        } else {
            eprintln!("[tray] START GUARD: the last start of this build ({build}) stopped while creating the tray icon — no tray for this build (closing the window quits)");
            crate::settings::overlay_pref_write(GUARD_PREF, &guard_line("off", &build, guard_now()));
            QString::from("guard")
        }
    }
    fn guard_done(&self) {
        crate::settings::overlay_pref_write(GUARD_PREF, &guard_line("ok", &guard_build(), guard_now()));
    }
    fn supported(&self, os: &QString) -> bool {
        supported(&os.to_string())
    }
    fn keep_in_tray(&self, pref: &QString) -> bool {
        keep_in_tray(&pref.to_string())
    }
    fn close_action(&self, tray_shown: bool, keep: bool, quitting: bool, in_call: bool, quit_confirmed: bool) -> QString {
        QString::from(close_action(tray_shown, keep, quitting, in_call, quit_confirmed).as_str())
    }
    fn icon_state(&self, unread_badge: &QString, in_call: bool, mic_muted: bool) -> QString {
        QString::from(icon_state(&unread_badge.to_string(), in_call, mic_muted))
    }
    fn tooltip(&self, unread_badge: &QString, in_call: bool, mic_muted: bool) -> QString {
        QString::from(&tooltip(&unread_badge.to_string(), in_call, mic_muted))
    }
    fn take_quit_request(self: Pin<&mut Self>) -> bool {
        let took = INSTANCE_DIR.get().is_some_and(|d| take_quit_request_in(d));
        if took {
            eprintln!("[tray] the installer asked Tin Hat to quit");
        }
        took
    }
    fn take_show_request(self: Pin<&mut Self>) -> bool {
        match INSTANCE_DIR.get() {
            Some(d) => {
                let took = take_show_request_in(d);
                if took {
                    eprintln!("[tray] a second launch asked for the window: showing it");
                }
                took
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_hides_to_the_tray_only_when_shown_and_kept() {
        // the ✕ with a tray and the setting on: hide, in a call or not (the call goes on, never a silent hang-up)
        assert_eq!(close_action(true, true, false, false, false), CloseAction::Hide);
        assert_eq!(close_action(true, true, false, true, false), CloseAction::Hide);
        // no tray (plain GNOME), or the setting off: exactly as before — quit, asking first in a call
        for (shown, keep) in [(false, true), (true, false), (false, false)] {
            assert_eq!(close_action(shown, keep, false, false, false), CloseAction::Quit);
            assert_eq!(close_action(shown, keep, false, true, false), CloseAction::Confirm);
            assert_eq!(close_action(shown, keep, false, true, true), CloseAction::Quit);
        }
    }

    #[test]
    fn quit_always_quits_and_asks_first_in_a_call() {
        assert_eq!(close_action(true, true, true, false, false), CloseAction::Quit);
        assert_eq!(close_action(true, true, true, true, false), CloseAction::Confirm);
        assert_eq!(close_action(true, true, true, true, true), CloseAction::Quit);
        // a "yes, quit" is never turned into a hide (review: the tray could come back between the question and the answer)
        assert_eq!(close_action(true, true, false, true, true), CloseAction::Quit);
        assert_eq!(close_action(true, true, false, false, true), CloseAction::Quit);
    }

    #[test]
    fn the_setting_is_on_unless_turned_off() {
        assert!(keep_in_tray(""));
        assert!(keep_in_tray("1"));
        assert!(!keep_in_tray("0"));
        assert!(!keep_in_tray(" 0\n"));
    }

    #[test]
    fn tray_on_windows_and_linux_only() {
        assert!(supported("windows") && supported("linux"));
        assert!(!supported("osx") && !supported("android") && !supported("ios") && !supported(""));
    }

    #[test]
    fn icon_and_tooltip_say_unread_and_call() {
        assert_eq!(icon_state("", false, false), "idle");
        assert_eq!(icon_state("3", false, false), "unread");
        assert_eq!(icon_state("99+", false, true), "unread");
        assert_eq!(icon_state("3", true, false), "call");
        assert_eq!(icon_state("", true, true), "call-muted");
        assert_eq!(tooltip("", false, false), "Tin Hat");
        assert_eq!(tooltip("3", false, false), "Tin Hat · 3 unread");
        assert_eq!(tooltip("", true, false), "Tin Hat · In a call");
        assert_eq!(tooltip("99+", true, true), "Tin Hat · In a call (muted) · 99+ unread");
    }

    #[test]
    fn the_start_guard_turns_the_tray_off_only_for_the_build_that_died() {
        let b = "12.3.0+abc123def";
        assert!(guard_allows("", b), "first start ever");
        assert!(guard_allows(&guard_line("ok", b, 1), b), "the last start created it fine");
        assert!(!guard_allows(&guard_line("starting", b, 1), b), "the last start of this build died while creating it");
        assert!(!guard_allows(&guard_line("off", b, 1), b), "stays off for this build (no crash, no-tray, crash … loop)");
        assert!(guard_allows(&guard_line("starting", "12.2.9+0123456", 1), b), "another build tries again");
        assert!(guard_allows(&guard_line("off", "12.2.9+0123456", 1), b));
        assert!(guard_allows("garbage", b) && guard_allows("starting", b), "a damaged marker never blocks");
    }

    #[test]
    fn a_second_launch_hands_over_a_show_request() {
        let d = std::env::temp_dir().join(format!("ws05-tray-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // stale requests from before this instance started: dropped at start
        std::fs::write(d.join(SHOW_REQUEST_FILE), "1").unwrap();
        std::fs::write(d.join(QUIT_REQUEST_FILE), "1").unwrap();
        set_instance_dir(&d);
        assert!(!take_show_request_in(&d), "a stale request never shows the window");
        assert!(!take_quit_request_in(&d), "a stale request never quits");
        std::fs::write(d.join(QUIT_REQUEST_FILE), "1").unwrap();
        assert!(take_quit_request_in(&d) && !take_quit_request_in(&d), "one quit request, taken once");
        // nobody takes it: false, and the file is taken back
        assert!(!request_show(&d, std::time::Duration::from_millis(250)));
        assert!(!d.join(SHOW_REQUEST_FILE).exists());
        // the running instance takes it (another thread stands in for its poll)
        let d2 = d.clone();
        let poll = std::thread::spawn(move || {
            for _ in 0..50 {
                if take_show_request_in(&d2) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            false
        });
        assert!(request_show(&d, std::time::Duration::from_secs(3)));
        assert!(poll.join().unwrap());
        assert!(!take_show_request_in(&d), "one request, one show");
        let _ = std::fs::remove_dir_all(&d);
    }
}
