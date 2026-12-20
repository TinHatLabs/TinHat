// CXX-Qt 0.8 build: register the QML module + every Rust bridge file.
// Each #[qml_element] QObject auto-inherits this module's URI; all bridge files
// must be registered on the SAME new_qml_module builder so they share the URI.
use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

// themes (desktop C1): the Th singleton's shape — shared with the app, which fills it at run time.
#[allow(dead_code)]
#[path = "src/theme_gen.rs"]
mod theme_gen;

/// themes (desktop C1): write qml/Th.qml from crates/theme/tokens.json + the built-in OLED when it is stale, so no
/// binary can ever carry a singleton that disagrees with the engine's token list (docs/MIGRATING-THEME.md). The
/// tinhat-theme build-dependency embeds tokens.json and the built-ins, so editing them re-runs this.
fn generate_th_qml() {
    let tokens = tinhat_theme::parse_json(tinhat_theme::engine::TOKENS_JSON).expect("crates/theme/tokens.json is JSON");
    let entries = theme_gen::entries(&tokens).unwrap_or_else(|e| panic!("tokens.json cannot become qml/Th.qml: {e}"));
    let doc = tinhat_theme::builtin_theme("oled").expect("the built-in OLED theme");
    let oled = tinhat_theme::resolve_for_app(doc, tinhat_theme::app_tokens(), tinhat_theme::App::Desktop)
        .unwrap_or_else(|e| panic!("the built-in OLED theme does not resolve: {e}"));
    let name = doc.get("name").and_then(|v| v.as_str()).unwrap_or("OLED");
    let text = theme_gen::th_qml(&entries, &oled, ("oled", name, oled.variant.as_str(), oled.names.as_str()));
    let path = std::path::Path::new(theme_gen::TH_FILE);
    if std::fs::read_to_string(path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(path, &text).unwrap_or_else(|e| panic!("{} is stale and cannot be rewritten: {e}", path.display()));
        println!("cargo:warning={} regenerated from crates/theme/tokens.json — commit it", path.display());
    }
}

/// H3 dev-key segregation (security review follow-up, 2026-10-26): the updater trusts a development key only in a LAB
/// build — the `lab-update-key` feature AND `TINHAT_UPDATE_DEV_KEY` (a minisign public key) together; either one alone
/// stops the build (a stray variable in a shell can't slip a key into an ordinary build), and so does the feature when
/// the build says it is a release (`TINHAT_RELEASE_BUILD=1`, set by the release trains). A lab binary carries a fixed
/// marker the publish step refuses (src/update_trust.rs LAB_TRUST_MARKER).
fn check_update_trust_config() {
    println!("cargo:rerun-if-env-changed=TINHAT_UPDATE_DEV_KEY");
    println!("cargo:rerun-if-env-changed=TINHAT_RELEASE_BUILD");
    let lab = std::env::var_os("CARGO_FEATURE_LAB_UPDATE_KEY").is_some();
    let key = std::env::var("TINHAT_UPDATE_DEV_KEY").ok().filter(|k| !k.trim().is_empty());
    let release = std::env::var("TINHAT_RELEASE_BUILD").map(|v| v.trim() == "1").unwrap_or(false);
    match (lab, &key) {
        (false, Some(_)) => panic!(
            "TINHAT_UPDATE_DEV_KEY is set, but this is not a lab build: unset it (a lab build adds --features lab-update-key)"
        ),
        (true, None) => panic!("--features lab-update-key needs TINHAT_UPDATE_DEV_KEY (the development minisign public key)"),
        _ => {}
    }
    if let Some(k) = key {
        let k = k.trim();
        if k.len() != 56 || !k.starts_with("RW") || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/') {
            panic!("TINHAT_UPDATE_DEV_KEY is not a minisign public key (the base64 line of a .pub file)");
        }
        if release {
            panic!("TINHAT_RELEASE_BUILD=1 with --features lab-update-key: a release never trusts a development update key");
        }
    }
}

/// Calls round M1: `--features lab-call-host` (the sheet answered by an environment variable, for the lab) never goes
/// into a release.
fn check_call_host_lab() {
    let lab = std::env::var_os("CARGO_FEATURE_LAB_CALL_HOST").is_some();
    let release = std::env::var("TINHAT_RELEASE_BUILD").map(|v| v.trim() == "1").unwrap_or(false);
    if lab && release {
        panic!("TINHAT_RELEASE_BUILD=1 with --features lab-call-host: a release never answers the call-host sheet by itself");
    }
}

/// aec-first-join (2026-10-29): `--features bench-aec` (the echo-cancellation bench hooks, read from environment
/// variables by the lab rigs) never goes into a release either.
fn check_bench_aec() {
    let bench = std::env::var_os("CARGO_FEATURE_BENCH_AEC").is_some();
    let release = std::env::var("TINHAT_RELEASE_BUILD").map(|v| v.trim() == "1").unwrap_or(false);
    if bench && release {
        panic!("TINHAT_RELEASE_BUILD=1 with --features bench-aec: a release never carries the echo-cancellation bench hooks");
    }
}

/// App size (2026-10-31, docs/UI-ZOOM.md): Qt's private include dirs were not found, so ui_scale_bridge.cpp builds its
/// restart-only path. Fine for a lab build (a warning); a RELEASE (`TINHAT_RELEASE_BUILD=1`) stops here unless
/// `TINHAT_NO_QT_PRIVATE=1` says it is wanted — a release that is quietly restart-only must be impossible (launch-gate).
fn qt_private_missing(where_: &str) {
    let release = std::env::var("TINHAT_RELEASE_BUILD").map(|v| v.trim() == "1").unwrap_or(false);
    let on_purpose = std::env::var_os("TINHAT_NO_QT_PRIVATE").is_some();
    if release && !on_purpose {
        panic!(
            "TINHAT_RELEASE_BUILD=1 without Qt's private include dirs ({where_}): App size would only change at a restart. \
             Install this Qt's private headers, or set TINHAT_NO_QT_PRIVATE=1 to ship the restart-only path on purpose (docs/UI-ZOOM.md)"
        );
    }
    println!(
        "cargo:warning=App size: Qt's private include dirs not found ({where_}) — this build changes the size only at the next start (docs/UI-ZOOM.md)"
    );
}

/// crypto follow-up (c): the env self-test hooks (TINHAT_LKTEST / TINHAT_CALLTEST / TINHAT_CAMTEST in main.rs) are
/// compiled only outside a release: `TINHAT_RELEASE_BUILD=1` builds neither contain nor accept them (lab and knob
/// builds keep them). The release checks (PKGBUILD, the release scripts) also refuse a binary that names them.
fn env_selftests_cfg() {
    println!("cargo:rerun-if-env-changed=TINHAT_RELEASE_BUILD");
    println!("cargo:rustc-check-cfg=cfg(tinhat_env_selftests)");
    let release = std::env::var("TINHAT_RELEASE_BUILD").map(|v| v.trim() == "1").unwrap_or(false);
    if !release {
        println!("cargo:rustc-cfg=tinhat_env_selftests");
    }
}

