//! inline_image — which bytes a timeline picture shows (ui-audit ws09, 2026-12-06).
//!
//! Before: every inline m.image was downloaded whole (up to viewer::INLINE_IMAGE_MAX, 32 MiB) and decoded at its full
//! size (a 12 MP phone photo = 46 MB of pixels) for a bubble at most 360 px tall. Now (the shared rule, vectors
//! testvectors/inline-image/vectors.json, Tin Hat Web's src/features/chat/lib/inlineImage.ts):
//!
//! - the fetch box in DEVICE pixels ([`box_for`]: the picture's size in the bubble ([`display`]: fitted into the cap the
//!   timeline view sets, ConversationView → RoomController.setImageBox → [`set_box`]) × the screen's device pixel
//!   ratio, rounded up to 128 px steps so a window resize doesn't ask for a new size every pixel);
//! - an unencrypted picture bigger than the box comes from the server's thumbnailer at that box (`method=scale`);
//! - an encrypted picture uses the event's own encrypted thumbnail (`info.thumbnail_file`) when it carries one big
//!   enough; an encrypted file is NEVER sent to the server's thumbnailer (it can't read it, and must not see it);
//! - animated types (GIF / WebP / APNG, or no type at all), pictures that already fit the box, and anything whose
//!   thumbnail turns out too small for the box (Synapse's stock sizes stop at 800x600: on a 2x screen) use the full
//!   file, as before. A thumbnail's real size is read from its bytes ([`covers`]) before it is kept; when the server
//!   shrank a bigger picture but not enough, its limit is remembered for the session and later pictures that need
//!   more skip the thumbnail.
//! - the lightbox (a click) always shows the full file (RoomController.openImage → `imageFull`).
//!
//! The bubble still decodes at its display size (ChatBubble's `sourceSize`), so even a full file costs only the pixels
//! it shows. Thumbnails are cached beside the full files in the media cache as `<event>.<key>.<ext>` (key `s<W>x<H>` for
//! the server's thumbnail at that box, `tf` for the event's encrypted thumbnail): the cache is keyed by size.

use serde_json::Value;

/// The box's rounding step (device pixels).
pub const STEP: u32 = 128;

/// The device-pixel box a picture is fetched for: the bubble's cap (logical px) × the device pixel ratio (≤ 0 = 1,
/// held to 1..4), each side rounded UP to [`STEP`] (at least one step).
pub fn image_box(cap_w: f64, cap_h: f64, dpr: f64) -> (u32, u32) {
    let d = if dpr.is_finite() && dpr > 0.0 { dpr.clamp(1.0, 4.0) } else { 1.0 };
    let side = |v: f64| -> u32 {
        let v = if v.is_finite() { v.max(0.0) } else { 0.0 };
        ((v * d / STEP as f64).ceil() as u32 * STEP).max(STEP)
    };
    (side(cap_w), side(cap_h))
}

/// A type a thumbnail would freeze (or no type at all: it may be one).
pub fn animated(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    m.is_empty() || m.contains("gif") || m.contains("webp") || m.contains("apng")
}

/// The natural size fitted into the box, never enlarged; None = natural size unknown.
fn need(nat: (u32, u32), bx: (u32, u32)) -> Option<(u32, u32)> {
    need_f(nat, (bx.0 as f64, bx.1 as f64))
}

fn need_f(nat: (u32, u32), bx: (f64, f64)) -> Option<(u32, u32)> {
    let (w, h) = nat;
    if w == 0 || h == 0 {
        return None;
    }
    let f = (bx.0 / w as f64).min(bx.1 / h as f64).min(1.0);
    let r = |v: u32| ((v as f64 * f + 0.5).floor() as u32).max(1);
    Some((r(w), r(h)))
}

/// The picture's size in the bubble (logical px): its natural size fitted into the cap; unknown = the cap. The fetch box
/// is `image_box(display, dpr)`, so a wider bubble asks for nothing new for a height-bound picture.
pub fn display(nat: (u32, u32), cap: (f64, f64)) -> (f64, f64) {
    need_f(nat, cap).map_or(cap, |(w, h)| (w as f64, h as f64))
}

/// Is a thumbnail of real size `got` sharp enough for a picture of natural size `nat` (0 = unknown) in box `bx`?
/// Judged on the long side (a thumbnail may be EXIF-rotated against the event's size), 2 px of rounding allowed.
pub fn covers(nat: (u32, u32), bx: (u32, u32), got: (u32, u32)) -> bool {
    let (gw, gh) = got;
    if gw == 0 || gh == 0 {
        return false;
    }
    match need(nat, bx) {
        None => gw + 2 >= bx.0 || gh + 2 >= bx.1,
        Some((nw, nh)) => gw.max(gh) + 2 >= nw.max(nh),
    }
}

