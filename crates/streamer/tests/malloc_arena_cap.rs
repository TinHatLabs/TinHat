//! 12.3.2: the malloc arena cap is in effect (Linux + glibc). Its own process with no test harness (harness = false), so
//! nothing has started a thread before the cap, as in the app's main (this proves glibc honours the cap; the app's own
//! boot line and the soaks' arena counts show it in the app). Many threads then allocate at once and
//! glibc's own malloc_info must list no more arenas than the cap. Planted control: TINHAT_ARENA_TEST_NO_CAP=1 skips the
//! cap, and the same check must then FAIL (each of the 24 threads' first allocation makes an arena of its own).
#![allow(dead_code)]
#[path = "../../app/src/malloc_cap.rs"]
mod malloc_cap;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" {
    fn fopen(path: *const std::ffi::c_char, mode: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    fn fclose(f: *mut std::ffi::c_void) -> std::ffi::c_int;
    fn malloc_info(options: std::ffi::c_int, f: *mut std::ffi::c_void) -> std::ffi::c_int;
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn arenas() -> usize {
    // a fresh file of ours: "x" = O_EXCL (never follows or reuses a planted name); removed before any check
    let path = std::env::temp_dir().join(format!("tinhat-malloc-info-{}-{:x}.xml", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
    // SAFETY: a FILE* we open, hand to malloc_info and close; the path is ours.
    let rc = unsafe {
        let f = fopen(c.as_ptr(), c"wx".as_ptr());
        assert!(!f.is_null(), "fopen {}", path.display());
        let rc = malloc_info(0, f);
        fclose(f);
        rc
    };
    let xml = std::fs::read_to_string(&path);
    let _ = std::fs::remove_file(&path);
    assert_eq!(rc, 0, "malloc_info");
    xml.unwrap().matches("<heap nr=").count()
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn main() {
    let plant = std::env::var_os("TINHAT_ARENA_TEST_NO_CAP").is_some();
    if !plant {
        let c = malloc_cap::cap();
        assert_eq!(c, malloc_cap::Capped::Set(malloc_cap::ARENA_MAX), "the cap (MALLOC_ARENA_MAX/GLIBC_TUNABLES set in this test's environment?)");
    }
    let n = 24;
    let go = std::sync::Arc::new(std::sync::Barrier::new(n + 1));
    let done = std::sync::Arc::new(std::sync::Barrier::new(n + 1));
    let hs: Vec<_> = (0..n)
        .map(|i| {
            let (go, done) = (go.clone(), done.clone());
            std::thread::spawn(move || {
                go.wait(); // all threads allocate at the same moment: each wants an arena of its own
                let held: Vec<Vec<u8>> = (0..64).map(|k| vec![(i + k) as u8; 32 * 1024]).collect();
                std::hint::black_box(&held); // the allocations really happen (not optimised away)
                done.wait(); // held while main counts
                done.wait();
                held.len()
            })
        })
        .collect();
    go.wait();
    done.wait();
    let count = arenas();
    done.wait();
    for h in hs {
        h.join().unwrap();
    }
    let cap = malloc_cap::ARENA_MAX as usize;
    println!("malloc_arena_cap: {count} arenas with {n} threads allocating at once (cap {cap}{})", if plant { ", PLANTED: cap skipped" } else { "" });
    assert!(count <= cap, "{count} arenas with the cap at {cap}");
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn main() {}