/// The Linux .bin (12.1.16): mpvqt (the watch-party item, MpvAbstractItem) is linked STATICALLY from the prefix
/// `TINHAT_MPVQT_STATIC` names (built by scripts/mpvqt-static.sh), because Arch's mpvqt 1.2.1 renamed the shared
/// library (libMpvQt.so.3 -> .so.4) and a .bin that needs the old name doesn't start on an updated system. A RELEASE
/// outside the Flatpak (`TINHAT_RELEASE_BUILD=1`) stops here without it, so a .bin can't quietly link the system's
/// libMpvQt.so again. The Flatpak builds its own libMpvQt.so into /app and ships it, so it ALWAYS keeps the shared
/// library (a stray TINHAT_MPVQT_STATIC there is ignored with a warning).
/// Returns the prefix to link from, or None = the shared library (lab builds, the Flatpak).
#[cfg(target_os = "linux")]
fn mpvqt_static_prefix() -> Option<std::path::PathBuf> {
    println!("cargo:rerun-if-env-changed=TINHAT_MPVQT_STATIC");
    println!("cargo:rerun-if-env-changed=TINHAT_RELEASE_BUILD");
    println!("cargo:rerun-if-env-changed=FLATPAK_ID");
    let release = std::env::var("TINHAT_RELEASE_BUILD").map(|v| v.trim() == "1").unwrap_or(false);
    // flatpak-builder builds inside a Flatpak sandbox (it has /.flatpak-info) with FLATPAK_ID set
    let flatpak = std::env::var("FLATPAK_ID").map(|v| !v.trim().is_empty()).unwrap_or(false)
        || std::path::Path::new("/.flatpak-info").exists();
    let prefix = std::env::var_os("TINHAT_MPVQT_STATIC").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    if flatpak {
        if let Some(p) = &prefix {
            println!("cargo:warning=TINHAT_MPVQT_STATIC={} ignored in a Flatpak build: the Flatpak ships its own libMpvQt.so", p.display());
        }
        return None;
    }
    match prefix {
        Some(p) => {
            let lib = p.join("lib").join("libMpvQt.a");
            let header = p.join("include").join("MpvQt").join("MpvAbstractItem");
            if !lib.is_file() || !header.is_file() {
                panic!(
                    "TINHAT_MPVQT_STATIC={} has no lib/libMpvQt.a + include/MpvQt (run scripts/mpvqt-static.sh)",
                    p.display()
                );
            }
            println!("cargo:rerun-if-changed={}", lib.display());
            Some(p)
        }
        None if release && !flatpak => panic!(
            "TINHAT_RELEASE_BUILD=1 for the Linux .bin without TINHAT_MPVQT_STATIC: the binary would need the system's \
             libMpvQt.so, whose name changes between mpvqt versions (12.1.13 doesn't start on an updated Arch). \
             Run scripts/mpvqt-static.sh and export the TINHAT_MPVQT_STATIC line it prints"
        ),
        None => None,
    }
}

