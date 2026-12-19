//! 12.3.1 (Windows): one output entry to share, "Everything".
//!
//! On Windows every output share is WASAPI process loopback (call.rs `audio_src_fragment`, the `.monitor` arm since
//! 0.8.5): device-less, "every process except Tin Hat". The endpoint a person picked was never used, so a list with
//! one "<device> — output" entry per output shared the same sound under each device's name. Windows now offers ONE
//! output entry, "Everything" ([`EVERYTHING_ID`]); applications (`pid:`) and capture devices are listed as before.
//! A named output saved or remembered by an earlier version (`<endpoint id>.monitor` in `tinhat/music-source`) counts
//! as Everything: it is shown as Everything (call bar, popover, Settings) and starts as Everything, never refused.
//!
//! lib.rs re-exports the wrappers below on Windows in place of call.rs's own functions (the app calls only those).
//! call.rs has two Windows-only lines: `audio_source_exists` (Everything is always there) and the `.monitor` arm of
//! `audio_src_fragment` (Everything has no endpoint: the fallback for a GStreamer without process loopback captures
//! the default output). Linux and macOS builds do not compile this file (tests excepted).
#![cfg_attr(not(windows), allow(dead_code))]

use anyhow::Result;

use crate::call::{self, MusicSince};
use crate::share_sound::Owner;

/// The one output entry on Windows. Ends in `.monitor`, so the popover's "Everything" pill finds it
/// (StreamPopover.qml `everythingId`) and a label lookup that misses still renders "Everything".
pub const EVERYTHING_ID: &str = "Everything.monitor";
/// Its label in the list (popover, Settings, call bar, pill and notice all take the list label).
pub const EVERYTHING_LABEL: &str = "Everything";

/// Is this id an output (`<endpoint>.monitor`, Everything included)?
fn is_output(id: &str) -> bool {
    id.ends_with(".monitor")
}

/// Is this the Everything entry?
pub fn is_everything(id: &str) -> bool {
    id == EVERYTHING_ID
}

/// The id that is shown, saved and started for `id`: every output (a named one from an earlier version, an empty
/// endpoint) is Everything; applications (`pid:` / `app:`), capture devices and "" are returned unchanged.
pub fn canonical_source(id: &str) -> String {
    if is_output(id) {
        EVERYTHING_ID.to_string()
    } else {
        id.to_string()
    }
}

/// The endpoint part of an output id (`audio_src_fragment` strips `.monitor`): Everything has none ("" = the
/// default output), any other endpoint is returned unchanged.
pub fn endpoint_of(dev: &str) -> &str {
    if dev == EVERYTHING_ID.trim_end_matches(".monitor") {
        ""
    } else {
        dev
    }
}

/// The share list on Windows: the output entries become ONE Everything entry at the first output's place; the rest
/// keep their order. No output listed = no Everything (nothing plays anywhere; the pill stays off as before).
pub fn share_outputs(list: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out = Vec::with_capacity(list.len());
    let mut placed = false;
    for (id, label) in list {
        if is_output(&id) {
            if !placed {
                out.push((EVERYTHING_ID.to_string(), EVERYTHING_LABEL.to_string()));
                placed = true;
            }
        } else {
            out.push((id, label));
        }
    }
    out
}

/// The saved pick as shown: an output saved by an earlier version is Everything.
fn shown_pick(saved: Option<String>) -> Option<String> {
    saved.map(|s| canonical_source(&s))
}

/// The id a start uses: the given one, else the saved pick; both canonical. A start that names nothing still uses the
/// saved pick (as call.rs does), but as Everything, so the live sound and its name are Everything.
fn start_node(node: Option<String>, saved: impl FnOnce() -> Option<String>) -> Option<String> {
    node.or_else(saved).map(|s| canonical_source(&s))
}

/// Windows [`call::list_audio_sources`]: one output entry, Everything.
pub fn list_audio_sources() -> Vec<(String, String)> {
    share_outputs(call::list_audio_sources())
}

/// Windows [`call::music_source`]: the saved pick, an earlier version's named output shown as Everything.
pub fn music_source() -> Option<String> {
    shown_pick(call::music_source())
}

/// Windows [`call::set_music_source`]: an output is saved as Everything.
pub fn set_music_source(node: Option<String>) {
    call::set_music_source(shown_pick(node))
}

/// Windows [`call::start_music_source`].
pub async fn start_music_source(node: Option<String>) -> Result<()> {
    start_music_source_since(node, Owner::Own, call::music_stops_now()).await
}

/// Windows [`call::start_music_source_as`].
pub async fn start_music_source_as(node: Option<String>, owner: Owner) -> Result<()> {
    start_music_source_since(node, owner, call::music_stops_now()).await
}

