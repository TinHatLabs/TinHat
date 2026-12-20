//! desk-leaks (claim C, the class): GLib CRITICAL / WARNING lines from GStreamer and GLib are rate-limited.
//!
//! A per-frame `g_return_if_fail` (a zero-height video item failed `gst_video_center_rect: assertion 'dst->h != 0'`
//! once per frame) wrote ~235,000 lines into one 9-hour log: disk, CPU and a log nobody can read. Every distinct
//! message (domain + text with digit runs folded, so pointers and sizes don't make each line "new") is shown in full
//! the first [`BURST`] times; after that at most one summary line per [`WINDOW`] says how many more there were.
//! Installed once at GStreamer init for the domains below (and messages without a domain); nothing is ever fatal.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Full lines per distinct message before the limiter steps in.
pub const BURST: u32 = 3;
/// At most one summary line per distinct message per window once it is limited.
pub const WINDOW: Duration = Duration::from_secs(60);
/// Distinct messages tracked; past this every new message shares one "other" bucket (bounded memory).
pub const MAX_KEYS: usize = 512;

/// GLib log domains handled (GStreamer's libraries set their own; plugins mostly log as "GStreamer").
pub const DOMAINS: &[&str] = &[
    "GStreamer",
    "GStreamer-Video",
    "GStreamer-GL",
    "GStreamer-Base",
    "GStreamer-Audio",
    "GStreamer-RTP",
    "GStreamer-Pbutils",
    "GStreamer-App",
    "GLib-GObject",
    "GLib",
];

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// print the line as it is
    Show,
    /// print the line with "(N more like this in the last S s)"
    Summary { suppressed: u64, secs: u64 },
    /// count it, print nothing
    Suppress,
}

struct Entry {
    seen: u64,
    suppressed: u64,
    window_start: Instant,
}

pub struct Limiter {
    keys: HashMap<String, Entry>,
}

const OTHER: &str = "\u{0}other";

/// The message's identity: domain + text with every digit run and every `0x…` hex run folded to `#` (pointers, sizes
/// and counters don't make a message new).
pub fn key_of(domain: &str, msg: &str) -> String {
    let mut k = String::with_capacity(domain.len() + msg.len().min(200) + 1);
    k.push_str(domain);
    k.push('\u{1}');
    let c: Vec<char> = msg.chars().take(200).collect();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '0' && c.get(i + 1) == Some(&'x') && c.get(i + 2).is_some_and(|h| h.is_ascii_hexdigit()) {
            k.push('#');
            i += 2;
            while i < c.len() && c[i].is_ascii_hexdigit() {
                i += 1;
            }
        } else if c[i].is_ascii_digit() {
            k.push('#');
            while i < c.len() && c[i].is_ascii_digit() {
                i += 1;
            }
        } else {
            k.push(c[i]);
            i += 1;
        }
    }
    k
}

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Limiter {
    pub fn new() -> Self {
        Self { keys: HashMap::new() }
    }

    pub fn tracked(&self) -> usize {
        self.keys.len()
    }

    pub fn admit(&mut self, key: &str, now: Instant) -> Verdict {
        let k = if self.keys.contains_key(key) || self.keys.len() < MAX_KEYS { key } else { OTHER };
        let e = self
            .keys
            .entry(k.to_owned())
            .or_insert(Entry { seen: 0, suppressed: 0, window_start: now });
        e.seen += 1;
        if e.seen <= BURST as u64 {
            e.window_start = now;
            return Verdict::Show;
        }
        let elapsed = now.saturating_duration_since(e.window_start);
        if elapsed >= WINDOW {
            let v = Verdict::Summary { suppressed: e.suppressed, secs: elapsed.as_secs() };
            e.suppressed = 0;
            e.window_start = now;
            return v;
        }
        e.suppressed += 1;
        Verdict::Suppress
    }
}

static LIMITER: Mutex<Option<Limiter>> = Mutex::new(None);
/// Extra context appended to "GStreamer" lines (the share step, capture.rs); None = nothing.
static TAG: Mutex<Option<fn() -> &'static str>> = Mutex::new(None);
/// Messages the installed handler received / lines it printed (process totals; the real-path test reads them).
static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PRINTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// (messages received, lines printed) by the installed handler so far.
pub fn counts() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (SEEN.load(Relaxed), PRINTED.load(Relaxed))
}

pub fn set_tag(f: fn() -> &'static str) {
    *TAG.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
}

/// The line written for one message (None = suppressed).
pub fn render(domain: &str, critical: bool, msg: &str, now: Instant) -> Option<String> {
    let verdict = {
        let mut g = LIMITER.lock().unwrap_or_else(|e| e.into_inner());
        g.get_or_insert_with(Limiter::new).admit(&key_of(domain, msg), now)
    };
    let what = if critical { "critical" } else { "warning" };
    let tag = if domain == "GStreamer" {
        TAG.lock().unwrap_or_else(|e| e.into_inner()).map(|f| format!(" (share step: {})", f())).unwrap_or_default()
    } else {
        String::new()
    };
    let dom = if domain.is_empty() { "-" } else { domain };
    match verdict {
        Verdict::Show => Some(format!("[gst-{what}] {dom}: {msg}{tag}")),
        Verdict::Summary { suppressed, secs } => Some(format!(
            "[gst-{what}] {dom}: {msg}{tag} ({suppressed} more like this in the last {secs} s, limited)"
        )),
        Verdict::Suppress => None,
    }
}