/// What a bubble shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// the file itself (today's path: fetch_media, MediaUse::InlineImage)
    Full,
    /// the server's thumbnail at the box (unencrypted media only)
    Server,
    /// the event's own encrypted thumbnail (info.thumbnail_file)
    Thumb,
}

/// The parts of an m.image the rule reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    pub mimetype: String,
    pub w: u32,
    pub h: u32,
    pub encrypted: bool,
    /// Some((w, h)) when the event carries an encrypted thumbnail (0, 0 = its size not given)
    pub thumb: Option<(u32, u32)>,
}

fn dim(v: Option<&Value>) -> u32 {
    v.and_then(|x| x.as_u64()).map_or(0, |n| n.min(u32::MAX as u64) as u32)
}

/// Read an m.image content (the event's JSON content). `thumb` is set only for an encrypted message carrying a
/// `thumbnail_file` (a plain `thumbnail_url` is not used: the server's thumbnailer gives the right size instead).
pub fn msg_of(content: &Value) -> Msg {
    let info = content.get("info");
    let encrypted = content.get("file").is_some_and(|f| f.is_object());
    let thumb = info.filter(|_| encrypted).and_then(|i| i.get("thumbnail_file")).filter(|f| f.is_object()).map(|_| {
        let ti = info.and_then(|i| i.get("thumbnail_info"));
        (dim(ti.and_then(|t| t.get("w"))), dim(ti.and_then(|t| t.get("h"))))
    });
    Msg {
        mimetype: info.and_then(|i| i.get("mimetype")).and_then(|m| m.as_str()).unwrap_or("").to_string(),
        w: dim(info.and_then(|i| i.get("w"))),
        h: dim(info.and_then(|i| i.get("h"))),
        encrypted,
        thumb,
    }
}

/// The rule (vectors `choose`). `server_max` = the long side of the largest thumbnail this server gave when asked for
/// more (learned this session, 0 = unknown): a picture that needs more goes straight to the file.
pub fn choose(m: &Msg, bx: (u32, u32), server_max: u32) -> Pick {
    if animated(&m.mimetype) {
        return Pick::Full;
    }
    if m.w > 0 && m.h > 0 && m.w <= bx.0 && m.h <= bx.1 {
        return Pick::Full;
    }
    if m.encrypted {
        return match m.thumb {
            None => Pick::Full,
            Some((tw, th)) if tw > 0 && th > 0 && !covers((m.w, m.h), bx, (tw, th)) => Pick::Full,
            Some(_) => Pick::Thumb,
        };
    }
    if server_max > 0 && need((m.w, m.h), bx).is_none_or(|(w, h)| w.max(h) > server_max + 2) {
        return Pick::Full;
    }
    Pick::Server
}

// ---- the cap the timeline view set --------------------------------------------------------------------------------

/// (cap w, cap h, dpr): the timeline view sets it; until then a 616 px bubble at 1x.
fn cap_cell() -> &'static std::sync::Mutex<(f64, f64, f64)> {
    static B: std::sync::OnceLock<std::sync::Mutex<(f64, f64, f64)>> = std::sync::OnceLock::new();
    B.get_or_init(|| std::sync::Mutex::new((616.0, 360.0, 1.0)))
}

/// RoomController.setImageBox: the bubble's cap (logical px) and the screen's device pixel ratio.
pub fn set_box(cap_w: f64, cap_h: f64, dpr: f64) {
    *cap_cell().lock().unwrap_or_else(|p| p.into_inner()) = (cap_w, cap_h, dpr);
}

/// The fetch box of a picture of natural size `nat` (device px).
pub fn box_for(nat: (u32, u32)) -> (u32, u32) {
    let (w, h, dpr) = *cap_cell().lock().unwrap_or_else(|p| p.into_inner());
    let d = display(nat, (w, h));
    image_box(d.0, d.1, dpr)
}

/// The server's thumbnail limit learned this session (choose's `server_max`).
static SERVER_MAX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// (event, key) pairs whose thumbnail came back too small for its box this session: straight to the full file next time.
fn too_small() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    S.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

// ---- fetching ---------------------------------------------------------------------------------------------------

/// The picture a timeline bubble shows: (file:// url, is it the full file). "" = nothing to show (as fetch_media's
/// error before). Every byte that is kept passes the same check as a full inline image (room::validate_media: png /
/// jpeg / gif / webp by its bytes, at most INLINE_IMAGE_MAX).
pub(crate) async fn fetch_inline(content: Value, event_id: &str, mime: Option<&str>) -> (String, bool) {
    use crate::room::{fetch_media, MediaUse};
    let m = msg_of(&content);
    let bx = box_for((m.w, m.h));
    let pick = choose(&m, bx, SERVER_MAX.load(std::sync::atomic::Ordering::Relaxed));
    if pick != Pick::Full {
        if let Some(url) = fetch_thumb(&content, event_id, pick, bx).await {
            return (url, false);
        }
    }
    (fetch_media(content, event_id, mime, MediaUse::InlineImage).await.unwrap_or_default(), true)
}