/// Windows [`call::start_music_source_since`]: starts the canonical id (a saved named output starts as Everything).
pub async fn start_music_source_since(node: Option<String>, owner: Owner, since: MusicSince) -> Result<()> {
    call::start_music_source_since(start_node(node, call::music_source), owner, since).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT_A: &str = "{0.0.0.00000000}.{6ad64163-5229-4c84-b9bb-b89ecb592b55}";
    const OUT_B: &str = "{0.0.0.00000000}.{11111111-2222-3333-4444-555555555555}";
    const CAP: &str = "{0.0.1.00000000}.{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}";

    fn s(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    /// The list call.rs builds on Windows (outputs, then inputs), as the app saw it up to 12.3.0.
    fn listed() -> Vec<(String, String)> {
        vec![
            s(&format!("{OUT_A}.monitor"), "Speakers (Realtek) — output"),
            s(&format!("{OUT_B}.monitor"), "CABLE Input (VB-Audio) — output"),
            s(".monitor", " — output"),
            s(CAP, "Line In (Realtek) — input"),
        ]
    }

    #[test]
    fn windows_lists_one_output_entry_everything() {
        let out = share_outputs(listed());
        assert_eq!(out, vec![s(EVERYTHING_ID, "Everything"), s(CAP, "Line In (Realtek) — input")]);
        assert_eq!(out.iter().filter(|(id, _)| id.ends_with(".monitor")).count(), 1, "one output entry");
        assert!(!out.iter().any(|(_, l)| l.ends_with(" — output")), "no '<device> — output' entry (and no blank one)");
        assert!(!out.iter().any(|(id, _)| id == ".monitor"), "an empty endpoint never lists");
    }

    #[test]
    fn everything_takes_the_first_output_place_and_the_rest_keep_their_order() {
        let list = vec![s(CAP, "Line In — input"), s(&format!("{OUT_A}.monitor"), "A — output"), s("x", "X — input"), s(&format!("{OUT_B}.monitor"), "B — output")];
        assert_eq!(share_outputs(list), vec![s(CAP, "Line In — input"), s(EVERYTHING_ID, "Everything"), s("x", "X — input")]);
        assert_eq!(share_outputs(vec![s(CAP, "Line In — input")]), vec![s(CAP, "Line In — input")], "no output: no Everything");
        assert_eq!(share_outputs(share_outputs(listed())), share_outputs(listed()), "stable");
    }

    #[test]
    fn everything_renders_as_everything_even_unlisted() {
        // StreamPopover.audioLabelFor's fallback and everythingId's test, in Rust: the id itself says Everything.
        assert!(EVERYTHING_ID.ends_with(".monitor"));
        assert_eq!(EVERYTHING_ID.trim_end_matches(".monitor"), EVERYTHING_LABEL);
        assert_eq!(EVERYTHING_LABEL, "Everything");
    }

    #[test]
    fn a_named_output_from_an_earlier_version_counts_as_everything() {
        assert_eq!(canonical_source(&format!("{OUT_A}.monitor")), EVERYTHING_ID);
        assert_eq!(canonical_source(&format!("{OUT_B}.monitor")), EVERYTHING_ID);
        assert_eq!(canonical_source(".monitor"), EVERYTHING_ID, "an empty endpoint id is Everything, never shown raw");
        assert_eq!(canonical_source(EVERYTHING_ID), EVERYTHING_ID);
        assert_eq!(shown_pick(Some(format!("{OUT_A}.monitor"))).as_deref(), Some(EVERYTHING_ID), "shown as Everything");
        assert_eq!(shown_pick(None), None);
    }

    #[test]
    fn canonical_source_leaves_apps_and_capture_devices_unchanged() {
        for id in ["pid:4242", "app:77", CAP, "", "Everything", "monitor"] {
            assert_eq!(canonical_source(id), id, "{id:?} unchanged");
            assert_eq!(shown_pick(Some(id.to_string())).as_deref(), Some(id));
        }
        assert!(!is_everything("pid:4242") && !is_everything(CAP) && !is_everything(&format!("{OUT_A}.monitor")));
        assert!(is_everything(EVERYTHING_ID));
    }

    #[test]
    fn a_start_with_a_saved_named_output_starts_everything_never_refused() {
        let saved = || Some(format!("{OUT_A}.monitor"));
        assert_eq!(start_node(None, saved).as_deref(), Some(EVERYTHING_ID), "saved pick, as Everything");
        assert_eq!(start_node(Some(format!("{OUT_B}.monitor")), || None).as_deref(), Some(EVERYTHING_ID), "a remembered pick");
        assert_eq!(start_node(Some("pid:9".into()), saved).as_deref(), Some("pid:9"), "the given id wins");
        assert_eq!(start_node(Some(CAP.into()), || None).as_deref(), Some(CAP));
        assert_eq!(start_node(None, || None), None, "nothing saved: call.rs says pick one, as before");
    }

    #[test]
    fn everything_has_no_endpoint_other_endpoints_stay() {
        assert_eq!(endpoint_of(EVERYTHING_ID.trim_end_matches(".monitor")), "");
        assert_eq!(endpoint_of(OUT_A), OUT_A);
        assert_eq!(endpoint_of(""), "");
    }

    /// `src` without `//` comments, so a site that is commented out does not count.
    fn code(src: &str) -> String {
        src.lines().filter(|l| !l.trim_start().starts_with("//")).map(|l| l.split(" // ").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
    }

    fn body<'a>(src: &'a str, sig: &str) -> &'a str {
        let at = src.find(sig).unwrap_or_else(|| panic!("{sig} not found"));
        let rest = &src[at..];
        &rest[..rest.find("\n}\n").map(|e| e + 2).unwrap_or(rest.len())]
    }

    const NAMES: &str = "{list_audio_sources, music_source, set_music_source, start_music_source, start_music_source_as, start_music_source_since}";

    /// lib.rs: Windows exports these wrappers in place of call.rs's own (and only Windows does).
    #[test]
    fn windows_exports_the_wrappers_in_place_of_call_rs() {
        let lib = code(include_str!("lib.rs"));
        assert!(lib.contains("#[cfg(any(windows, test))] mod win_share_outputs;"), "the module: Windows (and tests) only");
        assert!(lib.contains(&format!("#[cfg(windows)] pub use win_share_outputs::{NAMES};")), "Windows exports the wrappers");
        assert!(lib.contains(&format!("#[cfg(not(windows))] pub use call::{NAMES};")), "elsewhere call.rs's own, unchanged");
        for name in ["list_audio_sources", "music_source", "set_music_source", "start_music_source,", "start_music_source_as", "start_music_source_since"] {
            let n = name.trim_end_matches(',');
            let uses = lib.lines().filter(|l| l.contains("pub use call::{") && !l.contains("#[cfg(not(windows))]")).any(|l| {
                l.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == n)
            });
            assert!(!uses, "{n} is exported from call.rs on every platform (Windows would get two)");
        }
    }

    /// call.rs `audio_source_exists`: Everything is always there on Windows (process loopback is device-less).
    #[test]
    fn windows_everything_exists_site() {
        let src = code(include_str!("call.rs"));
        let b = body(&src, "fn audio_source_exists(node: &str) -> bool {");
        let site = "#[cfg(windows)] if crate::win_share_outputs::is_everything(node) { return true; }";
        let at = b.find(site).expect("audio_source_exists: Everything exists on Windows");
        assert!(at < b.find("list_devices(").unwrap(), "before the device lists (Everything is no device)");
    }

    /// call.rs `audio_src_fragment`: Everything has no endpoint, so the no-process-loopback fallback takes the default one.
    #[test]
    fn windows_everything_endpoint_site() {
        let src = code(include_str!("call.rs"));
        let b = body(&src, "pub(crate) fn audio_src_fragment(node: Option<&str>) -> String {");
        let strip = b.find("let dev = n.trim_end_matches(\".monitor\");").expect("the .monitor arm");
        let site = "#[cfg(windows)] let dev = crate::win_share_outputs::endpoint_of(dev);";
        let at = b.find(site).expect("audio_src_fragment: Everything maps to no endpoint");
        assert!(at > strip && at < b.find("wasapi2_process_loopback_fragment()").unwrap(), "right after the strip, before the fallback");
    }

    /// The wrappers go through the canonical forms (behaviour pinned above on the pure helpers).
    #[test]
    fn wrappers_use_the_canonical_forms() {
        let me = code(include_str!("win_share_outputs.rs"));
        assert!(body(&me, "pub fn list_audio_sources()").contains("share_outputs(call::list_audio_sources())"));
        assert!(body(&me, "pub fn music_source()").contains("shown_pick(call::music_source())"));
        assert!(body(&me, "pub fn set_music_source(").contains("call::set_music_source(shown_pick(node))"));
        assert!(body(&me, "pub async fn start_music_source_since(").contains("call::start_music_source_since(start_node(node, call::music_source), owner, since)"));
        assert!(body(&me, "pub async fn start_music_source(").contains("start_music_source_since(node, Owner::Own, call::music_stops_now())"));
        assert!(body(&me, "pub async fn start_music_source_as(").contains("start_music_source_since(node, owner, call::music_stops_now())"));
    }
}
