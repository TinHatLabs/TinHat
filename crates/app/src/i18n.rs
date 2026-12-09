//! i18n.rs — the desktop app's translation scaffolding at start-up (UI audit ws10c, 2026-12-06; docs/I18N.md).
//!
//! English is the source language: every `qsTr("…")` in QML returns its own text unless a translator has it. Nothing
//! but English is shipped in this round. What `install()` loads, right after `QGuiApplication::new()` and before the
//! first QML engine (i18n_bridge.cpp):
//!   * the English plural file `crates/app/i18n/tinhat_en.qm` (built by `tools/i18n/extract.sh --en`, embedded here),
//!     so `qsTr("%n member(s)", "", n)` reads "1 member" / "3 members";
//!   * test builds only: `TINHAT_I18N_QM=<file.qm>` on top (the pseudo-locale run, `extract.sh --pseudo`). Fenced by
//!     `cfg(tinhat_env_selftests)`: a release build neither names nor reads it (scripts/release-binary-check.sh).
//!
//! Strings that Rust hands to QML are not translated by this (docs/I18N.md "Strings from Rust").

use std::os::raw::{c_char, c_int};

extern "C" {
    fn tinhat_i18n_install(en_qm: *const u8, en_len: c_int, override_path: *const c_char) -> c_int;
}

/// The English plural forms (`lrelease` output of `crates/app/i18n/tinhat_en.ts`).
static EN_PLURALS: &[u8] = include_bytes!("../i18n/tinhat_en.qm");

/// What install() did, as the start-up log line says it.
fn describe(mask: c_int, wanted_override: bool) -> String {
    if mask < 0 {
        return "no application object yet: nothing loaded".to_owned();
    }
    let en = if mask & 1 != 0 { "English plural forms loaded" } else { "English plural forms NOT loaded" };
    match (wanted_override, mask & 2 != 0) {
        (true, true) => format!("{en}; test override loaded"),
        (true, false) => format!("{en}; test override could not be loaded"),
        _ => en.to_owned(),
    }
}

/// Install the translators. Call once, after QGuiApplication exists and before any QML loads.
pub fn install() {
    #[cfg(tinhat_env_selftests)]
    let over = std::env::var("TINHAT_I18N_QM").ok().filter(|p| !p.is_empty()).and_then(|p| std::ffi::CString::new(p).ok());
    #[cfg(not(tinhat_env_selftests))]
    let over: Option<std::ffi::CString> = None;
    let ptr = over.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
    let len = c_int::try_from(EN_PLURALS.len()).unwrap_or(0);
    // SAFETY: EN_PLURALS is 'static (QTranslator keeps the pointer); `ptr` is null or a NUL-terminated string that
    // outlives the call; the bridge only reads both.
    let mask = unsafe { tinhat_i18n_install(EN_PLURALS.as_ptr(), len, ptr) };
    eprintln!("[i18n] {}", describe(mask, over.is_some()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_english_plural_file_is_a_qm() {
        // lrelease's magic: 3C B8 64 18 CA EF 9C 95 CD 21 1C BF 60 A1 BD DD
        assert!(EN_PLURALS.len() > 16, "tinhat_en.qm is empty: run tools/i18n/extract.sh --en");
        assert_eq!(&EN_PLURALS[..4], &[0x3C, 0xB8, 0x64, 0x18], "tinhat_en.qm is not a Qt .qm file");
    }

    /// Every `qsTr("…%n…", …, n)` in QML has its English forms in tinhat_en.ts (else English reads "3 member(s)"):
    /// run tools/i18n/extract.sh --en after adding one. (Plain text match: code lines only, `//` comment lines skipped.)
    #[test]
    fn every_plural_has_its_english_forms() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let ts = std::fs::read_to_string(root.join("i18n/tinhat_en.ts")).expect("crates/app/i18n/tinhat_en.ts");
        let ts = ts.replace("&apos;", "'").replace("&quot;", "\"");
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let mut missing = Vec::new();
        for e in std::fs::read_dir(root.join("qml")).expect("qml dir").flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("qml") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                let mut rest = line;
                while let Some(at) = rest.find("qsTr(\"") {
                    let after = &rest[at + 6..];
                    let Some(end) = after.find('"') else { break };
                    let src = &after[..end];
                    if src.contains("%n") && after[end + 1..].trim_start().starts_with(',') {
                        let entry = format!("<source>{}</source>", esc(src));
                        let ok = ts.find(&entry).is_some_and(|i| ts[i..].split("</message>").next().unwrap_or("").contains("<numerusform>%n"));
                        if !ok {
                            missing.push(format!("{}: {src}", p.file_name().unwrap_or_default().to_string_lossy()));
                        }
                    }
                    rest = &after[end + 1..];
                }
            }
        }
        assert!(missing.is_empty(), "no English plural forms (tools/i18n/extract.sh --en): {missing:?}");
    }

    #[test]
    fn the_log_line_says_what_happened() {
        assert_eq!(describe(1, false), "English plural forms loaded");
        assert_eq!(describe(3, true), "English plural forms loaded; test override loaded");
        assert_eq!(describe(1, true), "English plural forms loaded; test override could not be loaded");
        assert_eq!(describe(-1, false), "no application object yet: nothing loaded");
    }
}
