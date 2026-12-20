//! 12.3.2 (Flatpak memory): cap glibc's malloc arenas on Linux.
//!
//! In a long call the Linux app's threads (decoders, GStreamer, GL) allocate and free from glibc's per-thread arenas. On
//! the Flatpak runtime (glibc 2.42, freedesktop 25.08) the memory those threads free stayed in their arenas instead of being
//! reused: in a 30-cycle soak the in-use heap stayed ~600 MB while the process grew by ~30 MB per cycle in ~64 MB arena
//! regions (the 12.3.2 release soaks). Fewer arenas = the freed memory is reused. Arenas made before the cap are never
//! removed (the cap only stops new ones), and glibc fixes its limit for good once it has made more than its test number
//! of arenas, so this runs first thing in `main`, before any thread exists.
//! A person's own valid MALLOC_ARENA_MAX (or glibc.malloc.arena_max tunable), a number of 1 or more, wins: then nothing is
//! changed. An empty, zero or unreadable value is one glibc ignores, so it does not count.
#![cfg_attr(not(all(target_os = "linux", target_env = "gnu")), allow(dead_code))]

#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" {
    // glibc <malloc.h>; declared here so the file also builds where it is included without the libc crate (the test)
    fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
}
/// glibc <malloc.h>: `#define M_ARENA_MAX -8`
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const M_ARENA_MAX: std::ffi::c_int = -8;

/// The arena limit (main arena included); the value comes from the 12.3.2 Flatpak soaks with MALLOC_ARENA_MAX set.
pub const ARENA_MAX: i32 = 4;

/// What `cap()` did, for the [mem] boot line.
#[derive(Debug, PartialEq, Eq)]
pub enum Capped {
    /// mallopt(M_ARENA_MAX) accepted the limit
    Set(i32),
    /// the environment already sets the limit (MALLOC_ARENA_MAX or the glibc tunable): left alone
    LeftToEnv,
    /// mallopt returned 0 (glibc's M_ARENA_MAX always returns 1; kept so a future allocator that refuses is said)
    Refused,
}

/// A limit value glibc takes: a whole number of 1 or more (it ignores empty, 0 and unreadable values).
fn valid_limit(v: &str) -> bool {
    v.trim().parse::<u64>().is_ok_and(|n| n >= 1)
}

/// Whether the environment already sets glibc's arena limit (to a value glibc takes).
pub fn env_sets_limit(arena_max: Option<&std::ffi::OsStr>, tunables: Option<&std::ffi::OsStr>) -> bool {
    arena_max.is_some_and(|v| valid_limit(&v.to_string_lossy()))
        || tunables.is_some_and(|t| {
            t.to_string_lossy()
                .split(':')
                .filter_map(|kv| kv.split_once('='))
                .any(|(k, v)| k.trim() == "glibc.malloc.arena_max" && valid_limit(v))
        })
}

/// Cap the arenas (Linux + glibc only). Call before any thread is started.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn cap() -> Capped {
    if env_sets_limit(std::env::var_os("MALLOC_ARENA_MAX").as_deref(), std::env::var_os("GLIBC_TUNABLES").as_deref()) {
        return Capped::LeftToEnv;
    }
    // SAFETY: mallopt takes two ints and only changes the allocator's parameters; called before any other thread exists.
    if unsafe { mallopt(M_ARENA_MAX, ARENA_MAX) } == 1 {
        Capped::Set(ARENA_MAX)
    } else {
        Capped::Refused
    }
}

/// The boot line: says what was done (and that the setting is in effect) so a log shows it.
pub fn boot_line(c: &Capped) -> String {
    match c {
        Capped::Set(n) => format!("[mem] malloc arenas capped at {n}"),
        Capped::LeftToEnv => "[mem] malloc arena limit left to the environment".to_string(),
        Capped::Refused => "[mem] malloc arena cap refused by the allocator".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn a_limit_from_the_environment_wins() {
        assert!(env_sets_limit(Some(OsStr::new("4")), None));
        assert!(env_sets_limit(None, Some(OsStr::new("glibc.malloc.arena_max=8:glibc.malloc.trim_threshold=1"))));
        assert!(env_sets_limit(None, Some(OsStr::new("glibc.malloc.trim_threshold=1:glibc.malloc.arena_max=1"))));
        assert!(!env_sets_limit(None, Some(OsStr::new("glibc.malloc.trim_threshold=1"))));
        assert!(!env_sets_limit(None, None));
    }

    /// Values glibc ignores (so the default limit would apply) do not switch the cap off.
    #[test]
    fn a_value_glibc_ignores_does_not_count() {
        for v in ["", " ", "0", "-1", "two", "4x"] {
            assert!(!env_sets_limit(Some(OsStr::new(v)), None), "MALLOC_ARENA_MAX={v:?}");
            assert!(!env_sets_limit(None, Some(OsStr::new(&format!("glibc.malloc.arena_max={v}")))), "tunable {v:?}");
        }
        assert!(!env_sets_limit(None, Some(OsStr::new("glibc.malloc.arena_max"))));
    }

    #[test]
    fn the_boot_line_names_what_was_done() {
        assert_eq!(boot_line(&Capped::Set(2)), "[mem] malloc arenas capped at 2");
        assert!(boot_line(&Capped::LeftToEnv).contains("left to the environment"));
    }

    /// The call sits first in main, before anything can start a thread.
    #[test]
    fn main_caps_first() {
        let src = include_str!("main.rs");
        let body = &src[src.find("fn main() {").expect("main")..];
        let first = body.lines().nth(1).unwrap_or("").trim();
        assert!(first.starts_with("let malloc_capped = malloc_cap::start();"), "first line of main: {first}");
    }
}

/// `main`'s first call: cap on Linux+glibc, nothing elsewhere (Windows/macOS have no glibc arenas).
pub fn start() -> Option<Capped> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        Some(cap())
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        None
    }
}
