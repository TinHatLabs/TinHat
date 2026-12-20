//! desk-leaks step 4: a per-stream thread cap for libwebrtc's dav1d AV1 decoder.
//!
//! libwebrtc's dav1d (the Tin Hat frame-parallel build, dav1d_decoder.cc:138-154) starts `n_threads =
//! hardware_concurrency` per remote AV1 stream with 3 frames in flight: 32 threads per stream on a 32-core desktop.
//! Measured (builder, 24 cores, dav1d 1.5.4, frame delay 3): throughput stops growing at 4-8 threads. A hardware-encoded
//! 2880x1792 clip decodes at 283 fps with 4, 304 with 8 and 302 with 24 threads, and a 3936x1648 one at 210 / 200 / 201.
//! CPU time at 60 fps is 3-8 % lower with 8 than with 24. So [`CAP`] threads per stream, set through the switch the
//! decoder already reads (`TINHAT_DAV1D_THREADS`, dav1d_decoder.cc:140-143) at startup, before any thread exists.
//! A value the user set is left alone.

/// Threads per AV1 stream at most.
pub const CAP: usize = 8;
/// The environment switch libwebrtc's dav1d reads in `Configure`.
pub const ENV: &str = "TINHAT_DAV1D_THREADS";

/// The thread count for a machine with `cores` cores.
pub fn threads_for(cores: usize) -> usize {
    cores.clamp(1, CAP)
}

/// What to set [`ENV`] to, or `None` when it already holds a value (the user's choice wins).
pub fn env_value(existing: Option<&str>, cores: usize) -> Option<String> {
    match existing {
        Some(v) if !v.trim().is_empty() => None,
        _ => Some(threads_for(cores).to_string()),
    }
}

/// Apply the cap. Call once at the top of `main`, while the process has one thread (setenv is not thread-safe).
/// Linux and macOS only: on Windows the decoder's `getenv` reads the C runtime's own copy of the environment, which
/// Rust's `set_var` (SetEnvironmentVariableW) does not update, so the cap there needs the decoder itself (owed).
#[cfg(not(windows))]
pub fn apply() {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let existing = std::env::var(ENV).ok();
    match env_value(existing.as_deref(), cores) {
        Some(v) => {
            std::env::set_var(ENV, &v);
            eprintln!("[dav1d] AV1 decode: {v} threads per stream ({cores} cores, cap {CAP})");
        }
        None => eprintln!("[dav1d] AV1 decode: {ENV}={} (set outside the app)", existing.unwrap_or_default()),
    }
}

/// Windows: not applied (see the Unix `apply`); the decoder keeps one thread per core there.
#[cfg(windows)]
pub fn apply() {
    eprintln!("[dav1d] AV1 decode: the app sets no cap on Windows (the decoder uses one thread per core, or TINHAT_DAV1D_THREADS if set outside the app)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_machines_get_the_cap_small_ones_their_cores() {
        assert_eq!(threads_for(32), CAP);
        assert_eq!(threads_for(24), CAP);
        assert_eq!(threads_for(8), 8);
        assert_eq!(threads_for(4), 4);
        assert_eq!(threads_for(0), 1);
        assert!(CAP <= 8, "the measurement found no gain above 8 threads per stream; raising the cap needs new numbers");
    }

    #[test]
    fn the_users_value_wins() {
        assert_eq!(env_value(Some("2"), 32), None);
        assert_eq!(env_value(Some("32"), 32), None);
        assert_eq!(env_value(None, 32), Some("8".to_string()));
        assert_eq!(env_value(Some(""), 32), Some("8".to_string()));
        assert_eq!(env_value(Some("  "), 6), Some("6".to_string()));
    }
}