/// The cache key of a thumbnail (the cache is keyed by size).
fn thumb_key(pick: Pick, bx: (u32, u32)) -> String {
    match pick {
        Pick::Server => format!("s{}x{}", bx.0, bx.1),
        _ => "tf".to_string(),
    }
}

/// A thumbnail that covers the box, from the cache or downloaded; None = use the full file.
async fn fetch_thumb(content: &Value, event_id: &str, pick: Pick, bx: (u32, u32)) -> Option<String> {
    use crate::room::{media_cache_dir, validate_media, MediaUse};
    use crate::viewer;
    use matrix_sdk::ruma::events::room::message::MessageType;
    use matrix_sdk::ruma::events::room::MediaSource;
    let key = thumb_key(pick, bx);
    let base = format!("{}.{key}", crate::room::sanitize_id(event_id));
    let dir = media_cache_dir();
    for ext in viewer::INLINE_EXTS {
        let path = dir.join(format!("{base}.{ext}"));
        if path.exists() {
            let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(u64::MAX);
            let ok = validate_media(MediaUse::InlineImage, None, &viewer::file_head(&path, 8192), len).ok()?;
            if ok != *ext {
                return None;
            }
            crate::room::touch_mtime(&path);
            return Some(crate::platform::file_url(&path));
        }
    }
    let memo = format!("{event_id}|{key}");
    if too_small().lock().ok().is_some_and(|s| s.contains(&memo)) {
        return None;
    }
    let MessageType::Image(img) = serde_json::from_value::<MessageType>(content.clone()).ok()? else { return None };
    let bytes = match pick {
        // never the server's thumbnailer for an encrypted file (download_media_capped refuses it too)
        Pick::Server => match img.source {
            MediaSource::Plain(_) => crate::room::download_media_capped(&img.source, viewer::INLINE_IMAGE_MAX, Some(bx)).await.ok()?,
            MediaSource::Encrypted(_) => return None,
        },
        Pick::Thumb => {
            let src = img.info.as_ref()?.thumbnail_source.clone()?;
            if !matches!(src, MediaSource::Encrypted(_)) {
                return None;
            }
            crate::room::download_media_capped(&src, viewer::INLINE_IMAGE_MAX, None).await.ok()?
        }
        Pick::Full => return None,
    };
    let ext = validate_media(MediaUse::InlineImage, None, &bytes, bytes.len() as u64).ok()?;
    let nat = msg_of(content);
    let got = crate::gamebg_ctl::image_dims(&bytes).unwrap_or((0, 0));
    if ext == "gif" || !covers((nat.w, nat.h), bx, got) {
        eprintln!("[inline-image] {key} thumbnail {}x{} too small for {}x{} ({}x{}): the full file", got.0, got.1, bx.0, bx.1, nat.w, nat.h);
        if let Ok(mut s) = too_small().lock() {
            s.insert(memo);
        }
        // the server shrank a bigger picture, but not enough: its largest thumbnail (later pictures skip asking)
        if pick == Pick::Server && nat.w > 0 && nat.h > 0 && nat.w.max(nat.h) > got.0.max(got.1) + 2 && got.0 > 0 {
            SERVER_MAX.fetch_max(got.0.max(got.1), std::sync::atomic::Ordering::Relaxed);
        }
        return None;
    }
    let path = dir.join(format!("{base}.{ext}"));
    tokio::fs::create_dir_all(&dir).await.ok()?;
    tokio::fs::write(&path, &bytes).await.ok()?;
    Some(crate::platform::file_url(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testvectors/inline-image/vectors.json");
        serde_json::from_str(&std::fs::read_to_string(path).expect("vectors")).expect("json")
    }
    fn pair(v: &Value) -> (u32, u32) {
        (v[0].as_u64().unwrap() as u32, v[1].as_u64().unwrap() as u32)
    }

    #[test]
    fn box_matches_the_shared_vectors() {
        let v = vectors();
        assert_eq!(v["step"].as_u64(), Some(STEP as u64));
        let cases = v["box"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for c in cases {
            let cap = &c["cap"];
            let got = image_box(cap[0].as_f64().unwrap(), cap[1].as_f64().unwrap(), c["dpr"].as_f64().unwrap());
            assert_eq!(got, pair(&c["out"]), "{}", c["name"]);
        }
    }

    #[test]
    fn choose_matches_the_shared_vectors() {
        let v = vectors();
        let cases = v["choose"].as_array().unwrap();
        assert!(cases.len() >= 20);
        for c in cases {
            let m = &c["msg"];
            let msg = Msg {
                mimetype: m["mimetype"].as_str().unwrap().to_string(),
                w: m["w"].as_u64().unwrap() as u32,
                h: m["h"].as_u64().unwrap() as u32,
                encrypted: m["encrypted"].as_bool().unwrap(),
                thumb: m["thumb"].as_object().map(|t| (t["w"].as_u64().unwrap() as u32, t["h"].as_u64().unwrap() as u32)),
            };
            let want = match c["out"].as_str().unwrap() {
                "full" => Pick::Full,
                "server" => Pick::Server,
                "thumb" => Pick::Thumb,
                o => panic!("unknown out {o}"),
            };
            let smax = c["serverMax"].as_u64().unwrap() as u32;
            assert_eq!(choose(&msg, pair(&c["box"]), smax), want, "{}", c["name"]);
        }
    }

    #[test]
    fn covers_matches_the_shared_vectors() {
        let v = vectors();
        let cases = v["covers"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for c in cases {
            let got = covers(pair(&c["natural"]), pair(&c["box"]), pair(&c["got"]));
            assert_eq!(got, c["out"].as_bool().unwrap(), "{}", c["name"]);
        }
    }

    #[test]
    fn display_matches_the_shared_vectors() {
        let v = vectors();
        let cases = v["display"].as_array().unwrap();
        assert!(cases.len() >= 5);
        for c in cases {
            let cap = (c["cap"][0].as_f64().unwrap(), c["cap"][1].as_f64().unwrap());
            let d = display(pair(&c["natural"]), cap);
            assert_eq!((d.0, d.1), (c["out"][0].as_f64().unwrap(), c["out"][1].as_f64().unwrap()), "{}", c["name"]);
        }
    }

    #[test]
    fn reads_the_event_content() {
        // Tin Hat's own plain picture: no thumbnail
        let plain = serde_json::json!({ "msgtype": "m.image", "body": "a.jpg", "url": "mxc://s/a",
            "info": { "mimetype": "image/jpeg", "w": 4032, "h": 3024, "size": 5 } });
        assert_eq!(msg_of(&plain), Msg { mimetype: "image/jpeg".into(), w: 4032, h: 3024, encrypted: false, thumb: None });
        // a plain thumbnail_url is not an encrypted thumbnail (the server's thumbnailer is used instead)
        let plain_t = serde_json::json!({ "msgtype": "m.image", "url": "mxc://s/a",
            "info": { "mimetype": "image/jpeg", "w": 4032, "h": 3024, "thumbnail_url": "mxc://s/t", "thumbnail_info": { "w": 800, "h": 600 } } });
        assert_eq!(msg_of(&plain_t).thumb, None);
        // Element's encrypted picture with its encrypted thumbnail
        let enc = serde_json::json!({ "msgtype": "m.image", "file": { "url": "mxc://s/a" },
            "info": { "mimetype": "image/jpeg", "w": 4032, "h": 3024, "thumbnail_file": { "url": "mxc://s/t" }, "thumbnail_info": { "w": 800, "h": 600 } } });
        assert_eq!(msg_of(&enc), Msg { mimetype: "image/jpeg".into(), w: 4032, h: 3024, encrypted: true, thumb: Some((800, 600)) });
        // no thumbnail_info: size unknown (0, 0) — the bytes decide
        let enc_nosize = serde_json::json!({ "msgtype": "m.image", "file": { "url": "mxc://s/a" }, "info": { "thumbnail_file": { "url": "mxc://s/t" } } });
        assert_eq!(msg_of(&enc_nosize).thumb, Some((0, 0)));
        // no info at all
        assert_eq!(msg_of(&serde_json::json!({ "msgtype": "m.image", "url": "mxc://s/a" })), Msg { mimetype: String::new(), w: 0, h: 0, encrypted: false, thumb: None });
    }

    #[test]
    fn an_encrypted_picture_never_picks_the_servers_thumbnailer() {
        for (w, h) in [(0, 0), (4032, 3024), (3024, 4032), (8000, 2000), (100_000, 100_000)] {
            for thumb in [None, Some((0, 0)), Some((800, 600)), Some((96, 72))] {
                for bx in [(640, 384), (1280, 768), (128, 128)] {
                    let m = Msg { mimetype: "image/jpeg".into(), w, h, encrypted: true, thumb };
                    for smax in [0, 300, 800] {
                        assert_ne!(choose(&m, bx, smax), Pick::Server, "{w}x{h} {thumb:?} {bx:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_cache_is_keyed_by_size() {
        assert_eq!(thumb_key(Pick::Server, (640, 384)), "s640x384");
        assert_ne!(thumb_key(Pick::Server, (640, 384)), thumb_key(Pick::Server, (1280, 768)));
        assert_eq!(thumb_key(Pick::Thumb, (640, 384)), "tf");
    }
}