fn main() {
    check_update_trust_config();
    check_call_host_lab();
    check_bench_aec();
    env_selftests_cfg();
    generate_th_qml();

    // Bake a short git hash so dev vs released builds are distinguishable (About sheet +
    // the auto-updater). Best-effort: falls back to "dev" if git/.git is unavailable.
    let hash = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(h) = hash {
        println!("cargo:rustc-env=TINHAT_BUILD_HASH={h}");
    }
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    // 0.8.35: every QML edit must reach the binary — without this the script only re-ran on a
    // version bump or a C++ bridge change, and QML edited after the bump was silently stale.
    println!("cargo:rerun-if-changed=qml");
    println!("cargo:rerun-if-changed=src/ambience_bridge.h");

    // MSVC assumes the *system ANSI codepage* for narrow string literals, but
    // qmlcachegen emits our QML strings as narrow UTF-8 inside QStringLiteral (which
    // expands to `u"" "..."`). Without /utf-8 every non-ASCII character in the UI is
    // transcoded from CP1252 and reaches users as mojibake — "Settings → Privacy"
    // rendered as "Settings â†' Privacy". GCC/Clang default to UTF-8, which is
    // exactly why this was Windows-only and invisible on the Linux build.
    //
    // SAFETY: the closure only appends a compiler flag; no cc::Build invariant is touched.
    unsafe {
        CxxQtBuilder::new_qml_module(
            QmlModule::new("dev.tinhat.app").qml_files([
                "qml/Main.qml",
                "qml/AppCore.qml",
                "qml/TrayIcon.qml", // UI audit ws05: the Windows tray icon (Qt.labs.platform; created by URL in Main.qml)
                "qml/SniTrayIcon.qml", // the Linux tray icon (SniTray, our own StatusNotifierItem; tray_sni.rs)
                "qml/ClipProbe.qml", // P22 text size gate hook (env TINHAT_GUI_CLIPPROBE only)
                "qml/ThHeading.qml", // A31.4: Kirigami.Heading at the person's text size
                "qml/ThWindow.qml", // P22: a secondary window whose font carries the person's text size
                "qml/GameReelPanel.qml",
                "qml/GameArtLayer.qml", // "Match the game" art in the chat background
                "qml/GameReelWindow.qml",
                "qml/ReelCover.qml",
                "qml/ReelButton.qml",
                "qml/TierList.qml",
                "qml/MyGamesEditor.qml",
                "qml/GameNightAdmin.qml",
                "qml/StartupWindow.qml",
                "qml/FallbackTheme.qml",
                // themes step 1b (contract THEMES-UI.md): Settings → Appearance, the gallery, cards, import
                "qml/AppearancePane.qml",
                "qml/EditMode.qml",   // 11.0 edit mode (EDITMODE-UI.md): the state + actions
                "qml/EditLayer.qml",  //   the chrome over the dock host
                "qml/EditToolbar.qml", //  the toolbar strip + its panels
                "qml/LayoutSection.qml", // Settings → Appearance → Layout (named layouts, reset, previous)
                "qml/ThemeSection.qml",
                "qml/ThemeNotices.qml",
                "qml/ThemeSummary.qml",
                "qml/ThemeGrid.qml",
                "qml/ThemeCard.qml",
                "qml/ThemeTile.qml",
                "qml/ThemeGalleryPage.qml",
                // 11.0 step 5 (THEMES-UI.md §13–§15): the theme editor, the share cards, the Pick tool, the review harness
                "qml/ThemeEditorPanel.qml",
                "qml/ThemeEditorSimple.qml",
                "qml/ThemeEditorAdvanced.qml",
                "qml/ThemeEditorIconButton.qml",
                "qml/ThemeEditorSwatch.qml",
                "qml/ThemeEditorWarnings.qml",
                "qml/ThemeColourPopover.qml",
                "qml/ThemePickerHandle.qml",
                "qml/ThemeChecker.qml",
                "qml/ThemePickOverlay.qml",
                "qml/ThemeShareCard.qml",
                "qml/ThemeShareButton.qml",
                "qml/ThemeTryBar.qml",
                "qml/ZoomToast.qml", // 2026-10-31 App size (docs/UI-ZOOM.md)
                "qml/ThemeEditorGallery.qml",
                "qml/ThemeImportDialog.qml",
                "qml/ThemeDropOverlay.qml",
                "qml/ThemeSwatch.qml", // THEMES-UI §12: the ☰ Theme menu's swatch
                "qml/UnreadBadge.qml",
                "qml/SectionLabel.qml",
                "qml/HintLabel.qml",
                "qml/CheckMenuItem.qml",
                "qml/MenuSectionLabel.qml",
                "qml/Avatar.qml",
                "qml/ChatBubble.qml",
                "qml/FoxScrollBar.qml",
                "qml/TimelineWheel.qml", // ui-audit ws03: the timeline's wheel (notches glide, sub-notch + pixel deltas 1:1)
                "qml/FoxWheel.qml",
                "qml/GlowButton.qml",
                "qml/RowLayoutShim.qml",
                "qml/LoginField.qml",
                "qml/LoginView.qml",
                "qml/HeaderIconButton.qml",
                "qml/RoomHeaderBar.qml",
                "qml/EmptyState.qml",
                "qml/ConfirmDialog.qml",
                "qml/TextViewerDialog.qml",   // launch-gate's web review #8: text-like attachments shown in the app
                "qml/PeoplePicker.qml",   // 2026-11-12: the add-people picker (people_ctl.rs; the web's PeoplePicker.tsx)
                "qml/ChangePasswordDialog.qml",   // selfhost: Settings → Devices & security → Password (password.rs)
                "qml/CallHostDialog.qml",     // calls round M1: "Join a call hosted elsewhere?" (call_ctl.rs callHostPrompt)
                "qml/TrustDeviceDialog.qml",   // 12.0.4: Settings → Devices & security → the phone's "Trust…" (trust_device.rs)
                "qml/SafetyHost.qml",   // account safety: the Ignore + Report dialogs (safety.rs)
                "qml/DeleteAccountDialog.qml",   // account safety: Settings → Devices & security → Delete my account
                "qml/BugReportDialog.qml",
                "qml/VerifyDeviceDialog.qml",
                "qml/EmojiPicker.qml",
                "qml/QuickSwitcher.qml",
                // 11.0 step 3 (buttons): action buttons, button rows, the id → command map, the review captures
                "qml/ActionButton.qml",
                "qml/ButtonRow.qml",
                "qml/ActionsHost.qml",
                "qml/ButtonsTest.qml",
                // 11.0 buttons: rows from the table (RowModel), this device's layout form (LayoutStore), the row editor,
                // your own button islands, Settings → Appearance → Buttons
                "qml/RowModel.qml",
                "qml/LayoutStore.qml",
                "qml/RowEditor.qml",
                "qml/ButtonsIsland.qml",
                "qml/ButtonsSettings.qml",
                "qml/ShortcutsPane.qml",
                "qml/RightPanel.qml",
                "qml/ThreadsPane.qml", // threads (docs/THREADS.md): the right panel's Threads tab
                "qml/SearchPane.qml", // message search (docs/SEARCH.md): the right panel's Search tab
                "qml/ThEmbedCard.qml",
                "qml/LinkPreviewCard.qml",
                "qml/ThDock.qml",
                "qml/ThSpaceRail.qml",
                "qml/ThRoomList.qml",
                "qml/ThNav.qml",
                "qml/Tour.qml",
                "qml/SoundboardPopover.qml",
                "qml/WatchPartyWindow.qml",
                "qml/MemoriesWindow.qml",
                "qml/ConversationView.qml",
                "qml/ComposerSpellCheck.qml", // ws10b: the composer's spell check (underline + menu), docs/SPELLCHECK.md
                "qml/ComposerSpellBackend.qml", // ws10b: its Sonnet checker (Loader-loaded: no Sonnet = no spell check)
                "qml/FloatingChats.qml",
                "qml/PipWindow.qml",
                "qml/StreamPopover.qml",
                "qml/ScreenFit.qml", // A33.3 / A33.4: remembered window spots stay on a connected screen
                "qml/ShareQuick.qml", // 12.1.15: the share picker's "Custom…" panel (the rules; shared vectors with the web)
                "qml/ShareEncoderText.qml", // 12.2.3: the share encoder words from this PC's real hardware encoder
                "qml/ShareCaptureText.qml", // 12.2.3 (item G): Screen capture / Capture method words per platform
                "qml/VolumePreview.qml", // 12.1.16 (D07.1): the Sound volume slider's preview (shared vectors with the web)
                "qml/RoomMissing.qml", // 12.1.16: a link to a room this account isn't in (shared vectors with the web)
                "qml/Lightbox.qml",
                "qml/OverlayWindow.qml",
                "qml/CamGlTest.qml",
                "qml/ThIcon.qml", // 0.8.26: icon-pack aware icon (static theme or animated webp)
                "qml/CalendarWindow.qml", // 0.8.26: squad calendar
                "qml/IconGalleryWindow.qml", // 0.8.26: icon-pack review gallery
                "qml/TinHatLoader.qml", // 10.0: the Tin Hat mark as a busy indicator (vector shimmer)
                "qml/IncomingCallToast.qml", // 10.0: incoming-call card (join / switch / dismiss)
                "qml/CornerMask.qml", // 0.8.30: rounded-corner bites for surfaces a clip cannot round (video)
                "qml/ThToolButton.qml", // 0.8.30: ToolButton drawn with the icon pack (hover stories)
                "qml/ParticipantVolumeMenu.qml", // 0.8.31: per-person volume menu shared by the left bar + call tiles
                "qml/CalendarCard.qml", // 0.8.33: live calendar invite card in chat bubbles
                "qml/EcOutputsPopup.qml", // 0.8.33: which outputs the echo canceller listens to
                "qml/CallOptionsPopover.qml", // 0.8.33: the call bar chevrons' slide-out settings
                "qml/ThComboBox.qml", // 0.8.33: house controls — dark, identical on both platforms
                "qml/ThTextField.qml",
                "qml/ThTextArea.qml",
                "qml/ThCheckBox.qml",
                "qml/ThSwitch.qml", // fix/basic-switch-on: every switch — the checked track reads toggle.track.checked (Basic drew palette.dark)
                "qml/ThSlider.qml", // fix/sliders-volume: every slider — fill / groove / handle read slider.* (Basic drew the fill in palette.dark)
                "qml/ThControlMetrics.qml", // ui/ws07-controls: the house controls' radius / ring / disabled opacity in one place
                "qml/KeyMenu.qml", // a11y round 2 (m11): a Menu that takes the keyboard when the keyboard opened it (focus back to the button)
                "qml/ThMenuBase.qml", // ui-audit ws06: the base menu (house enter/exit; KeyMenu is built on it)
                "qml/ThPopup.qml", // ui-audit ws06: the base popup (house enter/exit)
                "qml/ThDialog.qml", // ui-audit ws06: the base dialog (house enter/exit)
                "qml/ThPromptDialog.qml", // ui-audit ws06: Kirigami.PromptDialog on the house enter/exit + veil
                "qml/ThPopupEnter.qml", // ui-audit ws06: THE enter transition of menus/popups/dialogs (values: Motion.qml popup*)
                "qml/ThPopupExit.qml", // ui-audit ws06: THE exit transition
                "qml/ThVeil.qml", // ui-audit ws06: a modal dim that fades with its popup
                "qml/ThExitShield.qml", // ui-audit ws06: no clicks on a menu/popup/dialog while it fades out
                "qml/ThMenu.qml", // fix/sliders-volume: a Menu as wide as its widest row (Basic's is a fixed 200 px) — the menus with slider rows
                "qml/ThRadioButton.qml",
                "qml/ThButton.qml",
                "qml/ThBusyIndicator.qml", // 11.0 (GPU.md §2.5): the house busy mark — still, one step per progress event
                "qml/TimelineAnchor.qml", // UI audit ws02: the timeline holds the reader's row when rows land above it
                "qml/TimelineSkeleton.qml", // UI audit ws02: placeholder rows where the next older page lands
                "qml/ThGif.qml", // 11.0 (GPU.md §2.6): GIFs / animated WebP — ≤ 3 loops or 15 s while focused + in view
                "qml/WindowMemory.qml", // 10.1: remembered window size/position (TH-SHELL-05 & co.)
                "qml/SpaceSettingsWindow.qml", // RBAC: a space's Overview / Members / Roles / Rooms (docs/RBAC.md §7.2)
                "qml/SettingsWindow.qml", // the Settings window (contract SETTINGS-WINDOW.md, docs/SETTINGS-WINDOW.md)
                "qml/SettingsPage.qml",   //   a pane: the scroll area, the header, the 720 px column
                "qml/SettingsSection.qml", //  a section: heading, hint, card
                "qml/SettingsCard.qml",   //   a card of rows
                "qml/SettingsRow.qml",    //   a row: label, description, control; the search anchor + flash
                "qml/SettingsRowGroup.qml", // rows from another component in the same card
                "qml/AmbienceLayer.qml",  //  chat backgrounds + particle effects (docs/AMBIENCE.md)
                "qml/ParticlesMenu.qml", // round 4: the ☰ Particles submenu
                "qml/BackgroundSheet.qml", // room menu → Chat background…
                "qml/AmbienceGallery.qml", // TINHAT_AMBIENCE_GALLERY: captures + performance runs
                "qml/GameArtGallery.qml", // TINHAT_GAMEBG_GALLERY: "Match the game" review captures
                "qml/LevelMeter.qml",     //   the house level meter (was Main.qml's inline component)
                "qml/RoleBadge.qml", // RBAC: the one role chip (members list, RightPanel)
                "qml/PrestigeToken.qml", // mini games v1: the prestige token left of a name (GAMES-V1-SPEC §3.1)
                "qml/PersonName.qml", // mini games v1: a name label + its prestige token (GAMES-V1-SPEC §3.2)
                "qml/SpaceInviteCard.qml", // RBAC: invited-space card in the room panel (§7.3)
                "qml/StatusChip.qml", // 10.6: a custom status pill (docs/REACH.md A4.5)
                "qml/PresenceLine.qml", // 10.6: the profile card's presence line (REACH §2.6 + A4.5)
                // widgets (modular UI step 2, contract WIDGETS.md + WIDGETS-UI.md): the stack under the room list
                "qml/WidgetHost.qml",
                "qml/WidgetFrame.qml",
                "qml/WidgetGallery.qml",
                "qml/WidgetSettingsDialog.qml",
                "qml/WidgetText.qml",
                "qml/WidgetBusyMark.qml",
                "qml/WidgetRing.qml",
                "qml/WidgetSparkline.qml",
                "qml/WidgetCover.qml",
                "qml/UpNextWidget.qml",
                "qml/CallStatsWidget.qml",
                "qml/WhosAroundWidget.qml",
                // 11.1: the Game servers widget + its pieces Up next and the calendar card reuse (docs/GAMESERVERS.md)
                "qml/GameServersWidget.qml",
                "qml/GameServerIconButton.qml",
                "qml/GameServerLine.qml",
                "qml/GameServerPower.qml",
                "qml/PinnedWidget.qml", // widgets W1 (2026-09-28): Pinned
                "qml/WidgetHeaderText.qml", // widgets W1: an elided header line whose implicitWidth is the text's own
                "qml/MentionsWidget.qml", // widgets W1: Mentions
                "qml/NoteWidget.qml", // widgets W1: Sticky note
                "qml/ClocksWidget.qml", // widgets W1: People's clocks
                "qml/DiceWidget.qml", // widgets W3: Dice
                "qml/DiceCard.qml", // widgets W3: a roll as a card (the widget's last roll, the chat card)
                "qml/GamePanel.qml", // mini games v1 (GAMES-V1-SPEC.md)
                "qml/PlayCallChips.qml", // mini games v1 (GAMES-V1-SPEC.md)
                "qml/PlayingCard.qml", // mini games v1 (GAMES-V1-SPEC.md)
                "qml/HoldemTable.qml", // mini games v1 (GAMES-V1-SPEC.md)
                "qml/HandRankings.qml", // games round 2 (F5): the hand-rankings sheet
                "qml/GameCallStrip.qml", // games round 2 (B4): the call's watchers above the table
                "qml/StagePill.qml", // games round 2 (B4): the Table | Call switch
                "qml/CompactTable.qml", // games round 2 (B4/B10): the compact table (Call stage, PiP)
                "qml/TuneIn.qml", // games round 2 (F9): the Tune In side game
                "qml/AdminChips.qml", // games round 2 (F8): the admin money screen
                "qml/RigTable.qml", // mini games v1 (GAMES-V1-SPEC.md)
                "qml/RigSymbol.qml", // mini games v1: The Rig's reel symbols (the web's SVG paths)
                "qml/GameChatCard.qml", // mini games v1 (GAMES-V1-SPEC.md)
                "qml/PollsWidget.qml", // widgets W3: Polls
                "qml/PollCard.qml", // widgets W3: a poll as a card (the chat)
                "qml/VoiceRecorderRow.qml", // voice notes: the composer's recorder / review row (docs/VOICE-NOTES.md §2)
                "qml/NewPollDialog.qml", // widgets W3: the New poll dialog
                "qml/NewMenu.qml", // QA D21: the room column's + (contract menus.new)
                "qml/JustMeWidget.qml", // widgets W2: "Is it just me?" (WIDGETS.md §20)
                "qml/MemoriesWidget.qml", // widgets W2: Memories (WIDGETS.md §21)
                "qml/SoundPadWidget.qml", // widgets W2: the Soundboard pad (WIDGETS.md §22)
                "qml/GameNightWidget.qml", // widgets W2: Game night (WIDGETS.md §23)
                "qml/WidgetPeople.qml", // widgets W2: who's going (moved out of UpNextWidget, shared with Game night)
                "qml/WidgetRsvp.qml", // widgets W2: the RSVP buttons (moved out of UpNextWidget, shared with Game night)
                "qml/WidgetAnswerMark.qml", // widgets W2: ✓ ? ✕ (moved out of UpNextWidget)
                // islands (modular UI, ISLANDS-ARCH): the islands, extracted from Main.qml (C3), then placed by the dock host
                "qml/HeaderIsland.qml",
                "qml/RailFocus.qml", // a11y round 2 (M2): a rail slot as a keyboard + screen-reader button
                "qml/SpaceBubble.qml", // islands C3: the rail's bubble (was ThSpaceRail's inline component)
                "qml/NavIsland.qml",
                "qml/DmsIsland.qml",
                "qml/SpacesIsland.qml",
                "qml/RoomsIsland.qml",
                "qml/AccountIsland.qml",
                "qml/CallButton.qml", // islands C3: the call bar's round button (was Main.qml's inline component)
                "qml/HearPill.qml", // islands C3: the "can they hear me?" pill (was Main.qml's inline component)
                "qml/CallIsland.qml", // islands C3: the in-call panel + the call/chat seam
                "qml/TileTapReveal.qml", // asm-1232: a tap on a touch screen shows a picture tile's buttons
                "qml/Island.qml", // islands C4: an island's frame in the dock host
                "qml/DockHost.qml", // islands C4: the flat dock host (solve + one imperative apply; episodes; focus recovery)
                "qml/HostTest.qml", // islands C4: the host's offscreen test (TINHAT_HOST_TEST)
                // Pad (docs/PAD.md): the receiver's executor + snapshot, the Pad window and its pieces, the room-list bar
                "qml/PadHost.qml",
                "qml/PadWindow.qml",
                "qml/PadSoundButton.qml",
                "qml/PadVolumeMenu.qml",
                "qml/PadBar.qml",
                "qml/PadChip.qml",
            ])
            // themes (desktop C1): the active theme's colours, generated above (docs/MIGRATING-THEME.md).
            .qml_file(QmlFile::from(theme_gen::TH_FILE).singleton(true))
            // 11.0 (GPU.md §1): the app-wide window state + motion switch + the duration token (AppCore binds it).
            .qml_file(QmlFile::from("qml/Motion.qml").singleton(true))
            // UI audit ws08: the non-colour design tokens (radii, spacing, tooltip delay, disabled opacity, focus ring)
            .qml_file(QmlFile::from("qml/Tokens.qml").singleton(true))
            // selfhost/firstrun §6: one colour per person (the web's avatarSeed.ts)
            .qml_file(QmlFile::from("qml/Seeds.qml").singleton(true))
            .qml_file(QmlFile::from("qml/TilePicture.qml").singleton(true)) // tile-avatars: the camera-off picture size
            // selfhost/firstrun §4: an invite link pasted into the sign-in screen (the web's invite.ts)
            .qml_file(QmlFile::from("qml/InviteLink.qml").singleton(true))
            // security review 2026-10-26: the one door every link / attachment the app hands to the OS goes through
            .qml_file(QmlFile::from("qml/LinkGate.qml").singleton(true))
            // QOL A00.1: one player at a time (voice notes, audio, video; a recording pauses them)
            .qml_file(QmlFile::from("qml/NowPlaying.qml").singleton(true))
            // mini games v1 (GAMES-V1-SPEC §3): the prestige ranks every name label reads (AppCore mirrors PrestigeController)
            .qml_file(QmlFile::from("qml/Prestige.qml").singleton(true))
            // 11.0 step 5: the theme editor's pure helpers (targets + colour maths; the web's targets.ts + colour.ts)
            .qml_file(QmlFile::from("qml/ThemeEditorLib.qml").singleton(true))
            // UI audit ws10c (docs/I18N.md): I18n.fmt(qsTr("…%1…%2"), [a, b]) fills every %N in one pass
            .qml_file(QmlFile::from("qml/I18n.qml").singleton(true)),
        )
        .file("src/bridge.rs") // LoginController
        .file("src/boot.rs") // BootController (startup window stages, 0.8.24)
        .file("src/stream.rs") // StreamController
        .file("src/room.rs") // RoomController
        .file("src/call_ctl.rs") // CallController (full call: join/mic/screen)
        .file("src/settings.rs") // SettingsController (account profile / devices / security)
        .file("src/diagnostics.rs") // DiagnosticsController (opt-in redacted bug report)
        .file("src/update.rs") // UpdateController (in-app / startup update check + self-replace)
        .file("src/activity.rs") // GameActivityController ("what we're playing" per room)
        .file("src/gamebg_ctl.rs") // GameArtController ("Match the game" chat backgrounds)
        .file("src/audio_prefs.rs") // AudioPrefsController (per-(category,user) call volume/mute, #5)
        .file("src/status_ctl.rs") // UserStatusController (per-person "looking to play" status)
        .file("src/gif.rs") // GifController (in-chat Giphy picker via the server's Tin Hat API)
        .file("src/soundboard.rs") // SoundboardController (room + personal sounds, web search)
        .file("src/nav.rs") // NavController (corner-dock: spaces -> rooms drill-down)
        .file("src/watchparty.rs") // WatchPartyController (queue + sync-clock + viewer presence + search)
        .file("src/afk_ctl.rs") // AfkController (#7 BRB/AFK presence over Matrix reactions/state)
        .file("src/tray_ctl.rs") // TrayController (UI audit ws05: tray icon + close-to-tray rules, show request)
        .file("src/tray_sni.rs") // SniTray (the Linux tray icon — StatusNotifierItem + dbusmenu over zbus)
        .file("src/floating.rs") // FloatingController (#6 floating chat-bubble registry + metadata)
        .file("src/cam_gltest.rs") // CamGlTest (TINHAT_CAM_GLTEST camera GL-upload self-test harness)
        .file("src/pipvideo.rs") // PipVideoItem (PiP pop-out CPU video surface — no GstGL)
        .file("src/calendar.rs") // CalendarController (squad calendar in the space, 0.8.26)
        .file("src/games.rs") // GamesController (Game Reel: game-night picker in the space, 9.0)
        .file("src/iconpack.rs") // IconPackController (animated icon pack discovery, 0.8.26)
        .file("src/space.rs") // SpaceController (RBAC: space settings, members, roles, rooms)
        .file("src/invites.rs") // InviteController (10.4: registration invite codes for operators)
        .file("src/guests_ctl.rs") // GuestsController (selfhost: the guest room — Settings → Guests, the bar, the notices)
        .file("src/prestige.rs") // PrestigeController (mini games v1: the prestige rank store, GAMES-V1-SPEC §3.4)
        .file("src/presence.rs") // PresenceController (10.6: opt-in presence + "at the computer" pings, docs/REACH.md)
        .file("src/theme_ctl.rs") // ThemeController (themes, desktop C1: the engine → the Th singleton)
        .file("src/theme_editor.rs") // ThemeEditorController (11.0 step 5: the theme editor, share cards, the Pick tool)
        .file("src/callstats_ctl.rs") // CallStatsController (widgets, step 2: the Call stats widget's live data)
        .file("src/widgets_ctl.rs") // WidgetsController (widgets, step 2: call history, Up next's events, the shared formatters)
        .file("src/mentions_ctl.rs") // MentionsController (widgets W1: the Mentions widget's per-device highlight list)
        .file("src/voicenote_ctl.rs") // VoiceNoteController (voice notes: record, review, send — docs/VOICE-NOTES.md)
        .file("src/people_ctl.rs") // PeopleController (the add-people picker: room Invite, New DM, space Invite)
        .file("src/search_ctl.rs") // SearchController (message search in the open room, docs/SEARCH.md)
        .file("src/note_ctl.rs") // NoteController (widgets W1: the Sticky note — the space's dev.tinhat.note)
        .file("src/dice_ctl.rs") // DiceController (widgets W3: rolling with the OS CSPRNG, private rolls, the Dice history)
        .file("src/polls_ctl.rs") // PollsController (widgets W3: the Polls widget's Small line + samples; the poll card's JSON)
        .file("src/gameservers_ctl.rs") // GameServersController (11.1: the Game servers widget's data, docs/GAMESERVERS.md)
        .file("src/play_ctl.rs") // PlayController (mini games v1: Hold'em + The Rig tables, chips, cards; GAMES-V1-SPEC.md)
        .file("src/justme_ctl.rs") // JustMeController (widgets W2: "Is it just me?" — the checker, WIDGETS.md §20)
        .file("src/memories_ctl.rs") // MemoriesController (widgets W2: the Memories widget's data, WIDGETS.md §21)
        .file("src/gamenight_ctl.rs") // GameNightController (widgets W2: Game night's rules + my Reel credit, WIDGETS.md §23)
        .file("src/lowgpu_ctl.rs") // LowGpuController (step 3: the low-GPU contract's rules for QML, GPU.md)
        .file("src/ambience_ctl.rs") // AmbienceController (chat backgrounds + particle effects' rules, docs/AMBIENCE.md)
        .file("src/ambience_item.rs") // AmbienceItem (the particle layer: one scene-graph node, ambience_bridge.h)
        .file("src/callannounce_ctl.rs") // CallAnnounceController (a11y round 2: what a screen reader hears about calls)
        .file("src/layout_ctl.rs") // LayoutController (islands C1: the layout engine, JSON in / JSON out; no UI yet)
        .file("src/actions_ctl.rs") // ActionsController (11.0 step 3: the actions engine — rows, the palette, JSON in / out)
        .file("src/pad_ctl.rs") // PadController (Pad: the phone as a remote for my call — docs/PAD.md)
        .cc_builder(|cc| {
            if cc.get_compiler().is_like_msvc() {
                cc.flag("/utf-8");
            }
            // ambience_item.rs includes its scene-graph half, src/ambience_bridge.h
            cc.include(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        })
        .build();
    }

    // Native remote-video tiles: compile the C++ qml6glsink bridge. cxx-qt links
    // Qt Core/Gui/Qml; we additionally pull Qt6Quick (QQuickWindow/QQuickItem) +
    // GStreamer (gst_*) here so the shim both compiles (include paths) and links
    // (pkg-config emits the cargo:rustc-link-lib directives).
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file("src/video_bridge.cpp")
        .file("src/webengine_bridge.cpp") // QtWebEngineQuick::initialize() shim (inline embeds)
        .file("src/clipboard_bridge.cpp") // Ctrl+V attachments: clipboard image/files (9.3.2)
        .file("src/theme_bridge.cpp") // 11.0 step 5: the theme editor review harness's window grab
        .file("src/ui_scale_bridge.cpp") // 2026-10-31 App size: Qt's scale factor at run time (docs/UI-ZOOM.md)
        .file("src/ptt_bridge.cpp") // push to talk's hold key, whatever has the keyboard
        .file("src/ambience_image.cpp") // a chat background's own image: re-encoded as JPEG (docs/AMBIENCE.md)
        .file("src/i18n_bridge.cpp") // UI audit ws10c: translators at start-up (docs/I18N.md)
        .std("c++17")
        .flag_if_supported("-fPIC"); // no-op on MSVC
    // Same MSVC narrow-literal hazard as the QML units above: keep the shim's
    // own string literals on UTF-8 so nothing it surfaces to the UI can be mojibaked.
    if build.get_compiler().is_like_msvc() {
        build.flag("/utf-8");
    }

    #[cfg(target_os = "linux")]
    {
        // Static mpvqt (the Linux .bin, 12.1.16): the prefix's headers go on the path BEFORE every other include dir,
        // so <MpvQt/...> and <mpvqt_version.h> always match the linked libMpvQt.a (the system's /usr/include/MpvQt may
        // be another mpvqt version); MPVQT_STATIC_DEFINE = the static form of its export header.
        let mpvqt_static = mpvqt_static_prefix();
        if let Some(p) = &mpvqt_static {
            build.include(p.join("include"));
            build.include(p.join("include").join("MpvQt"));
            build.define("MPVQT_STATIC_DEFINE", None);
        }
        // Qt6WebEngineQuick: include paths for the init shim + (via pkg-config metadata) the
        // link directives for libQt6WebEngineQuick / libQt6WebEngineCore. `mpv` (the watch-party
        // player surface's libmpv) emits its own -lmpv link directive here too.
        // Qt6Multimedia + gstreamer-video-1.0: the QVideoSink tile path (0.8.19, Memories
        // side tiles) — QVideoFrame/QVideoSink + gst_video_frame_map.
        // Qt6QuickControls2: QQuickStyle::name() for tinhat_quick_style_name (the house veil copies the running style's dim)
        for pkg in ["Qt6Quick", "Qt6Qml", "Qt6QuickControls2", "Qt6WebEngineQuick", "Qt6Multimedia", "gstreamer-1.0", "gstreamer-video-1.0", "gstreamer-gl-1.0", "mpv"] {
            let lib = pkg_config::Config::new()
                .probe(pkg)
                .unwrap_or_else(|e| panic!("pkg-config {pkg} failed: {e}"));
            for inc in &lib.include_paths {
                build.include(inc);
            }
        }
        // App size (ui_scale_bridge.cpp, docs/UI-ZOOM.md): Qt's private include dirs of THIS Qt version, for
        // qpa/qplatformwindow.h (<QtGui|QtCore>/<version> and …/<version>/QtGui). Missing dirs are fine: the bridge
        // then builds its restart-only path (__has_include).
        let mut qt_private: Vec<(String, std::path::PathBuf)> = Vec::new();
        // TINHAT_NO_QT_PRIVATE=1: build without them on purpose (the restart-only path's own test)
        let qt_private_pkgs: &[&str] = if std::env::var_os("TINHAT_NO_QT_PRIVATE").is_some() { &[] } else { &["Qt6Gui", "Qt6Core"] };
        for pkg in qt_private_pkgs.iter().copied() {
            if let Ok(lib) = pkg_config::Config::new().cargo_metadata(false).probe(pkg) {
                for inc in &lib.include_paths {
                    let module = inc.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if module == "QtGui" || module == "QtCore" {
                        let v = inc.join(&lib.version);
                        if v.is_dir() && !qt_private.iter().any(|(m, _)| m == module) {
                            qt_private.push((module.to_string(), v));
                        }
                    }
                }
            }
        }
        // both or none: qplatformwindow.h needs QtCore's private headers too (one alone would fail the compile)
        if qt_private.len() == 2 {
            for (module, v) in &qt_private {
                build.include(v);
                build.include(v.join(module));
            }
        } else {
            qt_private_missing(if qt_private_pkgs.is_empty() { "TINHAT_NO_QT_PRIVATE=1" } else { "pkg-config Qt6Gui / Qt6Core" });
        }
        // KF6 KColorScheme (for full-app theming via KColorSchemeManager) ships no
        // pkg-config file here, so add its include dirs + link libs manually.
        // (/usr/include/KF6/KConfig: kconfig_version.h, which KSharedConfig needs — themes 1b's scheme-file activation)
        for inc in ["/usr/include/KF6", "/usr/include/KF6/KColorScheme", "/usr/include/KF6/KConfigCore", "/usr/include/KF6/KConfigGui", "/usr/include/KF6/KConfig"] {
            build.include(inc);
        }
        // mpvqt (the watch-party player surface — MpvAbstractItem) ships a cmake target but NO
        // pkg-config, so add its include dirs + link lib manually. `<MpvQt/MpvAbstractItem>`
        // resolves against /usr/include; the header's own `<mpvqt_version.h>` needs the
        // MpvQt dir directly on the path. MpvAbstractItem is a QQuickFramebufferObject — Qt6Quick
        // (probed above) covers it.
        // /app/... = the Flatpak prefix (10.0): mpvqt + libmpv are built into the app there.
        // Static mpvqt: its headers are already first on the path (top of this block); no system MpvQt dir then.
        if mpvqt_static.is_none() {
            for inc in ["/usr/include", "/usr/include/MpvQt", "/app/include", "/app/include/MpvQt"] {
                build.include(inc);
            }
        }
        build.compile("tinhatvideobridge");
        println!("cargo:rustc-link-lib=KF6ColorScheme");
        println!("cargo:rustc-link-lib=KF6ConfigCore");
        println!("cargo:rustc-link-lib=KF6ConfigGui");
        // mpvqt: link libMpvQt.so (no pkg-config). pkg-config "mpv" above already emitted -lmpv.
        // Static (the Linux .bin): libMpvQt.a from the prefix, plus what its objects need beyond the app's own
        // libraries (QOpenGLFramebufferObject = Qt6OpenGL); libmpv.so.2 stays a shared dependency (-lmpv above).
        if let Some(p) = &mpvqt_static {
            println!("cargo:rustc-link-search=native={}", p.join("lib").display());
            println!("cargo:rustc-link-lib=static:+verbatim=libMpvQt.a");
            println!("cargo:rustc-link-lib=dylib=Qt6OpenGL");
            println!("cargo:warning=mpvqt linked statically from {}", p.display());
        } else {
            println!("cargo:rustc-link-lib=MpvQt");
        }
        println!("cargo:rustc-link-search=native=/usr/lib");
    }

    #[cfg(target_os = "windows")]
    {
        // Windows arm (BUILD_WINDOWS.md §9): no KF6 (theming drops KColorScheme — §7.2),
        // no mpv/MpvQt (watch-party deferred — §5.4); video_bridge.cpp #ifdefs those out.
        //
        // 1) GStreamer via pkgconf (.pc ships in the MSVC devel install; PKG_CONFIG_PATH
        //    must point at <gstreamer>\lib\pkgconfig).
        // gstreamer-video-1.0: GstVideoFrame/GstVideoInfo for the Windows tile bridge
        // (video_bridge.cpp qvsBufferProbe) — stride-correct I420 plane access.
        for pkg in ["gstreamer-1.0", "gstreamer-video-1.0"] {
            let gst = pkg_config::Config::new().probe(pkg).unwrap_or_else(|e| {
                panic!(
                    "{pkg} not found ({e}): install GStreamer 1.28 MSVC *devel* and set \
                     PKG_CONFIG_PATH to its lib\\pkgconfig (and PKG_CONFIG to a pkg-config.exe)"
                )
            });
            for inc in &gst.include_paths {
                build.include(inc);
            }
        }

        // 2) Qt include/lib paths from qmake (NO pkg-config for Qt on Windows MSVC;
        //    cxx-qt-build itself also finds Qt via QMAKE — one variable drives both).
        let qmake = std::env::var("QMAKE")
            .expect("set QMAKE=C:\\Qt\\6.8.x\\msvc2022_64\\bin\\qmake.exe");
        let q = |var: &str| {
            let out = std::process::Command::new(&qmake)
                .args(["-query", var])
                .output()
                .expect("run qmake -query");
            String::from_utf8(out.stdout).expect("qmake output utf8").trim().to_string()
        };
        let qt_headers = q("QT_INSTALL_HEADERS"); // e.g. C:/Qt/6.8.3/msvc2022_64/include
        let qt_libs = q("QT_INSTALL_LIBS"); //       e.g. C:/Qt/6.8.3/msvc2022_64/lib
        build.include(&qt_headers);
        for m in ["QtCore", "QtGui", "QtQml", "QtQuick", "QtWebEngineQuick", "QtMultimedia", "QtQuickControls2"] {
            build.include(format!("{qt_headers}/{m}"));
        }
        // App size (ui_scale_bridge.cpp, docs/UI-ZOOM.md): this Qt's private include dirs for qpa/qplatformwindow.h
        // (the Qt installer ships them; without them the bridge builds its restart-only path)
        let qt_version = q("QT_VERSION");
        // TINHAT_NO_QT_PRIVATE=1: build without them on purpose (the restart-only path's own test); both or none
        let qt_private: Vec<std::path::PathBuf> =
            ["QtGui", "QtCore"].iter().map(|m| std::path::Path::new(&qt_headers).join(m).join(&qt_version)).collect();
        if std::env::var_os("TINHAT_NO_QT_PRIVATE").is_none() && qt_private.iter().all(|v| v.is_dir()) {
            for (v, m) in qt_private.iter().zip(["QtGui", "QtCore"]) {
                build.include(v);
                build.include(v.join(m));
            }
        } else {
            qt_private_missing(&format!("{qt_headers}/QtGui|QtCore/{qt_version}"));
        }
        // 12.1.17 (the monitor-DPI guard in ui_scale_bridge.cpp, docs/UI-ZOOM.md): QtQuick's private headers and the QML
        // ones they include, of THIS Qt (the bundle ships it, so the private layout matches at run time). Without
        // QtQuick + QtQml the guard is compiled out, which a release build must never do quietly.
        let quick_private: Vec<(std::path::PathBuf, &str)> = ["QtQml", "QtQmlModels", "QtQmlMeta", "QtQmlWorkerScript", "QtQuick"]
            .iter()
            .map(|m| (std::path::Path::new(&qt_headers).join(m).join(&qt_version), *m))
            .filter(|(v, _)| v.is_dir())
            .collect();
        let has = |m: &str| quick_private.iter().any(|(_, x)| *x == m);
        if std::env::var_os("TINHAT_NO_QT_PRIVATE").is_none() && has("QtQuick") && has("QtQml") {
            for (v, m) in &quick_private {
                build.include(v);
                build.include(v.join(m));
            }
            // the bridge stops with #error if the guard would still be compiled out (a header missing inside the dirs)
            build.define("TINHAT_REQUIRE_DPR_GUARD", None);
        } else {
            qt_private_missing(&format!("{qt_headers}/QtQuick|QtQml/{qt_version} (the monitor-DPI guard)"));
        }
        // 2b) MpvQt (watch-party) — bare-metal port: source-built MSVC MpvQt in the
        //     Kirigami prefix (C:\kde\install, override via TINHAT_MPVQT_PREFIX). When
        //     present, video_bridge.cpp registers the REAL MpvAbstractItem instead of
        //     the QML stub and forces the OpenGL RHI (mpvqt is GL-only). When absent,
        //     the build still succeeds — stub behavior, watch-party surface black.
        let mpvqt_prefix = std::env::var("TINHAT_MPVQT_PREFIX")
            .unwrap_or_else(|_| "C:\\kde\\install".to_string());
        let mpvqt_lib = std::path::Path::new(&mpvqt_prefix).join("lib").join("MpvQt.lib");
        let have_mpvqt = mpvqt_lib.exists();
        println!("cargo:rerun-if-env-changed=TINHAT_MPVQT_PREFIX");
        if have_mpvqt {
            build.include(format!("{mpvqt_prefix}\\include"));
            // mpvqt_export.h does `#include <mpvqt_version.h>` (angle brackets),
            // so the MpvQt subdir itself must be an include root too.
            build.include(format!("{mpvqt_prefix}\\include\\MpvQt"));
            // mpvcontroller.h includes <mpv/client.h> — the shinchiro libmpv
            // dev package headers (override via TINHAT_LIBMPV_PREFIX).
            let libmpv_prefix = std::env::var("TINHAT_LIBMPV_PREFIX")
                .unwrap_or_else(|_| "C:\\kde\\dist\\mpv-dev".to_string());
            build.include(format!("{libmpv_prefix}\\include"));
            println!("cargo:rerun-if-env-changed=TINHAT_LIBMPV_PREFIX");
            build.define("TINHAT_HAVE_MPVQT", None);
            println!("cargo:rustc-link-search=native={mpvqt_prefix}\\lib");
            println!("cargo:rustc-link-lib=MpvQt");
            println!("cargo:warning=MpvQt found at {mpvqt_prefix} — watch-party surface ENABLED (OpenGL RHI)");
        } else {
            println!("cargo:warning=MpvQt not found at {mpvqt_prefix} — watch-party stays stubbed");
        }

        // Windows-only shim: the QVideoSink display-tail prototype (TINHAT_QVS_TEST) —
        // the future primary video path (appsink -> QVideoFrame -> QVideoSink).
        build.file("src/qvideo_bridge.cpp");
        build.flag_if_supported("/EHsc");
        // Qt headers hard-error on MSVC without a truthful __cplusplus macro
        // (qcompilerdetection.h C1189). qmake/CxxQtBuilder pass these themselves;
        // our manual cc::Build must too. /permissive- matches qmake's default strictness.
        build.flag_if_supported("/Zc:__cplusplus");
        build.flag_if_supported("/permissive-");
        build.compile("tinhatvideobridge");

        // 3) Link the Qt libs the shims reference (cxx-qt already links Core/Gui/Qml).
        println!("cargo:rustc-link-search=native={qt_libs}");
        for l in ["Qt6Quick", "Qt6WebEngineQuick", "Qt6WebEngineCore", "Qt6Multimedia", "Qt6QuickControls2"] {
            println!("cargo:rustc-link-lib={l}");
        }
        // Dark DWM title bars (tinhat_dark_titlebars).
        println!("cargo:rustc-link-lib=dwmapi");
        println!("cargo:rerun-if-changed=src/qvideo_bridge.cpp");

        // 4) Exe icon + VERSIONINFO (polish §8.1): taskbar/Explorer/shortcut identity.
        //    tinhat.ico = the Tin Hat mark (the brand kit, 2026-09-16; packaging/icons has the PNG set).
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("tinhat.ico");
            res.set("ProductName", "Tin Hat");
            res.set("FileDescription", "Tin Hat");
            if let Err(e) = res.compile() {
                println!("cargo:warning=exe icon resource failed: {e}");
            }
        }
        println!("cargo:rerun-if-changed=tinhat.ico");
    }

    println!("cargo:rerun-if-changed=src/video_bridge.cpp");
    println!("cargo:rerun-if-changed=src/webengine_bridge.cpp");
    println!("cargo:rerun-if-changed=src/clipboard_bridge.cpp");
    println!("cargo:rerun-if-changed=src/theme_bridge.cpp");
    println!("cargo:rerun-if-changed=src/ui_scale_bridge.cpp");
    println!("cargo:rerun-if-changed=src/i18n_bridge.cpp");
    println!("cargo:rerun-if-changed=i18n/tinhat_en.qm");
    println!("cargo:rerun-if-changed=src/ptt_bridge.cpp");
    println!("cargo:rerun-if-env-changed=TINHAT_NO_QT_PRIVATE");
}