/// Once per process: route the domains' CRITICAL and WARNING messages through the limiter.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        use gstreamer::glib;
        let levels = glib::LogLevels::LEVEL_CRITICAL | glib::LogLevels::LEVEL_WARNING;
        let handler = |domain: Option<&str>, level: glib::LogLevel, msg: &str| {
            let critical = matches!(level, glib::LogLevel::Critical);
            SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(line) = render(domain.unwrap_or(""), critical, msg, Instant::now()) {
                PRINTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                eprintln!("{line}");
            }
        };
        for d in DOMAINS {
            glib::log_set_handler(Some(d), levels, false, false, handler);
        }
        glib::log_set_handler(None, levels, false, false, handler);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_frame_assertion_is_limited() {
        // 9 hours of one assertion at 30 fps: BURST full lines + one summary a minute, not 972,000 lines
        let mut l = Limiter::new();
        let t0 = Instant::now();
        let k = key_of("GStreamer-Video", "gst_video_center_rect: assertion 'dst->h != 0' failed");
        let mut shown = 0u64;
        let mut summarized = 0u64;
        let frames = 9 * 3600 * 30u64;
        for f in 0..frames {
            match l.admit(&k, t0 + Duration::from_millis(f * 1000 / 30)) {
                Verdict::Show => shown += 1,
                Verdict::Summary { suppressed, .. } => {
                    shown += 1;
                    summarized += suppressed;
                }
                Verdict::Suppress => {}
            }
        }
        assert!(shown <= BURST as u64 + 9 * 60 + 1, "{shown} lines");
        assert!(shown <= 600, "an absolute bound too, so raising BURST is caught: {shown} lines");
        assert!(summarized + shown >= frames - 60 * 30, "the summaries account for the suppressed lines");
    }

    #[test]
    fn distinct_messages_each_get_their_burst() {
        let mut l = Limiter::new();
        let t = Instant::now();
        for _ in 0..BURST {
            assert_eq!(l.admit(&key_of("GStreamer", "a failed"), t), Verdict::Show);
            assert_eq!(l.admit(&key_of("GStreamer", "b failed"), t), Verdict::Show);
        }
        assert_eq!(l.admit(&key_of("GStreamer", "a failed"), t), Verdict::Suppress);
        assert_eq!(l.admit(&key_of("GStreamer-GL", "a failed"), t), Verdict::Show, "the domain is part of the key");
    }

    #[test]
    fn digits_do_not_make_a_message_new() {
        assert_eq!(key_of("GLib-GObject", "instance 0x55d1 has no handler 12"), key_of("GLib-GObject", "instance 0x7f22 has no handler 9"));
        assert_ne!(key_of("GLib", "x"), key_of("GLib", "y"));
        assert_ne!(key_of("GLib", "box failed"), key_of("GLib", "fox failed"), "words with hex letters stay words");
    }

    #[test]
    fn summary_reports_the_count_and_resets() {
        let mut l = Limiter::new();
        let t0 = Instant::now();
        let k = "k";
        for _ in 0..BURST {
            l.admit(k, t0);
        }
        for i in 1..=10 {
            assert_eq!(l.admit(k, t0 + Duration::from_secs(i)), Verdict::Suppress);
        }
        assert_eq!(l.admit(k, t0 + WINDOW + Duration::from_secs(1)), Verdict::Summary { suppressed: 10, secs: 61 });
        assert_eq!(l.admit(k, t0 + WINDOW + Duration::from_secs(2)), Verdict::Suppress);
    }

    #[test]
    fn the_real_assertion_through_the_installed_handler() {
        // claim C's own line, raised by GStreamer itself: gst_video_center_rect() with a zero-height destination
        gstreamer::init().unwrap();
        install();
        let (seen0, printed0) = counts();
        let src = gstreamer_video::ffi::GstVideoRectangle { x: 0, y: 0, w: 1920, h: 1080 };
        let dst = gstreamer_video::ffi::GstVideoRectangle { x: 0, y: 0, w: 640, h: 0 };
        let mut out = gstreamer_video::ffi::GstVideoRectangle { x: 0, y: 0, w: 0, h: 0 };
        let n = 5000u64;
        for _ in 0..n {
            // the by-value wrapper (always in the bindings) forwards to gst_video_center_rect() since GStreamer 1.20
            unsafe { gstreamer_video::ffi::gst_video_sink_center_rect(src, dst, &mut out, gstreamer::glib::ffi::GTRUE) };
        }
        let (seen, printed) = counts();
        assert!(seen - seen0 >= n, "the handler saw the criticals ({} of {n})", seen - seen0);
        assert!(printed - printed0 <= BURST as u64 + 1, "{} lines printed for {n} identical criticals", printed - printed0);
    }

    #[test]
    fn memory_is_bounded() {
        let mut l = Limiter::new();
        let t = Instant::now();
        for i in 0..(MAX_KEYS * 3) {
            // letters only (digit runs fold into one key): i written in base 26
            let (mut n, mut name) = (i, String::new());
            loop {
                name.push(char::from(b'a' + (n % 26) as u8));
                n /= 26;
                if n == 0 {
                    break;
                }
            }
            l.admit(&key_of("GStreamer", &name), t);
        }
        assert!(l.tracked() <= MAX_KEYS + 1, "{}", l.tracked());
    }
}
