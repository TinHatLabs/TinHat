//! E2EE screen-share publish via the LiveKit Rust SDK.
//!
//! This is the real, peer-visible path (the gst `livekitwebrtcsink` path publishes
//! an UNencrypted track, which Element Call flags "no encryption" and peers can't
//! decode in an E2EE room). Here libwebrtc's NVENC factory does the hardware H.264
//! encode AND its FrameCryptor does per-participant AES-GCM E2EE that byte-matches
//! Element Call — keyed by HKDF(our key, salt="LKFrameEncryptionKey").
//!
//! Capture stays in GStreamer: `pipewiresrc` (KDE portal fd) -> I420 -> appsink,
//! and each raw frame is handed to a `NativeVideoSource` which libwebrtc encodes +
//! encrypts. The 16-byte media key is set here AND broadcast over Matrix
//! (`io.element.call.encryption_keys`, see crates/app/src/e2ee_keys.rs) so peers
//! install it and decode our stream.

use anyhow::{Context, Result};
use gstreamer as gst;
use gstreamer::prelude::*;

use livekit::e2ee::key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::{TrackPublishOptions, VideoCodec, VideoEncoderBackend};
use livekit::track::{LocalTrack, LocalVideoTrack, TrackSource};
use livekit::webrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::id::ParticipantIdentity;
use livekit::{Room, RoomOptions};

use crate::capture::ScreenCast;

// H.264 (incl. NVENC) maxes at 4096 per dimension; ultrawide/4K screens exceed it,
// which silently produces no encoded media (blank tile). We scale the source DOWN
// PRESERVING ASPECT (no more squishing an ultrawide into 16:9) — see fit_even.

// ---- Screen-share quality: a resolution preset (box), fps, and bitrate the user picks.
// The preset's short side is the line count the source is scaled to, preserving aspect,
// so the published frame matches the monitor's real shape (an ultrawide stays ultrawide
// AND keeps the preset's lines).
/// Which encoder the screen-share publishes with. The two viable choices on this
/// stack (libwebrtc's NVENC factory only does H.264/H.265, and browsers can only
/// *decode* H.264 of those over WebRTC):
///   * `NvencH264`  — hardware H.264 on the GPU's NVENC ASIC. ~zero CPU, ideal while
///     gaming (NVENC is a separate block from the shaders) and great for motion.
///   * `SoftwareVp9` — libvpx VP9 on the CPU. Sharpest for static text/documents;
///     trivially cheap on a 9950X3D2. No GPU use.
/// NOTE: VP9/AV1 have NO hardware encoder anywhere (no GPU has a VP9 encode block),
/// so "VP9 on the GPU" is impossible — that's why selecting VP9 idles the NVENC ASIC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareEncoder {
    NvencH264,
    SoftwareVp9,
    /// Pin H.264 even when AV1 is available (compat escape hatch).
    ForceH264,
}
impl ShareEncoder {
    pub fn from_code(c: i32) -> Self {
        match c { 1 => Self::SoftwareVp9, 2 => Self::ForceH264, _ => Self::NvencH264 }
    }
    pub fn code(self) -> i32 {
        match self { Self::NvencH264 => 0, Self::SoftwareVp9 => 1, Self::ForceH264 => 2 }
    }
    fn as_tag(self) -> &'static str {
        match self { Self::NvencH264 => "nvenc", Self::SoftwareVp9 => "vp9", Self::ForceH264 => "h264" }
    }
    fn from_tag(s: &str) -> Option<Self> {
        match s {
            "nvenc" => Some(Self::NvencH264),
            "vp9" => Some(Self::SoftwareVp9),
            "h264" => Some(Self::ForceH264),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShareQuality {
    pub max_w: u32,
    pub max_h: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub encoder: ShareEncoder,
}
impl Default for ShareQuality {
    fn default() -> Self {
        // "Game High": 1080p, 30fps, 12 Mbps over hardware NVENC. Aspect-preserving +
        // ÷16-aligned (a 21:9 ultrawide publishes 2560x1072). Safe default; higher/lower
        // presets are user-selectable.
        Self { max_w: 1920, max_h: 1080, fps: 30, bitrate_kbps: 12_000, encoder: ShareEncoder::NvencH264 }
    }
}

fn share_quality_path() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("tinhat/share-quality")
}
fn load_share_quality() -> ShareQuality {
    let d = ShareQuality::default();
    let Ok(s) = std::fs::read_to_string(share_quality_path()) else { return d };
    // Format: "W H FPS KBPS [encoder-tag]". The 5th token is optional so files written
    // before the encoder choice existed still load (defaulting to NVENC).
    let toks: Vec<&str> = s.split_whitespace().collect();
    let n: Vec<u32> = toks.iter().take(4).filter_map(|x| x.parse().ok()).collect();
    // `0 0` = Auto (fit connection): the resolution rung is chosen at runtime from the
    // MEASURED granted bitrate (see auto_rung machinery below).
    let auto_ok = n.len() == 4 && n[0] == 0 && n[1] == 0 && n[2] > 0;
    if n.len() == 4 && ((n[0] > 0 && n[1] > 0 && n[2] > 0) || auto_ok) {
        let encoder = toks.get(4).and_then(|t| ShareEncoder::from_tag(t)).unwrap_or(d.encoder);
        ShareQuality { max_w: n[0], max_h: n[1], fps: n[2], bitrate_kbps: n[3], encoder }
    } else {
        d
    }
}
fn save_share_quality(q: &ShareQuality) {
    let p = share_quality_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(
        &p,
        format!("{} {} {} {} {}", q.max_w, q.max_h, q.fps, q.bitrate_kbps, q.encoder.as_tag()),
    );
}
fn quality_cell() -> &'static std::sync::Mutex<ShareQuality> {
    static Q: std::sync::OnceLock<std::sync::Mutex<ShareQuality>> = std::sync::OnceLock::new();
    Q.get_or_init(|| std::sync::Mutex::new(load_share_quality()))
}
/// The current screen-share quality (resolution cap / fps / bitrate).
pub fn share_quality() -> ShareQuality {
    *quality_cell().lock().unwrap()
}
/// Set + persist the resolution/fps/bitrate (takes effect on the next share). The
/// encoder choice is preserved — change it separately via [`set_share_encoder`] so the
/// resolution presets and the encoder toggle don't clobber each other.
pub fn set_share_quality(max_w: u32, max_h: u32, fps: u32, bitrate_kbps: u32) {
    let mut q = share_quality();
    if max_w == 0 || max_h == 0 {
        // Auto (fit connection). Start optimistic at the 1080p rung — the stats
        // governor walks it to whatever the connection actually sustains.
        q.max_w = 0;
        q.max_h = 0;
        set_auto_rung(AUTO_RUNGS[2]);
    } else {
        q.max_w = max_w.clamp(2, 4096);
        q.max_h = max_h.clamp(2, 4096);
    }
    q.fps = fps.clamp(1, 120);
    q.bitrate_kbps = bitrate_kbps.max(500);
    *quality_cell().lock().unwrap() = q;
    save_share_quality(&q);
}

// ── Auto resolution (fit connection) ─────────────────────────────────────────
// Field finding (a 0.3.1 log + a game screenshot): the encoder config was
// perfect, but libwebrtc's bandwidth estimator GRANTED 6.1 Mbps of a requested 12–27
// (the user's uplink ceiling, shared with the camera) — and a fixed 1080p60..4K60 game share
// at 6 Mbps H.264 is wall-to-wall macroblock mush at full smoothness. No encoder
// setting beats that arithmetic; the fix is spending the granted bits on a pixel count
// they can actually feed. `Auto` publishes a rung and lets the publisher stats task
// walk it: absolute downshift when the grant sits below the rung's floor, one-rung
// upgrade probe when the grant SATURATES our own cap (BWE can never report more than
// we ask for, so "pinned at cap" is the only upgrade signal that exists).
/// (w, h, base_kbps at the Great tier, floor_kbps to sustain the rung)
pub const AUTO_RUNGS: &[(u32, u32, u32, u32)] = &[
    (3840, 2160, 24_000, 16_000),
    (2560, 1440, 15_000, 9_000),
    (1920, 1080, 9_000, 4_500),
    (1280, 720, 5_000, 2_200),
    (960, 540, 2_800, 0),
];

fn auto_rung_cell() -> &'static std::sync::Mutex<(u32, u32, u32, u32)> {
    static R: std::sync::OnceLock<std::sync::Mutex<(u32, u32, u32, u32)>> =
        std::sync::OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(AUTO_RUNGS[2]))
}
/// Is the share resolution in Auto mode? (persisted quality box = 0x0)
pub fn share_auto_res() -> bool {
    let q = share_quality();
    q.max_w == 0 || q.max_h == 0
}
pub fn auto_rung() -> (u32, u32, u32, u32) {
    *auto_rung_cell().lock().unwrap()
}
pub fn set_auto_rung(r: (u32, u32, u32, u32)) {
    *auto_rung_cell().lock().unwrap() = r;
}
/// The user's bandwidth-tier multiplier (Good/Great/Best pick kbps = 12000 × factor
/// for the Auto entry) — applied to every rung's base so Auto respects the tier.
fn auto_factor() -> f64 {
    (share_quality().bitrate_kbps as f64 / 12_000.0).clamp(0.3, 3.0)
}
/// Auto governor inputs: (current rung, its scaled cap kbps, its scaled floor kbps).
pub fn auto_state() -> ((u32, u32, u32, u32), u32, u32) {
    let r = auto_rung();
    let f = auto_factor();
    (r, (r.2 as f64 * f) as u32, (r.3 as f64 * f) as u32)
}
/// Largest rung whose (scaled) floor the measured grant sustains.
pub fn auto_rung_for_kbps(measured: u32) -> (u32, u32, u32, u32) {
    let f = auto_factor();
    for r in AUTO_RUNGS {
        if measured as f64 >= r.3 as f64 * f {
            return *r;
        }
    }
    *AUTO_RUNGS.last().unwrap()
}
/// One rung sharper than `cur`, if any (upgrade probe).
pub fn auto_rung_above(cur: (u32, u32, u32, u32)) -> Option<(u32, u32, u32, u32)> {
    AUTO_RUNGS.iter().position(|r| *r == cur).and_then(|i| i.checked_sub(1)).map(|i| AUTO_RUNGS[i])
}
/// Set + persist just the encoder (0 = NVENC H.264, 1 = software VP9). Takes effect on
/// the next share.
pub fn set_share_encoder(code: i32) {
    let mut q = share_quality();
    q.encoder = ShareEncoder::from_code(code);
    *quality_cell().lock().unwrap() = q;
    save_share_quality(&q);
}
// ── Share encoder effort (12.2.2) ────────────────────────────────────────────
// The GPU (NVENC) share encoders run a quality config (P5, two passes, spatial + temporal AQ) that costs a GPU-bound
// game more than a light one (12.2.2: P1, one pass, no AQ): -3.5 % vs -2.0 % next to a GPU-bound benchmark (RTX PRO 6000,
// AV1 2560x1072@60, 2026-11-25). 12.2.3: light = P5, one pass, no AQ (the same game cost as P1 in the lab, and on a
// moving game clip VMAF within 0.2 of the quality config at 6/12 Mbit/s where P1 lost 0.75-1.1; lane win-share-1223
// VMAF.md). The light one gives up a little picture quality at the same bitrate, so it is the user's
// choice (Settings -> Calls -> GPU encoder effort, and the share quality menu), never a silent change. Quality stays
// the default. Screen shares only: the encoders apply it to kScreensharing streams (vendor/webrtc-sys
// src/tinhat_knobs.cpp), a camera never gets it. VP9 (software) ignores it.

extern "C" {
    // vendor/webrtc-sys/src/tinhat_knobs.cpp (always compiled into webrtc-sys)
    fn tinhat_set_share_encoder_effort(effort: i32);
    fn tinhat_share_encoder_effort() -> i32;
    // 12.2.3: the NVENC preset / two-pass / AQ per effort (the table the AV1 and H.264 share encoders read)
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_share_effort_config(effort: i32, preset: *mut i32, two_pass: *mut i32, aq: *mut i32);
    // 12.2.3 (win-share-1223): the NVENC input mode policy (0 = CUDA session, 1 = D3D11 session on Windows; pin -1 =
    // the default) and the pin a test build's A/B switch sets (apply_ab_switches)
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_nvenc_input_mode_for(windows: i32, pin: i32) -> i32;
    #[cfg_attr(not(tinhat_env_selftests), allow(dead_code))]
    fn tinhat_pin_nvenc_input_mode(mode: i32);
    // 12.2.3 (item G): the NVENC session the saved Settings choice asks for (-1 = the default, 0 = CUDA session for
    // Screen capture → Compatible on Windows); a test build's pin wins over it
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    fn tinhat_set_nvenc_input_choice(mode: i32);
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_nvenc_input_choice() -> i32;
    // 12.2.3: Windows ICE-TCP listens (1) or not (0, the default); set only by a test build's A/B switch
    #[cfg_attr(not(tinhat_env_selftests), allow(dead_code))]
    fn tinhat_set_ice_tcp_listen(on: i32);
    // 12.2.4: the H.264 IDR slice-type normaliser (on by default; off only by a test build's switch,
    // the lab's planted regression) and its picture-level entry for the unit tests
    #[cfg_attr(not(tinhat_env_selftests), allow(dead_code))]
    fn tinhat_set_h264_norm(on: i32);
    // 12.2.4 commit 2: the key-picture flag of IDRs (on by default; off only by a test build's switch = the plant)
    #[cfg_attr(not(tinhat_env_selftests), allow(dead_code))]
    fn tinhat_set_h264_keyflag(on: i32);
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_h264_keyflag_enabled() -> i32;
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_h264_norm_enabled() -> i32;
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_h264_norm_frame(input: *const u8, n: usize, out: *mut u8, cap: usize, out_len: *mut usize) -> i32;
    // the knobs as set, for the handoff test (ab_switches_reach_webrtc_sys)
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_nvenc_input_pin() -> i32;
    #[cfg_attr(not(all(test, windows)), allow(dead_code))]
    fn tinhat_nvenc_input_mode() -> i32;
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_ice_tcp_listen() -> i32;
    // 12.2.3: the D3D11 upload self-test (vendor/webrtc-sys src/nvidia/nvenc_d3d11_input.cpp; 3 = not built here);
    // plant = 1 reads the UV plane one row off (must fail)
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_nvenc_d3d11_upload_selftest(w: i32, h: i32, plant: i32) -> i32;
    // 12.2.3 (review round 2): the D3D11 input-texture ownership self-test (same file; 3 = not built here)
    #[cfg_attr(not(test), allow(dead_code))]
    fn tinhat_nvenc_d3d11_texture_owner_selftest() -> i32;
}

// ── A/B switches of the 12.2.3 Windows share work (test builds only) ───────────────────────────────────────────
// TINHAT_NVENC_MODE=cuda|d3d11 (pin the NVENC session), TINHAT_ICE_TCP_LISTEN=1 (libwebrtc's listening ICE-TCP sockets
// on Windows), TINHAT_CAPTURE_CUDA_FIRST=1 (the 12.2.2 scaler order, windows_cuda_scale_first) and
// TINHAT_CAPTURE_API=wgc (capture_windows.rs) exist only with cfg tinhat_env_selftests (build.rs: any build without
// TINHAT_RELEASE_BUILD=1, i.e. the test builds the PCs measure with). A release names none of them
// (scripts/release-binary-check.sh refuses a binary that does) and runs the defaults, each one constant: D3D11 NVENC
// (tinhat_knobs.cpp kWindowsNvencInputDefault), no listening socket, D3D11 scale first (WINDOWS_CUDA_SCALE_FIRST),
// DXGI monitor capture (share_choice.rs AUTO_MONITOR_CAPTURE_WGC). Item G: Settings → Calls → Screen capture →
// Compatible (12.2.2's CUDA scale first + CUDA NVENC session) and Capture method are the release's user choices for the
// same paths (share_choice.rs); a test build's switch wins over the saved choice. The webrtc-sys side reads no environment for these:
// the switches reach it through knobs set here, before the first PeerConnectionFactory or encoder.

/// Hands a test build's NVENC / ICE switches to webrtc-sys, once per process. Called before anything can make a
/// PeerConnectionFactory (the app's main, the call connect, the probes); later calls do nothing. A release: nothing.
pub fn apply_ab_switches() {
    #[cfg(tinhat_env_selftests)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let pin = nvenc_mode_pin(std::env::var("TINHAT_NVENC_MODE").ok().as_deref());
            if pin >= 0 {
                eprintln!("[nvenc] test-build switch TINHAT_NVENC_MODE pins the {} session", if pin == 0 { "CUDA" } else { "D3D11" });
                unsafe { tinhat_pin_nvenc_input_mode(pin) };
            }
            if std::env::var("TINHAT_ICE_TCP_LISTEN").is_ok_and(|v| v.starts_with('1')) {
                eprintln!("[ice] test-build switch TINHAT_ICE_TCP_LISTEN=1: libwebrtc's listening ICE-TCP sockets (Windows)");
                unsafe { tinhat_set_ice_tcp_listen(1) };
            }
            if std::env::var("TINHAT_TEST_H264_KEYFLAG").is_ok_and(|v| v == "0") {
                eprintln!("[h264-norm] test-build switch TINHAT_TEST_H264_KEYFLAG=0: IDRs keep the encoder's own key flag (plant)");
                unsafe { tinhat_set_h264_keyflag(0) };
            }
            if std::env::var("TINHAT_TEST_H264_NORM").is_ok_and(|v| v == "0") {
                eprintln!("[h264-norm] test-build switch TINHAT_TEST_H264_NORM=0: the H.264 key picture normaliser is OFF (plant)");
                unsafe { tinhat_set_h264_norm(0) };
            }
        });
    }
}

/// TINHAT_NVENC_MODE's value -> the pin: "cuda" = 0, "d3d11" = 1, anything else (or unset) = -1 (the default).
#[cfg(tinhat_env_selftests)]
fn nvenc_mode_pin(env: Option<&str>) -> i32 {
    match env {
        Some("cuda") => 0,
        Some("d3d11") => 1,
        _ => -1,
    }
}

/// The Windows share's scaler order default (12.2.3: D3D11 first). The one constant the lead flips if the PCs'
/// numbers say otherwise.
pub(crate) const WINDOWS_CUDA_SCALE_FIRST: bool = false;

/// CUDA scale first on Windows? The default, Settings → Calls → Screen capture → Compatible (item G: the 12.2.2 path),
/// or a test build's TINHAT_CAPTURE_CUDA_FIRST (the 12.2.2 order, an A/B aid).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_cuda_scale_first() -> bool {
    #[cfg(tinhat_env_selftests)]
    if std::env::var_os("TINHAT_CAPTURE_CUDA_FIRST").is_some() {
        eprintln!("[call] screen-share: test-build switch TINHAT_CAPTURE_CUDA_FIRST (the 12.2.2 scaler order)");
    }
    crate::share_choice::current_windows_share_path().cuda_scale_first
}

/// Item G: hands the saved Screen capture choice's NVENC session to webrtc-sys at each Windows share start, before the
/// share's encoder exists (Compatible = the CUDA session of 12.2.2; Automatic = the default). Returns the path used.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn apply_windows_share_choice() -> crate::share_choice::WinSharePath {
    let p = crate::share_choice::current_windows_share_path();
    if p.nvenc_choice == 0 {
        eprintln!("[call] screen-share: Settings → Screen capture → Compatible (the 12.2.2 path: CUDA scale first, CUDA NVENC session)");
    }
    unsafe { tinhat_set_nvenc_input_choice(p.nvenc_choice) };
    p
}

/// The share encoder effort choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareEffort {
    /// P5, LOW_LATENCY, two-pass quarter resolution, spatial + temporal AQ (12.2.1's only config).
    Quality,
    /// P5, LOW_LATENCY, one pass, no AQ (12.2.3; 12.2.2 ran P1).
    Light,
}

impl ShareEffort {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Quality => "quality",
            Self::Light => "light",
        }
    }
    pub fn from_tag(t: &str) -> Option<Self> {
        match t.trim() {
            "quality" => Some(Self::Quality),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
    /// The knob's value in tinhat_knobs.cpp.
    fn knob(self) -> i32 {
        match self {
            Self::Quality => 0,
            Self::Light => 1,
        }
    }
}

fn share_effort_path() -> std::path::PathBuf {
    share_quality_path().with_file_name("share-encoder-effort")
}

fn effort_cell() -> &'static std::sync::Mutex<ShareEffort> {
    static E: std::sync::OnceLock<std::sync::Mutex<ShareEffort>> = std::sync::OnceLock::new();
    E.get_or_init(|| {
        let e = std::fs::read_to_string(share_effort_path()).ok().and_then(|t| ShareEffort::from_tag(&t)).unwrap_or(ShareEffort::Quality);
        std::sync::Mutex::new(e)
    })
}

/// The saved share encoder effort (Quality when nothing is saved).
pub fn share_effort() -> ShareEffort {
    *effort_cell().lock().unwrap_or_else(|e| e.into_inner())
}

/// Save the share encoder effort and hand it to the encoders; a live share picks it up when it is re-published.
pub fn set_share_effort(e: ShareEffort) {
    *effort_cell().lock().unwrap_or_else(|e| e.into_inner()) = e;
    let p = share_effort_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&p, e.tag());
    sync_share_effort();
}

/// The effort for this process only, not saved (the codecprobe rig tool: PROBE_EFFORT=light|quality).
pub fn use_share_effort_unsaved(e: ShareEffort) {
    *effort_cell().lock().unwrap_or_else(|e| e.into_inner()) = e;
    sync_share_effort();
}

/// Hand the saved effort to the encoders (called before every share publish, so the encoder created for it reads the
/// saved choice); what the encoders will read.
pub fn sync_share_effort() -> ShareEffort {
    let e = share_effort();
    // SAFETY: two plain C functions on a std::atomic<int>
    unsafe { tinhat_set_share_encoder_effort(e.knob()) };
    if unsafe { tinhat_share_encoder_effort() } == ShareEffort::Light.knob() {
        ShareEffort::Light
    } else {
        ShareEffort::Quality
    }
}

/// Compact "max_w max_h fps kbps encoder-tag" label for the QML mirror.
pub fn share_quality_label() -> String {
    let q = share_quality();
    format!("{} {} {} {} {}", q.max_w, q.max_h, q.fps, q.bitrate_kbps, q.encoder.as_tag())
}

/// Video encoder backends libwebrtc offers at runtime, as debug strings (e.g.
/// `["Auto", "Software", "Nvenc"]`). `Nvenc` present ⇒ the NVENC factory compiled in
/// AND a CUDA GPU was detected (libcuda dlopen + probe succeeded).
pub fn encoder_backends() -> Vec<String> {
    VideoEncoderBackend::list_available().into_iter().map(|b| format!("{b:?}")).collect()
}
/// Is hardware H.264 (NVENC) available right now?
pub fn nvenc_available() -> bool {
    VideoEncoderBackend::list_available()
        .into_iter()
        .any(|b| matches!(b, VideoEncoderBackend::Nvenc))
}

/// Round down to a multiple of 16 (H.264 macroblock alignment).
fn align16(x: u32) -> u32 {
    (x / 16) * 16
}

/// The longest side a share is published at: H.264 (incl. NVENC) stops at 4096 per dimension, and a share must
/// stay decodable when it falls back to H.264.
pub const SHARE_MAX_DIM: u32 = 4096;

/// The share's published size for a (sw,sh) source under a preset box (max_w,max_h) — the rule Tin Hat Web shares
/// (`shareFit.ts`, vectors in testvectors/share-fit/vectors.json).
///
/// The preset's SHORT side is its line count: "1080p" (1920x1080) means 1080 lines, so the source's short side is
/// scaled to it and the long side follows the source's aspect: a 21:9 5120x2160 publishes 2560x1072 at 1080p, a 16:9
/// screen 1920x1072 as before, a portrait 1080x1920 screen 1072x1920. (The old rule fitted the source into the 16:9
/// box itself, so the width bound first on any wider screen: 1080p on 21:9 came out 1920x800, 1440p 2560x1072.)
/// Never upscaled; the long side at most [`SHARE_MAX_DIM`]. Each side rounded to the nearest pixel, then aligned down to a multiple of 16:
/// H.264 (incl. NVENC / libwebrtc) needs ÷16 dimensions — a non-aligned width (e.g. 3412) silently encodes to a
/// BLACK frame for peers even though local capture looks fine. The ≤15px aspect drift is imperceptible.
/// An unknown source (0x0) gets the box itself.
pub fn fit_even(sw: u32, sh: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if sw == 0 || sh == 0 {
        return (align16(max_w).max(16), align16(max_h).max(16));
    }
    let lines = max_w.min(max_h) as f64;
    let scale = (lines / sw.min(sh) as f64)
        .min(SHARE_MAX_DIM as f64 / sw.max(sh) as f64)
        .min(1.0);
    let w = align16((sw as f64 * scale).round() as u32).max(16);
    let h = align16((sh as f64 * scale).round() as u32).max(16);
    (w, h)
}

/// The quality BOX a capture fits the real source into — the preset's, or in Auto the current rung's. The
/// capture builders used to take `q.max_w/max_h` raw, which is 0x0 in Auto: a capture that learned its size from the
/// first frame then fitted it into 0x0 and published 16x16.
pub fn share_box(q: ShareQuality) -> (u32, u32) {
    if q.max_w == 0 || q.max_h == 0 {
        let (rung, _, _) = auto_state();
        (rung.0, rung.1)
    } else {
        (q.max_w, q.max_h)
    }
}

/// Publish (width, height, fps, bitrate_bps) for a captured source of (sw,sh) under the
/// current quality setting. Falls back to the box if the source size is unknown.
pub fn publish_target(src: Option<(u32, u32)>, q: ShareQuality) -> (u32, u32, u32, u64) {
    // Auto: the box + bitrate come from the CURRENT rung (scaled by the user's
    // bandwidth tier), not the persisted 0x0 sentinel.
    if q.max_w == 0 || q.max_h == 0 {
        let (rung, cap_kbps, _) = auto_state();
        let (sw, sh) = src.unwrap_or((rung.0, rung.1));
        let (w, h) = fit_even(sw, sh, rung.0, rung.1);
        return (w, h, q.fps, (cap_kbps as u64) * 1000);
    }
    let (sw, sh) = src.unwrap_or((q.max_w, q.max_h));
    let (w, h) = fit_even(sw, sh, q.max_w, q.max_h);
    (w, h, q.fps, (q.bitrate_kbps as u64) * 1000)
}

/// Resolve an encoder preference against the backends libwebrtc actually offers —
/// the NVENC → VAAPI → software-VP9 ladder ([`ladder_pick`]). ONE implementation, used by BOTH the real
/// share publish (call.rs) and the connection probe below; [`share_hw_encoder`] asks the same ladder for the words
/// in Settings.
pub fn resolve_encoder_ladder(
    pref: ShareEncoder,
    allow_av1: bool,
) -> (livekit::options::VideoCodec, livekit::options::VideoEncoderBackend, &'static str) {
    use livekit::options::VideoEncoderBackend;
    // a chosen VP9 asks no backend (the probes open a CUDA context and an NVENC session on an NVIDIA machine)
    if matches!(pref, ShareEncoder::SoftwareVp9) {
        return LadderPick::Vp9Chosen.publish();
    }
    // asked only for GPU best, as before
    let nvenc_av1 = matches!(pref, ShareEncoder::NvencH264) && VideoEncoderBackend::nvenc_av1_available();
    let backends: Vec<_> = if nvenc_av1 && allow_av1 { Vec::new() } else { VideoEncoderBackend::list_available().into_iter().collect() };
    let avail = HwAvail {
        nvenc: backends.iter().any(|b| matches!(b, VideoEncoderBackend::Nvenc)),
        nvenc_av1,
        vaapi: backends.iter().any(|b| matches!(b, VideoEncoderBackend::Vaapi)),
    };
    let pick = ladder_pick(pref, allow_av1, avail);
    // 0.8.20: say WHY when AV1 is not taken — a share that silently came out H.264 on the same machine that did AV1
    // two days earlier had no line in the log to explain it.
    if matches!(pref, ShareEncoder::NvencH264) && !matches!(pick, LadderPick::Av1Nvenc) {
        eprintln!(
            "[encoder] AV1 preferred but not taken: allow_av1={allow_av1} nvenc_av1_available={} -> H.264 ladder",
            avail.nvenc_av1
        );
    }
    match pick {
        LadderPick::H264Vaapi => eprintln!("[encoder] NVENC unavailable -> falling back to VAAPI"),
        LadderPick::Vp9Fallback => eprintln!("[encoder] no hardware H.264 available -> falling back to software VP9"),
        _ => {}
    }
    pick.publish()
}

/// What the encoder backends on this machine offer (the inputs of [`ladder_pick`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct HwAvail {
    pub nvenc: bool,
    pub nvenc_av1: bool,
    pub vaapi: bool,
}

/// One rung of the NVENC → VAAPI → software-VP9 ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LadderPick {
    Av1Nvenc,
    H264Nvenc,
    H264Vaapi,
    /// No hardware H.264: libvpx VP9 on the CPU (the ladder's floor).
    Vp9Fallback,
    /// VP9 on the CPU because the user chose it.
    Vp9Chosen,
}

impl LadderPick {
    /// The codec, backend and log label the share publishes with.
    pub fn publish(self) -> (livekit::options::VideoCodec, livekit::options::VideoEncoderBackend, &'static str) {
        use livekit::options::{VideoCodec, VideoEncoderBackend};
        match self {
            Self::Av1Nvenc => (VideoCodec::AV1, VideoEncoderBackend::Nvenc, "AV1/NVENC (GPU)"),
            Self::H264Nvenc => (VideoCodec::H264, VideoEncoderBackend::Nvenc, "H.264/NVENC (GPU)"),
            Self::H264Vaapi => (VideoCodec::H264, VideoEncoderBackend::Vaapi, "H.264/VAAPI (GPU)"),
            Self::Vp9Fallback => (VideoCodec::VP9, VideoEncoderBackend::Software, "VP9 (software fallback)"),
            Self::Vp9Chosen => (VideoCodec::VP9, VideoEncoderBackend::Software, "VP9 (software)"),
        }
    }
}

/// The ladder itself, pure (unit-tested; [`resolve_encoder_ladder`] = this + the machine's backends + the log lines).
///
/// The ladder exists because pinning H.264 on a machine without a hardware encoder is not a graceful degrade:
/// libwebrtc falls back to software OpenH264, which is frequently not compiled in → the track negotiates H.264 but
/// emits no frames. On a share that is a black tile; on the probe it was worse — the grant crawled and the tiny
/// number was blamed on "this computer's encoding" (the 0.8.x bandwidth misverdict).
///
/// GPU best prefers AV1: ~2x quality per megabit and no 4096-wide H.264 wall, verified available BEFORE pinning (a
/// wrong pin is a black tile, the OpenH264 lesson). Everything decodes AV1: hardware on ~2021+ devices, dav1d
/// software as the floor in every client we ship. AV1 + E2EE (the black tile) — SOLVED 2026-08-12, three stacked
/// bugs: (1) the frame cryptor encrypted the WHOLE AV1 payload and the packetizer rewrote "OBU headers" inside the
/// ciphertext (fixed in our patched libwebrtc, tinhat-av1-e2ee-v2: ciphertext rides inside one synthetic OBU_FRAME,
/// keyframes lead with an empty synthetic sequence header so the packetizer sets the N bit); (2) NvEncoder
/// IVF-wrapped every AV1 frame, so NVENC-AV1 over RTP had never delivered a decodable frame even unencrypted
/// (bUseIVFContainer now false); (3) `allow_av1` blocked E2EE sessions — that gate is gone, the caller passes true
/// unless a browser watches. `allow_av1` remains as an escape hatch. Gate before any webrtc-sys bump:
/// TINHAT_E2EE_CODEC=av1 loopback PASS + negative control MissingKey.
pub fn ladder_pick(pref: ShareEncoder, allow_av1: bool, a: HwAvail) -> LadderPick {
    let h264 = if a.nvenc {
        LadderPick::H264Nvenc
    } else if a.vaapi {
        LadderPick::H264Vaapi
    } else {
        LadderPick::Vp9Fallback
    };
    match pref {
        ShareEncoder::SoftwareVp9 => LadderPick::Vp9Chosen,
        ShareEncoder::ForceH264 => h264,
        ShareEncoder::NvencH264 if allow_av1 && a.nvenc_av1 => LadderPick::Av1Nvenc,
        ShareEncoder::NvencH264 => h264,
    }
}

/// 12.2.3 (honest encoder text): the hardware share encoder this PC has, as the ladder answers for the default
/// choice (GPU best, no browser in the call). What Settings → Calls → Encoder and the share menu name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareHwEncoder {
    NvencAv1,
    NvencH264,
    VaapiH264,
    /// No hardware encoder Tin Hat can use: shares encode with VP9 on the CPU.
    None,
}

impl ShareHwEncoder {
    /// The QML key (ShareEncoderText.qml maps it to words).
    pub fn tag(self) -> &'static str {
        match self {
            Self::NvencAv1 => "nvenc-av1",
            Self::NvencH264 => "nvenc-h264",
            Self::VaapiH264 => "vaapi-h264",
            Self::None => "none",
        }
    }
    pub fn from_tag(t: &str) -> Option<Self> {
        match t.trim() {
            "nvenc-av1" => Some(Self::NvencAv1),
            "nvenc-h264" => Some(Self::NvencH264),
            "vaapi-h264" => Some(Self::VaapiH264),
            "none" => Some(Self::None),
            _ => None,
        }
    }
    /// The ladder's answer for GPU best on a machine with these backends.
    pub fn from_avail(a: HwAvail) -> Self {
        match ladder_pick(ShareEncoder::NvencH264, true, a) {
            LadderPick::Av1Nvenc => Self::NvencAv1,
            LadderPick::H264Nvenc => Self::NvencH264,
            LadderPick::H264Vaapi => Self::VaapiH264,
            LadderPick::Vp9Fallback | LadderPick::Vp9Chosen => Self::None,
        }
    }
}

/// The hardware share encoder of this PC, probed once per run (the same backend checks a share runs: a CUDA context
/// and an NVENC session are opened and closed on an NVIDIA machine, so call it off the UI thread). Cached: the
/// answer is for the words in Settings and the share menu; every share still resolves its own ladder.
pub fn share_hw_encoder() -> ShareHwEncoder {
    static HW: std::sync::OnceLock<ShareHwEncoder> = std::sync::OnceLock::new();
    *HW.get_or_init(|| {
        use livekit::options::VideoEncoderBackend;
        let backends: Vec<_> = VideoEncoderBackend::list_available().into_iter().collect();
        let nvenc = backends.iter().any(|b| matches!(b, VideoEncoderBackend::Nvenc));
        let a = HwAvail {
            nvenc,
            nvenc_av1: nvenc && VideoEncoderBackend::nvenc_av1_available(),
            vaapi: backends.iter().any(|b| matches!(b, VideoEncoderBackend::Vaapi)),
        };
        let hw = ShareHwEncoder::from_avail(a);
        eprintln!("[encoder] this PC's hardware share encoder: {} (backends={backends:?})", hw.tag());
        hw
    })
}

/// How the app names this PC's graphics adapters for the log (Windows: DXGI, set by the app; see
/// [`gpu_description`]).
static GPU_DESCRIBER: std::sync::OnceLock<fn() -> String> = std::sync::OnceLock::new();

/// The app hands in its adapter lister (Windows; Linux reads sysfs here).
pub fn set_gpu_describer(f: fn() -> String) {
    let _ = GPU_DESCRIBER.set(f);
}

/// The graphics adapters of this PC, e.g. "AMD (amdgpu)" or "AMD Radeon(TM) 8060S Graphics [VEN_1002]", for the
/// share's encoder log. "unknown" when nothing can be read.
pub fn gpu_description() -> String {
    if let Some(f) = GPU_DESCRIBER.get() {
        let s = f();
        if !s.trim().is_empty() {
            return s;
        }
    }
    #[cfg(target_os = "linux")]
    {
        let s = linux_gpu_description(std::path::Path::new("/sys/class/drm"));
        if !s.is_empty() {
            return s;
        }
    }
    "unknown".to_string()
}

/// A PCI vendor id as a name (the three that make PC graphics), else the id itself.
pub fn gpu_vendor_name(id: u32) -> String {
    match id {
        0x10de => "NVIDIA".to_string(),
        0x1002 | 0x1022 => "AMD".to_string(),
        0x8086 => "Intel".to_string(),
        0x1414 => "Microsoft".to_string(), // Basic Render / Basic Display (no GPU driver)
        _ => format!("vendor 0x{id:04x}"),
    }
}

/// Linux: every DRM card (`<drm>/cardN`, not its connectors) as "Vendor (driver)", sorted, joined with ", ".
#[cfg(target_os = "linux")]
fn linux_gpu_description(drm: &std::path::Path) -> String {
    let Ok(dir) = std::fs::read_dir(drm) else { return String::new() };
    let mut v: Vec<String> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.strip_prefix("card")?;
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let dev = e.path().join("device");
            let vendor = std::fs::read_to_string(dev.join("vendor")).ok()?;
            let id = u32::from_str_radix(vendor.trim().trim_start_matches("0x"), 16).ok()?;
            let driver = std::fs::read_link(dev.join("driver"))
                .ok()
                .and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "no driver".to_string());
            Some(format!("{} ({driver})", gpu_vendor_name(id)))
        })
        .collect();
    v.sort();
    v.dedup();
    v.join(", ")
}

/// The first share that lands on the VP9 floor says which graphics card this PC has, next to the ladder's
/// "no hardware H.264" line (once per run).
pub fn log_gpu_on_vp9_fallback(label: &str) -> bool {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if label != LadderPick::Vp9Fallback.publish().2 || SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    eprintln!(
        "[encoder] graphics on this PC: {} -> no hardware share encoder Tin Hat can use: VP9 on the CPU",
        gpu_description()
    );
    true
}

// ── Throttle opener ─────────────────────────────────────────────────────────
/// Walk the sender's `max_bitrate` allocation up to `target_bps` in doubling
/// steps. Each CHANGE of the allocation makes libwebrtc's probe controller fire
/// an allocation probe, so the bandwidth estimate roughly doubles per step on a
/// path that can carry it — reaching tens of Mbps in seconds instead of the
/// additive ~8-10%/s crawl that had every share stuck near 6 Mbps for minutes.
///
/// Why this and not a start-bitrate seed: all of SetBitrate(start), local-SDP
/// and remote-SDP `x-google-start-bitrate` munging were tried and MEASURED to
/// do nothing on an already-connected transport (the estimate is clamped to the
/// existing delay-based limit). Allocation probes are the one mechanism GCC
/// honors mid-call — and the allocation set AT publish is itself dropped,
/// because it races the initial probe sequence (state != kProbingComplete), so
/// somebody has to change it afterwards. That somebody is this task.
///
/// Fortitude: a probe is a short padding burst; if the path can't carry a step,
/// the probe simply fails to raise the estimate and the delay-based truth
/// stands — weak links converge to the same place they do today, just without
/// the ceiling on strong ones. The walk always ENDS at `target_bps`, so the
/// steady-state allocation equals what the caller asked to publish.
pub fn spawn_throttle_opener(track: livekit::track::LocalVideoTrack, target_bps: u64) {
    tokio::spawn(async move {
        // Let the publish negotiation settle and the initial exponential probes
        // finish (their race is why the publish-time allocation was dropped).
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let Some(sender) = track.rtp_sender() else {
            eprintln!("[throttle] no RTP sender on the track — skipping");
            return;
        };
        // Doubling ladder ending exactly at target: target/16, /8, /4, /2, target
        // (floored at 4 Mbps so the first probes are worth firing).
        let mut steps: Vec<u64> = (0..4).rev().map(|s| target_bps >> (s + 1)).collect();
        steps.push(target_bps);
        let steps: Vec<u64> = steps.into_iter().filter(|b| *b >= 4_000_000).collect();
        for step in steps {
            let mut params = sender.parameters();
            if params.encodings.is_empty() {
                eprintln!("[throttle] sender has no encodings yet — stopping");
                return;
            }
            for enc in params.encodings.iter_mut() {
                enc.max_bitrate = Some(step);
            }
            match sender.set_parameters(params) {
                Ok(()) => eprintln!("[throttle] allocation -> {} kbps", step / 1000),
                Err(e) => {
                    eprintln!("[throttle] set_parameters failed: {e} — stopping");
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        }
    });
}

// ── Connection throughput probe ("open the throttle") ───────────────────────
// Joins a SCRATCH LiveKit room and publishes 20s of maximally-incompressible
// snow at PROBE_CAP_BPS, then reports what the path actually granted. Measures
// the REAL media path (UDP vs TURN relaying included) — the number that
// predicts share quality, unlike a plain TCP speedtest.

/// The probe's own bitrate ceiling. It exists only to bound the test's traffic —
/// the scratch room has no subscribers. It MUST comfortably exceed the highest real
/// share preset (Source × Unleashed ≈ 45 Mbps, Auto-4K × Unleashed ≈ 60 Mbps),
/// because a result pinned at this cap says NOTHING about the encoder or the link —
/// the verdict has to treat cap-pinned as "both have headroom", not "encoder-limited"
/// (0.8.x: a 10G-LAN user was told their 9950X3D "limits" them at the old 50M cap).
pub const PROBE_CAP_BPS: u64 = 100_000_000;

#[derive(Debug, Clone)]
pub struct ProbeReport {
    /// Highest single-sample grant (libwebrtc target_bitrate), kbps.
    pub peak_grant_kbps: u64,
    /// Mean grant over the last 5 samples (the sustained figure), kbps.
    pub tail_grant_kbps: u64,
    /// Actual bytes-on-wire send rate at the tail, kbps.
    pub send_kbps: u64,
    /// The estimator's own available_outgoing_bitrate at the tail, kbps (0 = n/a).
    pub bwe_kbps: u64,
    /// "direct UDP" | "RELAYED (TURN/<proto>)" | "unknown" — relayed paths choke
    /// bandwidth estimation regardless of line speeds; this is the tunnel verdict.
    pub path: String,
    /// Which encoder the probe actually measured (the same ladder a real share
    /// resolves), e.g. "H.264/NVENC (GPU)" or "VP9 (software fallback)". Without
    /// this in the result, an encoding verdict is unfalsifiable for the reader.
    pub encoder_label: &'static str,
    /// True if the grant was still climbing when the probe hit its time wall —
    /// the path outlasted the test, so `peak_grant_kbps` is a floor, not a
    /// ceiling, and the verdict must not name a limiter.
    pub still_rising: bool,
}

pub async fn connection_probe(url: &str, token: &str, secs: u32) -> Result<ProbeReport> {
    use livekit::options::{TrackPublishOptions, VideoEncoding};
    use livekit::track::{LocalTrack, LocalVideoTrack, TrackSource};
    use livekit::webrtc::stats::RtcStats;
    use livekit::webrtc::video_source::native::NativeVideoSource;
    use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};

    crate::ensure_init()?;
    // Pad Watch Layer 2 (Astra r3 #6 desktop twin): the test holds a lease to its end — a Watch press stops its pattern
    // and leaves its probe room at the next step; nothing is published after the press
    let lease = crate::capture_lease::take(crate::capture_lease::Kind::ConnTest, None)
        .ok_or_else(|| anyhow::anyhow!("You're watching — tap Talk first"))?;
    // Probe with the encoder a real share would resolve to under the user's CURRENT
    // preference — the point is to predict share quality, so measure the same path.
    let (codec, backend, encoder_label) =
        resolve_encoder_ladder(share_quality().encoder, true); // probe room is unencrypted
    eprintln!("[conntest] probing via {encoder_label}");
    // The seed must be in place BEFORE Room::connect. The estimator
    // initializes with the transport (the data-channel negotiation), and that
    // is the ONLY moment this libwebrtc build honors a start rate — seeding at
    // publish time was measured to be clamped to the already-running estimate.
    let seed_kbps: u32 = std::env::var("LK_PROBE_SEED_KBPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(15_000);
    std::env::set_var("LK_BWE_START_KBPS", seed_kbps.to_string());
    eprintln!("[conntest] seeding BWE at {seed_kbps} kbps (pre-connect)");
    let (room, _events) = Room::connect(url, token, RoomOptions::default())
        .await
        .map_err(|e| anyhow::anyhow!("SFU connect failed: {e}"))?;
    if !lease.valid() {
        let _ = room.close().await;
        anyhow::bail!("You're watching — the connection test stopped");
    }
    let source = NativeVideoSource::new(VideoResolution { width: 1920, height: 1080 }, true);
    let track =
        LocalVideoTrack::create_video_track("conntest", RtcVideoSource::Native(source.clone()));
    let stats_track = track.clone();
    let publish_result = room
        .local_participant()
        .publish_track(
            LocalTrack::Video(track),
            TrackPublishOptions {
                source: TrackSource::Screenshare,
                video_codec: codec,
                video_encoder: backend,
                video_encoding: Some(VideoEncoding {
                    max_bitrate: PROBE_CAP_BPS,
                    max_framerate: 60.0,
                }),
                simulcast: false,
                ..Default::default()
            },
        )
        .await;
    // Clear on a DELAY, not immediately: the livekit engine debounces publisher
    // renegotiation, so the SetLocalDescription that reads the var fires AFTER
    // publish_track resolves — an immediate remove_var raced it and the seed never
    // applied (verified: t=1 grant was the unseeded ~4.8M with an immediate clear).
    // 3s cannot mis-seed anything: within 3s of share start the estimate ≈ seed.
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        std::env::remove_var("LK_BWE_START_KBPS");
    });
    let publication = publish_result.map_err(|e| anyhow::anyhow!("probe publish failed: {e}"))?;
    if !lease.valid() {
        let _ = room.close().await;
        anyhow::bail!("You're watching — the connection test stopped");
    }
    // Open the throttle: allocation-probe the estimator up to the probe cap so
    // the plateau arrives in seconds, not at the 45s wall.
    spawn_throttle_opener(stats_track.clone(), PROBE_CAP_BPS);

    // Snow is incompressible, so the encoder genuinely produces up to the cap and
    // the bandwidth estimator has a real load to probe against.
    let desc = "videotestsrc is-live=true pattern=snow ! \
                video/x-raw,format=I420,width=1920,height=1080,framerate=60/1 ! \
                queue ! appsink name=probe max-buffers=4 drop=true sync=false";
    let pipeline = gst::parse::launch(desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("probe: not a Pipeline"))?;
    let appsink = pipeline
        .by_name("probe")
        .context("probe appsink missing")?
        .downcast::<gstreamer_app::AppSink>()
        .map_err(|_| anyhow::anyhow!("probe sink not an AppSink"))?;
    wire_appsink_to_source(&appsink, source);
    if !crate::call::leased_play(&lease, &pipeline, 6000, "probe pattern start") {
        let _ = pipeline.set_state(gst::State::Null);
        let _ = room.close().await;
        anyhow::bail!("probe pipeline start failed or revoked");
    }

    let mut peak = 0u64;
    let mut tail: Vec<u64> = Vec::new();
    let mut send_kbps = 0u64;
    let mut bwe_kbps = 0u64;
    let mut path = "unknown".to_string();
    let mut prev_bytes: Option<(u64, i64)> = None;
    // ── Run-to-plateau (second finding) ────────────────────────────────────
    // libwebrtc's congestion controller RAMPS at roughly 8-10%/s once the initial
    // probe settles (measured on a LAN with hundreds of Mbps free: 14 Mbps after
    // 15s, send == grant every second — the encoder was filling every allocation
    // and NOTHING had plateaued). A fixed-length probe therefore measures
    // ramp-rate × duration, not the path OR the encoder, and the old verdict
    // pinned that artifact on "this computer's encoding".
    //
    // `secs` becomes the MINIMUM. After it, keep going while the grant is still
    // climbing (>4% over the trailing 5s) up to a hard wall. Slow links plateau in
    // seconds — they now finish EARLIER than the old fixed 20s. If we hit the wall
    // still climbing, `still_rising` tells the verdict to say "at least this,
    // the test ran out before the path did" instead of naming a limiter.
    let max_secs = secs.max(45);
    let mut grants: Vec<u64> = Vec::new();
    let mut still_rising = false;
    let mut i = 0u32;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        if !lease.valid() {
            let _ = pipeline.set_state(gst::State::Null);
            let _ = room.close().await;
            anyhow::bail!("You're watching — the connection test stopped");
        }
        let stats = match livekit::track::Track::LocalVideo(stats_track.clone()).get_stats().await {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[conntest] get_stats failed mid-probe: {e}");
                break;
            }
        };
        let mut grant = 0u64;
        let mut nominated_local: Option<String> = None;
        let mut locals: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for s in &stats {
            match s {
                RtcStats::OutboundRtp(o) => {
                    grant = (o.outbound.target_bitrate / 1000.0) as u64;
                    let bytes = o.sent.bytes_sent;
                    let ts = o.rtc.timestamp;
                    if let Some((pb, pt)) = prev_bytes {
                        let dt = ((ts - pt) as f64 / 1_000_000.0).max(0.001);
                        send_kbps = ((bytes.saturating_sub(pb)) as f64 * 8.0 / dt / 1000.0) as u64;
                    }
                    prev_bytes = Some((bytes, ts));
                }
                RtcStats::CandidatePair(p) => {
                    if p.candidate_pair.nominated {
                        nominated_local = Some(p.candidate_pair.local_candidate_id.clone());
                        if p.candidate_pair.available_outgoing_bitrate > 0.0 {
                            bwe_kbps = (p.candidate_pair.available_outgoing_bitrate / 1000.0) as u64;
                        }
                    }
                }
                RtcStats::LocalCandidate(c) => {
                    use livekit::webrtc::stats::IceCandidateType;
                    let label = match c.local_candidate.candidate_type {
                        Some(IceCandidateType::Relay) => format!(
                            "RELAYED (TURN{})",
                            c.local_candidate
                                .relay_protocol
                                .map(|p| format!("/{p:?}"))
                                .unwrap_or_default()
                        ),
                        Some(_) => "direct UDP".to_string(),
                        None => "unknown".to_string(),
                    };
                    locals.insert(c.rtc.id.clone(), label);
                }
                _ => {}
            }
        }
        if let Some(id) = nominated_local {
            if let Some(l) = locals.get(&id) {
                path = l.clone();
            }
        }
        peak = peak.max(grant);
        grants.push(grant);
        eprintln!(
            "[conntest] t={}s grant={grant}kbps send={send_kbps}kbps bwe={bwe_kbps}kbps path={path}",
            i + 1
        );
        i += 1;
        if i >= secs {
            // Plateau check over the trailing 5 samples: still climbing >4%?
            let n = grants.len();
            let rising = n >= 5 && {
                let then = grants[n - 5].max(1);
                (grants[n - 1] as f64 / then as f64) > 1.04
            };
            if !rising {
                eprintln!("[conntest] grant plateaued after {i}s — stopping");
                break;
            }
            if i >= max_secs {
                still_rising = true;
                eprintln!(
                    "[conntest] {max_secs}s wall hit with the grant STILL climbing — \
                     the path outlasted the test"
                );
                break;
            }
        }
    }
    // Tail = the last 5 samples, wherever the loop ended.
    tail.extend(grants.iter().rev().take(5).rev());
    let _ = pipeline.set_state(gst::State::Null);
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        room.local_participant().unpublish_track(&publication.sid()),
    )
    .await;
    room.close().await.ok();
    let tail_grant_kbps = if tail.is_empty() { 0 } else { tail.iter().sum::<u64>() / tail.len() as u64 };
    Ok(ProbeReport { peak_grant_kbps: peak, tail_grant_kbps, send_kbps, bwe_kbps, path, encoder_label, still_rising })
}

/// A live E2EE publish — keep it alive for the whole share; `close()` tears it down.
pub struct E2eePublish {
    room: Room,
    pipeline: gst::Pipeline,
    screencast: Option<ScreenCast>,
    // Stop flag for the pipeline's bus-watch thread (NULL posts no EOS — see watch_pipeline_bus).
    bus_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl E2eePublish {
    /// Stop the pipeline, leave the LiveKit room, and close the portal session.
    pub async fn close(mut self) {
        self.bus_stop.store(true, std::sync::atomic::Ordering::Relaxed); // let the bus thread exit
        let _ = self.pipeline.set_state(gst::State::Null);
        self.room.close().await.ok();
        if let Some(sc) = self.screencast.take() {
            sc.close().await;
        }
    }
}

/// Build the E2EE KeyProvider that matches Element Call's deployed config: per
/// participant (not shared), HKDF derivation, salt "LKFrameEncryptionKey".
pub(crate) fn matrix_key_provider() -> KeyProvider {
    KeyProvider::new(matrix_key_provider_options())
}

/// Log self-test hook (the app's tests use it to prove no call key reaches a log): install `key` for `participant`
/// through the same native key provider a call uses, after the libwebrtc log sink is registered the way a call
/// registers it, so libwebrtc's key derivation (and anything it logs) runs exactly as in a call.
#[doc(hidden)]
pub fn install_key_for_log_selftest(participant: &str, key: &[u8]) -> bool {
    let _factory = livekit::webrtc::peer_connection_factory::PeerConnectionFactory::default();
    matrix_key_provider().set_key(&ParticipantIdentity(participant.to_owned()), 0, key.to_vec())
}

/// The options behind [`matrix_key_provider`] (split out so the unit tests can pin them).
pub(crate) fn matrix_key_provider_options() -> KeyProviderOptions {
    let mut opts = KeyProviderOptions::default(); // salt already "LKFrameEncryptionKey"
    opts.key_derivation_algorithm = KeyDerivationAlgorithm::HKDF; // EC uses HKDF (livekit default is PBKDF2)
    // element-call's index space is % 256, but libwebrtc's ParticipantKeyHandler clamps
    // the ring to MAX_KEYRING_SIZE=255 slots while decryptFrame bounds-checks against the
    // UNCLAMPED option — key_ring_size=256 let a frame with trailer index 255 read one
    // past the ring (OOB/abort). 255 turns that frame into a clean kMissingKey drop
    // instead; install_peer_key_at refuses index 255 with a log for the same reason.
    opts.key_ring_size = 255;
    // A frame that meets a cryptor which isn't enabled (just attached, or already disabled at
    // teardown while its receiver lives on) is DROPPED, never passed through: upstream's
    // default forwards it untransformed, i.e. ciphertext straight into the decoder (black
    // frames; a hardware decoder fed garbage) and, on the send side, an unencrypted frame to
    // the SFU. Missing keys were already a drop; this closes the disabled-cryptor path too.
    // The web's livekit-client worker drops in the same window (state unknown → drop).
    opts.discard_frame_when_cryptor_not_ready = true;
    opts
}

#[cfg(test)]
mod key_provider_tests {
    use super::*;

    #[test]
    fn frames_meeting_a_cryptor_that_is_not_ready_are_dropped() {
        let o = matrix_key_provider_options();
        assert!(o.discard_frame_when_cryptor_not_ready, "never pass a frame through a disabled cryptor");
        assert!(!KeyProviderOptions::default().discard_frame_when_cryptor_not_ready, "vendored default stays upstream's");
    }

    /// The EFFECTIVE native values (libwebrtc's own options, read back): the copy constructor in
    /// libwebrtc drops the discard flag, so the Rust option alone proved nothing (it was
    /// uninitialized native memory on every build up to 12.1.2); and no magic "unencrypted"
    /// trailer is installed, so nothing bypasses decryption.
    #[test]
    fn the_native_key_provider_really_discards_and_has_no_bypass_trailer() {
        let (discard, magic_len) = matrix_key_provider().effective_options();
        assert!(discard, "libwebrtc must see discard_frame_when_cryptor_not_ready = true");
        assert_eq!(magic_len, 0, "no SIF / magic trailer may be installed");
    }

    /// The native log filter in the libwebrtc log sink: below WARNING nothing reaches the app's log, and a line
    /// naming key material never does (the exact shapes of the two key-derivation lines, frame_crypto_transformer.cc).
    #[test]
    fn native_webrtc_log_lines_with_key_material_or_below_warning_are_dropped() {
        use livekit::webrtc::native::native_log_line_forwarded as fwd;
        let hkdf = "(frame_crypto_transformer.cc:349): secret [1,2,3,] len 3 slat << [76,75,] len 2\n derived_key [9,8,] len 2";
        let pbkdf2 = "(frame_crypto_transformer.cc:373): raw_key [1,2,3,] len 3 slat << [76,75,] len 2\n derived_key [9,8,] len 2";
        for warning_or_worse in [false, true] {
            assert!(!fwd(hkdf, warning_or_worse));
            assert!(!fwd(pbkdf2, warning_or_worse));
            assert!(!fwd(" derived_key [9,8,] len 2", warning_or_worse));
        }
        assert!(!fwd("(port.cc:1): Port[x]: connection created", false), "below WARNING nothing passes");
        // negative control: an ordinary warning / error still reaches the log
        assert!(fwd("(rtc_event_log.cc:1): something went wrong", true));
        assert!(fwd("(frame_crypto_transformer.cc:345): Failed to derive HkdfSha256 key from secret.", true));
    }

    /// 12.1.5 early receiver attach: receiver cryptors are keyed by the NATIVE receiver object
    /// (the receiver track id is the remote SDP's choice and may repeat). The key must be the
    /// same whichever wrapper asks (on_track's transceiver vs. the track's at TrackSubscribed)
    /// and differ between receivers.
    #[test]
    fn a_receiver_has_one_native_key_whichever_wrapper_asks() {
        use livekit::webrtc::{
            peer_connection_factory::{PeerConnectionFactory, RtcConfiguration},
            rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit},
            MediaType,
        };
        let factory = PeerConnectionFactory::default();
        let pc = factory.create_peer_connection(RtcConfiguration::default()).expect("pc");
        let init = || RtpTransceiverInit {
            direction: RtpTransceiverDirection::RecvOnly,
            stream_ids: vec![],
            send_encodings: vec![],
        };
        let a = pc.add_transceiver_for_media(MediaType::Video, init()).expect("video transceiver");
        let b = pc.add_transceiver_for_media(MediaType::Audio, init()).expect("audio transceiver");
        let ka = a.receiver().native_key();
        assert_ne!(ka, 0);
        assert_eq!(ka, a.receiver().native_key(), "same receiver, new wrapper, same key");
        let listed: Vec<usize> = pc.transceivers().iter().map(|t| t.receiver().native_key()).collect();
        assert!(listed.contains(&ka), "the PeerConnection's own transceiver list gives the same key");
        assert_ne!(ka, b.receiver().native_key(), "two receivers, two keys");
        pc.close();
    }

    /// 12.1.3 C2: an add_track answer whose sid is already one of our live tracks (or empty) is
    /// refused before the publication/cryptor maps are touched (a replaced sender cryptor would
    /// detach encryption from a track that keeps sending).
    #[test]
    fn a_colliding_add_track_answer_is_refused() {
        use livekit::participant::check_add_track_answer;
        let live = || vec!["TR_mic".to_string(), "TR_cam".to_string()];
        assert!(check_add_track_answer(live(), "TR_share").is_ok());
        assert!(check_add_track_answer(live(), "TR_mic").is_err(), "a sid already in use");
        assert!(check_add_track_answer(live(), "TR_cam").is_err(), "a sid already in use");
        assert!(check_add_track_answer(live(), "").is_err(), "an empty sid");
        assert!(check_add_track_answer(Vec::<String>::new(), "TR_first").is_ok());
    }

    /// 12.1.3 C2b: the sid check is atomic with the inserts — concurrent publishes answered with the
    /// same sid (join: mic + camera + share; reconnect: the republish) get exactly ONE reservation;
    /// a held or live sid is refused; a released reservation frees the sid; an unpublish in
    /// progress (tombstone) refuses a publish answered with its sid.
    #[test]
    fn concurrent_publishes_answered_with_one_sid_get_one_reservation() {
        use livekit::participant::SidReservations;
        use std::sync::{Arc, Barrier, Mutex};
        let res = Arc::new(SidReservations::default());
        let live: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec!["TR_mic".into()]));
        for round in 0..50 {
            let sid = format!("TR_dup{round}");
            let gate = Arc::new(Barrier::new(8));
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let (res, live, gate, sid) = (res.clone(), live.clone(), gate.clone(), sid.clone());
                    std::thread::spawn(move || {
                        gate.wait();
                        res.reserve(&sid, || live.lock().unwrap().clone()).ok().map(|g| {
                            // the publication "is inserted" while the reservation is held
                            live.lock().unwrap().push(sid.clone());
                            drop(g);
                        })
                    })
                })
                .collect(); // all 8 spawned before any join (the barrier needs them all)
            let wins: Vec<_> = handles.into_iter().map(|t| t.join().unwrap()).filter(|w| w.is_some()).collect();
            assert_eq!(wins.len(), 1, "round {round}: exactly one publish may take the sid");
        }
        // live and held sids are refused; a dropped reservation frees its sid
        assert!(res.reserve("TR_mic", || live.lock().unwrap().clone()).is_err());
        let held = res.reserve("TR_new", || Vec::<String>::new()).unwrap();
        assert!(res.reserve("TR_new", || Vec::<String>::new()).is_err(), "held by a publish in flight");
        drop(held);
        assert!(res.reserve("TR_new", || Vec::<String>::new()).is_ok(), "released");
        // an unpublish in progress holds its sid
        let tomb = res.tombstone("TR_gone");
        assert!(res.reserve("TR_gone", || Vec::<String>::new()).is_err(), "unpublish in progress");
        drop(tomb);
        assert!(res.reserve("TR_gone", || Vec::<String>::new()).is_ok());
        assert!(res.reserve("", || Vec::<String>::new()).is_err(), "empty sid");
        // Astra's schedule: publish A still holds S when unpublish A takes its tombstone; A's
        // reservation goes first — S must stay held until the unpublish is done too (counted).
        let a = res.reserve("TR_S", || Vec::<String>::new()).unwrap();
        let unpub = res.tombstone("TR_S");
        drop(a);
        assert!(res.reserve("TR_S", || Vec::<String>::new()).is_err(), "still being unpublished");
        let unpub2 = res.tombstone("TR_S"); // an overlapping second unpublish
        drop(unpub);
        assert!(res.reserve("TR_S", || Vec::<String>::new()).is_err(), "the second unpublish still holds it");
        drop(unpub2);
        assert!(res.reserve("TR_S", || Vec::<String>::new()).is_ok(), "free once every holder let go");
    }

    /// 12.1.3 C2b: every publish / unpublish of ONE local track runs under that track's lock —
    /// operations on the same track never interleave (assembly-039's / Astra's same-track teardown
    /// schedules), different tracks run concurrently, and an unused entry is forgotten.
    #[test]
    fn same_track_operations_are_serialized_other_tracks_are_not() {
        use livekit::participant::TrackOpLocks;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).build().unwrap();
        rt.block_on(async {
            let locks = Arc::new(TrackOpLocks::default());
            let inside = Arc::new(AtomicUsize::new(0));
            let max_same = Arc::new(AtomicUsize::new(0));
            let mut tasks = Vec::new();
            for _ in 0..16 {
                let (locks, inside, max_same) = (locks.clone(), inside.clone(), max_same.clone());
                tasks.push(tokio::spawn(async move {
                    let _g = locks.lock("cid-T").await; // a publish or an unpublish of track T
                    let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    max_same.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(5)); // the operation's work (awaits in the real one)
                    tokio::task::yield_now().await;
                    inside.fetch_sub(1, Ordering::SeqCst);
                }));
            }
            for t in tasks {
                t.await.unwrap();
            }
            assert_eq!(max_same.load(Ordering::SeqCst), 1, "two operations of the same track interleaved");
            // other tracks are not held up by T
            let _t = locks.lock("cid-T").await;
            let _u = locks.lock("cid-U").await; // would hang here if T's lock blocked other tracks
        });
    }

    #[test]
    fn matrix_key_provider_keeps_the_element_call_contract() {
        let o = matrix_key_provider_options();
        assert_eq!(o.ratchet_salt, b"LKFrameEncryptionKey".to_vec());
        assert_eq!(o.key_ring_size, 255);
        assert!(matches!(o.key_derivation_algorithm, KeyDerivationAlgorithm::HKDF));
        // and the provider builds with them (the options cross the FFI into libwebrtc)
        let _ = matrix_key_provider();
    }
}

/// Connect to the SFU with E2EE, set our media key, and publish a hardware-encoded
/// (NVENC) H.264 screen-share track fed from the KDE portal capture.
///
/// * `ws_url`/`jwt` — from lk-jwt-service `/sfu/get`.
/// * `identity` — our LiveKit identity = `userId:deviceId` (what the JWT encodes and
///   what EC keys the media key by); the FrameCryptor encrypts our track with the
///   key set for this identity.
/// * `key` — the raw 16 bytes we ALSO broadcast over Matrix (same bytes + index).
/// * `key_index` — the keyring slot; advances per session so a re-share can never
///   collide with a previous key in peers' (identity,index) tracking.
pub async fn start_e2ee_screenshare(
    ws_url: &str,
    jwt: &str,
    identity: &str,
    key: [u8; 16],
    key_index: u8,
    screencast: ScreenCast,
) -> Result<E2eePublish> {
    crate::ensure_init()?; // gst init (NVENC ranking irrelevant here; libwebrtc encodes)

    let key_provider = matrix_key_provider();
    // Encrypt our outgoing track with `key` at `key_index` under our own identity.
    key_provider.set_key(&ParticipantIdentity(identity.to_owned()), key_index as i32, key.to_vec());

    // RoomOptions is #[non_exhaustive] — build via Default then set the field.
    let mut options = RoomOptions::default();
    options.encryption = Some(E2eeOptions {
        encryption_type: EncryptionType::Gcm,
        key_provider,
    });
    options.encrypt_data_channel = false; // data packets are never sealed with call keys (as the main call)

    eprintln!("[lk] connecting…");
    let (room, _events) = Room::connect(ws_url, jwt, options)
        .await
        .context("LiveKit connect failed")?;
    eprintln!("[lk] connected");
    // Sender cryptors are created at index 0 — pin them to the announced index.
    room.e2ee_manager()
        .set_sender_key_index(&room.local_participant().identity(), key_index as i32);

    // Drain room events so the channel doesn't grow unbounded (publish-only).
    {
        let mut rx = _events;
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
    }

    // Publish at the source's REAL aspect ratio (fit into the quality box), so an
    // ultrawide stays ultrawide instead of being squished into 16:9.
    let q = share_quality();
    let (tw, th, fps, bitrate_bps) = publish_target(screencast.size(), q);
    eprintln!(
        "[lk] screen-share source {:?} -> publishing {tw}x{th}@{fps} ~{}kbps",
        screencast.size(),
        bitrate_bps / 1000
    );
    let source = NativeVideoSource::new(VideoResolution { width: tw, height: th }, true);

    // Publish FIRST (track negotiates from its config, not frames), THEN start the
    // capture. Starting gst capture before publish runs the gst streaming thread
    // (capture_frame) concurrently with publish negotiation, which deadlocked.
    let track = LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(source.clone()));
    eprintln!("[lk] publishing track…");
    // Same estimator seed as the in-call share path (see call.rs
    // publish_screenshare) — without it this publish crawls from ~zero too.
    let seed_kbps = (bitrate_bps / 1000).min(15_000);
    std::env::set_var("LK_BWE_START_KBPS", seed_kbps.to_string());
    let publish_result = room
        .local_participant()
        .publish_track(
            LocalTrack::Video(track),
            TrackPublishOptions {
                video_codec: VideoCodec::H264,
                source: TrackSource::Screenshare,
                video_encoding: Some(livekit::options::VideoEncoding {
                    max_bitrate: bitrate_bps,
                    max_framerate: fps as f64,
                }),
                simulcast: false, // single sharp layer for screen text
                video_encoder: VideoEncoderBackend::Nvenc, // hardware H.264 (avoid blocky software OpenH264)
                ..Default::default()
            },
        )
        .await;
    // Delayed clear — see connection_probe for why immediate removal races the
    // engine's debounced renegotiation and silently skips the seed.
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        std::env::remove_var("LK_BWE_START_KBPS");
    });
    publish_result.context("publish_track failed")?;
    eprintln!("[lk] track published; starting capture");

    // GStreamer capture: portal fd -> raw I420 -> appsink (feeds the source).
    let pipeline = build_capture_pipeline(&screencast, tw, th, fps)?;
    let appsink = pipeline
        .by_name("sink")
        .context("appsink not found")?
        .downcast::<gstreamer_app::AppSink>()
        .map_err(|_| anyhow::anyhow!("sink is not an AppSink"))?;
    wire_appsink_to_source(&appsink, source);

    // round 9: a capture start like every other — under a lease (refused while watching), gated at its source; the
    // commit keeps the gate registered, so a Watch revoke closes it
    let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None)
        .ok_or_else(|| anyhow::anyhow!("You're watching — tap Talk first"))?;
    if !crate::call::leased_play(&lease, &pipeline, 6000, "e2ee screen-share start") || !lease.commit() {
        let _ = pipeline.set_state(gst::State::Null);
        anyhow::bail!("failed to start capture pipeline (or watching)");
    }
    eprintln!("[lk] capture pipeline PLAYING");
    let bus_stop = watch_pipeline_bus(&pipeline); // surface gst errors (no longer silent)

    Ok(E2eePublish {
        room,
        pipeline,
        screencast: Some(screencast),
        bus_stop,
    })
}

/// Self-test (no portal, no Matrix): connect with E2EE + publish synthetic frames,
/// to check whether LiveKit connect/publish work inside the app binary's
/// environment (libwebrtc linked alongside Qt/matrix-sdk/gst). Run via the app's
/// `TINHAT_LKTEST` path. Mirrors the standalone spike. Never in a release (cfg tinhat_env_selftests, build.rs).
#[cfg(tinhat_env_selftests)]
pub async fn selftest(ws_url: &str, jwt: &str, identity: &str, secs: u64) -> Result<()> {
    let key_provider = matrix_key_provider();
    // a fresh random key per run (was all-zero: frames readable by anyone, the SFU included); never persisted
    key_provider.set_key(&ParticipantIdentity(identity.to_owned()), 0, crate::call::fresh_test_key().to_vec());
    let mut options = RoomOptions::default();
    options.encryption = Some(E2eeOptions {
        encryption_type: EncryptionType::Gcm,
        key_provider,
    });
    options.encrypt_data_channel = false; // data packets are never sealed with call keys (as the main call)

    eprintln!("[selftest] connecting…");
    let (room, mut events) = Room::connect(ws_url, jwt, options)
        .await
        .context("connect failed")?;
    eprintln!("[selftest] connected as {}", room.local_participant().identity().0);
    tokio::spawn(async move { while events.recv().await.is_some() {} });

    let source = NativeVideoSource::new(VideoResolution { width: 1280, height: 720 }, true);
    let track = LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(source.clone()));
    eprintln!("[selftest] publishing…");
    room.local_participant()
        .publish_track(
            LocalTrack::Video(track),
            TrackPublishOptions {
                video_codec: VideoCodec::H264,
                source: TrackSource::Screenshare,
                ..Default::default()
            },
        )
        .await
        .context("publish failed")?;
    eprintln!("[selftest] published; feeding {secs}s of synthetic frames");

    let mut tick: u64 = 0;
    let frames = secs * 30;
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(33));
    while tick < frames {
        interval.tick().await;
        let mut buf = I420Buffer::new(1280, 720);
        let (y, u, v) = buf.data_mut();
        let s = (tick % 255) as u8;
        y.iter_mut().enumerate().for_each(|(i, p)| *p = (i as u8) ^ s);
        u.iter_mut().for_each(|p| *p = 128);
        v.iter_mut().for_each(|p| *p = 128);
        source.capture_frame(&VideoFrame {
            rotation: VideoRotation::VideoRotation0,
            timestamp_us: (tick as i64) * 33_333,
            frame_metadata: None,
            buffer: buf,
        });
        tick += 1;
    }
    eprintln!("[selftest] done; closing");
    room.close().await.ok();
    Ok(())
}

/// `max_w`/`max_h` are the quality BOX (not exact output dims). The published frame size is
/// derived from the REAL captured source size — read from the negotiated caps via a one-shot
/// pad probe and `fit_even()`d into the box — because KDE's portal reports NO size for a
/// WINDOW share (`stream.size()==None`). Forcing a fixed box-shaped output instead letterboxed
/// the window into a 16:9 frame, which the peer cropped to look horizontally squished.
/// Are the NVIDIA CUDA scaling elements present? (Cached.) The capture's convert+downscale of
/// a 4K/5K desktop is the single most expensive thing the app does while sharing — it is a
/// full-resolution GPU->CPU download plus a CPU lanczos resize on EVERY frame, and on a big
/// source it cannot keep up (measured on the dev laptop: the CPU path delivered 17.5fps and
/// burned 34% of a core; the CUDA path delivered 42.3fps for 24%). Doing it on the GPU also
/// means only the FINAL, small frame crosses the bus.
pub(crate) fn cuda_scale_available() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        let missing: Vec<&str> = ["cudaupload", "cudaconvertscale", "cudadownload"]
            .into_iter()
            .filter(|n| gst::ElementFactory::find(n).is_none())
            .collect();
        if !missing.is_empty() {
            // Said once: without it every share silently took the CPU path (a 12.0.0 Flatpak log had nothing).
            let nvcodec = gst::Registry::get().find_plugin("nvcodec").is_some();
            eprintln!(
                "[capture] GPU (CUDA) scale unavailable: no {} (GStreamer nvcodec plugin {}) — shares scale on the CPU",
                missing.join("/"),
                if nvcodec { "loaded, CUDA elements not registered" } else { "not found" }
            );
        }
        missing.is_empty()
    })
}

/// (nvcodec plugin found, its CUDA elements registered) in GStreamer's registry, initialising GStreamer if needed. For
/// the app's Flatpak registry check (flatpak-nvidia, 2026-11-07): `cudaupload` needs only a working CUDA driver (no
/// NVRTC), so "plugin found, no cudaupload" means CUDA failed while the registry was scanned.
pub fn nvcodec_cuda_state() -> (bool, bool) {
    if gst::init().is_err() {
        return (false, false);
    }
    (gst::Registry::get().find_plugin("nvcodec").is_some(), gst::ElementFactory::find("cudaupload").is_some())
}

/// Which capture path a share tries, as (GPU with a known size, GPU learning the size from the first frame); neither =
/// the CPU convert + lanczos path. `cuda` = the CUDA filters are registered (an NVIDIA driver AND NVRTC; a bundled
/// libnvrtc alone registers nothing on a machine without NVIDIA, so such a machine stays on the CPU path), `d3d11` =
/// the Windows D3D11 scaler. No size known (KDE's portal gives none for a window and often none for a monitor) → the
/// CUDA path that pins its output from the FIRST frame; Linux only, on Windows the picker always knows the size.
pub(crate) fn share_capture_plan(
    size_known: bool,
    gpu_pref_ok: bool,
    cuda: bool,
    d3d11: bool,
    force_cpu: bool,
    windows: bool,
) -> (bool, bool) {
    let has_gpu_elements = cuda || (windows && d3d11);
    let gpu_ok = gpu_pref_ok && has_gpu_elements && !force_cpu;
    let want_gpu = size_known && gpu_ok;
    let want_gpu_learn = !want_gpu && gpu_ok && !windows && cuda;
    (want_gpu, want_gpu_learn)
}

/// GPU capture path: scale + convert on the NVIDIA GPU, download only the finished frame.
/// Requires a KNOWN output size (so no mid-flight caps re-pin is needed) — callers use it only
/// when the portal reported the source size (monitor shares, i.e. the expensive case). Falls
/// back to [`build_capture_pipeline`] if it can't reach PLAYING (e.g. the compositor's DMABuf
/// can't be imported into CUDA on a hybrid/AMD box).
pub(crate) fn build_capture_pipeline_cuda(
    screencast: &ScreenCast,
    out_w: u32,
    out_h: u32,
    fps: u32,
    paced: bool,
) -> Result<gst::Pipeline> {
    // Windows: optionally pin the capture rate on the source (see the d3d11 builder).
    // Linux portal sources negotiate a variable rate; videorate handles pacing there.
    #[cfg(windows)]
    let src = if paced { screencast.src_fragment_paced(fps) } else { screencast.src_fragment() };
    #[cfg(not(windows))]
    let src = {
        let _ = paced;
        screencast.src_fragment_paced(fps)
    };
    let desc = cuda_presized_desc(&src, out_w, out_h, fps);
    gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("cuda capture: parsed element is not a Pipeline"))
}

/// 12.1.9 (SHARE-GAME-LAG): are the GStreamer GL elements of the zero-copy capture present? (Cached.)
#[cfg(not(windows))]
pub(crate) fn gl_dmabuf_available() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        let missing: Vec<&str> = ["glupload", "glcolorscale", "glcolorconvert", "gldownload"]
            .into_iter()
            .filter(|n| gst::ElementFactory::find(n).is_none())
            .collect();
        if !missing.is_empty() {
            eprintln!("[capture] zero-copy (DMA-BUF) capture unavailable: no {}", missing.join("/"));
        }
        missing.is_empty()
    })
}

/// 12.1.9 zero-copy capture (Linux, opt-in TINHAT_SHARE_DMABUF=1): take the compositor's DMA-BUF, import it into GL
/// (an EGLImage, no copy), scale + convert to I420 on the GPU and download only the finished frame. The shm path that
/// the CUDA chain negotiates (12.1.8: `modifier=absent`) makes KWin read every full-size frame back into system memory
/// (44 MB for a 5120x2160 desktop) and makes us upload it again; here neither copy happens. DMA-BUF only (see
/// [`crate::capture::source_head_dmabuf`]): without one the candidate fails and the share takes the CUDA path. Needs a
/// known output size, like [`build_capture_pipeline_cuda`].
#[cfg(not(windows))]
pub(crate) fn build_capture_pipeline_gl_dmabuf(
    screencast: &ScreenCast,
    out_w: u32,
    out_h: u32,
    fps: u32,
) -> Result<gst::Pipeline> {
    let desc = gl_dmabuf_desc(&screencast.src_fragment_dmabuf(fps), out_w, out_h, fps);
    gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("zero-copy capture: parsed element is not a Pipeline"))
}

/// The launch line of [`build_capture_pipeline_gl_dmabuf`] for a source head (the gates feed it a test producer).
/// The import goes through glcolorconvert to RGBA/2D first (an NVIDIA tiled DMA-BUF can import as an external-oes
/// texture or another format, which glcolorscale does not take; on a plain RGBA 2D import it passes through), then the
/// scale, then the small frame is converted to I420 and downloaded (~4 MB instead of the source's full size).
pub(crate) fn gl_dmabuf_desc(src: &str, out_w: u32, out_h: u32, fps: u32) -> String {
    format!(
        "{src} ! \
         videorate drop-only=true ! video/x-raw(ANY),framerate={fps}/1 ! \
         glupload ! glcolorconvert ! video/x-raw(memory:GLMemory),format=RGBA,texture-target=2D ! \
         glcolorscale name=vscale ! \
         video/x-raw(memory:GLMemory),width={out_w},height={out_h},pixel-aspect-ratio=1/1 ! \
         glcolorconvert ! video/x-raw(memory:GLMemory),format=I420 ! \
         gldownload ! video/x-raw,format=I420 ! \
         queue name=outq max-size-buffers=4 leaky=downstream ! \
         appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false"
    )
}

/// The launch line of [`build_capture_pipeline_cuda`] (the pre-sized GPU capture: its output caps are final at build
/// time, so nothing renegotiates mid-stream) for a source head; the share-start gate feeds it a videotestsrc.
pub(crate) fn cuda_presized_desc(src: &str, out_w: u32, out_h: u32, fps: u32) -> String {
    format!(
        "{src} ! \
         videorate drop-only=true ! video/x-raw(ANY),framerate={fps}/1 ! \
         cudaupload ! cudaconvertscale name=vscale ! \
         video/x-raw(memory:CUDAMemory),format=I420,width={out_w},height={out_h},pixel-aspect-ratio=1/1 ! \
         cudadownload ! \
         queue name=outq max-size-buffers=4 leaky=downstream ! \
         appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false"
    )
}

/// The GPU (CUDA) capture for a source whose size nobody told us (KDE's portal gives none for a window share,
/// and often none for a monitor; the stream probe failed on every share in the field logs). Same chain as
/// [`build_capture_pipeline_cuda`], but the output size is pinned from the REAL size on the first frame — the one-shot
/// re-pin the CPU path has always used ([`install_first_frame_repin`]) — instead of at build time. Until 10.8 such a
/// share fell back to the CPU path: a full-resolution DMABuf read-back + convert + lanczos per frame on one core, which
/// published 11–22 fps for a 3–5K source whatever the settings. The caller commits to it only once a
/// frame has come through (call.rs start_share_capture), so a box whose DMABuf will not import into CUDA still falls
/// back to the CPU path.
pub(crate) fn build_capture_pipeline_cuda_learn(
    screencast: &ScreenCast,
    box_w: u32,
    box_h: u32,
    fps: u32,
) -> Result<gst::Pipeline> {
    let desc = cuda_learn_desc(&screencast.src_fragment_paced(fps), fps);
    let pipeline = gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("cuda capture: parsed element is not a Pipeline"))?;
    install_first_frame_repin(&pipeline, box_w, box_h, Some("memory:CUDAMemory"), screencast.size_memo(), "GPU");
    Ok(pipeline)
}

/// The launch line of [`build_capture_pipeline_cuda_learn`] for a source head (tests feed a videotestsrc).
pub(crate) fn cuda_learn_desc(src: &str, fps: u32) -> String {
    format!(
        "{src} ! \
         videorate drop-only=true ! video/x-raw(ANY),framerate={fps}/1 ! \
         cudaupload ! cudaconvertscale name=vscale ! \
         capsfilter name=outcaps caps=video/x-raw(memory:CUDAMemory),format=I420 ! \
         cudadownload ! \
         queue name=outq max-size-buffers=4 leaky=downstream ! \
         appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false"
    )
}

/// The one-shot output re-pin of the capture builders: on the FIRST buffer at the scaler's sink pad, read the real
/// source size off the negotiated caps, pin `outcaps` to fit_even(real, box) (I420, square pixels, in `feature` memory
/// when given) and remember the size in `memo` (so a re-publish of the same cast knows it). Removes itself.
pub(crate) fn install_first_frame_repin(
    pipeline: &gst::Pipeline,
    box_w: u32,
    box_h: u32,
    feature: Option<&'static str>,
    memo: std::sync::Arc<std::sync::Mutex<Option<(u32, u32)>>>,
    path: &'static str,
) {
    let (Some(outcaps), Some(vscale)) = (pipeline.by_name("outcaps"), pipeline.by_name("vscale")) else { return };
    let Some(sinkpad) = vscale.static_pad("sink") else { return };
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    sinkpad.add_probe(gst::PadProbeType::BUFFER, move |pad, _info| {
        if done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return gst::PadProbeReturn::Remove;
        }
        if let Some(caps) = pad.current_caps() {
            if let Some(s) = caps.structure(0) {
                if let (Ok(rw), Ok(rh)) = (s.get::<i32>("width"), s.get::<i32>("height")) {
                    let (rw, rh) = (rw.max(0) as u32, rh.max(0) as u32);
                    let (ow, oh) = fit_even(rw, rh, box_w, box_h);
                    let mut nc = gst::Caps::builder("video/x-raw")
                        .field("format", "I420")
                        .field("width", ow as i32)
                        .field("height", oh as i32)
                        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                        .build();
                    if let (Some(f), Some(c)) = (feature, nc.get_mut()) {
                        c.set_features(0, Some(gst::CapsFeatures::new([f])));
                    }
                    outcaps.set_property("caps", &nc);
                    if rw > 0 && rh > 0 {
                        *memo.lock().unwrap() = Some((rw, rh));
                    }
                    // What the portal actually hands the scaler: memory:DMABuf on the CPU path is a GPU->CPU read of the
                    // whole source per frame (the expensive case), system memory is the compositor's own copy.
                    let mem = caps.features(0).map(|f| f.to_string()).unwrap_or_default();
                    let fmt = s.get::<&str>("format").unwrap_or("?");
                    eprintln!(
                        "[lk] capture real {rw}x{rh} -> publishing {ow}x{oh} (aspect-correct, {path}; input {fmt} {})",
                        if mem.is_empty() { "memory:SystemMemory" } else { mem.as_str() }
                    );
                }
            }
        }
        gst::PadProbeReturn::Remove
    });
}

/// Windows GPU capture path: convert + downscale on the D3D11 device the capture
/// textures already live on, then download only the FINISHED small frame. This is the
/// "near-zero game impact" capture: the full-res 5K readback + CPU lanczos of the CPU
/// path is replaced by an on-GPU scale, so the one GPU->CPU copy shrinks from ~42 MB
/// (5120x2160 I420) to ~2.2 MB (1920x800) per frame and no CPU resize runs at all.
/// Scaling quality is the D3D11 sampler (bilinear-ish) — that's why the VP9 "sharp
/// text" preset keeps the CPU lanczos path (see start_share_capture's policy).
/// `add-borders=false` mirrors the CPU path: out dims already carry the source aspect
/// via fit_even, the ≤15px alignment drift is stretched, not letterboxed.
/// `nv12_download` = download NV12 and convert to I420 on the CPU (small frame, cheap
/// chroma reshuffle) — fallback for d3d11convert builds that can't emit planar I420 in
/// D3D11 memory.
#[cfg(windows)]
pub(crate) fn build_capture_pipeline_d3d11(
    screencast: &ScreenCast,
    out_w: u32,
    out_h: u32,
    fps: u32,
    nv12_download: bool,
    paced: bool,
) -> Result<gst::Pipeline> {
    // paced=true pins framerate on the SOURCE caps (capture element runs at {fps});
    // videorate stays as a passthrough belt. Preferred cascade candidate — a setup
    // that can't negotiate it falls back to the unpaced variant automatically.
    let src = if paced { screencast.src_fragment_paced(fps) } else { screencast.src_fragment() };
    let tail = if nv12_download {
        format!(
            "video/x-raw(memory:D3D11Memory),format=NV12,width={out_w},height={out_h},pixel-aspect-ratio=1/1 ! \
             d3d11download ! videoconvert ! video/x-raw,format=I420"
        )
    } else {
        format!(
            "video/x-raw(memory:D3D11Memory),format=I420,width={out_w},height={out_h},pixel-aspect-ratio=1/1 ! \
             d3d11download"
        )
    };
    let desc = format!(
        "{src} ! \
         videorate drop-only=true ! video/x-raw(ANY),framerate={fps}/1 ! \
         d3d11convert name=vscale add-borders=false ! \
         {tail} ! \
         queue name=outq max-size-buffers=4 leaky=downstream ! \
         appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false"
    );
    gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("d3d11 capture: parsed element is not a Pipeline"))
}

/// A GPU scaler family of the Windows share capture (call.rs start_share_capture's candidates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum GpuScaler {
    D3D11,
    Cuda,
}

/// 12.2.3 (win-share-1223): the order a Windows share tries the GPU scalers in. D3D11 first: the capture textures are
/// already on the D3D11 device, and next to a GPU-bound DX11 game (RTX PRO 6000, 5120x2160, share 2560x1080@60, lab
/// side-load, one 20 s pass each) capture + D3D11 scale + download cost -4.3 % avg / -4.1 % 1 % low where capture +
/// CUDA scale + download cost -6.3 % / -7.5 %, and any CUDA context moves the card from P0 to P1. Until 12.2.2 CUDA was
/// tried first and won on every NVIDIA card. `cuda_first` (windows_cuda_scale_first: the default constant, or a test
/// build's TINHAT_CAPTURE_CUDA_FIRST) restores that order.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_scaler_order(cuda: bool, d3d11: bool, cuda_first: bool) -> Vec<GpuScaler> {
    let mut v = Vec::with_capacity(2);
    if d3d11 {
        v.push(GpuScaler::D3D11);
    }
    if cuda {
        if cuda_first {
            v.insert(0, GpuScaler::Cuda);
        } else {
            v.push(GpuScaler::Cuda);
        }
    }
    v
}

/// Are the gstd3d11 convert/download elements present? (Cached.)
#[cfg(windows)]
pub(crate) fn d3d11_scale_available() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        ["d3d11convert", "d3d11download"]
            .iter()
            .all(|n| gst::ElementFactory::find(n).is_some())
    })
}

pub(crate) fn build_capture_pipeline(screencast: &ScreenCast, max_w: u32, max_h: u32, fps: u32) -> Result<gst::Pipeline> {
    // Frame-rate cap goes FIRST, before videoconvert, to kill the in-game frametime hitch.
    //
    // KDE's portal PipeWire stream delivers frames on-damage at the monitor's full rate
    // (<=165Hz under a fullscreen game) and advertises a VARIABLE framerate (caps carry
    // framerate=0/1). If videoconvert runs ahead of the rate cap it maps/reads-back the
    // portal DMABuf (GPU->CPU) on EVERY captured frame, and each readback forces a GPU sync
    // that stalls the game. So `videorate` must drop to {fps} BEFORE any element that touches
    // pixels.
    //
    // Two non-obvious constraints make this work where past attempts broke the stream:
    //   1. A bare `videorate max-rate={fps}` head (no fixed-framerate capsfilter) CANNOT
    //      derive a drop cadence from a framerate=0/1 source and emits ~1fps (the
    //      "smoke-signal" regression). videorate must be FOLLOWED by a capsfilter pinning a
    //      fixed `framerate={fps}/1`. drop-only=true never duplicates up to {fps}.
    //   2. That capsfilter MUST carry the `(ANY)` caps-feature. videorate is a passthrough
    //      GstBaseTransform that advertises video/x-raw(ANY) on both pads, so it forwards
    //      whatever memory the portal hands it (memory:DMABuf OR system memory) untouched and
    //      only re-times. A FEATURELESS `video/x-raw,framerate={fps}/1` capsfilter matches
    //      ONLY system memory: against a DMABuf source it either fails to link (videorate
    //      "can't handle caps") or shoves the GPU->CPU download up to videorate's INPUT side
    //      at full source rate — defeating the whole fix. `video/x-raw(ANY)` constrains ONLY
    //      framerate while preserving the memory feature, so the drop happens on GPU buffers
    //      and the single unavoidable readback (videoconvert, required by libwebrtc's CPU
    //      NativeVideoSource) runs only at {fps}.
    // The output capsfilter pins ONLY format at build (no width/height) + add-borders=false; a
    // one-shot probe below reads the REAL source size from videoscale's sink pad and pins
    // width/height = fit_even(realW, realH, box) so the published frame matches the source
    // aspect exactly (no stretch, no letterbox bars).
    // videoscale method=lanczos: the default bilinear (2-tap) skips source pixels past a 2x
    // downscale (5K -> the 1080p box is 2.67x), so HUD/chat text aliases and shimmers — which
    // the encoder then wastes bitrate on. Cost scales with OUTPUT pixels; when the source
    // already fits the box videoscale stays passthrough and method is inert.
    // Linux: the stream's maximum frame rate is negotiated with the compositor (src_fragment_paced). Windows keeps its
    // plain head on this path (its paced head is a different mechanism, chosen by the GPU candidates).
    #[cfg(not(windows))]
    let src = screencast.src_fragment_paced(fps);
    #[cfg(windows)]
    let src = screencast.src_fragment();
    // Windows: d3d11screencapturesrc hands out D3D11 GPU textures; videorate's (ANY)
    // passthrough re-times them untouched (same reasoning as the DMABuf case above) and
    // `d3d11download` then performs the one GPU->CPU readback AFTER the rate cap — the
    // exact Windows analogue of "the single unavoidable readback runs only at {fps}".
    let download = if cfg!(windows) { "d3d11download ! " } else { "" };
    let desc = cpu_capture_desc(&src, download, fps, cpu_capture_threads());
    let pipeline = gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("parsed element is not a Pipeline"))?;
    install_first_frame_repin(&pipeline, max_w, max_h, None, screencast.size_memo(), "CPU");
    Ok(pipeline)
}

/// Threads for the CPU path's full-resolution convert + lanczos scale. Both elements ran on ONE thread
/// (GStreamer's default n-threads=1): 16 ms per 3245x2067 frame on the rig, i.e. the stream's frame rate was capped by one
/// core while the rest idled. Half the cores, at most 4 (measured on the rig: 21 → 10 ms per frame with 4).
/// 12.1.2: at most 8. The field ceiling is a share while a GAME loads every core: builder with all 24 threads busy,
/// 5120x2160 -> 3408x1440 ran 44 fps on 4 threads and 55 on 8 (-> 2560x1072: 61 -> 72), and a tester's 5K shares sat at
/// 32-37 fps on the 4-thread path (STREAM-QUALITY-FINDINGS.md). The threads only work while a frame is scaling.
pub(crate) fn cpu_capture_threads() -> u32 {
    cpu_capture_threads_for(std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2))
}

pub(crate) fn cpu_capture_threads_for(cores: u32) -> u32 {
    (cores / 2).clamp(1, 8)
}

/// 12.1.2: where a share's frames go missing, said every 5 s while it runs. A 60 fps cap that publishes 35 fps used to
/// leave nothing to tell the compositor's delivery from the scaler from the encoder (the field logs only had "fed N
/// frames"). Counts buffers at the capture source's pad, at the scaler's input (after the rate cap) and at the appsink;
/// times the scaler (in -> out) and the whole synchronous capture chain (source pad -> the output queue: rate cap,
/// upload, scale, download, which all run on the source's streaming thread, so a slow chain holds the source back);
/// then names the stage that set the rate. RC2: the chain timing exists because RC1's first-start path read
/// "source 19 fps" and blamed the compositor while its own CUDA chain was what held pipewiresrc back
/// (the 12.1.2 RC1 field diagnosis, F6). Probes only count; the reporter holds a weak ref and ends with the pipeline.
pub(crate) fn install_cadence_probes(pipeline: &gst::Pipeline, cap_fps: u32, path: &'static str) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Counts {
        src: AtomicU64,
        scale_in: AtomicU64,
        out: AtomicU64,
        scale_sum_us: AtomicU64,
        scale_max_us: AtomicU64,
        scale_n: AtomicU64,
        chain_sum_us: AtomicU64,
        chain_max_us: AtomicU64,
        chain_n: AtomicU64,
    }
    let c = Arc::new(Counts::default());
    // a stopwatch started at one pad and read at a later pad on the SAME streaming thread
    let timed = |c: &Arc<Counts>, start: &gst::Pad, end: &gst::Pad, which: fn(&Counts) -> (&AtomicU64, &AtomicU64, &AtomicU64)| {
        let t0: Arc<Mutex<Option<std::time::Instant>>> = Arc::new(Mutex::new(None));
        {
            let t0 = t0.clone();
            start.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                if let Ok(mut t) = t0.lock() {
                    *t = Some(std::time::Instant::now());
                }
                gst::PadProbeReturn::Ok
            });
        }
        let c = c.clone();
        end.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            if let Some(t) = t0.lock().ok().and_then(|mut t| t.take()) {
                let us = t.elapsed().as_micros() as u64;
                let (sum, max, n) = which(&c);
                sum.fetch_add(us, Relaxed);
                max.fetch_max(us, Relaxed);
                n.fetch_add(1, Relaxed);
            }
            gst::PadProbeReturn::Ok
        });
    };
    let src_pad = pipeline.iterate_sources().into_iter().flatten().next().and_then(|e| e.static_pad("src"));
    if let Some(pad) = &src_pad {
        let c = c.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            c.src.fetch_add(1, Relaxed);
            gst::PadProbeReturn::Ok
        });
    }
    let vscale = pipeline.by_name("vscale");
    let (scale_in_pad, scale_out_pad) = (
        vscale.as_ref().and_then(|v| v.static_pad("sink")),
        vscale.as_ref().and_then(|v| v.static_pad("src")),
    );
    if let Some(pad) = &scale_in_pad {
        let c = c.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            c.scale_in.fetch_add(1, Relaxed);
            gst::PadProbeReturn::Ok
        });
    }
    if let (Some(i), Some(o)) = (&scale_in_pad, &scale_out_pad) {
        timed(&c, i, o, |c| (&c.scale_sum_us, &c.scale_max_us, &c.scale_n));
    }
    let outq_in = pipeline.by_name("outq").and_then(|q| q.static_pad("sink"));
    if let (Some(s), Some(q)) = (&src_pad, &outq_in) {
        timed(&c, s, q, |c| (&c.chain_sum_us, &c.chain_max_us, &c.chain_n));
    }
    if let Some(pad) = pipeline.by_name("sink").and_then(|s| s.static_pad("sink")) {
        let c = c.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            c.out.fetch_add(1, Relaxed);
            gst::PadProbeReturn::Ok
        });
    }
    let (has_scaler, has_chain) = (scale_in_pad.is_some() && scale_out_pad.is_some(), src_pad.is_some() && outq_in.is_some());
    if !has_scaler || !has_chain {
        eprintln!("[lk/cadence] {path}: not measured here: {}{}", if has_scaler { "" } else { "scaler " }, if has_chain { "" } else { "capture chain" });
    }
    let weak = pipeline.downgrade();
    let src_pad = src_pad.map(|p| p.downgrade());
    let _ = std::thread::Builder::new().name("share-cadence".into()).spawn(move || {
        let period = std::time::Duration::from_secs(5);
        let mut caps_seen = false;
        let mut window = std::time::Instant::now();
        let all = |c: &Counts| {
            [&c.src, &c.scale_in, &c.out, &c.scale_sum_us, &c.scale_max_us, &c.scale_n, &c.chain_sum_us, &c.chain_max_us, &c.chain_n]
                .map(|a| a.swap(0, Relaxed))
        };
        loop {
            std::thread::sleep(period);
            let Some(p) = weak.upgrade() else { return };
            let state = p.current_state();
            drop(p);
            if state != gst::State::Playing {
                if state == gst::State::Null {
                    return;
                }
                // paused/ready: start a fresh window when it plays again
                all(&c);
                window = std::time::Instant::now();
                continue;
            }
            let secs = window.elapsed().as_secs_f64().max(0.001);
            window = std::time::Instant::now();
            let [src, scale_in, out, s_sum, s_max, s_n, c_sum, c_max, c_n] = all(&c);
            let m = Cadence {
                chain_measured: has_chain,
                cap: cap_fps as f64,
                src: src as f64 / secs,
                out: out as f64 / secs,
                scale_ms: if s_n > 0 { s_sum as f64 / s_n as f64 / 1000.0 } else { 0.0 },
                chain_ms: if c_n > 0 { c_sum as f64 / c_n as f64 / 1000.0 } else { 0.0 },
                chain_busy: c_sum as f64 / 1e6 / secs,
            };
            if !caps_seen {
                if let Some(caps) = src_pad.as_ref().and_then(|w| w.upgrade()).and_then(|p| p.current_caps()) {
                    eprintln!("[lk/cadence] {} source caps: {caps}", utc_hms());
                    caps_seen = true;
                }
            }
            let scaler = if has_scaler {
                format!("scaler {:.1} ({:.1} ms, max {:.1})", scale_in as f64 / secs, m.scale_ms, s_max as f64 / 1000.0)
            } else {
                "scaler n/a".to_string()
            };
            let chain = if has_chain {
                format!("capture chain {:.1} ms/frame (max {:.1}), busy {:.0} %", m.chain_ms, c_max as f64 / 1000.0, m.chain_busy * 100.0)
            } else {
                "capture chain n/a".to_string()
            };
            eprintln!(
                "[lk/cadence] {} {path}: source {:.1} fps -> {scaler} -> appsink {:.1} (cap {cap_fps}); {chain} — {}",
                utc_hms(),
                m.src,
                m.out,
                cadence_verdict(&m)
            );
        }
    });
}

/// One [lk/cadence] window: rates per second, mean milliseconds per frame, and the share of wall time the source's
/// streaming thread spent pushing frames through the synchronous capture chain (0..1).
/// The timing sums, maxima and counts are swapped out one by one, so a frame on a window's edge can land half in
/// each window: the figures are approximate at the edges, which is fine for a 5 s log line.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cadence {
    /// the source pad and the output queue were both found (else nothing is attributed to the source)
    pub chain_measured: bool,
    pub cap: f64,
    pub src: f64,
    pub out: f64,
    pub scale_ms: f64,
    pub chain_ms: f64,
    pub chain_busy: f64,
}

/// The stage that set a share's rate, in words (the [lk/cadence] line's tail). Order matters: a busy chain explains a
/// low source count (the source can only push the next frame when the chain returns), so it is checked first. The
/// chain time covers the source pad to the output queue only (not allocation before the pad, nor work on frames the
/// rate cap dropped), so a low source rate with a quiet chain is reported as unexplained by it, not proven to be the
/// compositor.
pub(crate) fn cadence_verdict(m: &Cadence) -> &'static str {
    if m.src < 0.5 && m.out < 0.5 {
        "no frames"
    } else if m.out >= m.cap * 0.9 {
        "at the cap (within 10 %)"
    } else if m.chain_busy > 0.7 || (m.scale_ms > 0.0 && m.scale_ms * m.out > 800.0) {
        "the capture pipeline (upload/scale/download) is the ceiling"
    } else if !m.chain_measured {
        "below the cap; this pipeline's stages are not measured"
    } else if m.src < m.cap * 0.9 && m.out >= m.src * 0.9 {
        "few buffers at the source pad, not explained by the measured chain (pipewiresrc/compositor, or work outside it)"
    } else {
        "frames lost between the source and the appsink"
    }
}

/// Wall-clock UTC "HHhMMmSSsZ" for log lines that phases get correlated by (the log has no timestamps otherwise).
fn utc_hms() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) % 86_400;
    // 12.1.4: "19h47m24sZ", not "19:47:24Z" — the shipped log's IP scrubber (app logship.rs) reads hex groups joined
    // by ':' as an IPv6 address and turned every 12.1.3 stamp into "[ip]24Z".
    format!("{:02}h{:02}m{:02}sZ", s / 3600, s / 60 % 60, s % 60)
}

/// The CPU path's convert + scale: ONE `videoconvertscale` pass (GStreamer 1.22+) where it exists. The old pair
/// converted the WHOLE source to I420 and then read that full-size copy again to scale it; one pass reads the source
/// once and writes only the output. Measured on builder (lanczos, 4 threads, ms per frame): 5120x2160 -> 2560x1072
/// 7.8 -> 5.1, 5120x2160 -> 1920x800 6.5 -> 4.2, 3840x2160 -> 1920x1072 6.0 -> 3.9 — and about 4x all of those while
/// another build loaded the box, i.e. what a game does to the share on the same machine.
fn cpu_convert_scale(threads: u32) -> String {
    static ONE_PASS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let one_pass = *ONE_PASS.get_or_init(|| {
        let _ = gst::init();
        gst::ElementFactory::find("videoconvertscale").is_some()
    });
    if one_pass {
        format!("videoconvertscale method=lanczos add-borders=false n-threads={threads} name=vscale")
    } else {
        format!("videoconvert n-threads={threads} ! videoscale method=lanczos add-borders=false n-threads={threads} name=vscale")
    }
}

/// The launch line of the CPU capture (tests feed a videotestsrc head).
pub(crate) fn cpu_capture_desc(src: &str, download: &str, fps: u32, threads: u32) -> String {
    let convert_scale = cpu_convert_scale(threads);
    format!(
        "{src} ! \
         videorate drop-only=true ! \
         video/x-raw(ANY),framerate={fps}/1 ! \
         {download}{convert_scale} ! \
         capsfilter name=outcaps caps=video/x-raw,format=I420 ! \
         queue name=outq max-size-buffers=4 leaky=downstream ! \
         appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false"
    )
}

/// The launch line of the PRE-SIZED CPU capture (12.1.12): [`cpu_capture_desc`] with its output caps final at build
/// time, so nothing changes mid-stream. The first-frame re-pin of [`cpu_capture_desc`] sends a reconfigure upstream;
/// pipewiresrc answers that by disconnecting and reconnecting its stream, and from then on it gives each compositor
/// buffer back only when the next frame arrives (gstpipewire 1.4.9 and 1.6.11). That starves a compositor with few
/// stream buffers exactly like a source keepalive does (capture.rs `source_head`): the CPU path, which always
/// re-pinned, ran a 60 fps share at 30 or 25 fps against KWin 6.8.
pub(crate) fn cpu_presized_desc(src: &str, download: &str, out_w: u32, out_h: u32, fps: u32, threads: u32) -> String {
    let convert_scale = cpu_convert_scale(threads);
    format!(
        "{src} ! \
         videorate drop-only=true ! \
         video/x-raw(ANY),framerate={fps}/1 ! \
         {download}{convert_scale} ! \
         video/x-raw,format=I420,width={out_w},height={out_h},pixel-aspect-ratio=1/1 ! \
         queue name=outq max-size-buffers=4 leaky=downstream ! \
         appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false"
    )
}

/// The launch line of the size-learning run (12.1.12): the share's own source head into a sink that only reads the
/// first frame's caps. Nothing is converted and nothing is re-pinned, so the source is never asked to renegotiate:
/// stopping a pipeline whose pipewiresrc is in the middle of the reconnect a re-pin causes took 4 to 5 s in the lab
/// in two starts of five. The `video/x-raw` filter is needed: straight into a sink that takes anything, pipewiresrc
/// fails to negotiate ("No supported formats found") and the pipeline never starts.
pub(crate) fn size_probe_desc(src: &str) -> String {
    format!("{src} ! video/x-raw ! fakesink name=sink sync=false async=false")
}

/// The size-learning run for a cast whose size nobody told us (Linux, the CPU path): [`size_probe_desc`] with a
/// probe that records the REAL source size in the cast's memo on the first frame and flips the returned flag.
#[cfg(not(windows))]
pub(crate) fn build_size_probe_pipeline(screencast: &ScreenCast, fps: u32) -> Result<gst::Pipeline> {
    let pipeline = gst::parse::launch(&size_probe_desc(&screencast.src_fragment_paced(fps)))?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("size probe: parsed element is not a Pipeline"))?;
    install_size_probe(&pipeline, screencast.size_memo()).context("size probe: no sink")?;
    Ok(pipeline)
}

/// On the first buffer at `sink`'s pad: the frame's size from its caps into `memo`. None = no such sink.
pub(crate) fn install_size_probe(pipeline: &gst::Pipeline, memo: std::sync::Arc<std::sync::Mutex<Option<(u32, u32)>>>) -> Option<()> {
    let pad = pipeline.by_name("sink")?.static_pad("sink")?;
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, _| {
        let size = pad.current_caps().as_ref().and_then(|c| c.structure(0)).and_then(|s| match (s.get::<i32>("width"), s.get::<i32>("height")) {
            (Ok(w), Ok(h)) if w > 0 && h > 0 => Some((w as u32, h as u32)),
            _ => None,
        });
        if let Some(size) = size {
            *memo.lock().unwrap_or_else(|e| e.into_inner()) = Some(size);
        }
        gst::PadProbeReturn::Remove
    });
    Some(())
}

/// The Linux CPU capture for a source whose real size is known (from the portal, or learned by the size-learning
/// run, call.rs start_share_capture): [`cpu_presized_desc`], nothing re-pinned mid-stream.
#[cfg(not(windows))]
pub(crate) fn build_capture_pipeline_presized(screencast: &ScreenCast, out_w: u32, out_h: u32, fps: u32) -> Result<gst::Pipeline> {
    let desc = cpu_presized_desc(&screencast.src_fragment_paced(fps), "", out_w, out_h, fps, cpu_capture_threads());
    gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("cpu capture: parsed element is not a Pipeline"))
}

/// Log gst bus errors/EOS for the capture pipeline (otherwise silent). Returns a stop
/// flag the OWNER MUST flip on teardown: every watched pipeline is torn down via
/// set_state(Null), which posts NO EOS, so without the flag the thread polls the
/// orphaned bus forever — one leaked OS thread per camera toggle / share stop / quality
/// restart (mirrors the VideoHandle.stop pattern in call.rs).
pub(crate) fn watch_pipeline_bus(pipeline: &gst::Pipeline) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    watch_pipeline_bus_notify(pipeline, None)
}

/// `watch_pipeline_bus` + an optional one-shot `on_dead` callback fired when the
/// pipeline dies ON ITS OWN (bus Error/EOS — e.g. the shared window was closed).
/// Deliberate teardown never fires it: owners flip the stop flag BEFORE NULLing
/// (and NULL posts no EOS), and the callback is skipped once the flag is set.
pub(crate) fn watch_pipeline_bus_notify(
    pipeline: &gst::Pipeline,
    on_dead: Option<Box<dyn FnOnce() + Send>>,
) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    watch_bus(pipeline, std::sync::Arc::new(PipelineEnd::new(on_dead, None)))
}

/// How a watched pipeline ended ON ITS OWN. Decided once, under one lock, by whichever thread sees it first (the
/// bus thread, or a share's source pad): a pipeline gets `on_resized` or `on_dead`, never both, never twice.
pub(crate) struct PipelineEnd {
    inner: std::sync::Mutex<PipelineEndInner>,
}
struct PipelineEndInner {
    over: bool,
    on_dead: Option<Box<dyn FnOnce() + Send>>,
    on_resized: Option<Box<dyn FnOnce() + Send>>,
}
impl PipelineEnd {
    pub(crate) fn new(on_dead: Option<Box<dyn FnOnce() + Send>>, on_resized: Option<Box<dyn FnOnce() + Send>>) -> Self {
        Self { inner: std::sync::Mutex::new(PipelineEndInner { over: false, on_dead, on_resized }) }
    }
    /// Claim the pipeline's one ending and get the callback to run for it (after this returns: the lock is not
    /// held while it runs). `resized` = the source changed its format; without a resize callback that is a death
    /// like any other. None = it had already ended, or nobody listens.
    pub(crate) fn claim(&self, resized: bool) -> Option<Box<dyn FnOnce() + Send>> {
        let mut g = self.inner.lock().ok()?;
        if g.over {
            return None;
        }
        g.over = true;
        let cb = if resized { g.on_resized.take().or_else(|| g.on_dead.take()) } else { g.on_dead.take() };
        g.on_resized = None;
        g.on_dead = None;
        cb
    }
}

/// [`watch_pipeline_bus_notify`] for a SCREEN SHARE, plus `on_resized`: fired once, INSTEAD of `on_dead`, when the
/// source changed its format mid-stream (a shared window changed size). pipewiresrc cannot follow that, so the
/// owner restarts the capture on the same portal session. Two forms, both seen on KWin 6.8.2: a bus error
/// (gstpipewire 1.4, capture.rs `source_format_changed`), or caps of another size at the source pad and then a
/// stalled stream with no error at all (gstpipewire 1.6). The size is watched from before the capture played
/// ([`install_source_size_watch`], call.rs), so a change that came before this call is reported by it too.
pub(crate) fn watch_share_bus(
    pipeline: &gst::Pipeline,
    on_dead: Option<Box<dyn FnOnce() + Send>>,
    on_resized: Option<Box<dyn FnOnce() + Send>>,
) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let watch_size = on_resized.is_some();
    let end = std::sync::Arc::new(PipelineEnd::new(on_dead, on_resized));
    let stop = watch_bus(pipeline, end.clone());
    if watch_size {
        watch_source_size(pipeline, stop.clone(), end);
    }
    stop
}

/// The size of a capture's source, watched from BEFORE the capture plays (call.rs installs it on every share
/// pipeline it is about to start): the first caps give the size, caps of another size later are a change. The
/// share's watcher ([`watch_share_bus`]) attaches to it once the share is published, and is told at once when the
/// change came before that. (A probe added to a running pad does not replay the caps that went by, and the pad's
/// current caps read next to it can already be the changed ones: either way a resize in that gap, which
/// gstpipewire 1.6 follows with a stalled stream and no error, would go unseen.)
pub(crate) struct SourceSizeWatch {
    state: std::sync::Mutex<SourceSizeState>,
}
type SizeChangeFn = Box<dyn FnOnce((i32, i32), (i32, i32)) + Send>;
#[derive(Default)]
struct SourceSizeState {
    first: Option<(i32, i32)>,
    changed: Option<((i32, i32), (i32, i32))>,
    on_change: Option<SizeChangeFn>,
}
impl SourceSizeWatch {
    fn saw(&self, now: (i32, i32)) {
        let fire = {
            let Ok(mut st) = self.state.lock() else { return };
            match (st.first, st.changed) {
                (None, _) => {
                    st.first = Some(now);
                    None
                }
                (Some(was), None) if was != now => {
                    st.changed = Some((was, now));
                    st.on_change.take().map(|cb| (cb, was))
                }
                _ => None,
            }
        };
        if let Some((cb, was)) = fire {
            cb(was, now); // (outside the lock)
        }
    }
    /// Run `cb(was, now)` when the size changes; at once when it already has.
    fn on_change(&self, cb: SizeChangeFn) {
        let already = {
            let Ok(mut st) = self.state.lock() else { return };
            match st.changed {
                Some(c) => Some((cb, c)),
                None => {
                    st.on_change = Some(cb);
                    None
                }
            }
        };
        if let Some((cb, (was, now))) = already {
            cb(was, now);
        }
    }
}

/// The watches of the pipelines that have one, by pipeline (weak: an entry goes with its pipeline).
fn source_size_watches() -> &'static std::sync::Mutex<Vec<(gst::glib::WeakRef<gst::Pipeline>, std::sync::Arc<SourceSizeWatch>)>> {
    static W: std::sync::OnceLock<std::sync::Mutex<Vec<(gst::glib::WeakRef<gst::Pipeline>, std::sync::Arc<SourceSizeWatch>)>>> = std::sync::OnceLock::new();
    W.get_or_init(Default::default)
}

/// Start watching the size of `pipeline`'s source. Call it BEFORE the pipeline plays; once per pipeline (a second
/// call returns the first watch).
pub(crate) fn install_source_size_watch(pipeline: &gst::Pipeline) -> Option<std::sync::Arc<SourceSizeWatch>> {
    let mut all = source_size_watches().lock().ok()?;
    all.retain(|(p, _)| p.upgrade().is_some());
    if let Some((_, w)) = all.iter().find(|(p, _)| p.upgrade().as_ref() == Some(pipeline)) {
        return Some(w.clone());
    }
    let pad = pipeline.iterate_sources().into_iter().flatten().next().and_then(|e| e.static_pad("src"))?;
    fn size_of(caps: &gst::CapsRef) -> Option<(i32, i32)> {
        let s = caps.structure(0)?;
        Some((s.get::<i32>("width").ok()?, s.get::<i32>("height").ok()?))
    }
    let watch = std::sync::Arc::new(SourceSizeWatch { state: Default::default() });
    // (a pipeline that already plays, e.g. a watcher installed without this call before: the size it has now)
    if let Some(now) = pad.current_caps().as_deref().and_then(size_of) {
        watch.saw(now);
    }
    let w = watch.clone();
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        if let Some(gst::PadProbeData::Event(ev)) = &info.data {
            if let gst::EventView::Caps(c) = ev.view() {
                if let Some(now) = size_of(c.caps()) {
                    w.saw(now);
                }
            }
        }
        gst::PadProbeReturn::Ok
    });
    all.push((pipeline.downgrade(), watch.clone()));
    Some(watch)
}

/// The source-pad half of [`watch_share_bus`]: a source that changed size (now, or since the capture started)
/// claims the pipeline's end.
fn watch_source_size(pipeline: &gst::Pipeline, stop: std::sync::Arc<std::sync::atomic::AtomicBool>, end: std::sync::Arc<PipelineEnd>) {
    let Some(watch) = install_source_size_watch(pipeline) else { return };
    watch.on_change(Box::new(move |was, now| {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if let Some(cb) = end.claim(true) {
            eprintln!("[lk] the share's source changed size mid-stream: {}x{} -> {}x{}", was.0, was.1, now.0, now.1);
            cb();
        }
    }));
}

fn watch_bus(pipeline: &gst::Pipeline, end: std::sync::Arc<PipelineEnd>) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let Some(bus) = pipeline.bus() else { return stop };
    let stop_w = stop.clone();
    std::thread::spawn(move || {
        use gst::MessageView;
        loop {
            if stop_w.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(500)) else {
                continue;
            };
            match msg.view() {
                MessageView::Error(e) => {
                    let why = format!("error: {} ({:?})", e.error(), e.debug());
                    eprintln!("[lk] capture gst ERROR: {} ({:?})", e.error(), e.debug());
                    #[cfg(not(windows))]
                    crate::capture::note_buffer_refusal(&why);
                    #[cfg(not(windows))]
                    let resized = crate::capture::source_format_changed(&why);
                    #[cfg(windows)]
                    let resized = {
                        let _ = &why;
                        false
                    };
                    if !stop_w.load(std::sync::atomic::Ordering::Relaxed) {
                        if let Some(cb) = end.claim(resized) {
                            cb();
                        }
                    }
                    break;
                }
                MessageView::Eos(_) => {
                    eprintln!("[lk] capture gst EOS");
                    if !stop_w.load(std::sync::atomic::Ordering::Relaxed) {
                        if let Some(cb) = end.claim(false) {
                            cb();
                        }
                    }
                    break;
                }
                _ => {}
            }
        }
    });
    stop
}

/// Pull each I420 sample and hand it to the LiveKit `NativeVideoSource`.
///
/// KEEPALIVE (the blank-screen-share fix): a Wayland/portal screen capture is DAMAGE-DRIVEN
/// — a screen whose content isn't changing produces NO frames at all (`pipewiresrc`'s own
/// `keepalive-time` resend does not survive `videorate`/libwebrtc's frame pacing). libwebrtc
/// needs a CONTINUOUS frame feed: with the source silent the encoder starves, so it emits
/// exactly ONE keyframe and then nothing, peers PLI-storm for a picture that never comes, and
/// the share renders as a permanently BLANK tile. (Reproduced verbatim on the dev laptop:
/// idle screen => `[lk-stats] 0x0@0 key=1` forever — the user's exact log.)
///
/// So we re-push the LAST captured frame on a timer whenever the capture goes quiet. A static
/// duplicate costs the encoder almost nothing (a few-byte P-frame) but keeps the stream alive,
/// keeps peers' decoders fed, and lets NVENC answer a PLI with a fresh keyframe. This mirrors
/// what the mic feeder already does for audio (concealment frames on underrun).
///
/// The repeater self-terminates: it holds only a Weak ref to the pipeline, so when the share
/// stops (pipeline NULLed + dropped) the upgrade fails and the thread exits — no handle
/// plumbing, no leak per share/camera toggle.
pub(crate) fn wire_appsink_to_source(appsink: &gstreamer_app::AppSink, source: NativeVideoSource) {
    wire_appsink_to_source_ext(appsink, source, "video", None)
}

/// 0.8.28: the labelled form. `label` names the feeder in the keepalive log line
/// (camera / share — "capture quiet" used to read the same for both, which misled triage), and
/// `on_quiet` is called ONCE per stall, after `QUIET_HOOK_MS` without a real frame while the
/// pipeline still reports PLAYING and at least one frame was seen before (a camera that stops
/// mid-call — a field user's webcam froze for 30+ s stretches, 27 times in one night; the repeater
/// dutifully kept the frozen picture alive for everyone). Re-armed when frames flow again.
pub(crate) fn wire_appsink_to_source_ext(
    appsink: &gstreamer_app::AppSink,
    source: NativeVideoSource,
    label: &'static str,
    on_quiet: Option<std::sync::Arc<dyn Fn(u64) + Send + Sync>>,
) {
    let frame_count = std::sync::atomic::AtomicU64::new(0);
    // Last frame (I420 planes + dims), shared with the repeater thread below.
    let last: std::sync::Arc<std::sync::Mutex<Option<(Vec<u8>, Vec<u8>, Vec<u8>, u32, u32)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    // Millis (monotonic-ish) of the most recent push, so the repeater only fires when the
    // real capture has gone quiet — it never competes with a live, moving screen.
    let last_push = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let started = std::time::Instant::now();
    let now_ms = move || started.elapsed().as_millis() as u64;

    // ── Frame PACING (tinhat-capture-pts-v1) ────────────────────────────────────────────
    // Screen-share frames used to go out with `timestamp_us: 0`, which makes the SDK stamp
    // each one with SystemTime::now() at the moment the appsink callback runs — i.e. with
    // its ARRIVAL time, not the time it was captured.
    //
    // That is indistinguishable from correct while the GPU is idle, because frames arrive
    // as evenly as they were captured. Under a GPU-bound game it is not: the portal
    // DMABuf import, cudaconvertscale and download all queue behind the game's work, so
    // frames land in CLUMPS — several within a couple of milliseconds, then a long gap.
    // Stamping arrival times bakes that jitter into the encoder's timeline, so the pacer
    // and the receiver faithfully reproduce judder even though every individual frame is
    // encoded at full quality. Which is exactly the reported symptom: per-frame quality
    // fine, motion jittery, and only in GPU-heavy games.
    //
    // `videorate` upstream has already snapped PTS onto a clean fixed-fps grid, so the
    // capture timeline is the honest one. Re-base it onto the wall clock of the first
    // frame to stay in the epoch the SDK expects (micros since UNIX epoch), and keep it
    // strictly increasing — a non-monotonic capture timestamp is worse than jitter.
    //
    // TINHAT_CAPTURE_ARRIVAL_TS=1 restores the old arrival-time behaviour.
    let arrival_ts_mode = std::env::var_os("TINHAT_CAPTURE_ARRIVAL_TS").is_some();
    if arrival_ts_mode {
        eprintln!("[lk] TINHAT_CAPTURE_ARRIVAL_TS=1 — stamping frames on arrival (pre-0.8.1 behaviour)");
    }
    // the capture -> wall mapping (re-bases on a backwards or far jump: see CaptureClock)
    let clock: std::sync::Arc<std::sync::Mutex<CaptureClock>> = Default::default();
    // Rolling evidence for the next "it is still jittery" report: how far apart the
    // CAPTURE clock and the ARRIVAL clock drift. Big numbers here mean the capture chain
    // is being starved, and say so without needing a profiler on the user's machine.
    let jitter_sum_us = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let jitter_max_us = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let jitter_n = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    // wall µs of the last [lk/pacing] report, for the delivered rate
    let report_at = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let prev_arrival_us = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let prev_pts_us = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let (clock_cb, clock_rep) = (clock.clone(), clock.clone());
    let (jsum_cb, jmax_cb, jn_cb, report_cb) = (jitter_sum_us.clone(), jitter_max_us.clone(), jitter_n.clone(), report_at.clone());
    let (parr_cb, ppts_cb) = (prev_arrival_us.clone(), prev_pts_us.clone());

    let last_cb = last.clone();
    // Throttle for the local share preview (see crate::call::local_preview_wanted).
    let preview_last = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let preview_cb = preview_last.clone();
    let push_cb = last_push.clone();
    let now_cb = now_ms;
    let source_rep = source.clone(); // for the repeater thread (the callback consumes `source`)
    appsink.set_callbacks(
        gstreamer_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                let caps = sample.caps().ok_or(gst::FlowError::Error)?;
                let info =
                    gstreamer_video::VideoInfo::from_caps(caps).map_err(|_| gst::FlowError::Error)?;
                let src_frame = gstreamer_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info)
                    .map_err(|_| gst::FlowError::Error)?;

                let w = info.width();
                let h = info.height();
                // Periodic counter (not just the first frame) so a live test reveals
                // whether frames KEEP flowing to the encoder vs stalling after one.
                let n = frame_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n == 0 {
                    eprintln!("[lk] first capture frame {w}x{h} — feeding encoder");
                } else if n % 150 == 0 {
                    eprintln!("[lk] fed {n} frames to encoder ({w}x{h})");
                }
                let mut dst = I420Buffer::new(w, h);
                copy_i420(&src_frame, &info, &mut dst, w, h);

                // Stash a copy of this frame so the repeater can re-push it if the screen
                // goes static (cheap: only on real capture frames, not on repeats).
                {
                    let (sy, su, sv) = dst.strides();
                    let (dy, du, dv) = dst.data();
                    let mut g = last_cb.lock().unwrap();
                    *g = Some((
                        dy[..(sy as usize * h as usize).min(dy.len())].to_vec(),
                        du[..(su as usize * ((h as usize + 1) / 2)).min(du.len())].to_vec(),
                        dv[..(sv as usize * ((h as usize + 1) / 2)).min(dv.len())].to_vec(),
                        w,
                        h,
                    ));
                }
                push_cb.store(now_cb(), std::sync::atomic::Ordering::Relaxed);
                // The stream popover's live preview of what we're sending — a
                // ~5 fps RGBA copy to the PiP router, only while a viewer asked for it.
                if crate::call::local_preview_wanted() {
                    let t = now_cb();
                    if t.saturating_sub(preview_cb.load(std::sync::atomic::Ordering::Relaxed)) >= 200 {
                        preview_cb.store(t, std::sync::atomic::Ordering::Relaxed);
                        let (sy, su, sv) = dst.strides();
                        let (dy, du, dv) = dst.data();
                        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
                        livekit::webrtc::native::yuv_helper::i420_to_abgr(
                            dy, sy, du, su, dv, sv, &mut rgba, w * 4, w as i32, h as i32,
                        );
                        crate::call::route_local_frame(crate::call::LOCAL_SHARE_PREVIEW_ID, w, h, rgba);
                    }
                }

                // Capture-clock timestamp (see tinhat-capture-pts-v1 above and CaptureClock). Falls back to
                // 0 (= SDK stamps on arrival) when the source gives us no PTS. Arrival is on a monotonic clock.
                let now_us = mono_epoch_us();
                // u64 ns -> i64 µs without a wrap (u64::MAX ns / 1000 fits an i64)
                let pts_us = buffer.pts().map(|t| (t.nseconds() / 1000) as i64);
                // Stamp AND submit under the clock's lock: the keepalive repeater stamps from the same clock, and
                // the order libwebrtc sees must be the order the stamps were handed out.
                let mut clock = clock_cb.lock().unwrap_or_else(|e| e.into_inner());
                let (stamp_us, rebased) = match pts_us {
                    _ if arrival_ts_mode => (0, None),
                    Some(pts) => clock.stamp(pts, now_us),
                    // no PTS: still this clock's timeline (the SDK's own clock would be a second one)
                    None => (clock.stamp_no_pts(now_us), None),
                };
                if let Some(jump_ms) = rebased {
                    // said at once (the 150-frame report would hide WHEN); a storm is summarised there
                    if clock.stats.rebased_back + clock.stats.rebased_jump <= 3 {
                        eprintln!(
                            "[lk/pacing] capture PTS {} by {} ms between two frames — re-based the frame timeline (no frame dropped)",
                            if jump_ms < 0 { "went back" } else { "jumped ahead" },
                            jump_ms.abs()
                        );
                    }
                }
                if let (Some(pts), false) = (pts_us, arrival_ts_mode) {
                    // Measure how badly delivery is clumping vs the capture cadence (signed; a pair across a
                    // re-base or a reset is not a skew sample).
                    let pa = parr_cb.swap(now_us, std::sync::atomic::Ordering::Relaxed);
                    let pp = ppts_cb.swap(pts, std::sync::atomic::Ordering::Relaxed);
                    if pa != 0 && rebased.is_none() {
                        if let Some(skew) = delivery_skew_us(pa, now_us, pp, pts) {
                            jsum_cb.fetch_add(skew, std::sync::atomic::Ordering::Relaxed);
                            jmax_cb.fetch_max(skew, std::sync::atomic::Ordering::Relaxed);
                            jn_cb.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
                let report = if n > 0 && n % 150 == 0 { Some(clock.take_stats()) } else { None };
                let frame = VideoFrame {
                    rotation: VideoRotation::VideoRotation0,
                    timestamp_us: stamp_us,
                    frame_metadata: None,
                    buffer: dst,
                };
                source.capture_frame(&frame);
                VIDEO_FRAMES_FED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                drop(clock);
                if let Some(st) = report {
                    let sum = jsum_cb.swap(0, std::sync::atomic::Ordering::Relaxed);
                    let max = jmax_cb.swap(0, std::sync::atomic::Ordering::Relaxed);
                    let cnt = jn_cb.swap(0, std::sync::atomic::Ordering::Relaxed);
                    let since = report_cb.swap(now_us, std::sync::atomic::Ordering::Relaxed);
                    let rate = if since > 0 && now_us > since { format!("{:.1} fps", 150.0 * 1e6 / (now_us - since) as f64) } else { "-".into() };
                    let fixes = if st == ClockStats::default() {
                        "timeline clean".to_string()
                    } else {
                        format!(
                            "timeline: re-based {} (PTS went back {}, jumped ahead {}; last {} ms), re-anchored {}, nudged {}, keepalive repeats {}, no PTS {}",
                            st.rebased_back + st.rebased_jump,
                            st.rebased_back,
                            st.rebased_jump,
                            st.last_jump_ms.map(|j| j.to_string()).unwrap_or_else(|| "-".into()),
                            st.reanchored,
                            st.nudged,
                            st.repeats,
                            st.no_pts
                        )
                    };
                    eprintln!(
                        "[lk/pacing] last 150 frames: mean delivery-vs-capture skew {:.1}ms, worst {:.1}ms; {rate} to the encoder; {fixes}",
                        if cnt > 0 { sum as f64 / cnt as f64 / 1000.0 } else { 0.0 },
                        max as f64 / 1000.0
                    );
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );

    // ── The keepalive repeater ────────────────────────────────────────────────────────
    // Re-push the last frame whenever the capture has been quiet for QUIET_MS. ~10/s is
    // plenty to hold a stream open + satisfy PLIs, and is inaudible in CPU/bitrate terms
    // for a still image.
    const QUIET_MS: u64 = 200; // no real frame for this long => the screen is static
    const QUIET_HOOK_MS: u64 = 3000; // 0.8.28: this long with a frame seen before => a stalled capture
    const TICK: std::time::Duration = std::time::Duration::from_millis(100);
    let weak_sink = appsink.downgrade();
    std::thread::spawn(move || {
        let mut repeats: u64 = 0;
        let mut quiet_hook_fired = false;
        loop {
            std::thread::sleep(TICK);
            // Pipeline gone (share stopped / camera off) -> the appsink is dropped -> exit.
            let Some(sink) = weak_sink.upgrade() else { break };
            if sink.current_state() != gst::State::Playing {
                // Paused (e.g. camera muted): don't repeat, but keep waiting.
                continue;
            }
            let quiet = now_ms().saturating_sub(last_push.load(std::sync::atomic::Ordering::Relaxed));
            if quiet < QUIET_MS {
                quiet_hook_fired = false; // frames again — re-arm the stall hook
                continue; // the real screen is producing frames — stay out of the way
            }
            let snapshot = { last.lock().unwrap().clone() };
            let Some((py, pu, pv, w, h)) = snapshot else { continue };
            // 0.8.28: a stalled capture, not a static screen — tell the owner once.
            if !quiet_hook_fired && quiet >= QUIET_HOOK_MS {
                if let Some(cb) = on_quiet.as_ref() {
                    quiet_hook_fired = true;
                    eprintln!("[lk] keepalive({label}): capture quiet for {quiet} ms — asking the owner to restart it");
                    cb(quiet);
                }
            }
            let mut dst = I420Buffer::new(w, h);
            {
                let (sy, su, sv) = dst.strides();
                let (dy, du, dv) = dst.data_mut();
                let cp = |src: &[u8], dst: &mut [u8], stride: u32, rows: usize| {
                    let n = (stride as usize * rows).min(src.len()).min(dst.len());
                    dst[..n].copy_from_slice(&src[..n]);
                };
                cp(&py, dy, sy, h as usize);
                cp(&pu, du, su, (h as usize + 1) / 2);
                cp(&pv, dv, sv, (h as usize + 1) / 2);
            }
            // 12.1.4: stamped by the feeder's own clock (never before the last capture stamp) and submitted under
            // its lock, so a repeat can't land out of order with a resuming capture. The SDK's own clock (stamp 0)
            // is a different timeline. Arrival-time mode keeps 0, like its captures.
            let mut clock = clock_rep.lock().unwrap_or_else(|e| e.into_inner());
            let ts = if arrival_ts_mode { 0 } else { clock.stamp_repeat(mono_epoch_us()) };
            let frame = VideoFrame {
                rotation: VideoRotation::VideoRotation0,
                timestamp_us: ts,
                frame_metadata: None,
                buffer: dst,
            };
            source_rep.capture_frame(&frame);
            VIDEO_FRAMES_FED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            drop(clock);
            repeats += 1;
            // Neutral wording — this repeater is wired to BOTH the camera and the
            // screen publish ("screen static" on a frozen camera misled 2026-08-20
            // triage), and the first repeat logs too so a real capture freeze is
            // visible from its first 200ms instead of its 10th cumulative second.
            if repeats == 1 || repeats % 100 == 0 {
                eprintln!("[lk] keepalive({label}): capture quiet — re-pushed last frame {repeats}x (stream stays alive)");
            }
        }
    });
}

/// 12.1.12: every video frame handed to libwebrtc by wire_appsink_to_source_ext (camera + share, keepalive repeats included), for
/// the app's [mem] log line (memory growth per fed frame).
static VIDEO_FRAMES_FED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn video_frames_fed() -> u64 {
    VIDEO_FRAMES_FED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Copy a GStreamer I420 frame (with its strides) into a LiveKit I420Buffer
/// (with its own strides), plane by plane, row by row.
fn copy_i420(
    src: &gstreamer_video::VideoFrameRef<&gst::BufferRef>,
    info: &gstreamer_video::VideoInfo,
    dst: &mut I420Buffer,
    w: u32,
    h: u32,
) {
    // VideoFrameExt brings plane_stride()/info() into scope (they reflect the MAPPED
    // frame's real strides, honoring any GstVideoMeta padding — unlike the caps info).
    use gstreamer_video::prelude::VideoFrameExt;
    let (dst_sy, dst_su, dst_sv) = dst.strides();
    let (dy, du, dv) = dst.data_mut();
    // Use the FRAME's actual plane strides — v4l2/videoscale buffers are commonly
    // row-padded, and reading them at the unpadded caps stride shears the image
    // (green/magenta horizontal tearing). `info` is kept for the API/signature.
    let _ = info;
    let src_strides = src.plane_stride(); // &[i32], one per plane (real, padded)
    let cw = (w as usize + 1) / 2; // chroma width
    let ch = (h as usize + 1) / 2; // chroma height
    let planes: [(usize, usize, &mut [u8], usize, usize); 3] = [
        (0, w as usize, dy, dst_sy as usize, h as usize),
        (1, cw, du, dst_su as usize, ch),
        (2, cw, dv, dst_sv as usize, ch),
    ];
    for (plane, row_bytes, dst_plane, dst_stride, rows) in planes {
        let src_plane = src.plane_data(plane as u32).unwrap_or(&[]);
        let src_stride = *src_strides.get(plane).unwrap_or(&0) as usize;
        let copy = row_bytes.min(src_stride).min(dst_stride);
        for row in 0..rows {
            let s = row * src_stride;
            let d = row * dst_stride;
            if s + copy <= src_plane.len() && d + copy <= dst_plane.len() {
                dst_plane[d..d + copy].copy_from_slice(&src_plane[s..s + copy]);
            }
        }
    }
}

/// The capture clock of a share/camera feeder: maps a capture PTS onto the epoch WebRTC expects (micros since the UNIX
/// epoch) so the SPACING comes from the capture timeline (which `videorate` has already snapped to a fixed-fps grid)
/// while the EPOCH comes from the clock. Delivery jitter (frames landing in clumps because a game is monopolising the
/// GPU) then no longer reaches the encoder's timeline. See `tinhat-capture-pts-v1`.
///
/// 12.1.4 (BUG-20261030 finding 1): it RE-BASES instead of clinging to a broken mapping. 12.1.3 kept the result
/// strictly increasing by stamping `prev + 1 µs` whenever the mapping said "earlier". After a capture hiccup one frame
/// carried a wrapped PTS (a slightly negative running time read as u64 nanoseconds: ~584 years ahead); it became
/// `prev`, and every later frame was stamped 1 µs after it, for the rest of the session; libwebrtc then encoded about
/// half the frames: "the share settles back to ~30 fps".
///
/// A DISCONTINUITY is judged from the PTS step against the arrival step, both from this feeder (arrival = a monotonic
/// clock anchored once to the epoch, so wall-clock steps and drift can't trigger it): the PTS went back by more than
/// `BACK_TOL_US`, or moved forward `JUMP_US` more than real time did. A discontinuity starts a new mapping one frame
/// step after the previous stamp. A frame that merely maps to before the previous stamp (keepalive repeats or a
/// drained backlog ran ahead) is re-anchored after it once (more than `BACK_TOL_US` behind) or nudged by 1 µs
/// (within it). Nothing is dropped; every correction is counted by reason. Stamps never decrease, including the
/// keepalive's ([`Self::stamp_repeat`]).
#[derive(Debug, Default)]
pub(crate) struct CaptureClock {
    /// (capture PTS µs, stamp µs) the mapping is anchored at
    base: Option<(i64, i64)>,
    /// the previous capture frame's (PTS µs, arrival µs)
    prev: Option<(i64, i64)>,
    /// the last stamp handed out (µs since the epoch); 0 = none yet
    last: i64,
    /// the last plausible stamp-to-stamp spacing (µs), the step a re-base continues with
    step: i64,
    pub stats: ClockStats,
}

/// What the capture clock had to correct since the last report (see [`CaptureClock::take_stats`]).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ClockStats {
    /// re-based: the capture PTS went back (a capture restart or a reset clock)
    pub rebased_back: u64,
    /// re-based: the capture PTS jumped forward far more than time passed (a wrapped PTS, a clock change)
    pub rebased_jump: u64,
    /// re-anchored: the frame mapped to well before the previous stamp (repeats or a backlog ran ahead)
    pub reanchored: u64,
    /// a tiny regression (within the tolerance) nudged to 1 µs after the previous stamp
    pub nudged: u64,
    /// keepalive repeats stamped
    pub repeats: u64,
    /// capture frames that came without a PTS (stamped on arrival, by this clock)
    pub no_pts: u64,
    /// the PTS step of the last re-base in ms (signed: negative = went back)
    pub last_jump_ms: Option<i64>,
}

impl CaptureClock {
    /// The PTS may run ahead of real time by this much between two frames before it counts as a jump.
    pub(crate) const JUMP_US: i64 = 1_000_000;
    /// A backwards step up to this much is jitter; beyond it the capture clock restarted.
    pub(crate) const BACK_TOL_US: i64 = 50_000;
    const DEFAULT_STEP_US: i64 = 16_667;

    /// The stamp for a capture frame with PTS `pts_us` that arrived at `now_us` (monotonic, epoch-anchored); and the
    /// PTS step in ms when this frame re-based the mapping.
    pub(crate) fn stamp(&mut self, pts_us: i64, now_us: i64) -> (i64, Option<i64>) {
        #[cfg(test)]
        if LEGACY_RULE_FOR_LAB.load(std::sync::atomic::Ordering::SeqCst) {
            // 12.1.3's rule, for the lab's side-by-side run only
            let (p0, w0) = *self.base.get_or_insert((pts_us, now_us));
            let want = w0.saturating_add(pts_us.saturating_sub(p0));
            let ts = if want <= self.last { self.last.saturating_add(1) } else { want };
            self.last = ts;
            return (ts, None);
        }
        let prev = self.prev.replace((pts_us, now_us));
        let Some((base_pts, base_ts)) = self.base else {
            self.base = Some((pts_us, now_us.max(self.next_after_last())));
            let ts = self.base.unwrap().1;
            return (self.advance(ts), None);
        };
        if let Some((ppts, parr)) = prev {
            let dp = pts_us.saturating_sub(ppts);
            let da = now_us.saturating_sub(parr).max(0);
            if dp < -Self::BACK_TOL_US || dp > da.saturating_add(Self::JUMP_US) {
                if dp < 0 {
                    self.stats.rebased_back += 1;
                } else {
                    self.stats.rebased_jump += 1;
                }
                let jump_ms = dp / 1000;
                self.stats.last_jump_ms = Some(jump_ms);
                let ts = now_us.max(self.next_after_last());
                self.base = Some((pts_us, ts));
                return (self.advance(ts), Some(jump_ms));
            }
        }
        let want = base_ts.saturating_add(pts_us.saturating_sub(base_pts));
        if self.last != 0 && want <= self.last {
            if self.last.saturating_sub(want) > Self::BACK_TOL_US {
                self.stats.reanchored += 1;
                let ts = self.next_after_last();
                self.base = Some((pts_us, ts));
                return (self.advance(ts), None);
            }
            self.stats.nudged += 1;
            return (self.advance(self.last.saturating_add(1)), None);
        }
        (self.advance(want), None)
    }

    /// The stamp for a keepalive repeat at `now_us`: the clock's time, never before the previous stamp.
    pub(crate) fn stamp_repeat(&mut self, now_us: i64) -> i64 {
        self.stats.repeats += 1;
        self.stamp_arrival(now_us)
    }

    /// The stamp for a capture frame that came without a PTS: its arrival, never before the previous stamp.
    pub(crate) fn stamp_no_pts(&mut self, now_us: i64) -> i64 {
        self.stats.no_pts += 1;
        self.stamp_arrival(now_us)
    }

    fn stamp_arrival(&mut self, now_us: i64) -> i64 {
        let ts = now_us.max(self.last.saturating_add(1_000));
        self.last = ts;
        ts
    }

    fn next_after_last(&self) -> i64 {
        if self.last == 0 {
            return 0;
        }
        self.last.saturating_add(if self.step > 0 { self.step } else { Self::DEFAULT_STEP_US })
    }

    fn advance(&mut self, ts: i64) -> i64 {
        if self.last != 0 {
            let d = ts.saturating_sub(self.last);
            if (1_000..=100_000).contains(&d) {
                self.step = d;
            }
        }
        self.last = ts;
        ts
    }

    /// The counters since the last call (they reset).
    pub(crate) fn take_stats(&mut self) -> ClockStats {
        std::mem::take(&mut self.stats)
    }
}

/// The lab case runs 12.1.3's stamping rule through the same feeder and SDK path for comparison.
#[cfg(test)]
pub(crate) static LEGACY_RULE_FOR_LAB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Micros since the UNIX epoch on a MONOTONIC clock: the epoch read once per process, then `Instant` (a wall-clock
/// step, e.g. NTP, can't move capture stamps).
pub(crate) fn mono_epoch_us() -> i64 {
    static ANCHOR: std::sync::OnceLock<(std::time::Instant, i64)> = std::sync::OnceLock::new();
    let (t0, e0) = *ANCHOR.get_or_init(|| {
        let e = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0);
        (std::time::Instant::now(), e)
    });
    e0.saturating_add(t0.elapsed().as_micros() as i64)
}

/// The pre-12.1.4 helper's shape (kept for the tests that describe the mapping): one shared clock behind a mutex.
#[cfg(test)]
fn rebase_capture_ts(pts_us: i64, now_us: i64, clock: &std::sync::Mutex<CaptureClock>) -> i64 {
    clock.lock().unwrap().stamp(pts_us, now_us).0
}

/// One delivery-vs-capture skew sample: how much more (or less) wall time passed between two deliveries than capture
/// time between their PTS. Signed maths throughout; None when the pair spans a re-base or the PTS step is not a
/// plausible frame step (a reset or a wrapped PTS would otherwise print a nonsense skew).
pub(crate) fn delivery_skew_us(prev_arrival: i64, arrival: i64, prev_pts: i64, pts: i64) -> Option<i64> {
    let dp = pts.checked_sub(prev_pts)?;
    let da = arrival.checked_sub(prev_arrival)?;
    if !(0..=CaptureClock::JUMP_US).contains(&dp) || !(0..=CaptureClock::JUMP_US).contains(&da) {
        return None;
    }
    Some((da - dp).abs())
}

#[cfg(test)]
mod pacing_tests {
    use super::{delivery_skew_us, rebase_capture_ts, CaptureClock, ClockStats};
    use std::sync::Mutex;

    /// The reported bug in miniature: a 30fps capture whose frames are DELIVERED in
    /// clumps (the GPU is busy) must still leave the encoder on an even 33.3ms cadence.
    /// Stamping arrival times — what `timestamp_us: 0` does — reproduces the clumping,
    /// which is the judder.
    #[test]
    fn clumped_delivery_still_yields_an_even_capture_cadence() {
        let clock = Mutex::new(CaptureClock::default());
        const STEP: i64 = 33_333; // 30fps
        let wall0 = 1_700_000_000_000_000i64;

        // Capture is even; delivery is not: three frames land almost together, then a
        // long stall, repeatedly. This is what a GPU-bound game does to the portal.
        let delivery_offsets = [0i64, 1_000, 2_000, 130_000, 131_000, 132_000, 260_000];
        let mut out = Vec::new();
        for (i, off) in delivery_offsets.iter().enumerate() {
            let pts = i as i64 * STEP;
            out.push(rebase_capture_ts(pts, wall0 + off, &clock));
        }

        for w in out.windows(2) {
            let d = w[1] - w[0];
            assert_eq!(d, STEP, "capture cadence must stay even, got {d}us between frames");
        }
        // And the arrival times it replaced were emphatically not even.
        let worst = delivery_offsets
            .windows(2)
            .map(|w| (w[1] - w[0] - STEP).abs())
            .max()
            .unwrap();
        assert!(worst > 90_000, "the test's own delivery pattern should be badly clumped");
    }

    /// A capture clock that steps backwards (source restart, portal renegotiation) must
    /// never emit a regressing timestamp — WebRTC drops those frames outright, turning a
    /// glitch into a freeze.
    #[test]
    fn timestamps_never_regress() {
        let clock = Mutex::new(CaptureClock::default());
        let wall0 = 1_700_000_000_000_000i64;
        let a = rebase_capture_ts(100_000, wall0, &clock);
        let b = rebase_capture_ts(133_333, wall0 + 33_000, &clock);
        let c = rebase_capture_ts(0, wall0 + 66_000, &clock); // PTS jumped back
        let d = rebase_capture_ts(33_333, wall0 + 99_000, &clock);
        assert!(b > a, "normal progression");
        assert!(c > b, "a backwards PTS must still move the stamp forward");
        assert!(d > c, "and recovery must keep moving forward");
        // 12.1.4: and recovery keeps the real spacing, not 1 µs steps
        assert_eq!(d - c, 33_333, "after the jump back the capture spacing continues");
    }

    const F60: i64 = 16_667;
    const WALL0: i64 = 1_790_000_000_000_000;
    /// A wrapped PTS: a running time of -9.3 s read as u64 nanoseconds, in µs (a 12.1.3 field log: the skew line
    /// printed 18446734725993 ms).
    const WRAPPED_US: i64 = ((u64::MAX - 9_300_000_000) / 1000) as i64;

    /// What 12.1.3 did: never go backwards by stamping prev + 1 µs (kept here to show the failure).
    fn old_rule(pts: i64, now: i64, base: &mut Option<(i64, i64)>, last: &mut i64) -> i64 {
        let (p0, w0) = *base.get_or_insert((pts, now));
        let want = w0 + (pts - p0);
        let ts = if want <= *last { *last + 1 } else { want };
        *last = ts;
        ts
    }

    /// BUG-20261030 finding 1 in miniature: 60 fps, ONE frame with a wrapped PTS, then normal frames again.
    #[test]
    fn a_wrapped_pts_does_not_poison_the_timeline() {
        let frames: Vec<(i64, i64)> = (0..240i64)
            .map(|i| {
                let pts = if i == 120 { WRAPPED_US } else { i * F60 };
                (pts, WALL0 + i * F60 + 300) // delivered 0.3 ms after capture
            })
            .collect();
        let mut clock = CaptureClock::default();
        let new: Vec<i64> = frames.iter().map(|&(p, w)| clock.stamp(p, w).0).collect();
        let (mut base, mut last) = (None, 0i64);
        let old: Vec<i64> = frames.iter().map(|&(p, w)| old_rule(p, w, &mut base, &mut last)).collect();

        assert!(new.windows(2).all(|w| w[1] > w[0]), "strictly increasing");
        // after the bad frame: real 60 fps spacing again, and the stamps stay near the wall clock
        for w in new[122..].windows(2) {
            assert_eq!(w[1] - w[0], F60);
        }
        let (_, wall_last) = frames[239];
        assert!((new[239] - wall_last).abs() < 100_000, "stamp {} vs wall {wall_last}", new[239]);
        let st = clock.take_stats();
        assert_eq!((st.rebased_jump, st.rebased_back), (1, 1), "{st:?}");
        // 12.1.3's rule: 1 µs apart for the rest of the session (what libwebrtc's frame-rate limiter then halved)
        assert!(old[122..].windows(2).all(|w| w[1] - w[0] == 1), "the old rule stamped 1 µs steps");
        assert!(old[239] - wall_last > 1_000_000_000_000, "and centuries ahead of the wall clock");
    }

    /// A PTS reset (the capture restarted its clock at 0) mid-share: one re-base, spacing kept.
    #[test]
    fn a_pts_reset_rebases_once_and_keeps_the_spacing() {
        let mut clock = CaptureClock::default();
        let mut out = Vec::new();
        for i in 0..200i64 {
            let pts = if i < 100 { 5_000_000 + i * F60 } else { (i - 100) * F60 };
            out.push(clock.stamp(pts, WALL0 + i * F60).0);
        }
        assert!(out.windows(2).all(|w| w[1] - w[0] == F60), "even spacing straight through the reset");
        let st = clock.take_stats();
        assert_eq!((st.rebased_back, st.rebased_jump, st.nudged), (1, 0, 0), "{st:?}");
        assert_eq!(st.last_jump_ms, Some(-6_650)); // 5 s of PTS + the 99 frames already mapped
        assert_eq!(clock.take_stats(), ClockStats::default(), "counters reset after a report");
    }

    /// Jitter backwards within the tolerance is nudged, not re-based; a far forward jump re-bases.
    #[test]
    fn small_regressions_nudge_far_jumps_rebase() {
        let mut clock = CaptureClock::default();
        let a = clock.stamp(1_000_000, WALL0).0;
        let b = clock.stamp(1_000_000 - 10_000, WALL0 + F60).0; // 10 ms back: jitter
        assert_eq!(b, a + 1);
        let c = clock.stamp(1_000_000 + 5_000_000, WALL0 + 2 * F60).0; // 5 s ahead of the wall clock
        assert!(c > b && c - b < 100_000, "re-based next to the previous stamp, not 5 s ahead");
        let st = clock.take_stats();
        assert_eq!((st.nudged, st.rebased_jump, st.rebased_back), (1, 1, 0), "{st:?}");
    }

    /// Astra (12.1.4 review): a drained backlog (frames delivered 2 s late, then in a burst) must not re-base over and
    /// over; it re-anchors at most once and the spacing stays the capture spacing.
    #[test]
    fn a_drained_backlog_does_not_rebase_in_a_loop() {
        let mut clock = CaptureClock::default();
        let mut out = Vec::new();
        for i in 0..300i64 {
            // frames 100..220 arrive in a burst 2 s late, 1 ms apart; the rest on time
            let now = if (100..220).contains(&i) { WALL0 + 100 * F60 + 2_000_000 + (i - 100) * 1_000 } else { WALL0 + i * F60 + 2_000_000 };
            out.push(clock.stamp(i * F60, now).0);
        }
        assert!(out.windows(2).all(|w| w[1] > w[0]));
        let st = clock.take_stats();
        assert_eq!(st.rebased_back + st.rebased_jump, 0, "{st:?}");
        assert!(st.reanchored <= 1, "{st:?}");
        assert_eq!(out[299] - out[298], F60);
    }

    /// Keepalive repeats come from the same clock: never before the last capture stamp, and a capture that resumes
    /// after them stays after them.
    #[test]
    fn repeats_and_resumed_captures_stay_in_order() {
        let mut clock = CaptureClock::default();
        let a = clock.stamp(0, WALL0).0;
        let b = clock.stamp(F60, WALL0 + F60).0;
        let r1 = clock.stamp_repeat(WALL0 + 300_000);
        let r2 = clock.stamp_repeat(WALL0 + 400_000);
        // the screen moves again: its PTS (running time) advanced with real time
        let c = clock.stamp(450_000, WALL0 + 450_000).0;
        let d = clock.stamp(450_000 + F60, WALL0 + 450_000 + F60).0;
        assert!(a < b && b < r1 && r1 < r2 && r2 < c && c < d, "{a} {b} {r1} {r2} {c} {d}");
        assert_eq!(d - c, F60);
        assert_eq!(clock.take_stats().repeats, 2);
    }

    /// The skew sample is signed maths and skips pairs that are not a frame step.
    #[test]
    fn skew_is_signed_and_skips_resets() {
        assert_eq!(delivery_skew_us(0, 20_000, 0, F60), Some(20_000 - F60));
        assert_eq!(delivery_skew_us(0, 10_000, 0, F60), Some(F60 - 10_000));
        assert_eq!(delivery_skew_us(0, F60, 5_000_000, 0), None, "PTS went back");
        assert_eq!(delivery_skew_us(0, F60, 0, WRAPPED_US), None, "wrapped PTS");
        assert_eq!(delivery_skew_us(i64::MIN, 0, 0, F60), None, "no overflow");
    }
}

#[cfg(test)]
mod quiet_hook_tests {
    use super::*;

    /// 0.8.28: a camera feeder whose frames stop must fire the quiet hook (≥ 3 s
    /// after the last real frame) while the pipeline still reports PLAYING.
    #[test]
    fn camera_quiet_hook_fires_after_frames_stop() {
        let _ = gst::init();
        // NativeVideoSource::new spawns onto the LiveKit runtime — give this thread one.
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let desc = "videotestsrc num-buffers=6 is-live=true ! \
                    video/x-raw,format=I420,width=64,height=48,framerate=30/1 ! \
                    appsink name=sink emit-signals=false max-buffers=2 drop=true sync=false";
        let pipeline = match gst::parse::launch(desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().unwrap(),
            Err(e) => {
                eprintln!("skipping: {e}");
                return;
            }
        };
        let appsink = pipeline
            .by_name("sink")
            .unwrap()
            .downcast::<gstreamer_app::AppSink>()
            .unwrap();
        let source = NativeVideoSource::new(
            livekit::webrtc::video_source::VideoResolution { width: 64, height: 48 },
            false,
        );
        let fired = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let f2 = fired.clone();
        wire_appsink_to_source_ext(
            &appsink,
            source,
            "camera",
            Some(std::sync::Arc::new(move |q| {
                f2.store(q, std::sync::atomic::Ordering::Relaxed);
            })),
        );
        pipeline.set_state(gst::State::Playing).unwrap();
        let t0 = std::time::Instant::now();
        while fired.load(std::sync::atomic::Ordering::Relaxed) == 0
            && t0.elapsed() < std::time::Duration::from_secs(10)
        {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let q = fired.load(std::sync::atomic::Ordering::Relaxed);
        let _ = pipeline.set_state(gst::State::Null);
        assert!(q >= 3000, "quiet hook did not fire (quiet={q} ms)");
    }
}

/// The capture paths for a source whose size nobody told us (KDE's portal: a window share, often a monitor).
/// A videotestsrc at a field window size (3245x2067 BGRx, from a 10.6.1 log) stands in for the portal stream.
#[cfg(test)]
mod share_capture_tests {
    use super::*;

    /// The share size rule, case by case from the vectors Tin Hat Web runs too (testvectors/share-fit).
    #[test]
    fn share_fit_matches_the_shared_vectors() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testvectors/share-fit/vectors.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cases = v["cases"].as_array().unwrap();
        assert!(cases.len() >= 10);
        let pair = |c: &serde_json::Value, k: &str| (c[k][0].as_u64().unwrap() as u32, c[k][1].as_u64().unwrap() as u32);
        for c in cases {
            let (sw, sh) = pair(c, "src");
            let (bw, bh) = pair(c, "box");
            assert_eq!(fit_even(sw, sh, bw, bh), pair(c, "out"), "{}", c["name"]);
        }
    }

    /// A 21:9 5120x2160 under every share preset: the preset's lines, the screen's aspect, H.264-safe.
    #[test]
    fn ultrawide_keeps_the_preset_lines() {
        for (bw, bh) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let (w, h) = fit_even(5120, 2160, bw, bh);
            assert!(w <= SHARE_MAX_DIM && h <= SHARE_MAX_DIM && w % 16 == 0 && h % 16 == 0, "{w}x{h}");
            if 5120 * bh / 2160 <= SHARE_MAX_DIM {
                assert!(h + 16 > bh, "{bw}x{bh} -> {w}x{h} lost lines");
            } else {
                assert_eq!(w, SHARE_MAX_DIM, "{bw}x{bh} -> {w}x{h}: the long side is the limit");
            }
            let aspect = w as f64 / h as f64;
            assert!((aspect - 5120.0 / 2160.0).abs() < 0.03, "{bw}x{bh} -> {w}x{h} aspect {aspect}");
        }
    }

    const SRC: &str = "videotestsrc is-live=true pattern=smpte ! video/x-raw,format=BGRx,width=3245,height=2067,framerate=60/1";

    /// Run a capture launch line with the first-frame re-pin for a 1920x1080 box; the first sample's size + the
    /// size the re-pin remembered + how many samples arrived in `secs`. None when the pipeline cannot run here.
    fn run(desc: &str, feature: Option<&'static str>, secs: f64) -> Option<((u32, u32), Option<(u32, u32)>, u32)> {
        let _ = gst::init();
        let pipeline = gst::parse::launch(desc).ok()?.downcast::<gst::Pipeline>().ok()?;
        let memo: std::sync::Arc<std::sync::Mutex<Option<(u32, u32)>>> = Default::default();
        install_first_frame_repin(&pipeline, 1920, 1080, feature, memo.clone(), "test");
        let sink = pipeline.by_name("sink")?.downcast::<gstreamer_app::AppSink>().ok()?;
        pipeline.set_state(gst::State::Playing).ok()?;
        let mut first = None;
        let mut n = 0u32;
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs_f64() < secs {
            let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(200)) else { continue };
            let info = gstreamer_video::VideoInfo::from_caps(sample.caps()?).ok()?;
            assert_eq!(info.format(), gstreamer_video::VideoFormat::I420);
            first.get_or_insert((info.width(), info.height()));
            n += 1;
        }
        let _ = pipeline.set_state(gst::State::Null);
        let got = *memo.lock().unwrap();
        Some((first?, got, n))
    }

    /// Auto's 0x0 quality box used to reach the capture builders raw: fit_even(real, 0, 0) = 16x16.
    #[test]
    fn auto_quality_has_a_real_box() {
        let preset = ShareQuality { max_w: 2560, max_h: 1440, ..ShareQuality::default() };
        assert_eq!(share_box(preset), (2560, 1440));
        let auto = ShareQuality { max_w: 0, max_h: 0, ..preset };
        let (w, h) = share_box(auto);
        assert!(w >= 960 && h >= 540, "Auto must fit into the current rung, got {w}x{h}");
        assert_ne!(fit_even(3245, 2067, w, h), (16, 16));
    }

    /// The CPU path: the FIRST frame already comes out at fit_even(real, box) — not the source size, not the box.
    #[test]
    fn cpu_capture_pins_the_first_frame_from_the_real_size() {
        let desc = cpu_capture_desc(SRC, "", 60, cpu_capture_threads());
        let Some((first, memo, n)) = run(&desc, None, 2.0) else {
            eprintln!("skipping: the CPU capture pipeline cannot run here");
            return;
        };
        assert_eq!(first, (1696, 1072), "first frame {first:?} (the field log: 3245x2067 -> 1696x1072)");
        assert_eq!(memo, Some((3245, 2067)));
        eprintln!("cpu capture ({} threads): {n} frames in 2 s", cpu_capture_threads());
        assert!(n > 0);
    }

    /// The GPU path for an unknown size: same first-frame pin, in CUDA memory. Skips without CUDA.
    #[test]
    fn cuda_capture_learns_the_size_from_the_first_frame() {
        let _ = gst::init();
        if !cuda_scale_available() {
            eprintln!("skipping: no CUDA elements");
            return;
        }
        let desc = cuda_learn_desc(SRC, 60);
        let Some((first, memo, n)) = run(&desc, Some("memory:CUDAMemory"), 2.0) else {
            eprintln!("skipping: the CUDA capture pipeline cannot run here (no GPU?)");
            return;
        };
        assert_eq!(first, (1696, 1072), "first frame {first:?} (the field log: 3245x2067 -> 1696x1072)");
        assert_eq!(memo, Some((3245, 2067)));
        eprintln!("cuda capture: {n} frames in 2 s");
        assert!(n > 0);
    }

    /// No NVIDIA (no CUDA filters, bundled NVRTC or not) → the CPU path on Linux whatever the size; with CUDA → GPU.
    #[test]
    fn share_capture_plan_without_nvidia_is_the_cpu_path() {
        // Linux, no CUDA filters: neither GPU variant, size known or not
        assert_eq!(share_capture_plan(true, true, false, false, false, false), (false, false));
        assert_eq!(share_capture_plan(false, true, false, false, false, false), (false, false));
        // Linux with CUDA: GPU when the size is known, GPU-learn when not
        assert_eq!(share_capture_plan(true, true, true, false, false, false), (true, false));
        assert_eq!(share_capture_plan(false, true, true, false, false, false), (false, true));
        // TINHAT_CAPTURE_CPU wins
        assert_eq!(share_capture_plan(true, true, true, false, true, false), (false, false));
        // Windows: D3D11 alone is a GPU path; never the learn variant; the d3d11 flag means nothing on Linux
        assert_eq!(share_capture_plan(true, true, false, true, false, true), (true, false));
        assert_eq!(share_capture_plan(true, true, false, true, false, false), (false, false));
        assert_eq!(share_capture_plan(true, false, true, true, false, true), (false, false));
    }

    /// 12.2.3: a Windows share scales on D3D11 first; CUDA only when there is no D3D11 scaler or the A/B switch asks.
    #[test]
    fn windows_share_scales_on_d3d11_before_cuda() {
        use GpuScaler::{Cuda, D3D11};
        assert_eq!(windows_scaler_order(true, true, false), [D3D11, Cuda], "an NVIDIA card: D3D11 scale first");
        assert_eq!(windows_scaler_order(false, true, false), [D3D11], "AMD / Intel: D3D11 only");
        assert_eq!(windows_scaler_order(true, false, false), [Cuda], "no d3d11convert: CUDA is still a GPU path");
        assert_eq!(windows_scaler_order(false, false, false), Vec::<GpuScaler>::new());
        assert_eq!(windows_scaler_order(true, true, true), [Cuda, D3D11], "TINHAT_CAPTURE_CUDA_FIRST: the 12.2.2 order");
        assert_eq!(windows_scaler_order(false, true, true), [D3D11], "the switch cannot invent a CUDA scaler");
    }

    /// 12.2.3 (win-share-1223): the D3D11 session's upload (I420 -> NV12 staging texture -> input texture), checked byte
    /// for byte after a read-back on whatever D3D11 device the machine has (WARP on the GPU-less build VM: it proves the
    /// NV12 layout and the copy, not NVENC). Windows builds with the NVIDIA sources only (else the stub says 3 and the
    /// test says so). Plant: TINHAT_NVENC_UPLOAD_PLANT=1 reads the UV plane one row off and must fail it.
    #[cfg(windows)]
    #[test]
    fn nvenc_d3d11_upload_round_trips_nv12() {
        for (w, h) in [(64, 32), (1920, 1080), (2560, 1072), (1730, 966), (3936, 1648)] {
            // the plant comes from the test's own environment (no switch name in the library), test builds only
            #[cfg(tinhat_env_selftests)]
            let plant = std::env::var("TINHAT_NVENC_UPLOAD_PLANT").is_ok_and(|v| v == "1") as i32;
            #[cfg(not(tinhat_env_selftests))]
            let plant = 0;
            let rc = unsafe { super::tinhat_nvenc_d3d11_upload_selftest(w, h, plant) };
            // review: a planted run that could not run must not be green
            assert!(!(rc == 3 && plant == 1), "the plant was asked for but this build has no NVIDIA sources");
            if rc == 3 {
                eprintln!("skipping: this Windows build has no NVIDIA sources (no CUDA headers at build time)");
                return;
            }
            assert_eq!(rc, 0, "{w}x{h}: 0 = pass, 1 = a byte differs, 2 = could not run on this machine");
        }
    }

    /// 12.2.3: Light = P5 single pass without AQ (VMAF-backed, lane win-share-1223 VMAF.md; 12.2.2 ran P1), Quality =
    /// P5 two-pass with AQ, on the AV1 and H.264 NVENC share encoders (they read this very table).
    #[test]
    fn share_effort_light_is_p5_single_pass_without_aq() {
        let cfg = |e: ShareEffort| {
            let (mut p, mut t, mut a) = (-1, -1, -1);
            unsafe { super::tinhat_share_effort_config(e.knob(), &mut p, &mut t, &mut a) };
            (p, t, a)
        };
        assert_eq!(cfg(ShareEffort::Light), (5, 0, 0), "light: P5, one pass, no AQ");
        assert_eq!(cfg(ShareEffort::Quality), (5, 1, 1), "quality: P5, two-pass quarter resolution, AQ");
    }

    /// 12.2.3 (review round 2): the D3D11 session's input textures are released on every way an encoder ends, also
    /// when the base class already destroyed the session (a failed nvEncInitializeEncoder on the P4 retry): real
    /// textures on the machine's D3D11 device (WARP on the build VM) through D3D11TextureOwner, the class
    /// NvEncoderD3D11 keeps them in; a leaked reference fails it. Windows builds with the NVIDIA sources only.
    #[cfg(windows)]
    #[test]
    fn nvenc_d3d11_input_textures_never_leak() {
        let rc = unsafe { super::tinhat_nvenc_d3d11_texture_owner_selftest() };
        if rc == 3 {
            eprintln!("skipping: this Windows build has no NVIDIA sources (no CUDA headers at build time)");
            return;
        }
        assert_eq!(rc, 0, "0 = pass, 1 = a texture leaked or unregister ran wrong, 2 = could not run on this machine");
    }

    /// 12.2.3 (win-share-1223): Windows NVENC runs a D3D11-mode session unless a test build pins it to CUDA; elsewhere
    /// CUDA. The pin comes from TINHAT_NVENC_MODE only in a test build (nvenc_mode_pin, cfg tinhat_env_selftests).
    #[test]
    fn nvenc_input_mode_is_d3d11_on_windows_unless_pinned_to_cuda() {
        let mode = |windows: bool, pin: i32| unsafe { super::tinhat_nvenc_input_mode_for(windows as i32, pin) };
        assert_eq!(mode(true, -1), 1, "Windows default: the D3D11 session");
        assert_eq!(mode(true, 1), 1);
        assert_eq!(mode(true, 0), 0, "pinned to the CUDA session");
        assert_eq!(mode(true, 7), 1, "a bad pin is no pin");
        assert_eq!(mode(false, -1), 0, "Linux: CUDA, as before");
        assert_eq!(mode(false, 1), 0, "the pin means nothing off Windows");
    }

    /// 12.2.3: the test-build switches still work (they exist only with cfg tinhat_env_selftests: a release has none).
    #[cfg(tinhat_env_selftests)]
    #[test]
    fn ab_switches_parse_in_test_builds() {
        assert_eq!(super::nvenc_mode_pin(Some("cuda")), 0, "TINHAT_NVENC_MODE=cuda pins the CUDA session");
        assert_eq!(super::nvenc_mode_pin(Some("d3d11")), 1);
        assert_eq!(super::nvenc_mode_pin(Some("CUDA ")), -1, "only the exact word pins it");
        assert_eq!(super::nvenc_mode_pin(Some("")), -1);
        assert_eq!(super::nvenc_mode_pin(None), -1);
        assert!(!super::WINDOWS_CUDA_SCALE_FIRST, "12.2.3 default: D3D11 scale first");
    }

    /// 12.2.3 (review): the switches really reach webrtc-sys through apply_ab_switches (its Once and the C++ cache are
    /// per process, so each case runs in a child process of this test binary: the hidden test below).
    #[cfg(tinhat_env_selftests)]
    #[test]
    fn ab_switches_reach_webrtc_sys() {
        let exe = std::env::current_exe().unwrap();
        for (nvenc, ice, want_pin, want_listen) in
            [(None, None, -1, 0), (Some("cuda"), None, 0, 0), (Some("d3d11"), Some("1"), 1, 1), (Some("x"), Some("0"), -1, 0)]
        {
            let mut c = std::process::Command::new(&exe);
            c.args(["--exact", "lk_publish::share_capture_tests::ab_switch_child", "--ignored", "--nocapture", "--test-threads=1"]);
            c.env_remove("TINHAT_NVENC_MODE").env_remove("TINHAT_ICE_TCP_LISTEN");
            if let Some(v) = nvenc {
                c.env("TINHAT_NVENC_MODE", v);
            }
            if let Some(v) = ice {
                c.env("TINHAT_ICE_TCP_LISTEN", v);
            }
            c.env("WS_AB_CHILD_WANT", format!("{want_pin} {want_listen}"));
            let o = c.output().unwrap();
            let out = String::from_utf8_lossy(&o.stdout);
            assert!(o.status.success() && out.contains("AB_CHILD_OK"), "{nvenc:?}/{ice:?}: {out}\n{}", String::from_utf8_lossy(&o.stderr));
        }
    }

    /// Item G: the Settings choice's NVENC session reaches webrtc-sys (child process: the knob is process-wide); on
    /// Windows the mode the encoders read follows it at the next ask (no per-process cache), and off Windows it stays
    /// the CUDA session.
    #[test]
    fn settings_nvenc_choice_reaches_webrtc_sys() {
        let exe = std::env::current_exe().unwrap();
        let o = std::process::Command::new(&exe)
            .args(["--exact", "lk_publish::share_capture_tests::nvenc_choice_child", "--ignored", "--nocapture", "--test-threads=1"])
            .env("WS_NVENC_CHOICE_CHILD", "1")
            .env_remove("TINHAT_NVENC_MODE")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(o.status.success() && out.contains("NVENC_CHOICE_OK"), "{out}\n{}", String::from_utf8_lossy(&o.stderr));
    }

    #[test]
    #[ignore = "child of settings_nvenc_choice_reaches_webrtc_sys"]
    fn nvenc_choice_child() {
        if std::env::var_os("WS_NVENC_CHOICE_CHILD").is_none() {
            return;
        }
        let mode = || unsafe { super::tinhat_nvenc_input_mode() };
        let windows = cfg!(windows);
        assert_eq!(unsafe { super::tinhat_nvenc_input_choice() }, -1, "no choice before Settings sets one");
        assert_eq!(mode(), if windows { 1 } else { 0 }, "default");
        for (set, want_choice) in [(0, 0), (-1, -1), (7, -1), (1, 1), (-1, -1)] {
            unsafe { super::tinhat_set_nvenc_input_choice(set) };
            assert_eq!(unsafe { super::tinhat_nvenc_input_choice() }, want_choice, "choice after set({set})");
            let want_mode = if !windows { 0 } else if want_choice == 0 { 0 } else { 1 };
            assert_eq!(mode(), want_mode, "mode after set({set})");
        }
        println!("NVENC_CHOICE_OK");
    }

    #[cfg(tinhat_env_selftests)]
    #[test]
    #[ignore = "child of ab_switches_reach_webrtc_sys"]
    fn ab_switch_child() {
        let Ok(want) = std::env::var("WS_AB_CHILD_WANT") else { return };
        super::apply_ab_switches();
        let got = unsafe { format!("{} {}", super::tinhat_nvenc_input_pin(), super::tinhat_ice_tcp_listen()) };
        assert_eq!(got, want, "pin / listen knobs after apply_ab_switches");
        // Windows: the mode the encoders and the factory really read (at each ask; item G: also with the Settings
        // choice set to the CUDA session, the test build's pin wins)
        #[cfg(windows)]
        {
            let pin: i32 = want.split(' ').next().unwrap().parse().unwrap();
            let mode = unsafe { super::tinhat_nvenc_input_mode() };
            assert_eq!(mode, if pin == 0 { 0 } else { 1 }, "the NVENC input mode");
            unsafe { super::tinhat_set_nvenc_input_choice(0) };
            let mode = unsafe { super::tinhat_nvenc_input_mode() };
            assert_eq!(mode, if pin == 1 { 1 } else { 0 }, "the NVENC input mode with Compatible saved");
            unsafe { super::tinhat_set_nvenc_input_choice(-1) };
        }
        println!("AB_CHILD_OK");
    }

    /// 12.2.3 (review round 2, structure gate): no NVIDIA GPU runs on the build machines, so the production wiring of
    /// the two leak fixes is checked in the source: each NVENC encoder destroys the failed encoder and opens a fresh
    /// session before its P4/ULL retry, and NvEncoderD3D11 adopts every texture straight after creating it and
    /// releases through the owner. Deleting any of those steps fails this test (the owner itself: the WARP test).
    #[test]
    fn nvenc_retry_and_texture_ownership_are_wired() {
        let nv = concat!(env!("CARGO_MANIFEST_DIR"), "/../../vendor/webrtc-sys/src/nvidia/");
        for f in ["av1_encoder_impl.cpp", "h264_encoder_impl.cpp", "h265_encoder_impl.cpp"] {
            let s = std::fs::read_to_string(format!("{nv}{f}")).unwrap();
            let retry = s.find("NV_ENC_PRESET_P4_GUID").unwrap_or_else(|| panic!("{f}: no P4 retry"));
            let before = &s[..retry];
            let catch = before.rfind("catch (const NVENCException& e)").unwrap_or_else(|| panic!("{f}: no outer catch"));
            let window = &before[catch..];
            let d = window.find("encoder_->DestroyEncoder();").unwrap_or_else(|| panic!("{f}: the retry keeps the failed encoder"));
            let r = window.find("encoder_.reset();").unwrap_or_else(|| panic!("{f}: the failed encoder is not dropped"));
            let o = window.find("open_session()").unwrap_or_else(|| panic!("{f}: no fresh session before the retry"));
            assert!(d < r && r < o, "{f}: destroy, drop, then open a fresh session");
            assert!(s.contains("const auto open_session = [&]() -> int32_t {"), "{f}: the session opener");
        }
        let s = std::fs::read_to_string(format!("{nv}NvCodec/NvCodec/NvEncoder/NvEncoderD3D11.cpp")).unwrap();
        let c = s.find("CreateTexture2D(&desc, nullptr, &tex)").expect("texture creation");
        let a = s.find("m_textures.Adopt(tex);").expect("every texture adopted");
        let reg = s.find("RegisterInputResources(").expect("registration");
        assert!(c < a && a < reg, "adopted after creation and before registration");
        assert!(s.contains("m_textures.ReleaseAll(m_hEncoder != nullptr"), "released through the owner, session or not");
    }

    /// RC2: a first start that learned the size builds its pipeline with fit_even(learned, box) — the very dims a
    /// re-publish gets from publish_target(Some(learned)), so the two starts run the same launch line.
    #[test]
    fn first_start_dims_equal_republish_dims() {
        for (bw, bh) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let q = ShareQuality { max_w: bw, max_h: bh, ..ShareQuality::default() };
            for src in [(5120, 2160), (3840, 2160), (3233, 2150), (2560, 1440), (1920, 1080)] {
                let (w, h, _, _) = publish_target(Some(src), q);
                assert_eq!(fit_even(src.0, src.1, share_box(q).0, share_box(q).1), (w, h), "{src:?} in {bw}x{bh}");
            }
        }
    }

    /// RC2 share-START gate (the 12.1.2 RC1 field diagnosis, F2): under load, a share started cold with no known size
    /// must run like a re-publish. Cold starts from a live 5120x2160 BGRA source at 90 fps (KWin's shm frames
    /// stand-in, PTS restamped on arrival like pipewiresrc's), 1440p box, cap 60, each measured at the appsink over a
    /// fixed window after a 3 s warm-up, in the order C, B, C, A:
    ///   C = the re-publish (the pre-sized pipeline straight away)
    ///   B = RC2's first start (learn the size, stop and drop that pipeline, start the pre-sized one)
    ///   A = RC1's first start (the first-frame "learn" pipeline kept as the share; reported, not asserted)
    /// Pass: every run got frames with the expected output caps and no bus error, B >= 90 % of mean(C), and in CUDA
    /// mode B and C each >= 90 % of the cap (the 60 fps claim). CUDA mode = the real launch lines + parallel 8K CUDA
    /// scale pipelines as GPU load; elsewhere the software stand-in under one spinning thread per core. This is a
    /// pipeline-level gate: the portal, start_share_capture's candidate handling and a cold process are the release candidate's field test.
    /// Opt-in: TINHAT_SHARE_START_GATE=1 [TINHAT_GATE_SECS=15] [TINHAT_GATE_GPU_LOAD=4] [TINHAT_GATE_REQUIRE_CUDA=1].
    #[test]
    fn share_start_gate() {
        if std::env::var_os("TINHAT_SHARE_START_GATE").is_none() {
            eprintln!("skipping: TINHAT_SHARE_START_GATE not set");
            return;
        }
        let _ = gst::init();
        let secs: f64 = std::env::var("TINHAT_GATE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(15.0);
        assert!(secs.is_finite() && (3.0..=600.0).contains(&secs), "TINHAT_GATE_SECS out of range: {secs}");
        let gpu_load_n: usize = std::env::var("TINHAT_GATE_GPU_LOAD").ok().map(|v| v.parse().expect("TINHAT_GATE_GPU_LOAD")).unwrap_or(4);
        assert!((1..=32).contains(&gpu_load_n), "TINHAT_GATE_GPU_LOAD out of range");
        let require_cuda = std::env::var_os("TINHAT_GATE_REQUIRE_CUDA").is_some();

        // a pipeline that must stay healthy: Err on a bus error
        let bus_error = |p: &gst::Pipeline| -> Option<String> {
            let msg = p.bus()?.pop_filtered(&[gst::MessageType::Error])?;
            match msg.view() {
                gst::MessageView::Error(e) => Some(format!("{} ({:?})", e.error(), e.debug())),
                _ => None,
            }
        };
        let launch = |d: &str| gst::parse::launch(d).unwrap_or_else(|e| panic!("{e}: {d}")).downcast::<gst::Pipeline>().unwrap();

        // CUDA mode only when a CUDA chain really RUNS here: a registry scanned on another machine can list the
        // elements without a GPU (a build container without a GPU).
        let cuda = cuda_scale_available()
            && gst::parse::launch(
                "videotestsrc num-buffers=1 ! video/x-raw,format=BGRA,width=64,height=64 ! cudaupload ! cudaconvertscale ! \
                 video/x-raw(memory:CUDAMemory),format=I420,width=32,height=32 ! cudadownload ! fakesink",
            )
            .ok()
            .and_then(|p| p.downcast::<gst::Pipeline>().ok())
            .is_some_and(|p| {
                let ok = p.set_state(gst::State::Playing).is_ok()
                    && p.bus()
                        .and_then(|b| b.timed_pop_filtered(gst::ClockTime::from_seconds(3), &[gst::MessageType::Eos, gst::MessageType::Error]))
                        .is_some_and(|m| matches!(m.view(), gst::MessageView::Eos(_)));
                let _ = p.set_state(gst::State::Null);
                ok
            });
        assert!(cuda || !require_cuda, "TINHAT_GATE_REQUIRE_CUDA: no working CUDA chain here");

        let src = "videotestsrc name=gatesrc is-live=true pattern=solid-color ! video/x-raw,format=BGRA,width=5120,height=2160,framerate=90/1";
        let (box_w, box_h, fps) = (2560u32, 1440u32, 60u32);
        let emulate = |d: String| -> String {
            if cuda {
                d
            } else {
                d.replace("cudaupload ! cudaconvertscale name=vscale", &format!("videoconvertscale method=lanczos add-borders=false n-threads={} name=vscale", cpu_capture_threads()))
                    .replace("(memory:CUDAMemory)", "")
                    .replace("cudadownload ! ", "")
            }
        };
        let feature = if cuda { Some("memory:CUDAMemory") } else { None };
        let learn_desc = emulate(cuda_learn_desc(src, fps));
        let sink_of = |p: &gst::Pipeline| p.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        // pipewiresrc stamps buffers on arrival; videotestsrc keeps its nominal 90 fps stamps even when it falls
        // behind, and the rate cap would then drop a third of what arrives. Restamp PTS to the running time.
        let restamp = |p: &gst::Pipeline| {
            let pad = p.by_name("gatesrc").and_then(|s| s.static_pad("src")).unwrap();
            let weak = p.downgrade();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let now = weak.upgrade().and_then(|p| p.current_running_time());
                if let (Some(now), Some(gst::PadProbeData::Buffer(buf))) = (now, info.data.as_mut()) {
                    buf.make_mut().set_pts(now);
                }
                gst::PadProbeReturn::Ok
            });
        };
        // (fps over the fixed window, the first sample's size)
        let measure = |p: gst::Pipeline, label: &'static str| -> (f64, Option<(u32, u32)>) {
            restamp(&p);
            install_cadence_probes(&p, fps, label);
            let sink = sink_of(&p);
            p.set_state(gst::State::Playing).unwrap();
            let t0 = std::time::Instant::now();
            let (mut n, mut size) = (0u32, None);
            while t0.elapsed().as_secs_f64() < 3.0 + secs {
                if let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(200)) {
                    if size.is_none() {
                        size = sample.caps().and_then(|c| gstreamer_video::VideoInfo::from_caps(c).ok()).map(|i| (i.width(), i.height()));
                    }
                    if t0.elapsed().as_secs_f64() >= 3.0 {
                        n += 1;
                    }
                }
                if let Some(e) = bus_error(&p) {
                    panic!("{label}: bus error {e}");
                }
            }
            let _ = p.set_state(gst::State::Null);
            (n as f64 / secs, size)
        };

        // the load, stopped by a guard (also on a panic)
        struct Load {
            stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
            threads: Vec<std::thread::JoinHandle<()>>,
            pipelines: Vec<gst::Pipeline>,
        }
        impl Drop for Load {
            fn drop(&mut self) {
                self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                for t in self.threads.drain(..) {
                    let _ = t.join();
                }
                for p in &self.pipelines {
                    let _ = p.set_state(gst::State::Null);
                }
            }
        }
        let mut load = Load { stop: Default::default(), threads: Vec::new(), pipelines: Vec::new() };
        if cuda {
            for _ in 0..gpu_load_n {
                let p = launch(
                    "videotestsrc pattern=solid-color ! video/x-raw,format=BGRA,width=7680,height=4320 ! cudaupload ! \
                     cudaconvertscale ! video/x-raw(memory:CUDAMemory),format=I420,width=3840,height=2160 ! fakesink sync=false",
                );
                p.set_state(gst::State::Playing).unwrap();
                load.pipelines.push(p);
            }
        } else {
            for _ in 0..std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) {
                let stop = load.stop.clone();
                load.threads.push(std::thread::spawn(move || {
                    let mut x = 0u64;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                    }
                }));
            }
        }
        // the load must hold for every measured run, not just at the start
        let load_ok = |load: &Load, when: &str| {
            for p in &load.pipelines {
                if let Some(e) = bus_error(p) {
                    panic!("the GPU load pipeline failed {when}: {e}");
                }
                assert_eq!(p.current_state(), gst::State::Playing, "the GPU load pipeline stopped {when}");
            }
        };
        std::thread::sleep(std::time::Duration::from_secs(1));
        load_ok(&load, "before the runs");

        let presized = |(rw, rh): (u32, u32)| {
            let (ow, oh) = fit_even(rw, rh, box_w, box_h);
            launch(&emulate(cuda_presized_desc(src, ow, oh, fps)))
        };
        let (fps_c1, size_c1) = measure(presized((5120, 2160)), "gate C re-publish");
        load_ok(&load, "during C1");

        // B: RC2's first start: learn (first frame), stop AND drop the learner, then the pre-sized pipeline
        let t0 = std::time::Instant::now();
        let learned = {
            let memo: std::sync::Arc<std::sync::Mutex<Option<(u32, u32)>>> = Default::default();
            let learner = launch(&learn_desc);
            restamp(&learner);
            install_first_frame_repin(&learner, box_w, box_h, feature, memo.clone(), "gate");
            let sink = sink_of(&learner);
            learner.set_state(gst::State::Playing).unwrap();
            while sink.try_pull_sample(gst::ClockTime::from_mseconds(200)).is_none() {
                assert!(t0.elapsed().as_secs() < 4, "the learning pipeline gave no frame in 4 s");
                assert!(bus_error(&learner).is_none(), "the learning pipeline failed");
            }
            let _ = learner.set_state(gst::State::Null);
            let learned = memo.lock().unwrap().expect("the first frame carried no size");
            learned
        };
        let learn_ms = t0.elapsed().as_millis();
        let (fps_b, size_b) = measure(presized(learned), "gate B rc2-first-start");
        load_ok(&load, "during B");

        let (fps_c2, size_c2) = measure(presized((5120, 2160)), "gate C re-publish");
        load_ok(&load, "during C2");
        let fps_c = (fps_c1 + fps_c2) / 2.0;

        let a = launch(&learn_desc);
        install_first_frame_repin(&a, box_w, box_h, feature, Default::default(), "gate");
        let (fps_a, _) = measure(a, "gate A rc1-first-start");
        load_ok(&load, "during A");
        drop(load);

        let mode = if cuda { "GPU (CUDA)" } else { "CPU (software stand-in, no CUDA here)" };
        eprintln!(
            "[gate] share start under {mode} load: A rc1-first-start {fps_a:.1} fps | B rc2-first-start {fps_b:.1} fps \
             (learned {}x{} in {learn_ms} ms) | C re-publish {fps_c:.1} fps ({fps_c1:.1} / {fps_c2:.1}) (cap {fps}, {secs} s windows)",
            learned.0, learned.1
        );
        assert_eq!(learned, (5120, 2160));
        for (label, size) in [("B", size_b), ("C1", size_c1), ("C2", size_c2)] {
            assert_eq!(size, Some((3408, 1440)), "{label}: output caps");
        }
        assert!(fps_b > 0.0 && fps_c1 > 0.0 && fps_c2 > 0.0, "a run got no frames");
        assert!(fps_b >= fps_c * 0.9, "first start {fps_b:.1} fps vs re-publish {fps_c:.1} fps");
        if cuda {
            let floor = fps as f64 * 0.9;
            assert!(fps_b >= floor && fps_c >= floor, "the 60 fps claim: B {fps_b:.1} / C {fps_c:.1} below {floor}");
        }
    }

    /// 12.1.12: the share's source element keeps none of the compositor's stream buffers. 12.1.11's head carried a
    /// keepalive: pipewiresrc then holds the newest frame until the next arrives, and a 60 fps share locked at 48,
    /// 45 or 30 fps against KWin 6.8 (about 1 fps through the wlroots portal). A buffer count only when asked.
    #[cfg(not(windows))]
    #[test]
    fn share_head_holds_no_compositor_buffer() {
        use crate::capture::source_head;
        assert_eq!(source_head(Some(3), 7, 0), "pipewiresrc fd=3 path=7 do-timestamp=true");
        assert_eq!(source_head(None, 7, 0), "pipewiresrc path=7 do-timestamp=true");
        // (the property's name is split so the source scan below sees no head with a count of its own)
        assert_eq!(source_head(Some(3), 7, 4), format!("pipewiresrc fd=3 path=7 do-timestamp=true {}=4", ["min", "buffers"].join("-")));
        // The element itself, where this machine has it: neither property that makes it keep the newest frame is
        // set, and without a request the buffer count is left to the compositor.
        let _ = gst::init();
        if gst::ElementFactory::find("pipewiresrc").is_none() {
            eprintln!("skipping the element half: no pipewiresrc here");
            return;
        }
        let plain = gst::ElementFactory::make("pipewiresrc").build().expect("pipewiresrc");
        let el = gst::parse::launch(&source_head(None, 7, 0)).expect("the head parses");
        assert_eq!(el.property::<i32>("keepalive-time"), 0, "a keepalive makes pipewiresrc hold the newest buffer");
        assert!(!el.property::<bool>("resend-last"), "resend-last holds it too");
        for count in ["min-buffers", "max-buffers"] {
            assert_eq!(el.property::<i32>(count), plain.property::<i32>(count), "{count} must stay the element's default");
        }
        let kwin = gst::parse::launch(&source_head(None, 7, crate::capture::KWIN_MIN_BUFFERS)).expect("the KWin head parses");
        assert_eq!(kwin.property::<i32>("min-buffers"), 4);
        assert_eq!(kwin.property::<i32>("keepalive-time"), 0);
        // 12.1.11's head, to show this is the property it set (the name is split so the source scan below stays clean)
        let old = gst::parse::launch(&format!("pipewiresrc path=7 do-timestamp=true {}=1000", ["keepalive", "time"].join("-"))).unwrap();
        assert_eq!(old.property::<i32>("keepalive-time"), 1000);
    }

    /// The spare stream buffer is asked of KWin only: the wlroots portal backend does not survive the buffer
    /// renegotiation a request causes, and mutter needs none. The override wins; 0 never asks.
    #[cfg(not(windows))]
    #[test]
    fn only_kwin_is_asked_for_a_spare_buffer() {
        use crate::capture::{buffer_request_refused, min_buffers_for, KWIN_MIN_BUFFERS};
        assert_eq!(KWIN_MIN_BUFFERS, 4, "every KWin since 5.27 allows 4 (2..16 up to 6.0, 2..4 since 6.1)");
        for kde in ["KDE", "kde", "plasma:KDE", "KDE:plasma"] {
            assert_eq!(min_buffers_for(Some(kde), None), 4, "{kde}");
        }
        for other in [Some("GNOME"), Some("ubuntu:GNOME"), Some("sway"), Some("Hyprland"), Some("wlroots"), Some("COSMIC"), Some("niri"), Some("KDEX"), Some(""), None] {
            assert_eq!(min_buffers_for(other, None), 0, "{other:?}");
        }
        assert_eq!(min_buffers_for(Some("KDE"), Some("0")), 0, "the override switches the request off");
        assert_eq!(min_buffers_for(Some("sway"), Some("3")), 3, "or sets it");
        assert_eq!(min_buffers_for(Some("KDE"), Some("999")), 16, "bounded");
        assert_eq!(min_buffers_for(Some("KDE"), Some("yes")), 4, "not a number: ignored");
        // the refusal as PipeWire words it (1.6 server; pipewiresrc 1.4.9 and 1.6.11 post it the same)
        assert!(buffer_request_refused("error: stream error: error alloc buffers: Invalid argument (Some(\"../src/gst/gstpipewiresrc.c(748): on_state_changed (): /GstPipeline:pipeline0/GstPipeWireSrc:pipewiresrc0\"))"));
        for other in [
            "no frame in 4 s",
            "error: Internal data stream error. (Some(\"streaming stopped, reason not-negotiated (-4)\"))",
            "error: stream error: target not found (None)",
            "error: Failed to allocate required memory. (Some(\"gstvideofilter.c: Buffer pool activation failed: no buffers\"))",
        ] {
            assert!(!buffer_request_refused(other), "not a buffer refusal: {other}");
        }
    }

    /// No capture line may bring the keepalive back, or set a buffer count of its own: every share head comes from
    /// capture.rs `source_head`. Scans the code (not comments) of the files that build capture lines.
    #[cfg(not(windows))]
    #[test]
    fn no_capture_line_sets_a_source_keepalive_or_buffer_count() {
        let needles = [["keepalive", "time="].join("-"), ["resend", "last="].join("-"), ["min", "buffers="].join("-"), ["max", "buffers="].join("-")];
        let files = [
            ("capture.rs", include_str!("capture.rs")),
            ("lk_publish.rs", include_str!("lk_publish.rs")),
            ("call.rs", include_str!("call.rs")),
            ("lib.rs", include_str!("lib.rs")),
            ("bin/captest.rs", include_str!("bin/captest.rs")),
        ];
        for (name, src) in files {
            for (i, line) in src.lines().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                for n in &needles {
                    // not a share head's own count: appsink's max-buffers (the output side), call.rs's audio heads
                    // (the microphone asks for its own buffer count; the share's head is not written in call.rs),
                    // and source_head itself (the one place that writes the count it is given)
                    let count = n.contains("buffers");
                    let allowed = count && (code.contains("appsink") || name == "call.rs" || (name == "capture.rs" && code.contains("{min_buffers}")));
                    assert!(!(code.contains(n.as_str()) && !allowed), "{name}:{}: a capture line sets {n} on the source (see capture.rs source_head)", i + 1);
                }
            }
        }
    }

    /// The pre-sized CPU line never asks its source to renegotiate; 12.1.11's line (size pinned on the first frame)
    /// does, once, and that is what made pipewiresrc reconnect its stream and hold every buffer until the next frame
    /// (cpu_presized_desc). Counted as RECONFIGURE events arriving at the source's pad after its first buffer; the
    /// old line is the control that shows the count can be non-zero.
    #[test]
    fn presized_cpu_capture_never_renegotiates_its_source() {
        let _ = gst::init();
        let head = "videotestsrc is-live=true num-buffers=45 ! video/x-raw,format=BGRx,width=640,height=360,framerate=30/1";
        let reconfigures_after_the_first_frame = |desc: &str, repin: bool| -> (u32, Option<(i32, i32)>) {
            let pipeline = gst::parse::launch(desc).unwrap().downcast::<gst::Pipeline>().unwrap();
            if repin {
                install_first_frame_repin(&pipeline, 320, 180, None, Default::default(), "test");
            }
            let src_pad = pipeline.iterate_sources().into_iter().flatten().next().and_then(|e| e.static_pad("src")).expect("source pad");
            let flowing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let count = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            {
                let flowing = flowing.clone();
                src_pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                    flowing.store(true, std::sync::atomic::Ordering::SeqCst);
                    gst::PadProbeReturn::Ok
                });
            }
            {
                let (flowing, count) = (flowing.clone(), count.clone());
                src_pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
                    if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                        if ev.type_() == gst::EventType::Reconfigure && flowing.load(std::sync::atomic::Ordering::SeqCst) {
                            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    gst::PadProbeReturn::Ok
                });
            }
            let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
            pipeline.set_state(gst::State::Playing).unwrap();
            let mut last = None;
            while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(3)) {
                last = sample.caps().and_then(|c| c.structure(0).map(|s| (s.get::<i32>("width").unwrap_or(0), s.get::<i32>("height").unwrap_or(0))));
            }
            let _ = pipeline.set_state(gst::State::Null);
            (count.load(std::sync::atomic::Ordering::SeqCst), last)
        };
        // the size the share would publish for this source in a 320x180 box (what the first-frame line pins itself to)
        let (ow, oh) = fit_even(640, 360, 320, 180);
        let want = Some((ow as i32, oh as i32));
        let presized = reconfigures_after_the_first_frame(&cpu_presized_desc(head, "", ow, oh, 30, 2), false);
        assert_eq!(presized.1, want, "the pre-sized line delivers its size");
        assert_eq!(presized.0, 0, "the pre-sized line must never make its source renegotiate");
        let repinned = reconfigures_after_the_first_frame(&cpu_capture_desc(head, "", 30, 2), true);
        assert_eq!(repinned.1, want, "the first-frame line ends at the same size");
        assert!(repinned.0 >= 1, "control: the first-frame re-pin reaches the source as a reconfigure ({} seen)", repinned.0);
    }

    /// The planted faults of the gates below, from their PLANT variable: "keepalive" = 12.1.11's source head,
    /// "repin" = 12.1.11's CPU chain (output size pinned on the first frame), anything else = both (12.1.11 as it was).
    #[cfg(not(windows))]
    fn buffer_gate_plants(var: &str) -> (bool, bool) {
        match std::env::var(var).ok().as_deref() {
            None => (false, false),
            Some("keepalive") => (true, false),
            Some("repin") => (false, true),
            Some(_) => (true, true),
        }
    }

    /// The source head of a gate run on `node`: the app's for this desktop (XDG_CURRENT_DESKTOP decides whether it
    /// asks for KWin's spare buffer, as in the app), or 12.1.11's when planted.
    #[cfg(not(windows))]
    fn buffer_gate_head(node: u32, plant_keepalive: bool) -> String {
        if plant_keepalive {
            format!("pipewiresrc path={node} do-timestamp=true {}=1000", ["keepalive", "time"].join("-"))
        } else {
            crate::capture::source_head(None, node, crate::capture::share_min_buffers())
        }
    }

    /// How long a capture's source keeps each compositor buffer, in microseconds: from the buffer leaving the source's
    /// pad to the last reference to its memory being dropped (when pipewiresrc can hand the buffer back). A source
    /// keepalive keeps every buffer until the NEXT frame arrives (a whole frame interval); the app's chain lets go
    /// when the frame is converted (a few ms). It measures the first memory of the buffers this source hands out
    /// (shared memory here), not what the source may keep inside its own pool: see [`watch_source_reconfigures`].
    #[cfg(not(windows))]
    fn watch_source_holds(pipeline: &gst::Pipeline) -> std::sync::Arc<std::sync::Mutex<Vec<u64>>> {
        struct Ctx {
            t0: std::time::Instant,
            out: std::sync::Arc<std::sync::Mutex<Vec<u64>>>,
        }
        unsafe extern "C" fn freed(data: gst::glib::ffi::gpointer, _obj: *mut gst::ffi::GstMiniObject) {
            // SAFETY: `data` is the Box leaked for exactly this notify, which GStreamer calls once
            let ctx = unsafe { Box::from_raw(data as *mut Ctx) };
            let us = ctx.t0.elapsed().as_micros() as u64;
            let out = ctx.out.clone();
            let mut v = out.lock().unwrap_or_else(|e| e.into_inner());
            v.push(us);
        }
        let held = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let Some(pad) = pipeline.iterate_sources().into_iter().flatten().next().and_then(|e| e.static_pad("src")) else {
            return held;
        };
        let out = held.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(gst::PadProbeData::Buffer(buf)) = &info.data {
                if buf.n_memory() > 0 {
                    let ctx = Box::into_raw(Box::new(Ctx { t0: std::time::Instant::now(), out: out.clone() }));
                    // SAFETY: the memory is alive (the buffer holds it); the weak ref only registers a notify
                    unsafe {
                        gst::ffi::gst_mini_object_weak_ref(
                            buf.peek_memory(0).as_ptr() as *mut gst::ffi::GstMiniObject,
                            Some(freed),
                            ctx as gst::glib::ffi::gpointer,
                        )
                    };
                }
            }
            gst::PadProbeReturn::Ok
        });
        held
    }

    /// How often a capture's source was asked to renegotiate after its first buffer (RECONFIGURE events reaching its
    /// pad). pipewiresrc answers one by reconnecting its stream, and then gives every buffer back a frame late (which
    /// [`watch_source_holds`] cannot see: the late part is inside its own pool). 12.1.11's first-frame re-pin sends one.
    #[cfg(not(windows))]
    fn watch_source_reconfigures(pipeline: &gst::Pipeline) -> std::sync::Arc<std::sync::atomic::AtomicU32> {
        let count = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let Some(pad) = pipeline.iterate_sources().into_iter().flatten().next().and_then(|e| e.static_pad("src")) else {
            return count;
        };
        let flowing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let flowing = flowing.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                flowing.store(true, std::sync::atomic::Ordering::SeqCst);
                gst::PadProbeReturn::Ok
            });
        }
        let c = count.clone();
        pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                if ev.type_() == gst::EventType::Reconfigure && flowing.load(std::sync::atomic::Ordering::SeqCst) {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
            gst::PadProbeReturn::Ok
        });
        count
    }

    /// The longest a capture may keep a compositor buffer in the gates below, as the median over a run: under 10 ms
    /// is well inside a 60 fps frame interval (16.7 ms). Measured: the app's chain 1-5 ms, a source keepalive 13-16 ms
    /// (one frame interval, whatever the rate).
    #[cfg(not(windows))]
    const MAX_HOLD_MS: f64 = 10.0;

    /// What one gate run measured: the share's fps, the median time the source kept a compositor buffer (ms), and
    /// how often the source was asked to renegotiate mid-stream.
    #[cfg(not(windows))]
    #[derive(Debug, Clone, Copy)]
    struct GateRun {
        fps: f64,
        hold_ms: f64,
        reconfigures: u32,
    }

    #[cfg(not(windows))]
    impl GateRun {
        /// The two cause-level checks, true for the app's capture against ANY producer: buffers come back within
        /// MAX_HOLD_MS (fails on a source keepalive) and the source is never renegotiated mid-stream (fails on the
        /// first-frame re-pin).
        fn holds_nothing(&self) -> bool {
            self.hold_ms < MAX_HOLD_MS && self.reconfigures == 0
        }
    }

    /// One capture run for the gates below: the app's CPU capture line on `head`, started like the app's (under a
    /// lease, gated at the source). The source is 1920x1080 and the share's
    /// box 1280x720: the app's pre-sized chain, or (`repin`) 12.1.11's chain that pins the size on the first frame.
    /// What it measured over `secs` after a 2 s warm-up.
    #[cfg(not(windows))]
    fn buffer_gate_run(head: &str, secs: f64, repin: bool) -> GateRun {
        buffer_gate_run_on(head, secs, repin, false)
    }

    /// [`buffer_gate_run`] on the CPU chain (`zero_copy` false) or on the app's zero-copy line ([`gl_dmabuf_desc`] behind
    /// [`crate::capture::source_head_dmabuf`], the DMA-BUF-only head): the same start, the same measurements.
    #[cfg(not(windows))]
    fn buffer_gate_run_on(head: &str, secs: f64, repin: bool, zero_copy: bool) -> GateRun {
        if zero_copy {
            let fps = buffer_gate_fps();
            let ask = fps.saturating_mul(crate::capture::share_rate_headroom());
            return buffer_gate_measure(&gl_dmabuf_desc(&crate::capture::source_head_dmabuf(head, ask, true), 1280, 720, fps), secs, false);
        }
        let head = crate::capture::source_head_with_cap(head, 60, true);
        let desc = if repin {
            cpu_capture_desc(&head, "", 60, cpu_capture_threads())
        } else {
            cpu_presized_desc(&head, "", 1280, 720, 60, cpu_capture_threads())
        };
        buffer_gate_measure(&desc, secs, repin)
    }

    /// The zero-copy gate's share rate: TINHAT_BUFLOCK_FPS (default 60).
    #[cfg(not(windows))]
    fn buffer_gate_fps() -> u32 {
        std::env::var("TINHAT_BUFLOCK_FPS").ok().and_then(|v| v.parse().ok()).filter(|f| *f > 0).unwrap_or(60)
    }

    /// One measured capture run of `desc` (see [`buffer_gate_run`]).
    #[cfg(not(windows))]
    fn buffer_gate_measure(desc: &str, secs: f64, repin: bool) -> GateRun {
        let pipeline = gst::parse::launch(desc).unwrap().downcast::<gst::Pipeline>().unwrap();
        if repin {
            install_first_frame_repin(&pipeline, 1280, 720, None, Default::default(), "gate");
        }
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        let holds = watch_source_holds(&pipeline);
        let reconfigures = watch_source_reconfigures(&pipeline);
        let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
        assert!(crate::call::leased_play(&lease, &pipeline, 8000, "buffer gate"), "the gate's capture did not start");
        let t0 = std::time::Instant::now();
        let (mut n, mut first) = (0u32, None);
        while t0.elapsed().as_secs_f64() < secs + 2.0 {
            if sink.try_pull_sample(gst::ClockTime::from_mseconds(200)).is_some() && t0.elapsed().as_secs_f64() >= 2.0 {
                first.get_or_insert_with(std::time::Instant::now);
                n += 1;
            }
        }
        let fps = n as f64 / first.map(|f| f.elapsed().as_secs_f64()).unwrap_or(1.0).max(0.001);
        // the median, read while the capture still runs (the teardown frees the last buffers late)
        let mut h = holds.lock().unwrap().clone();
        h.sort_unstable();
        let hold_ms = h.get(h.len() / 2).map(|us| *us as f64 / 1000.0).unwrap_or(f64::MAX);
        let reconfigures = reconfigures.load(std::sync::atomic::Ordering::SeqCst);
        let _ = pipeline.set_state(gst::State::Null);
        GateRun { fps, hold_ms, reconfigures }
    }

    /// A stand-in for the app's size-learning run (call.rs learn_share_size_gpu: the CUDA learner negotiates shared
    /// memory): `head` into a system-memory sink up to the first frame (4 s at most), then stopped.
    #[cfg(not(windows))]
    fn buffer_gate_learn_run(head: &str) {
        let desc = format!("{} ! capsfilter caps=video/x-raw ! appsink name=sink max-buffers=1 drop=true sync=false", crate::capture::source_head_with_cap(head, 60, true));
        let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
        let got = crate::call::leased_play(&lease, &pipeline, 8000, "buffer gate learn") && sink.try_pull_sample(gst::ClockTime::from_seconds(4)).is_some();
        eprintln!("[buffer-lock] learning run: {}", if got { "first frame" } else { "no frame" });
        let _ = pipeline.set_state(gst::State::Null);
    }

    /// The lab producer of the gates below (kwin68like-src): started with `args`, its PipeWire node id, and its
    /// output lines so far. [`LabProducer::finish`] stops it and returns its output; dropping it (a failed assertion,
    /// no node id in time) kills and reaps the child too.
    #[cfg(not(windows))]
    struct LabProducer {
        child: std::process::Child,
        reader: Option<std::thread::JoinHandle<()>>,
        lines: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        node: u32,
    }

    #[cfg(not(windows))]
    impl Drop for LabProducer {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(r) = self.reader.take() {
                let _ = r.join();
            }
        }
    }

    #[cfg(not(windows))]
    impl LabProducer {
        fn start(bin: &std::ffi::OsStr, args: &[&str]) -> LabProducer {
            let mut child = std::process::Command::new(bin).args(args).stdout(std::process::Stdio::piped()).spawn().expect("kwin68like-src");
            let out = child.stdout.take().unwrap();
            let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let (tx, rx) = std::sync::mpsc::channel::<u32>();
            let reader = {
                let lines = lines.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        if let Some(id) = l.strip_prefix("node id: ").and_then(|v| v.trim().parse().ok()) {
                            let _ = tx.send(id);
                        }
                        lines.lock().unwrap().push(l);
                    }
                })
            };
            // owned from here on, so a missing node id below still kills and reaps the child (Drop)
            let mut producer = LabProducer { child, reader: Some(reader), lines, node: 0 };
            producer.node = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("no node id from kwin68like-src");
            producer
        }
        /// Stop it; its whole output.
        fn finish(mut self) -> String {
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(r) = self.reader.take() {
                let _ = r.join();
            }
            let log = self.lines.lock().unwrap().join("\n");
            log
        }
    }

    /// 12.1.12 stream-buffer gate, opt-in: TINHAT_BUFGATE=<path to the kwin68like-src lab producer> (a PipeWire
    /// daemon must run). The producer hands out frames like KWin 6.8 (a fixed grid, 3 buffers by default and 2 to 4
    /// on request, a skipped tick when none is free) and says how many buffers it allocated.
    ///   - the app's head and chain: every compositor buffer back within MAX_HOLD_MS, no mid-stream renegotiation
    ///     of the source, the share at the cap; with XDG_CURRENT_DESKTOP=KDE the producer allocates 4 buffers, on
    ///     any other desktop its own 3;
    ///   - TINHAT_BUFGATE_PLANT=keepalive = 12.1.11's head: the hold assertion must fire;
    ///     TINHAT_BUFGATE_PLANT=repin = 12.1.11's chain: the renegotiation assertion must fire.
    /// The 48/45/30/25 fps lock itself needs a real KWin (this producer never starves): `share_buffer_lock_probe`.
    #[cfg(not(windows))]
    #[test]
    fn share_buffer_gate() {
        let Some(bin) = std::env::var_os("TINHAT_BUFGATE") else {
            eprintln!("skipping: TINHAT_BUFGATE not set");
            return;
        };
        let _ = gst::init();
        let (plant_keepalive, plant_repin) = buffer_gate_plants("TINHAT_BUFGATE_PLANT");
        let producer = LabProducer::start(&bin, &["1920", "1080", "165", "14", "kwin"]);
        let run = buffer_gate_run(&buffer_gate_head(producer.node, plant_keepalive), 6.0, plant_repin);
        let log = producer.finish();
        let starts: Vec<u32> = log
            .lines()
            .filter_map(|l| l.strip_prefix("[kwin68like] streaming with ")?.split_whitespace().next()?.parse().ok())
            .collect();
        eprintln!(
            "[buffer-gate]{}{}: {} stream start(s), buffers per start {starts:?}, {run:?}",
            if plant_keepalive { " (PLANTED 12.1.11 head)" } else { "" },
            if plant_repin { " (PLANTED 12.1.11 re-pin chain)" } else { "" },
            starts.len()
        );
        assert!(run.holds_nothing(), "the source kept compositor buffers too long, or was renegotiated mid-stream: {run:?}");
        if !plant_keepalive {
            let want = if crate::capture::share_min_buffers() > 0 { crate::capture::share_min_buffers() } else { 3 };
            assert_eq!(starts.last().copied(), Some(want), "the buffers the producer allocated (4 when the head asks KWin for its spare, else its own 3)");
        }
        assert!(run.fps >= 54.0, "the share got {:.1} fps", run.fps);
    }

    /// 12.1.12 lock probe, opt-in, against a REAL compositor stream: TINHAT_BUFLOCK_NODE=<the PipeWire node id of a
    /// running 1920x1080 screencast> (KWin 6.8, mutter, a wlroots portal). Starts the app's CPU capture
    /// TINHAT_BUFLOCK_STARTS times (default 12) and requires of every start: each compositor buffer back within
    /// MAX_HOLD_MS, no mid-stream renegotiation of the source, and at least TINHAT_BUFLOCK_MIN_FPS. The default floor
    /// is 50 of the 60 fps cap: a starved stream locks at 4/5 of the cap or less (48, 45, 30, 25 measured), while a
    /// software-rendered lab compositor on a busy machine dips to 52-58 without being starved; set it lower for a
    /// compositor whose own rate is lower. Planted with TINHAT_BUFLOCK_PLANT=keepalive (12.1.11's head: buffers held
    /// a whole frame interval in every start, a lock in some), =repin (12.1.11's chain: one renegotiation and a lock
    /// in every start) or =1 (both).
    #[cfg(not(windows))]
    #[test]
    fn share_buffer_lock_probe() {
        let Some(node) = std::env::var("TINHAT_BUFLOCK_NODE").ok().and_then(|v| v.trim().parse::<u32>().ok()) else {
            eprintln!("skipping: TINHAT_BUFLOCK_NODE not set");
            return;
        };
        let _ = gst::init();
        let (plant_keepalive, plant_repin) = buffer_gate_plants("TINHAT_BUFLOCK_PLANT");
        let planted = match (plant_keepalive, plant_repin) {
            (false, false) => "",
            (true, false) => " (PLANTED 12.1.11 head)",
            (false, true) => " (PLANTED 12.1.11 re-pin chain)",
            (true, true) => " (PLANTED 12.1.11 head + re-pin chain)",
        };
        let starts: u32 = std::env::var("TINHAT_BUFLOCK_STARTS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
        let min_fps: f64 = std::env::var("TINHAT_BUFLOCK_MIN_FPS").ok().and_then(|v| v.parse().ok()).unwrap_or(50.0);
        // 12.2.2: TINHAT_BUFLOCK_PATH=dmabuf runs the app's zero-copy line instead of the CPU one, and
        // TINHAT_BUFLOCK_LEARN=1 starts each run the way the app's share start does when the portal gives no size: a
        // shared-memory learning run on the same node up to its first frame, stopped, then the capture
        let zero_copy = std::env::var("TINHAT_BUFLOCK_PATH").is_ok_and(|v| v == "dmabuf");
        let learn_first = std::env::var("TINHAT_BUFLOCK_LEARN").is_ok_and(|v| v == "1");
        eprintln!("[buffer-lock] chain: {}{}", if zero_copy { "zero-copy (DMA-BUF)" } else { "CPU" }, if learn_first { ", each start after a shared-memory learning run" } else { "" });
        let (mut rates, mut holds, mut renegotiated) = (Vec::new(), Vec::new(), 0u32);
        for i in 0..starts {
            if learn_first {
                buffer_gate_learn_run(&buffer_gate_head(node, plant_keepalive));
            }
            let r = buffer_gate_run_on(&buffer_gate_head(node, plant_keepalive), 7.0, plant_repin, zero_copy);
            eprintln!(
                "[buffer-lock] start {i}{planted}: {:.1} fps (cap {}), compositor buffers held {:.1} ms (median), source renegotiated {}x",
                r.fps,
                if zero_copy { buffer_gate_fps() } else { 60 }, r.hold_ms, r.reconfigures
            );
            rates.push(r.fps);
            holds.push(r.hold_ms);
            renegotiated += u32::from(r.reconfigures > 0);
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        let low: Vec<String> = rates.iter().filter(|f| **f < min_fps).map(|f| format!("{f:.1}")).collect();
        let held: Vec<String> = holds.iter().filter(|h| **h >= MAX_HOLD_MS).map(|h| format!("{h:.1}")).collect();
        let all = |v: &[f64]| v.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(", ");
        eprintln!("[buffer-lock] {} starts{planted}: fps [{}]; buffers held ms [{}]", rates.len(), all(&rates), all(&holds));
        eprintln!(
            "[buffer-lock] {} below {min_fps} fps, {} held a buffer {MAX_HOLD_MS} ms or longer, {renegotiated} renegotiated the source mid-stream",
            low.len(),
            held.len()
        );
        assert!(held.is_empty(), "{} of {} starts kept compositor buffers too long (ms): [{}]", held.len(), holds.len(), held.join(", "));
        assert_eq!(renegotiated, 0, "{renegotiated} of {} starts renegotiated the source mid-stream (pipewiresrc reconnects and then returns buffers a frame late)", rates.len());
        assert!(low.is_empty(), "{} of {} starts ran below {min_fps} fps: [{}]", low.len(), rates.len(), low.join(", "));
    }

    /// The wordings pipewiresrc posts when a shared window changes size (captured on KWin 6.8.2 with gstpipewire
    /// 1.4.9, the first one also in a field log), against the ones it posts for other deaths.
    #[cfg(not(windows))]
    #[test]
    fn a_source_format_change_is_told_from_other_capture_errors() {
        use crate::capture::source_format_changed;
        for resized in [
            "error: stream error: unhandled format (Some(\"../src/gst/gstpipewiresrc.c(748): on_state_changed (): /GstPipeline:pipeline8/GstPipeWireSrc:pipewiresrc6\"))",
            "error: stream error: Format negotiation failed (Some(\"../src/gst/gstpipewiresrc.c(748): on_state_changed (): /GstPipeline:pipeline0/GstPipeWireSrc:src\"))",
        ] {
            assert!(source_format_changed(resized), "a size change: {resized}");
        }
        for other in [
            // the shared window was closed
            "error: stream error: target not found (Some(\"../src/gst/gstpipewiresrc.c(748): on_state_changed (): /GstPipeline:pipeline0/GstPipeWireSrc:src\"))",
            "error: stream error: error alloc buffers: Invalid argument (None)",
            "error: Internal data stream error. (Some(\"streaming stopped, reason not-negotiated (-4)\"))",
            "error: Failed to allocate required memory. (Some(\"unhandled format in the pool\"))",
            "no frame in 4 s",
        ] {
            assert!(!source_format_changed(other), "not a size change: {other}");
        }
    }

    /// Restarts after a size change wait longer while the changes keep coming, start over only after a restarted
    /// capture stayed up for QUIET (the time a restart takes is not quiet), and stop for good after MAX_IN_A_ROW.
    #[test]
    fn resize_restarts_back_off_and_give_up() {
        use crate::call::ShareResizeBackoff as B;
        use std::time::{Duration, Instant};
        let (ms, secs) = (Duration::from_millis, Duration::from_secs);
        let t0 = Instant::now();
        // a window being dragged: every restart comes up and dies on the next change a second later
        let (mut b, mut t, mut waits) = (B::new(), t0, Vec::new());
        for _ in 0..6 {
            waits.push(b.next(t).expect("a wait").as_millis() as u64);
            t += secs(1);
            b.restarted(b.seen(), t);
            t += secs(1);
        }
        assert_eq!(waits, [400, 800, 1600, 2000, 2000, 2000]);
        // the last restart stayed up: the next change starts over
        t += B::QUIET;
        assert_eq!(b.next(t), Some(ms(400)), "a capture that stayed up ends the run");
        // a restart that takes a minute (or never comes up) is not a quiet spell
        t += secs(60);
        assert_eq!(b.next(t), Some(ms(800)), "slow recovery keeps the run");
        b.restarted(b.seen(), t);
        t += B::QUIET - ms(1);
        assert_eq!(b.next(t), Some(ms(1600)), "up for less than QUIET keeps the run");
        // a restart that finishes AFTER a newer change was seen: the capture it brought up is the one that change
        // was seen on, so it is not up, however long the next recovery takes
        let began = b.seen();
        assert_eq!(b.next(t), Some(ms(2000)), "the newer change, seen while that restart still ran");
        b.restarted(began, t);
        t += secs(60);
        assert_eq!(b.next(t), Some(ms(2000)), "the run goes on");
        // any restart that brings a capture up counts (a quality change too)
        b.restarted(b.seen(), t);
        t += B::QUIET + ms(1);
        assert_eq!(b.next(t), Some(ms(400)));

        let (mut b, mut t, mut n) = (B::new(), t0, 0u32);
        while b.next(t).is_some() {
            n += 1;
            t += secs(20);
            b.restarted(b.seen(), t);
            t += secs(2);
            assert!(n <= 1000, "never gives up");
        }
        assert_eq!(n, B::MAX_IN_A_ROW, "slow restarts count like fast ones");
        t += secs(30);
        assert_eq!(b.next(t), None, "still none while the changes keep coming");
    }

    /// A pipeline ends once: whichever of the two watchers sees it first decides, and the other gets nothing.
    #[test]
    fn a_pipeline_gets_one_ending() {
        use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
        let (dead, resized) = (std::sync::Arc::new(AtomicU32::new(0)), std::sync::Arc::new(AtomicU32::new(0)));
        let end = |with_resized: bool| {
            let (d, r) = (dead.clone(), resized.clone());
            dead.store(0, SeqCst);
            resized.store(0, SeqCst);
            let on_resized: Option<Box<dyn FnOnce() + Send>> = with_resized.then(|| {
                Box::new(move || {
                    r.fetch_add(1, SeqCst);
                }) as Box<dyn FnOnce() + Send>
            });
            PipelineEnd::new(
                Some(Box::new(move || {
                    d.fetch_add(1, SeqCst);
                })),
                on_resized,
            )
        };
        let run = |e: &PipelineEnd, claims: &[bool]| -> (u32, u32, Vec<bool>) {
            let got: Vec<bool> = claims
                .iter()
                .map(|&resized| match e.claim(resized) {
                    Some(cb) => {
                        cb();
                        true
                    }
                    None => false,
                })
                .collect();
            (dead.load(SeqCst), resized.load(SeqCst), got)
        };
        // the source pad saw the new size first, then the bus brings an error and an EOS: a resize, nothing else
        assert_eq!(run(&end(true), &[true, false, false]), (0, 1, vec![true, false, false]));
        // the bus saw a death first (a closed window): the late caps do not turn it into a restart
        assert_eq!(run(&end(true), &[false, true]), (1, 0, vec![true, false]));
        // both see the same size change (1.4 can post the error and the caps): one restart
        assert_eq!(run(&end(true), &[true, true]), (0, 1, vec![true, false]));
        // nobody restarts shares (Windows, the camera): a format error is a death like any other
        assert_eq!(run(&end(false), &[true, false]), (1, 0, vec![true, false]));
    }

    /// watch_share_bus, the bus form (gstpipewire 1.4): a format error fires the resize hook and NOT the dead hook;
    /// every other death fires the dead hook only.
    #[cfg(not(windows))]
    #[test]
    fn a_format_error_restarts_a_share_and_any_other_death_ends_it() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let _ = gst::init();
        let run = |text: &str| -> (bool, bool) {
            let pipeline = gst::Pipeline::new();
            let (dead, resized) = (std::sync::Arc::new(AtomicBool::new(false)), std::sync::Arc::new(AtomicBool::new(false)));
            let (d, r) = (dead.clone(), resized.clone());
            let stop = watch_share_bus(&pipeline, Some(Box::new(move || d.store(true, SeqCst))), Some(Box::new(move || r.store(true, SeqCst))));
            let msg = gst::message::Error::builder(gst::ResourceError::Failed, text).src(&pipeline).build();
            pipeline.bus().expect("a bus").post(msg).expect("posted");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !dead.load(SeqCst) && !resized.load(SeqCst) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::thread::sleep(std::time::Duration::from_millis(50)); // the other hook would have fired by now
            stop.store(true, SeqCst);
            (dead.load(SeqCst), resized.load(SeqCst))
        };
        assert_eq!(run("stream error: unhandled format"), (false, true));
        assert_eq!(run("stream error: Format negotiation failed"), (false, true));
        assert_eq!(run("stream error: target not found"), (true, false), "a closed window ends the share");
        assert_eq!(run("Internal data stream error."), (true, false));
        // a watcher without a resize callback (Windows; the camera's watcher): a format error is a death
        let pipeline = gst::Pipeline::new();
        let dead = std::sync::Arc::new(AtomicBool::new(false));
        let d = dead.clone();
        let stop = watch_share_bus(&pipeline, Some(Box::new(move || d.store(true, SeqCst))), None);
        let msg = gst::message::Error::builder(gst::ResourceError::Failed, "stream error: unhandled format").src(&pipeline).build();
        pipeline.bus().expect("a bus").post(msg).expect("posted");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !dead.load(SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        stop.store(true, SeqCst);
        assert!(dead.load(SeqCst));
    }

    /// watch_share_bus, the source-pad form (gstpipewire 1.6: no error, caps of the new size, then a stalled stream):
    /// caps of another SIZE fire the resize hook, once; the same size again (another rate) does not. The watcher is
    /// installed once the capture RUNS, as call.rs does: the size to compare with is the one the source has by then
    /// (a probe does not replay the caps event that went by before it was added).
    #[test]
    fn a_new_size_at_the_source_restarts_a_share_once() {
        use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
        let _ = gst::init();
        let line = "videotestsrc is-live=true ! capsfilter name=c caps=video/x-raw,width=320,height=240,framerate=30/1 ! fakesink sync=false";
        let pipeline = gst::parse::launch(line).unwrap().downcast::<gst::Pipeline>().unwrap();
        let fired = std::sync::Arc::new(AtomicU32::new(0));
        let f = fired.clone();
        pipeline.set_state(gst::State::Playing).unwrap();
        let (res, _, _) = pipeline.state(gst::ClockTime::from_seconds(5));
        assert!(res.is_ok(), "the test pipeline did not start");
        std::thread::sleep(std::time::Duration::from_millis(300)); // frames flow: the first caps are long gone
        let stop = watch_share_bus(
            &pipeline,
            None,
            Some(Box::new(move || {
                f.fetch_add(1, SeqCst);
            })),
        );
        let c = pipeline.by_name("c").unwrap();
        let set = |caps: &str| c.set_property("caps", caps.parse::<gst::Caps>().unwrap());
        let settle = |want: u32| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while fired.load(SeqCst) < want && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            fired.load(SeqCst)
        };
        // (every count is read first and checked after the pipeline is down: a failed check must not unwind past a
        // playing pipeline)
        let quiet = settle(0);
        set("video/x-raw,width=320,height=240,framerate=15/1");
        let same_size = settle(0);
        set("video/x-raw,width=640,height=480,framerate=15/1");
        let new_size = settle(1);
        set("video/x-raw,width=800,height=600,framerate=15/1");
        let again = settle(1);
        stop.store(true, SeqCst);
        let _ = pipeline.set_state(gst::State::Null);
        assert_eq!(quiet, 0, "nothing changed yet");
        assert_eq!(same_size, 0, "the same size at another rate is not a size change");
        assert_eq!(new_size, 1, "another size fires the hook");
        assert_eq!(again, 1, "once: the owner restarts the capture, this pipeline is done");

        // call.rs's order: the size is watched from BEFORE the capture plays, the share's watcher comes once the
        // share is published. A change in between (which gstpipewire 1.6 follows with a stalled stream and no
        // error) is reported the moment the watcher attaches.
        let pipeline = gst::parse::launch(line).unwrap().downcast::<gst::Pipeline>().unwrap();
        install_source_size_watch(&pipeline).expect("the size watch");
        pipeline.set_state(gst::State::Playing).unwrap();
        let (res, _, _) = pipeline.state(gst::ClockTime::from_seconds(5));
        assert!(res.is_ok(), "the test pipeline did not start");
        std::thread::sleep(std::time::Duration::from_millis(300));
        pipeline.by_name("c").unwrap().set_property("caps", "video/x-raw,width=640,height=480,framerate=30/1".parse::<gst::Caps>().unwrap());
        std::thread::sleep(std::time::Duration::from_millis(700)); // the new caps went by: nobody was listening yet
        let early = std::sync::Arc::new(AtomicU32::new(0));
        let e = early.clone();
        let stop = watch_share_bus(
            &pipeline,
            None,
            Some(Box::new(move || {
                e.fetch_add(1, SeqCst);
            })),
        );
        let reported = early.load(SeqCst);
        stop.store(true, SeqCst);
        let _ = pipeline.set_state(gst::State::Null);
        assert_eq!(reported, 1, "a size change from before the watcher is reported when it attaches");
    }

    /// REAL-COMPOSITOR gate, opt-in: TINHAT_RESIZE_NODE=<the node of a WINDOW screencast> and TINHAT_RESIZE_CMD=<a
    /// shell command that changes that window's size> (the lab: KWin 6.8.2 and a KWin script). What a share does
    /// when its window changes size:
    ///   1. the app's pre-sized capture runs at the cap;
    ///   2. the command runs, and the share's watcher (`watch_share_bus`) must report the change within 8 s;
    ///   3. the restart (the size learned again, a new pre-sized capture) must run at the cap at the NEW size.
    /// TINHAT_RESIZE_PLANT=1 is 12.1.13: nothing is restarted and the old capture is measured after the change;
    /// the gate must FAIL with it.
    #[cfg(not(windows))]
    #[test]
    fn share_window_resize_gate() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
        let (Some(node), Ok(cmd)) = (
            std::env::var("TINHAT_RESIZE_NODE").ok().and_then(|v| v.trim().parse::<u32>().ok()),
            std::env::var("TINHAT_RESIZE_CMD"),
        ) else {
            eprintln!("skipping: TINHAT_RESIZE_NODE / TINHAT_RESIZE_CMD not set");
            return;
        };
        let plant = std::env::var("TINHAT_RESIZE_PLANT").is_ok();
        let floor: f64 = std::env::var("TINHAT_RESIZE_MIN_FPS").ok().and_then(|v| v.parse().ok()).unwrap_or(50.0);
        let _ = gst::init();
        let secs = std::time::Duration::from_secs;
        let learn = || -> (u32, u32) {
            let head = crate::capture::source_head_with_cap(&buffer_gate_head(node, false), 60, true);
            let pipeline = gst::parse::launch(&size_probe_desc(&head)).unwrap().downcast::<gst::Pipeline>().unwrap();
            let memo: std::sync::Arc<std::sync::Mutex<Option<(u32, u32)>>> = Default::default();
            install_size_probe(&pipeline, memo.clone()).expect("the probe's sink");
            let flowing = crate::call::first_frame_flag(&pipeline.by_name("sink").expect("the probe's sink"));
            let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
            assert!(crate::call::leased_play(&lease, &pipeline, 6000, "resize gate"), "the size-learning run did not start");
            let deadline = std::time::Instant::now() + secs(4);
            while !flowing.load(SeqCst) {
                assert!(std::time::Instant::now() < deadline, "the size-learning run got no frame in 4 s");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let _ = crate::call::set_state_bounded(pipeline.upcast_ref(), gst::State::Null, 4000, "resize gate");
            let size = *memo.lock().unwrap();
            size.expect("the size-learning run recorded no size")
        };
        // the app's pre-sized capture of a `size` source + the share's watcher: (pipeline, lease, frames, resized, stop)
        type Run = (gst::Pipeline, crate::capture_lease::Lease, std::sync::Arc<AtomicU64>, std::sync::Arc<AtomicBool>, std::sync::Arc<AtomicBool>);
        let start = |size: (u32, u32)| -> Run {
            let (w, h) = fit_even(size.0, size.1, 1920, 1080);
            let head = crate::capture::source_head_with_cap(&buffer_gate_head(node, false), 60, true);
            let desc = cpu_presized_desc(&head, "", w, h, 60, cpu_capture_threads());
            let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
            let frames = std::sync::Arc::new(AtomicU64::new(0));
            let f = frames.clone();
            let sink = pipeline.by_name("sink").expect("the capture's sink");
            sink.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                f.fetch_add(1, SeqCst);
                gst::PadProbeReturn::Ok
            });
            let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
            install_source_size_watch(&pipeline).expect("the size watch"); // before it plays, as call.rs does it
            assert!(crate::call::leased_play(&lease, &pipeline, 8000, "resize gate"), "the capture did not start");
            let deadline = std::time::Instant::now() + secs(6);
            while frames.load(SeqCst) == 0 {
                assert!(std::time::Instant::now() < deadline, "the capture got no frame in 6 s");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            // the share's watcher, installed once the capture runs (as call.rs does it)
            let resized = std::sync::Arc::new(AtomicBool::new(false));
            let r = resized.clone();
            let stop = watch_share_bus(&pipeline, None, Some(Box::new(move || r.store(true, SeqCst))));
            (pipeline, lease, frames, resized, stop)
        };
        let fps_over = |frames: &AtomicU64, d: std::time::Duration| -> f64 {
            let n0 = frames.load(SeqCst);
            std::thread::sleep(d);
            (frames.load(SeqCst) - n0) as f64 / d.as_secs_f64()
        };
        let finish = |run: Run| {
            run.4.store(true, SeqCst);
            let _ = crate::call::set_state_bounded(run.0.upcast_ref(), gst::State::Null, 4000, "resize gate");
            drop(run.1);
        };

        let size0 = learn();
        let run = start(size0);
        std::thread::sleep(secs(1));
        let before = fps_over(&run.2, secs(2));
        eprintln!("[resize-gate] sharing a {}x{} window: {before:.1} fps before the change", size0.0, size0.1);
        assert!(before >= floor, "the share must run at the cap before the window changes size: {before:.1} fps");

        let status = std::process::Command::new("sh").arg("-c").arg(&cmd).status().expect("the resize command");
        assert!(status.success(), "the resize command failed: {status:?}");
        let t = std::time::Instant::now();
        while !run.3.load(SeqCst) && t.elapsed() < secs(8) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let seen = run.3.load(SeqCst);
        eprintln!("[resize-gate] the window changed size: the watcher {} after {:.1} s", if seen { "reported it" } else { "reported NOTHING" }, t.elapsed().as_secs_f64());
        if plant {
            std::thread::sleep(secs(4).saturating_sub(t.elapsed()));
            let after = fps_over(&run.2, secs(3));
            eprintln!("[resize-gate] PLANTED 12.1.13 (no restart): {after:.1} fps from the old capture after the change");
            finish(run);
            assert!(after >= floor, "PLANTED 12.1.13: the share is dead after the window changed size: {after:.1} fps");
            return;
        }
        assert!(seen, "the share's watcher must report the size change within 8 s");
        finish(run);
        std::thread::sleep(std::time::Duration::from_millis(crate::call::ShareResizeBackoff::WAITS_MS[0]));

        let size1 = learn();
        assert_ne!(size1, size0, "the restart must learn the window's NEW size");
        let run = start(size1);
        std::thread::sleep(secs(1));
        let after = fps_over(&run.2, secs(3));
        let again = run.3.load(SeqCst);
        eprintln!("[resize-gate] restarted at {}x{}: {after:.1} fps; another size change reported: {again}", size1.0, size1.1);
        finish(run);
        assert!(after >= floor, "the restarted share must run at the cap: {after:.1} fps");
        assert!(!again, "a window that stays put must not restart the share again");
    }


    /// 12.1.12 start-time probe, opt-in, against a REAL compositor stream (TINHAT_BUFLOCK_NODE): how long a CPU
    /// share takes from building its capture to the first frame at the encoder's door, TINHAT_START_ROUNDS (default
    /// 7) starts each:
    ///   - 12.1.11: the first-frame pipeline IS the share;
    ///   - the app, size unknown: the size-learning run to its first frame, stopped, then the pre-sized pipeline
    ///     (what start_share_capture does);
    ///   - the app, size known: the pre-sized pipeline alone.
    /// Neither may cost more than 1 s over 12.1.11's, as the median AND in its slowest start.
    #[cfg(not(windows))]
    #[test]
    fn share_start_time_probe() {
        let Some(node) = std::env::var("TINHAT_BUFLOCK_NODE").ok().and_then(|v| v.trim().parse::<u32>().ok()) else {
            eprintln!("skipping: TINHAT_BUFLOCK_NODE not set");
            return;
        };
        let _ = gst::init();
        // one capture start, up to its first frame at the appsink: the running pipeline, its lease, the ms it took
        let start = |head: &str, presized: bool| -> (gst::Pipeline, crate::capture_lease::Lease, f64) {
            let t0 = std::time::Instant::now();
            let head = crate::capture::source_head_with_cap(head, 60, true);
            let desc = if presized {
                cpu_presized_desc(&head, "", 1280, 720, 60, cpu_capture_threads())
            } else {
                cpu_capture_desc(&head, "", 60, cpu_capture_threads())
            };
            let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
            install_first_frame_repin(&pipeline, 1280, 720, None, Default::default(), "probe");
            let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
            let flowing = crate::call::first_frame_flag(&sink);
            let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
            assert!(crate::call::leased_play(&lease, &pipeline, 8000, "start-time probe"), "the probe's capture did not start");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
            while !flowing.load(std::sync::atomic::Ordering::SeqCst) {
                assert!(std::time::Instant::now() < deadline, "no first frame in 6 s");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            (pipeline, lease, t0.elapsed().as_secs_f64() * 1000.0)
        };
        let stop = |p: gst::Pipeline| {
            let _ = crate::call::set_state_bounded(p.upcast_ref(), gst::State::Null, 4000, "start-time probe");
        };
        let median = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[v.len() / 2]
        };
        // the app's size-learning run: Ok((ms to its first frame, ms its stop took, the size it learned))
        let learn = || -> (f64, f64, Option<(u32, u32)>) {
            let t0 = std::time::Instant::now();
            let head = crate::capture::source_head_with_cap(&buffer_gate_head(node, false), 60, true);
            let pipeline = gst::parse::launch(&size_probe_desc(&head)).unwrap().downcast::<gst::Pipeline>().unwrap();
            let memo: std::sync::Arc<std::sync::Mutex<Option<(u32, u32)>>> = Default::default();
            install_size_probe(&pipeline, memo.clone()).expect("the probe's sink");
            let flowing = crate::call::first_frame_flag(&pipeline.by_name("sink").expect("the probe's sink"));
            let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
            assert!(crate::call::leased_play(&lease, &pipeline, 6000, "start-time probe"), "the size-learning run did not start");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
            while !flowing.load(std::sync::atomic::Ordering::SeqCst) {
                assert!(std::time::Instant::now() < deadline, "the size-learning run got no frame in 4 s");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let first = t0.elapsed().as_secs_f64() * 1000.0;
            let t1 = std::time::Instant::now();
            let _ = crate::call::set_state_bounded(pipeline.upcast_ref(), gst::State::Null, 4000, "start-time probe");
            let size = *memo.lock().unwrap();
            (first, t1.elapsed().as_secs_f64() * 1000.0, size)
        };
        let rounds: u32 = std::env::var("TINHAT_START_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
        let (mut old, mut learned, mut known) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..rounds {
            let (p, lease, ms) = start(&buffer_gate_head(node, true), false);
            old.push(ms);
            stop(p);
            drop(lease);
            std::thread::sleep(std::time::Duration::from_millis(300));

            let t0 = std::time::Instant::now();
            let (learn_ms, stop_ms, size) = learn();
            assert_eq!(size, Some((1920, 1080)), "the size-learning run must record the source's real size");
            let (p, lease, pre_ms) = start(&buffer_gate_head(node, false), true);
            let total = t0.elapsed().as_secs_f64() * 1000.0;
            eprintln!("[start-time] round {i}: learn {learn_ms:.0} ms + stop {stop_ms:.0} ms + pre-sized {pre_ms:.0} ms = {total:.0} ms");
            learned.push(total);
            stop(p);
            drop(lease);
            std::thread::sleep(std::time::Duration::from_millis(300));

            let (p, lease, ms) = start(&buffer_gate_head(node, false), true);
            known.push(ms);
            stop(p);
            drop(lease);
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let fmt = |v: &[f64]| v.iter().map(|x| format!("{x:.0}")).collect::<Vec<_>>().join(", ");
        eprintln!("[start-time] 12.1.11 (first-frame pipeline is the share): [{}] ms", fmt(&old));
        eprintln!("[start-time] the app, size unknown (learn, stop, pre-sized): [{}] ms", fmt(&learned));
        eprintln!("[start-time] the app, size known (pre-sized): [{}] ms", fmt(&known));
        let worst = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
        let (w_learned, w_known) = (worst(&learned), worst(&known));
        let (m_old, m_learned, m_known) = (median(&mut old), median(&mut learned), median(&mut known));
        eprintln!(
            "[start-time] medians: 12.1.11 {m_old:.0} ms, size unknown {m_learned:.0} ms ({:+.0}; slowest {w_learned:.0}), size known {m_known:.0} ms ({:+.0}; slowest {w_known:.0})",
            m_learned - m_old,
            m_known - m_old
        );
        assert!(m_learned - m_old <= 1000.0, "the learning start costs {:.0} ms more than 12.1.11's", m_learned - m_old);
        assert!(m_known - m_old <= 1000.0, "the pre-sized start costs {:.0} ms more than 12.1.11's", m_known - m_old);
        assert!(w_learned - m_old <= 1000.0, "the slowest learning start took {w_learned:.0} ms (12.1.11's median {m_old:.0})");
        assert!(w_known - m_old <= 1000.0, "the slowest pre-sized start took {w_known:.0} ms (12.1.11's median {m_old:.0})");
    }

    /// 12.1.12 still-screen probe, opt-in, against a REAL compositor stream whose screen does not change:
    /// TINHAT_STILL_NODE=<node id>, TINHAT_STILL_SECS (default 130). The share's source carries no keepalive, so the
    /// feeder's own repeater must keep handing frames to the encoder for the whole run with the compositor silent
    /// (at least 5 a second in every 5 s window), from the one frame the compositor sends when the stream starts.
    /// TINHAT_STILL_FIRST_MS (default 3000) is how long that first frame may take: a compositor that sends nothing
    /// until its screen changes (the wlroots portal) is given one change by the lab script within that time.
    /// TINHAT_STILL_STARTS=N instead runs N short starts and only counts how many got their first frame within
    /// TINHAT_STILL_FIRST_MS: how often a still screen's one start frame is lost before the lease's gate opens.
    #[cfg(not(windows))]
    #[test]
    fn still_screen_share_stays_live() {
        let Some(node) = std::env::var("TINHAT_STILL_NODE").ok().and_then(|v| v.trim().parse::<u32>().ok()) else {
            eprintln!("skipping: TINHAT_STILL_NODE not set");
            return;
        };
        let _ = gst::init();
        let secs: u64 = std::env::var("TINHAT_STILL_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(130);
        let first_ms: u64 = std::env::var("TINHAT_STILL_FIRST_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(3000);
        // NativeVideoSource::new spawns onto the LiveKit runtime: give this thread one
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        // one start of the app's pre-sized CPU capture into the app's feeder: the running pipeline, its lease, the
        // count of buffers that left the source, and the ms to the first frame at the feeder's door (None = none)
        let start = || {
            let head = crate::capture::source_head_with_cap(&buffer_gate_head(node, false), 60, true);
            let desc = cpu_presized_desc(&head, "", 1280, 720, 60, cpu_capture_threads());
            let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
            let seen = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            {
                let seen = seen.clone();
                let pad = pipeline.iterate_sources().into_iter().flatten().next().and_then(|e| e.static_pad("src")).expect("source pad");
                pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    gst::PadProbeReturn::Ok
                });
            }
            let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
            let source = NativeVideoSource::new(livekit::webrtc::video_source::VideoResolution { width: 1280, height: 720 }, true);
            wire_appsink_to_source(&sink, source);
            let flowing = crate::call::first_frame_flag(&sink);
            let lease = crate::capture_lease::take(crate::capture_lease::Kind::Screen, None).expect("a screen lease");
            assert!(crate::call::leased_play(&lease, &pipeline, 8000, "still-screen probe"), "the probe's capture did not start");
            let t0 = std::time::Instant::now();
            let mut first = None;
            while first.is_none() && t0.elapsed() < std::time::Duration::from_millis(first_ms) {
                if flowing.load(std::sync::atomic::Ordering::SeqCst) {
                    first = Some(t0.elapsed().as_millis() as u64);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            (pipeline, lease, seen, first)
        };
        if let Some(starts) = std::env::var("TINHAT_STILL_STARTS").ok().and_then(|v| v.parse::<u32>().ok()) {
            let (mut got, mut lost_at_the_gate, mut nothing_sent) = (0, 0, 0);
            for _ in 0..starts {
                let (pipeline, lease, seen, first) = start();
                match (first, seen.load(std::sync::atomic::Ordering::SeqCst)) {
                    (Some(_), _) => got += 1,
                    (None, 0) => nothing_sent += 1,
                    (None, _) => lost_at_the_gate += 1,
                }
                let _ = pipeline.set_state(gst::State::Null);
                drop(lease);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            eprintln!(
                "[still] {starts} starts on a still screen: {got} got their first frame within {first_ms} ms, {lost_at_the_gate} lost it before the gate opened, {nothing_sent} were sent none"
            );
            return;
        }
        let (pipeline, _lease, seen, first) = start();
        eprintln!(
            "[still] first frame {} ({} buffer(s) left the source so far)",
            first.map(|ms| format!("through after {ms} ms")).unwrap_or_else(|| format!("MISSING after {first_ms} ms")),
            seen.load(std::sync::atomic::Ordering::SeqCst)
        );
        if first.is_none() {
            let _ = pipeline.set_state(gst::State::Null);
        }
        assert!(first.is_some(), "no first frame within {first_ms} ms");
        let mut worst = u64::MAX;
        let mut total = 0;
        let windows = (secs / 5).max(1);
        for w in 0..windows {
            let before = video_frames_fed();
            let at_source = seen.load(std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_secs(5));
            let fed = video_frames_fed() - before;
            let fresh = seen.load(std::sync::atomic::Ordering::SeqCst) - at_source;
            worst = worst.min(fed);
            total += fed;
            if w % 6 == 0 || fed < 25 {
                eprintln!("[still] {:>3} s: {fed} frames to the encoder in 5 s ({fresh} new from the compositor)", (w + 1) * 5);
            }
        }
        let _ = pipeline.set_state(gst::State::Null);
        eprintln!("[still] {} s: {total} frames to the encoder, worst 5 s window {worst}", windows * 5);
        assert!(worst >= 25, "a 5 s window got only {worst} frames: the share would freeze for the receiver");
    }

    /// 12.1.8: the capped head offers max-framerate EXACTLY fps first, then anything; no cap = the plain head.
    #[cfg(not(windows))]
    #[test]
    fn source_head_carries_the_max_framerate() {
        let head = crate::capture::source_head(Some(3), 7, 0);
        let head = head.as_str();
        assert_eq!(
            crate::capture::source_head_with_cap(head, 60, true),
            format!("{head} ! capsfilter name=ratecap caps=\"video/x-raw(ANY),max-framerate=(fraction)60/1; video/x-raw(ANY)\"")
        );
        assert_eq!(crate::capture::source_head_with_cap(head, 0, true), head, "fps 0 = no cap");
        assert_eq!(crate::capture::source_head_with_cap(head, 60, false), head, "cap off = the plain head");
    }

    /// 12.1.9: the zero-copy head accepts ONLY DMA-BUF (capped first, then uncapped); no shm structure, so a compositor
    /// without DMA-BUF makes the candidate fail and the share falls back to the CUDA path.
    #[cfg(not(windows))]
    #[test]
    fn dmabuf_head_accepts_only_dmabuf() {
        let head = crate::capture::source_head(Some(3), 7, 0);
        let head = head.as_str();
        let capped = crate::capture::source_head_dmabuf(head, 60, true);
        assert_eq!(
            capped,
            format!("{head} ! capsfilter name=ratecap caps=\"video/x-raw(memory:DMABuf),max-framerate=(fraction)60/1; video/x-raw(memory:DMABuf)\"")
        );
        assert_eq!(crate::capture::source_head_dmabuf(head, 60, false), format!("{head} ! capsfilter name=ratecap caps=\"video/x-raw(memory:DMABuf)\""));
        assert_eq!(crate::capture::source_head_dmabuf(head, 0, true), format!("{head} ! capsfilter name=ratecap caps=\"video/x-raw(memory:DMABuf)\""));
        let _ = gst::init();
        let caps: gst::Caps = "video/x-raw(memory:DMABuf),max-framerate=(fraction)60/1; video/x-raw(memory:DMABuf)".parse().unwrap();
        assert_eq!(caps.size(), 2);
        for s in caps.iter_with_features() {
            assert!(s.1.contains("memory:DMABuf"), "every structure must be DMA-BUF: {caps}");
        }
        assert!(!caps.can_intersect(&"video/x-raw,format=BGRA".parse::<gst::Caps>().unwrap()), "shm must not match");
    }

    /// The zero-copy tail (glupload -> glcolorscale -> glcolorconvert I420 -> gldownload) delivers I420 frames at the
    /// pinned size. Fed from system memory here (a test source can't make a DMA-BUF); the DMA-BUF import is the rig gate
    /// below. Skips (says so) when this machine has no GL at all.
    #[cfg(not(windows))]
    #[test]
    fn gl_dmabuf_tail_scales_to_i420() {
        let _ = gst::init();
        if !gl_dmabuf_available() {
            eprintln!("skipping: no GStreamer GL elements");
            return;
        }
        // preflight: can this machine run GL at all? (the builder has no EGL; the GPU rig and the desktops do)
        let pre = gst::parse::launch("videotestsrc num-buffers=1 ! glupload ! gldownload ! fakesink").unwrap();
        let pre_ok = pre.set_state(gst::State::Playing).is_ok()
            && pre
                .bus()
                .unwrap()
                .timed_pop_filtered(gst::ClockTime::from_seconds(5), &[gst::MessageType::Eos, gst::MessageType::Error])
                .is_some_and(|m| matches!(m.view(), gst::MessageView::Eos(_)));
        let _ = pre.set_state(gst::State::Null);
        if !pre_ok {
            eprintln!("skipping: no working GL here (preflight videotestsrc ! glupload ! gldownload failed)");
            return;
        }
        // GL works: from here on every failure is the tail's
        let head = "videotestsrc num-buffers=40 ! video/x-raw,format=RGBA,width=1280,height=540,framerate=120/1";
        let desc = gl_dmabuf_desc(head, 640, 270, 60);
        let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).expect("zero-copy tail did not start");
        let mut n = 0;
        let mut caps = None;
        while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(5)) {
            caps = sample.caps().map(|c| c.to_owned());
            n += 1;
        }
        let bus_err = pipeline.bus().and_then(|b| b.pop_filtered(&[gst::MessageType::Error]));
        let _ = pipeline.set_state(gst::State::Null);
        if let Some(m) = bus_err {
            if let gst::MessageView::Error(e) = m.view() {
                panic!("zero-copy tail failed: {} ({:?})", e.error(), e.debug());
            }
        }
        // 40 frames at 120 fps -> ~20 at the 60 cap; the leaky queue / dropping appsink may shed a few
        assert!(n >= 5, "only {n} frames through the zero-copy tail");
        let caps = caps.unwrap();
        let st = caps.structure(0).unwrap();
        assert_eq!(st.get::<&str>("format").unwrap(), "I420", "{caps}");
        assert_eq!((st.get::<i32>("width").unwrap(), st.get::<i32>("height").unwrap()), (640, 270), "{caps}");
        assert!(caps.features(0).map(|f| f.is_any() || !f.contains("memory:GLMemory")).unwrap_or(true), "must be system memory: {caps}");
    }

    /// SHARE-GAME-LAG zero-copy gate (12.1.9), opt-in: TINHAT_DMABUF_GATE=/path/to/kwingpu-src (stream-perf tool,
    /// share claude/tinhat-desktop/SHARE-GAME-LAG/stream-perf-20261103/) on a machine with an NVIDIA EGL + PipeWire
    /// (the laptop GPU rig). The producer negotiates like KWin's screencast: DMA-BUF (the modifier NVIDIA's EGL exports)
    /// offered FIRST, shm second, max-framerate [0..165]. Runs, each through the app's own launch lines at a 60 fps share:
    ///   zero-copy head + GL tail vs the DMA-BUF producer: it must pick DMA-BUF and the share must get >= 54 fps;
    ///   control 1, the same head vs a shm-only producer: NO frames (that is what makes the app fall back to CUDA);
    ///   control 2, the 12.1.8 CUDA chain vs the DMA-BUF producer: it picks shm (the readback being removed).
    #[cfg(not(windows))]
    #[test]
    fn dmabuf_capture_gate() {
        let Some(bin) = std::env::var_os("TINHAT_DMABUF_GATE") else {
            eprintln!("skipping: TINHAT_DMABUF_GATE not set");
            return;
        };
        let _ = gst::init();
        // (what the producer says the consumer chose, frames/s the share got)
        // (what the producer says the consumer chose, fps in the fixed window, all samples, bus errors)
        let run = |dmabuf_producer: bool, desc_for: &dyn Fn(u32) -> String| -> (String, f64, u32, usize) {
            let mut cmd = std::process::Command::new(&bin);
            cmd.args(["1920", "1080", "165", "14", "range0"]).stdout(std::process::Stdio::piped());
            cmd.env_remove("DMABUF").env_remove("GPU");
            if dmabuf_producer { cmd.env("DMABUF", "1"); } else { cmd.env("GPU", "1"); }
            let mut child = cmd.spawn().expect("kwingpu-src");
            let out = child.stdout.take().unwrap();
            let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let (tx, rx) = std::sync::mpsc::channel::<u32>();
            let reader = {
                let lines = lines.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        if let Some(id) = l.strip_prefix("node id: ").and_then(|v| v.trim().parse().ok()) {
                            let _ = tx.send(id);
                        }
                        lines.lock().unwrap().push(l);
                    }
                })
            };
            let node = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("producer node id");
            let pipeline = gst::parse::launch(&desc_for(node)).unwrap().downcast::<gst::Pipeline>().unwrap();
            let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
            // started like every capture: through the lease (capture_lint; a refused or failed start = no frames)
            let _ = crate::call::leased_start(crate::capture_lease::Kind::Screen, &pipeline, 8000, "dmabuf gate");
            // warm-up 2 s, then count over a FIXED 6 s window (a late burst can't pass); total = every sample seen
            let t0 = std::time::Instant::now();
            let (mut n, mut total) = (0u32, 0u32);
            while t0.elapsed() < std::time::Duration::from_secs(8) {
                if sink.try_pull_sample(gst::ClockTime::from_mseconds(200)).is_some() {
                    total += 1;
                    if t0.elapsed() >= std::time::Duration::from_secs(2) {
                        n += 1;
                    }
                }
            }
            let errors = pipeline
                .bus()
                .map(|b| std::iter::from_fn(|| b.pop_filtered(&[gst::MessageType::Error])).count())
                .unwrap_or(0);
            let _ = pipeline.set_state(gst::State::Null);
            let fps = n as f64 / 6.0;
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            let chose = lines
                .lock()
                .unwrap()
                .iter()
                .find_map(|l| l.strip_prefix("[kwingpu] consumer chose ").map(|r| r.split(' ').next().unwrap_or("").to_string()))
                .unwrap_or_else(|| "nothing".into());
            eprintln!(
                "[dmabuf-gate] producer {} -> consumer chose {chose}, share got {fps:.1} fps ({total} samples, {errors} bus errors)",
                if dmabuf_producer { "DMA-BUF+shm" } else { "shm only" }
            );
            (chose, fps, total, errors)
        };
        let src = |node: u32| crate::capture::source_head(None, node, 0);
        // TINHAT_DMABUF_GATE_PLANT=1 = the planted fault that shows the gate can fail: a head that asks for system
        // memory (what 12.1.8 effectively negotiated), so the producer hands over shm and the DMA-BUF assertion must fire.
        let plant = std::env::var_os("TINHAT_DMABUF_GATE_PLANT").is_some();
        let zero_copy = |node: u32| {
            let head = if plant {
                format!("{} ! capsfilter name=ratecap caps=\"video/x-raw,max-framerate=(fraction)60/1\"", src(node))
            } else {
                crate::capture::source_head_dmabuf(&src(node), 60, true)
            };
            gl_dmabuf_desc(&head, 960, 540, 60)
        };
        let (chose, fps, _, errors) = run(true, &zero_copy);
        assert_eq!(chose, "DMA-BUF", "the zero-copy head must take the DMA-BUF");
        assert!(fps >= 54.0, "zero-copy share got {fps:.1} fps");
        assert_eq!(errors, 0, "the zero-copy share posted bus errors");
        assert!(cuda_scale_available(), "the controls need the CUDA chain (an NVIDIA rig)");
        let cuda = |node: u32| cuda_presized_desc(&crate::capture::source_head_with_cap(&src(node), 60, true), 960, 540, 60);
        // control 1: the shm-only producer WORKS (an accepting chain gets frames from it) ...
        let (chose_ok, fps_ok, _, _) = run(false, &cuda);
        assert!(chose_ok == "shm" && fps_ok > 10.0, "control 1a: the shm-only producer did not work ({chose_ok}, {fps_ok:.1} fps)");
        // ... and the DMA-BUF-only head gets NOTHING from it: what makes the app fall back to CUDA
        let (_, _, total_shm, _) = run(false, &zero_copy);
        assert_eq!(total_shm, 0, "control 1b: the DMA-BUF-only head took {total_shm} frames from a shm-only producer");
        // control 2: the 12.1.8 CUDA chain against the DMA-BUF producer picks shm (the read-back this removes)
        let (chose_cuda, fps_cuda, _, _) = run(true, &cuda);
        assert_eq!(chose_cuda, "shm", "control 2: the 12.1.8 CUDA chain must still pick shm");
        assert!(fps_cuda > 0.0, "control 2 got no frames");
    }

    /// The capped head parses and negotiates through the real CPU launch line with a source that has NO
    /// max-framerate field (GStreamer side; the PipeWire side is the gate below).
    #[cfg(not(windows))]
    #[test]
    fn capped_head_negotiates_without_a_max_framerate_field() {
        let _ = gst::init();
        let head = crate::capture::source_head_with_cap(
            // faster than the cap: videorate drop-only can't raise a rate (a 30 fps source fails with or without the
            // cap); the field source is variable-rate or the game's rate
            "videotestsrc num-buffers=40 ! video/x-raw,format=BGRx,width=640,height=360,framerate=120/1",
            60,
            true,
        );
        let desc = cpu_capture_desc(&head, "", 60, 2);
        let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
        install_first_frame_repin(&pipeline, 640, 360, None, Default::default(), "test");
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let mut n = 0;
        while sink.try_pull_sample(gst::ClockTime::from_seconds(3)).is_some() {
            n += 1;
        }
        let _ = pipeline.set_state(gst::State::Null);
        assert!(n >= 15, "only {n} frames through the capped head"); // 40 at 120 fps -> ~20 at the 60 cap
    }

    /// SHARE-GAME-LAG gate (12.1.8), opt-in: TINHAT_RATECAP_GATE=/path/to/kwinlike-src with a PipeWire daemon in the
    /// environment (the build machine's rig). kwinlike-src negotiates like a compositor's screencast and then produces at
    /// the negotiated maximum (KWin: `m_vsync->setRefreshRate(framerate())`), writing every frame. Runs, each through
    /// the app's own CPU capture launch line and head at a 60 fps share, 165 Hz "monitor":
    ///   kwin   ([0..165] offered, KWin's form) capped:   negotiated max must be EXACTLY 60/1, the source <= 63 fps
    ///   mutter ([1..165], mutter/xdpw/Hyprland form) capped: the same (the range form would have picked 1 fps)
    ///   fixed  (165 only) capped:   negotiates via the plain structure (165) and the share still gets ~60
    ///   kwin   cap OFF (control):   negotiated max 165, the source runs free (>= 120 fps) — the gate can fail.
    #[cfg(not(windows))]
    #[test]
    fn rate_cap_gate() {
        let Some(bin) = std::env::var_os("TINHAT_RATECAP_GATE") else {
            eprintln!("skipping: TINHAT_RATECAP_GATE not set");
            return;
        };
        let _ = gst::init();
        // (negotiated max_framerate as "n/d", the source's produced fps after warm-up, the share's fps)
        let run = |mode: &str, cap: bool| -> (String, f64, f64) {
            let mut child = std::process::Command::new(&bin)
                .args(["1920", "1080", "165", "16", mode])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("kwinlike-src");
            let out = child.stdout.take().unwrap();
            let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let (tx, rx) = std::sync::mpsc::channel::<u32>();
            let reader = {
                let lines = lines.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        if let Some(id) = l.strip_prefix("node id: ").and_then(|v| v.trim().parse().ok()) {
                            let _ = tx.send(id);
                        }
                        lines.lock().unwrap().push(l);
                    }
                })
            };
            let node = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("no node id from kwinlike-src");
            let head = crate::capture::source_head_with_cap(&crate::capture::source_head(None, node, 0), 60, cap);
            let desc = cpu_capture_desc(&head, "", 60, cpu_capture_threads());
            let pipeline = gst::parse::launch(&desc).unwrap().downcast::<gst::Pipeline>().unwrap();
            install_first_frame_repin(&pipeline, 1920, 1080, None, Default::default(), "gate");
            let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
            // started like every capture: through the lease (capture_lint)
            assert!(crate::call::leased_start(crate::capture_lease::Kind::Screen, &pipeline, 8000, "rate-cap gate"), "the gate's capture did not start");
            let t0 = std::time::Instant::now();
            let (mut n, mut first) = (0u32, None);
            while t0.elapsed().as_secs_f64() < 13.0 {
                if sink.try_pull_sample(gst::ClockTime::from_mseconds(200)).is_some() && t0.elapsed().as_secs_f64() >= 3.0 {
                    first.get_or_insert_with(std::time::Instant::now);
                    n += 1;
                }
            }
            let share_fps = n as f64 / first.map(|f| f.elapsed().as_secs_f64()).unwrap_or(1.0).max(0.001);
            let _ = pipeline.set_state(gst::State::Null);
            let _ = child.wait();
            let _ = reader.join();
            let log = lines.lock().unwrap().join("\n");
            let neg = log
                .lines()
                .find_map(|l| l.strip_prefix("[kwinlike] negotiated ")?.split("max_framerate ").nth(1)?.split_whitespace().next().map(str::to_owned))
                .unwrap_or_default();
            // complete 5 s reports only, after the first (warm-up)
            let produced: Vec<f64> = log
                .lines()
                .filter_map(|l| l.strip_prefix("[kwinlike] produced ")?.split_whitespace().next()?.parse().ok())
                .collect();
            let src_fps = produced.iter().skip(1).take(2).copied().fold(0.0, f64::max);
            eprintln!(
                "[ratecap-gate] {mode:6} cap {}: negotiated max {neg}, source produced {src_fps:.1} fps, share got {share_fps:.1} fps",
                if cap { "ON " } else { "OFF" }
            );
            (neg, src_fps, share_fps)
        };
        let kwin = run("range0", true);
        let mutter = run("range1", true);
        let fixed = run("fixed", true);
        let control = run("range0", false);
        assert_eq!(kwin.0, "60/1", "KWin-style offer: negotiated max");
        assert!(kwin.1 > 0.0 && kwin.1 <= 63.0, "KWin-style: the source still produced {:.1} fps", kwin.1);
        assert!(kwin.2 >= 54.0, "KWin-style: the share got {:.1} fps", kwin.2);
        assert_eq!(mutter.0, "60/1", "[1..refresh] offer: negotiated max (a range cap would pick 1)");
        assert!(mutter.2 >= 54.0, "[1..refresh]: the share got {:.1} fps", mutter.2);
        assert_eq!(fixed.0, "165/1", "fixed-max producer: negotiates through the plain structure");
        assert!(fixed.2 >= 54.0, "fixed-max producer: the share still works ({:.1} fps)", fixed.2);
        assert_eq!(control.0, "165/1", "control: without the cap the stream takes the producer's maximum");
        assert!(control.1 >= 120.0, "control: the source should run free ({:.1} fps): the gate could not fail", control.1);
    }

    /// Half the cores, 1..=8 (12.1.2: was at most 4).
    #[test]
    fn cpu_capture_threads_scale_to_eight() {
        assert_eq!(cpu_capture_threads_for(1), 1);
        assert_eq!(cpu_capture_threads_for(8), 4);
        assert_eq!(cpu_capture_threads_for(16), 8);
        assert_eq!(cpu_capture_threads_for(32), 8);
    }

    /// The [lk/cadence] verdicts, from the field numbers (a 12.1.0 field log: cap 60, ~36 fps out; RC1 first-start: 19 fps).
    #[test]
    fn cadence_verdict_names_the_stage() {
        let m = |src, out, scale_ms, chain_ms: f64, busy| Cadence { chain_measured: true, cap: 60.0, src, out, scale_ms, chain_ms, chain_busy: busy };
        assert_eq!(cadence_verdict(&m(100.0, 59.0, 3.0, 4.0, 0.3)), "at the cap (within 10 %)");
        assert_eq!(cadence_verdict(&m(0.0, 0.0, 0.0, 0.0, 0.0)), "no frames");
        assert_eq!(cadence_verdict(&Cadence { chain_measured: false, ..m(36.0, 36.0, 0.0, 0.0, 0.0) }), "below the cap; this pipeline's stages are not measured");
        // RC1 P1: source 19, chain busy most of the time -> the pipeline, NOT the compositor
        assert_eq!(cadence_verdict(&m(19.5, 19.5, 2.0, 48.0, 0.94)), "the capture pipeline (upload/scale/download) is the ceiling");
        // 12.1.0 CPU path: 36 fps x 25 ms in the scaler
        assert_eq!(cadence_verdict(&m(36.0, 36.0, 25.0, 0.0, 0.0)), "the capture pipeline (upload/scale/download) is the ceiling");
        // chain mostly idle, few buffers: the source
        assert!(cadence_verdict(&m(36.0, 36.0, 5.0, 6.0, 0.22)).starts_with("few buffers at the source pad"));
        assert_eq!(cadence_verdict(&m(60.0, 30.0, 5.0, 6.0, 0.36)), "frames lost between the source and the appsink");
    }

    /// Pacing proof for the CPU path: a LIVE 5120x2160 BGRx source at 60 fps through the real launch line (cap 60,
    /// 3408x1440 box like the field test's 1440p share) with the cadence probes installed. Always: frames flow. With
    /// TINHAT_PERF_TESTS=1 (an idle machine with >= 8 cores, release build): >= 54 fps at the appsink.
    #[test]
    fn cpu_capture_keeps_60_from_a_5k_source() {
        let _ = gst::init();
        let src = "videotestsrc is-live=true pattern=solid-color ! video/x-raw,format=BGRx,width=5120,height=2160,framerate=60/1";
        let desc = cpu_capture_desc(src, "", 60, cpu_capture_threads());
        let Ok(pipeline) = gst::parse::launch(&desc).map(|p| p.downcast::<gst::Pipeline>().unwrap()) else {
            eprintln!("skipping: the CPU capture pipeline cannot run here");
            return;
        };
        install_first_frame_repin(&pipeline, 3408, 1440, None, Default::default(), "test");
        install_cadence_probes(&pipeline, 60, "test CPU");
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let (mut n, mut warm) = (0u32, None);
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs_f64() < 7.0 {
            if sink.try_pull_sample(gst::ClockTime::from_mseconds(200)).is_none() {
                continue;
            }
            // count from 1 s in: the first second is negotiation + the re-pin
            if t0.elapsed().as_secs_f64() >= 1.0 {
                warm.get_or_insert_with(std::time::Instant::now);
                n += 1;
            }
        }
        let fps = n as f64 / warm.map(|w| w.elapsed().as_secs_f64()).unwrap_or(1.0);
        let _ = pipeline.set_state(gst::State::Null);
        eprintln!("cpu capture 5120x2160 -> 3408x1440 ({} threads): {fps:.1} fps", cpu_capture_threads());
        assert!(n > 0, "no frames");
        if std::env::var_os("TINHAT_PERF_TESTS").is_some() {
            assert!(fps >= 54.0, "{fps:.1} fps");
        }
    }
}

/// 12.1.4 lab case (BUG-20261030 finding 1): a live 60 fps source through the REAL share feeder
/// (`wire_appsink_to_source`) into a real `NativeVideoSource`, with a sink on its track recording the timestamps the
/// SDK hands on. Mid-share it injects ONE wrapped PTS (frame 120: a running time of -9.3 s read as u64 ns, as in
/// the field log) and later a PTS reset to 0 (frame 300: a capture restart). Run twice through the identical path: with
/// 12.1.3's stamping rule (test-only switch) and with 12.1.4's. Proves for 12.1.4: every delivered frame reaches the
/// track, timestamps strictly increase, and keep the 60 fps spacing after both events; and shows what 12.1.3's rule
/// turned the same events into at the same point. What libwebrtc's encoder then drops is NOT modelled here: the field
/// log (encoder fed ~half) and a real share are that evidence. Opt-in, run alone: TINHAT_PACING_LAB=1, filter
/// `pacing_lab` (the legacy switch is process-wide).
#[cfg(test)]
mod pacing_lab {
    use super::*;
    use futures_util::StreamExt;
    use livekit::webrtc::video_stream::native::NativeVideoStream;
    use std::sync::{Arc, Mutex};

    /// (frames delivered to the appsink, timestamps the track sink received)
    fn run(legacy: bool) -> (usize, Vec<i64>) {
        LEGACY_RULE_FOR_LAB.store(legacy, std::sync::atomic::Ordering::SeqCst);
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let source = NativeVideoSource::new(VideoResolution { width: 320, height: 240 }, true);
        let track = LocalVideoTrack::create_video_track("pacing-lab", RtcVideoSource::Native(source.clone()));
        let received: Arc<Mutex<Vec<i64>>> = Default::default();
        // the sink is attached HERE, before anything plays (no startup frames missed)
        let mut stream = NativeVideoStream::new(track.rtc_track());
        {
            let rx = received.clone();
            rt.spawn(async move {
                while let Some(frame) = stream.next().await {
                    rx.lock().unwrap().push(frame.timestamp_us);
                }
            });
        }
        let pipeline = gst::parse::launch(
            "videotestsrc is-live=true pattern=ball ! video/x-raw,format=I420,width=320,height=240,framerate=60/1 ! \
             identity name=inj ! appsink name=sink emit-signals=false max-buffers=8 drop=false sync=false",
        )
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let n_in = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let reset_at: Arc<Mutex<Option<u64>>> = Default::default();
        {
            let (n_in, reset_at) = (n_in.clone(), reset_at.clone());
            pipeline.by_name("inj").unwrap().static_pad("src").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let n = n_in.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if let Some(gst::PadProbeData::Buffer(buf)) = info.data.as_mut() {
                    let pts = buf.pts().map(|t| t.nseconds()).unwrap_or(0);
                    let new = if n == 120 {
                        Some(u64::MAX - 9_300_000_000)
                    } else if n >= 300 {
                        let base = *reset_at.lock().unwrap().get_or_insert(pts);
                        Some(pts - base)
                    } else {
                        None
                    };
                    if let Some(v) = new {
                        buf.make_mut().set_pts(gst::ClockTime::from_nseconds(v));
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }
        let delivered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sink = pipeline.by_name("sink").unwrap().downcast::<gstreamer_app::AppSink>().unwrap();
        {
            let delivered = delivered.clone();
            sink.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                delivered.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                gst::PadProbeReturn::Ok
            });
        }
        wire_appsink_to_source(&sink, source.clone());
        pipeline.set_state(gst::State::Playing).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(9));
        let _ = pipeline.set_state(gst::State::Null);
        // drain the sink (the keepalive repeater ends with the pipeline's appsink)
        std::thread::sleep(std::time::Duration::from_millis(500));
        LEGACY_RULE_FOR_LAB.store(false, std::sync::atomic::Ordering::SeqCst);
        let got = received.lock().unwrap().clone();
        (delivered.load(std::sync::atomic::Ordering::SeqCst), got)
    }

    /// (median step µs, smallest step µs, steps under 1 ms) from frame 130 on (after both events)
    fn after_events(v: &[i64]) -> (i64, i64, usize, usize) {
        let tail = &v[130.min(v.len())..];
        let mut d: Vec<i64> = tail.windows(2).map(|w| w[1] - w[0]).collect();
        d.sort();
        let tiny = d.iter().filter(|&&x| x < 1_000).count();
        (d[d.len() / 2], d[0], tiny, d.len())
    }

    #[test]
    fn pts_jumps_mid_share_keep_every_frame_and_the_spacing() {
        if std::env::var_os("TINHAT_PACING_LAB").is_none() {
            eprintln!("skipping: TINHAT_PACING_LAB not set");
            return;
        }
        let _ = gst::init();
        let (d_old, old) = run(true);
        let (d_new, new) = run(false);
        let (med_old, min_old, tiny_old, n_old) = after_events(&old);
        let (med_new, min_new, tiny_new, n_new) = after_events(&new);
        let regress = |v: &[i64]| v.windows(2).filter(|w| w[1] <= w[0]).count();
        eprintln!("[pacing-lab] wrapped PTS injected at frame 120, PTS reset to 0 at frame 300; 9 s at 60 fps, both runs through the same feeder + SDK path");
        eprintln!(
            "[pacing-lab] 12.1.3 rule: delivered {d_old}, the track got {}; after the events: median step {:.3} ms, smallest {:.3} ms, {tiny_old}/{n_old} steps under 1 ms, {} non-increasing",
            old.len(), med_old as f64 / 1000.0, min_old as f64 / 1000.0, regress(&old)
        );
        eprintln!(
            "[pacing-lab] 12.1.4 rule: delivered {d_new}, the track got {}; after the events: median step {:.3} ms, smallest {:.3} ms, {tiny_new}/{n_new} steps under 1 ms, {} non-increasing",
            new.len(), med_new as f64 / 1000.0, min_new as f64 / 1000.0, regress(&new)
        );
        assert!(d_new > 450, "only {d_new} frames delivered");
        assert!(new.len() + 2 >= d_new, "the track got {} of {d_new} delivered frames", new.len());
        assert_eq!(regress(&new), 0, "timestamps handed on must strictly increase");
        assert!((15_000..=18_500).contains(&med_new), "median step {med_new} µs after the events");
        assert!(tiny_new <= 2, "{tiny_new} sub-millisecond steps after the events");
        assert!(med_old < 15_000 || tiny_old > n_old / 2, "the comparison run should show 12.1.3's collapse");
    }
}

#[cfg(test)]
mod send_gate_tests {
    //! 12.1.5 (assembly-041): the vendored livekit's send gate that keeps offers back while a new sender has
    //! no cryptor yet (peer_transport.rs `send_gate`, rtc_session.rs `create_sender`,
    //! local_participant.rs `publish_track`).
    use livekit::rtc_engine::take_offer_gate;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::RwLock as AsyncRwLock;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn an_offer_waits_for_a_publish_still_attaching_and_is_skipped_on_expiry() {
        rt().block_on(async {
            let gate = Arc::new(AsyncRwLock::new(()));
            let held = gate.clone().read_owned().await; // a publish between add_transceiver and its attach
            assert!(take_offer_gate(&gate, Duration::from_millis(30)).await.is_none(), "no offer while a sender has no cryptor");
            drop(held); // attached
            assert!(take_offer_gate(&gate, Duration::from_millis(30)).await.is_some(), "the offer goes once attached");
        });
    }

    #[test]
    fn a_publish_waits_while_an_offer_is_being_created_then_goes() {
        rt().block_on(async {
            let gate = Arc::new(AsyncRwLock::new(()));
            let offer = take_offer_gate(&gate, Duration::from_millis(30)).await.expect("free gate");
            // a sender added now would be in neither this offer nor (without the gate) safe from the next one
            assert!(tokio::time::timeout(Duration::from_millis(30), gate.clone().read_owned()).await.is_err());
            drop(offer); // the offer is the local description now
            assert!(tokio::time::timeout(Duration::from_millis(30), gate.clone().read_owned()).await.is_ok());
        });
    }

    #[test]
    fn two_publishes_hold_the_gate_together_and_the_offer_waits_for_both() {
        rt().block_on(async {
            let gate = Arc::new(AsyncRwLock::new(()));
            let a = gate.clone().read_owned().await;
            let b = gate.clone().read_owned().await; // a full reconnect republishes concurrently
            drop(a);
            assert!(take_offer_gate(&gate, Duration::from_millis(30)).await.is_none());
            drop(b);
            assert!(take_offer_gate(&gate, Duration::from_millis(30)).await.is_some());
        });
    }

    fn region<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let i = src.find(from).unwrap_or_else(|| panic!("missing {from:?}"));
        let j = i + src[i..].find(to).unwrap_or_else(|| panic!("missing {to:?} after {from:?}"));
        &src[i..j]
    }

    #[test]
    fn the_held_region_never_awaits_and_negotiation_comes_after_the_attach() {
        // the publish's hold must never wait on the offer path or the transport lock: no .await while held
        let lp = include_str!("../../../vendor/livekit/src/room/participant/local_participant.rs");
        let held = region(lp, "let (transceiver, send_gate) =", "send_gate.commit();");
        let after_create = &held[held.find(".await?;").expect("create_sender awaited") + ".await?;".len()..];
        assert!(!after_create.contains(".await"), "publish_track awaits while holding the send gate");
        assert!(after_create.contains("local_track_published(self.clone(), publication.clone())"), "the attach hook runs under the gate");
        assert!(!after_create.contains("publisher_negotiation_needed"), "negotiation requested before the attach");
        let tail = region(lp, "send_gate.commit();", "Ok(publication)");
        assert!(tail.contains("publisher_negotiation_needed()"), "the negotiation request (and retry) after the attach");

        let rs = include_str!("../../../vendor/livekit/src/rtc_engine/rtc_session.rs");
        let held = region(rs, "let mut gate = self.publisher_pc.hold_send_gate().await;", "Ok((transceiver, gate))");
        assert!(!held[held.find(";").unwrap()..].contains(".await"), "create_sender awaits while holding the send gate");
        assert!(held.contains("add_transceiver(track.rtc_track(), init)"), "the transceiver is added under the gate");
        assert!(held.contains("let _ = transceiver.stop();"), "a sender returned without a handle is stopped (fail closed)");

        let pt = include_str!("../../../vendor/livekit/src/rtc_engine/peer_transport.rs");
        let offer = region(pt, "pub async fn create_and_send_offer", "set_local_description(offer.clone())");
        let g = offer.find("take_offer_gate(&self.send_gate, SEND_GATE_WAIT)").expect("the offer takes the gate");
        let l = offer.find("self.inner.lock().await").expect("the transport lock");
        assert!(g < l, "the offer takes the send gate before the transport lock");

        // fail closed: the guard is armed with the new transceiver at once and stops it unless committed
        assert!(rs.contains("self.publisher_pc.peer_connection().add_transceiver(track.rtc_track(), init)?;\n        gate.arm(transceiver.clone());"),
            "the guard is armed right after add_transceiver");
        let guard_drop = region(pt, "impl Drop for SendGateGuard", "pub const SEND_GATE_HELD");
        assert!(guard_drop.contains("if !self.committed") && guard_drop.contains("t.stop()"), "an uncommitted guard stops its sender");
        // the answer path releases the transport lock before it renegotiates (the offer takes the gate, then that lock)
        let answer = region(pt, "pub async fn set_remote_description", "Ok(())\n    }");
        let d = answer.find("drop(inner);").expect("the transport lock released");
        let o = answer.find("self.create_and_send_offer(").expect("the renegotiation offer");
        assert!(d < o, "renegotiation offer made while holding the transport lock");
        // a held-back offer is retried on both negotiation paths
        let fast = region(rs, "async fn execute_negotiation_with_retry", "fn debounce_negotiation");
        assert!(fast.contains("is_send_gate_held(&err)") && fast.contains("NegotiationState::PendingRetry;"), "the fast path retries a held-back offer");
        assert!(fast.contains("*state = NegotiationState::Idle;\n                    self.negotiation_queue.task_running.store(false"), "the worker's exit is atomic with Idle");
        // every held-back offer (debounced, fast, the answer path's renegotiation) asks the session again
        assert!(offer.contains("self.on_offer_held.lock().as_ref()"), "a held-back offer calls the re-ask hook");
        let hook = region(rs, "is asked for again,", "// Start session tasks");
        assert!(hook.contains("inner.publisher_negotiation_needed()") && hook.contains("Arc::downgrade(&inner)"), "the hook asks the session's own negotiation path");
        // a debouncer that has fired refuses call() at once, so a request made while (or after) it offers starts a new one
        let db = include_str!("../../../vendor/livekit/src/utils/debouncer.rs");
        let fired = region(db, "_ = livekit_runtime::sleep(duration) => {", "break;");
        assert!(fired.find("rx.close();").expect("rx closed") < fired.find("future.await;").expect("the future"),
            "the debouncer must stop taking requests before its future runs");
        // the re-ask is coalesced and skipped for a closed session; a closed session's fast worker stops
        assert!(hook.contains("held_retry_scheduled.swap(true") && hook.contains("held_retry_scheduled.store(false"), "re-asks are coalesced");
        assert!(fast.contains("if self.closed.load(Ordering::Acquire) {"), "a closed session's worker stops");
        // the fast path goes only through the state-locked queue
        let need = region(rs, "fn publisher_negotiation_needed(self: &Arc<Self>)", "fn queue_negotiation");
        assert!(!need.contains("NegotiationState::PendingRetry"), "an unlocked PendingRetry write is back");
    }
}

/// VP9 E2EE keyframe IV (share-never-decodes, 12.1.7): the rule lives in the patched libwebrtc
/// (vendor/webrtc-sys/libwebrtc-patches/vp9-e2ee-keyframe-iv.patch) and in Tin Hat Web's patched E2EE worker; both are
/// pinned to the shared vectors (testvectors/vp9-kf-iv, byte-identical in both repos; web: tools/vp9-kf-iv-unit.mjs).
#[cfg(test)]
mod vp9_kf_iv_tests {
    fn vectors() -> serde_json::Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testvectors/vp9-kf-iv/vectors.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }
    fn patch() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../vendor/webrtc-sys/libwebrtc-patches/vp9-e2ee-keyframe-iv.patch");
        std::fs::read_to_string(path).unwrap()
    }
    /// The C++ predicate, line for line as the patch adds it (a change there must change this test and the vectors).
    fn looks_like_keyframe(b: u8) -> bool {
        if (b & 0xc0) != 0x80 {
            return false;
        }
        let profile = (b >> 4) & 0x3;
        if profile != 3 {
            return (b & 0x0c) == 0;
        }
        (b & 0x06) == 0
    }

    #[test]
    fn predicate_matches_the_shared_vectors() {
        let v = vectors();
        let keys: Vec<u8> = v["looks_like_keyframe"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u8).collect();
        assert_eq!(keys.len(), 16, "1 byte in 16 looks like a VP9 keyframe to the SFU");
        for b in 0..=255u8 {
            assert_eq!(looks_like_keyframe(b), keys.contains(&b), "byte {b:#04x}");
        }
        for c in v["cases"].as_array().unwrap() {
            let b = c["byte"].as_u64().unwrap() as u8;
            assert_eq!(looks_like_keyframe(b), c["key"].as_bool().unwrap(), "{}", c["why"]);
        }
    }

    /// The patch carries exactly this predicate, the vectors' cap, both stamps the build gates grep for, the IV
    /// allocator (domain || 64-bit counter, each value once, no wrap) behind makeIv, and the drop path. Its only
    /// receiver change is tinhat-iv-rx-v1: decryptFrame takes the IV from the UNESCAPED body (SplitRxTail), never
    /// from the raw tail. The allocator and the split are tested by tests/tinhat_iv_test.cc (the header as shipped
    /// against real AES-GCM); the receiver itself by tests/run-tinhat-rx-test.sh against the built archive.
    #[test]
    fn the_libwebrtc_patch_carries_the_same_rule() {
        let v = vectors();
        let p = patch();
        assert!(p.contains(&format!("constexpr char kTinHatVp9KfIvStamp[] = \"{}\";", v["stamp"].as_str().unwrap())));
        assert!(p.contains("constexpr char kTinHatIvStamp[] = \"tinhat-iv-v2\";"));
        assert!(p.contains(&format!("constexpr int kVp9KfIvMaxTries = {};", v["max_tries"].as_u64().unwrap())));
        for line in [
            "+  if ((b & 0xc0) != 0x80) return false;",
            "+  const uint8_t profile = (b >> 4) & 0x3;",
            "+  if (profile != 3) return (b & 0x0c) == 0;",
            "+  return (b & 0x06) == 0;",
            "+    if (next_ >= kCounterLimit) return std::nullopt;",
            "+    EncodeCounter(c, iv.data() + 4);",
            "+    domain_[0] = static_cast<uint8_t>(4 + ((domain >> 24) & 0xff) % 252);",
            "+    const uint64_t c = next_++;",
            "+    std::optional<Iv> iv = alloc.Next();",
            "+    if (Vp9ByteLooksLikeKeyFrame(c0) == want_key) {",
            "+  std::optional<tinhat::Iv> iv = tinhat::ProcessIvAllocator().Next();",
            "+  if (unencrypted_bytes == 0 && FrameIsVp9(frame.get(), type_)) {",
            "+    if (r.step != tinhat::Vp9IvStep::kMatched) {",
            "+    iv = webrtc::Buffer(r.iv.data(), r.iv.size());",
        ] {
            assert!(p.lines().any(|l| l == line), "patch line missing: {line}");
        }
        assert!(p.contains("constexpr char kTinHatIvRxStamp[] = \"tinhat-iv-rx-v1\";"));
        for line in [
            "+  if (!tinhat::SplitRxTail(encrypted_buffer.data(), encrypted_buffer.size(), ivLength, tinhat::kGcmTagLen,",
            "+  webrtc::Buffer iv(encrypted_buffer.data() + rx_tail.iv_off, rx_tail.iv_len);",
            "+  webrtc::Buffer encrypted_payload(encrypted_buffer.data(), rx_tail.ct_len);",
            "+  if (data_in.size() < static_cast<size_t>(unencrypted_bytes) + 2) {",
            "-    iv[i] = data_in[data_in.size() - 2 - ivLength + i];",
            "+  if (frameSize < 3) return false;",
            "+  if (encrypted_buffer.size() < static_cast<size_t>(ivLength) + 2 + tinhat::kGcmTagLen) {",
        ] {
            assert!(p.lines().any(|l| l == line), "receiver line missing: {line}");
        }
        // the raw-tail IV read (upstream) is GONE: it is what broke every v1 H.264 frame for native receivers
        assert!(!p.lines().any(|l| l.starts_with('+') && l.contains("data_in[data_in.size() - 2 - ivLength")));
        assert!(!p.contains("TINHAT_LAB_"), "lab knobs never go into the shipped patch");
    }

    /// The sender's length check (tinhat-tx-len-v1, 12.1.17): encryptFrame drops a frame SHORTER than its own clear
    /// header (get_unencrypted_bytes) before it copies that header or sizes the payload as size - header; upstream read
    /// past the frame there and then underflowed. The check sits in encryptFrame, ahead of both. The sender itself is
    /// tested by tests/run-tinhat-tx-test.sh against the built archive (guarded frames: a one-byte overread faults).
    #[test]
    fn the_sender_drops_frames_shorter_than_their_header() {
        let p = patch();
        assert!(p.contains("constexpr char kTinHatTxLenStamp[] = \"tinhat-tx-len-v1\";"));
        let lines: Vec<&str> = p.lines().collect();
        let at = |want: &str| lines.iter().position(|l| *l == want);
        let check = at("+  if (data_in.size() < static_cast<size_t>(unencrypted_bytes)) {")
            .expect("the sender's length check is missing from the patch");
        // the drop: nothing is handed to the sink on that path
        assert_eq!(lines[check + 8], "+    return;", "the short frame must be dropped right there");
        assert!(!lines[check..check + 10].iter().any(|l| l.contains("OnTransformedFrame")), "a short frame is never sent");
        let header_copy = at("   webrtc::Buffer frame_header(unencrypted_bytes);").expect("header copy context");
        let payload = at("   webrtc::Buffer payload(data_in.size() - unencrypted_bytes);").expect("payload sizing context");
        let decrypt = lines.iter().position(|l| l.contains("FrameCryptorTransformer::decryptFrame() frame too short")).unwrap();
        assert!(check < header_copy && header_copy < payload && payload < decrypt, "the check must guard encryptFrame's copy and sizing");
    }

    /// The shared vectors (testvectors/tx-len/vectors.json, byte-identical in tinhat-web; the cases themselves run
    /// through the built sender in tests/tinhat_tx_test.cc and through the web worker in tools/tx-len-unit.mjs) carry
    /// the patch's stamp, and every verdict follows from the rule: drop <=> shorter than the header (native and web).
    #[test]
    fn tx_len_vectors_match_the_patch() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testvectors/tx-len/vectors.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let stamp = v["stamp"].as_str().unwrap();
        assert!(patch().contains(&format!("constexpr char kTinHatTxLenStamp[] = \"{stamp}\";")));
        let cases = v["cases"].as_array().unwrap();
        let mut drops = 0;
        for c in cases {
            let hex = c["hex"].as_str().unwrap();
            let len = c["len"].as_u64().unwrap() as usize;
            assert_eq!(hex.len(), 2 * len, "{hex}");
            for (h, e) in [("header", "expect"), ("web_header", "web_expect")] {
                let short = len < c[h].as_u64().unwrap() as usize;
                assert_eq!(short, c[e].as_str().unwrap() == "drop", "{hex} {h}");
            }
            if c["expect"] == "drop" { drops += 1; }
        }
        assert!(drops > 0 && drops < cases.len(), "both verdicts are covered");
    }

    /// The H.264-safe IV layout (tinhat-iv-v2): a Rust mirror of the patch's encoding, pinned to the shared vectors
    /// (testvectors/iv-layout, byte-identical in the web repo): counter = 8 base-255 digits + 1, domain bytes in 1..255
    /// with byte 0 >= 4. Every vector byte is nonzero, so H.264 RBSP escaping can't land inside the IV (the 12.1.8 v1
    /// layout's top bytes were 00 00 00: every H.264 frame undecodable for native receivers).
    #[test]
    fn iv_layout_matches_the_shared_vectors() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testvectors/iv-layout/vectors.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(v["stamp"], "tinhat-iv-v2");
        let limit: u128 = v["counter_limit"].as_str().unwrap().parse().unwrap();
        assert_eq!(limit, 255u128.pow(8));
        let enc = |mut c: u128| -> Vec<u8> {
            let mut out = vec![0u8; 8];
            for i in (0..8).rev() {
                out[i] = (c % 255 + 1) as u8;
                c /= 255;
            }
            out
        };
        let cases = v["counters"].as_array().unwrap();
        assert!(cases.len() >= 40);
        for c in cases {
            let n: u128 = c["counter"].as_str().unwrap().parse().unwrap();
            let want: Vec<u8> = c["bytes"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u8).collect();
            assert_eq!(enc(n), want, "counter {n}");
            assert!(want.iter().all(|b| *b != 0), "a zero byte at counter {n}");
        }
        for d in v["domains"].as_array().unwrap() {
            let dom = d["domain"].as_u64().unwrap() as u32;
            let b = dom.to_be_bytes();
            let mine = [4 + b[0] % 252, 1 + b[1] % 255, 1 + b[2] % 255, 1 + b[3] % 255];
            let want: Vec<u8> = d["bytes"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u8).collect();
            assert_eq!(mine.to_vec(), want, "domain {dom:#x}");
            assert!(mine[0] >= 4 && mine.iter().all(|x| *x != 0));
        }
        // the patch's header carries exactly this rule
        let p = patch();
        assert!(p.contains("static constexpr uint64_t kCounterLimit = 17878103347812890625ull;"));
        assert!(p.lines().any(|l| l == "+      out8[i] = static_cast<uint8_t>(c % 255 + 1);"));
        assert!(p.lines().any(|l| l == "+    for (int i = 1; i < 4; i++) domain_[i] = static_cast<uint8_t>(1 + ((domain >> (24 - 8 * i)) & 0xff) % 255);"));
    }

    /// Crypto follow-up (a): the data-packet cryptor takes its IVs from the process allocator too (upstream's own
    /// random | ts | ts - count % 0xFFFF rule is gone from the patched file).
    #[test]
    fn data_packet_ivs_come_from_the_allocator() {
        let p = patch();
        // the signature is a context line of the hunk (only the body changes): find it with either diff prefix
        let i = p.find("webrtc::Buffer DataPacketCryptor::makeIv(uint32_t timestamp) {").expect("data makeIv hunk");
        // the function's lines in the hunk: up to the hunk's next header or its closing brace
        let rest = &p[i..];
        let end = rest.find("\n@@").or_else(|| rest.find("\n }")).or_else(|| rest.find("\n+}")).unwrap_or(rest.len());
        let body = &rest[..end];
        assert!(!body.contains("send_count_ % 0xFFFF") || body.contains("-  buf.WriteUInt32(timestamp - (send_count_ % 0xFFFF));"),
            "upstream's data IV rule must be removed, not kept");
        assert!(body.contains("tinhat::ProcessIvAllocator().Next()"), "data packets must use the allocator");
        assert!(p.contains("DataPacketCryptor::Encrypt() IV allocator exhausted"), "an exhausted allocator must fail the packet");
    }
}

/// 12.2.2: the share encoder effort choice reaches the encoders' knob, both ways.
#[cfg(test)]
mod share_effort_tests {
    use super::{ShareEffort, sync_share_effort, effort_cell};

    #[test]
    fn the_effort_choice_reaches_the_encoder_knob() {
        for e in [ShareEffort::Light, ShareEffort::Quality] {
            *effort_cell().lock().unwrap() = e;
            assert_eq!(sync_share_effort(), e, "the knob the NVENC share encoders read");
            assert_eq!(ShareEffort::from_tag(e.tag()), Some(e));
        }
        assert_eq!(ShareEffort::from_tag("light\n"), Some(ShareEffort::Light));
        assert_eq!(ShareEffort::from_tag("p1"), None);
    }
}

#[cfg(test)]
mod honest_encoder_text_tests {
    //! 12.2.3 (honest encoder text): the ladder → the key Settings and the share menu show (ShareEncoderText.qml).
    use super::*;

    fn a(nvenc: bool, nvenc_av1: bool, vaapi: bool) -> HwAvail {
        HwAvail { nvenc, nvenc_av1, vaapi }
    }

    #[test]
    fn the_ladder_picks_as_before() {
        use ShareEncoder::*;
        // GPU best
        assert_eq!(ladder_pick(NvencH264, true, a(true, true, false)), LadderPick::Av1Nvenc, "RTX 40+");
        assert_eq!(ladder_pick(NvencH264, false, a(true, true, false)), LadderPick::H264Nvenc, "a browser watches");
        assert_eq!(ladder_pick(NvencH264, true, a(true, false, false)), LadderPick::H264Nvenc, "older NVIDIA");
        assert_eq!(ladder_pick(NvencH264, true, a(false, false, true)), LadderPick::H264Vaapi, "Linux iGPU");
        assert_eq!(ladder_pick(NvencH264, true, a(false, false, false)), LadderPick::Vp9Fallback, "AMD/Intel Windows");
        // Force H.264: never AV1; without a hardware encoder the VP9 floor too (never OpenH264)
        assert_eq!(ladder_pick(ForceH264, true, a(true, true, false)), LadderPick::H264Nvenc);
        assert_eq!(ladder_pick(ForceH264, true, a(false, false, true)), LadderPick::H264Vaapi);
        assert_eq!(ladder_pick(ForceH264, true, a(false, false, false)), LadderPick::Vp9Fallback);
        // VP9 chosen
        assert_eq!(ladder_pick(SoftwareVp9, true, a(true, true, true)), LadderPick::Vp9Chosen);
        assert_eq!(LadderPick::Vp9Fallback.publish().2, "VP9 (software fallback)", "call.rs encoder_mismatch reads this label");
        assert_eq!(LadderPick::Av1Nvenc.publish().2, "AV1/NVENC (GPU)");
    }

    #[test]
    fn the_hardware_encoder_key_is_the_ladders_answer() {
        let cases = [
            (a(true, true, false), "nvenc-av1"),
            (a(true, true, true), "nvenc-av1"),
            (a(true, false, false), "nvenc-h264"),
            (a(true, false, true), "nvenc-h264"),
            (a(false, false, true), "vaapi-h264"),
            (a(false, false, false), "none"),
        ];
        for (avail, key) in cases {
            let hw = ShareHwEncoder::from_avail(avail);
            assert_eq!(hw.tag(), key, "{avail:?}");
            assert_eq!(ShareHwEncoder::from_tag(key), Some(hw), "round trip {key}");
        }
        assert_eq!(ShareHwEncoder::from_tag("rtx"), None);
    }

    #[test]
    fn gpu_vendor_names() {
        assert_eq!(gpu_vendor_name(0x10de), "NVIDIA");
        assert_eq!(gpu_vendor_name(0x1002), "AMD");
        assert_eq!(gpu_vendor_name(0x8086), "Intel");
        assert_eq!(gpu_vendor_name(0x1af4), "vendor 0x1af4");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_gpu_description_reads_cards_not_connectors() {
        let base = std::env::temp_dir().join(format!("tinhat-gpudesc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let card = |n: &str, vendor: &str, driver: Option<&str>| {
            let dev = base.join(n).join("device");
            std::fs::create_dir_all(&dev).unwrap();
            std::fs::write(dev.join("vendor"), vendor).unwrap();
            if let Some(d) = driver {
                let target = base.join("drivers").join(d);
                std::fs::create_dir_all(&target).unwrap();
                std::os::unix::fs::symlink(&target, dev.join("driver")).unwrap();
            }
        };
        card("card1", "0x1002\n", Some("amdgpu"));
        card("card0", "0x8086\n", Some("i915"));
        card("card0-eDP-1", "0x8086\n", Some("i915")); // a connector: not a card
        card("card2", "0x10de\n", None);
        assert_eq!(linux_gpu_description(&base), "AMD (amdgpu), Intel (i915), NVIDIA (no driver)");
        assert_eq!(linux_gpu_description(&base.join("missing")), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_gpu_line_is_said_once_and_only_on_the_floor() {
        assert!(!log_gpu_on_vp9_fallback("VP9 (software)"), "a chosen VP9 is not a fallback");
        assert!(!log_gpu_on_vp9_fallback("AV1/NVENC (GPU)"));
        assert!(log_gpu_on_vp9_fallback("VP9 (software fallback)"), "the first fallback share says it");
        assert!(!log_gpu_on_vp9_fallback("VP9 (software fallback)"), "once per run");
    }
}

/// 12.2.4: the IDR slice-type normaliser (vendor/webrtc-sys/src/tinhat_h264_norm.h) on a real AMD
/// AMF key picture's header (SPS + PPS + the IDR slice's first 40 bytes + a stop bit, from a recorded
/// 1366x768 sample of an AMD laptop on Windows). The expected bytes come from an independent Python reference.
#[cfg(test)]
mod h264_norm_tests {
    const SC: &str = "00000001";
    const SPS: &str = "6742402ad94056061e6fff000100014202020280000003008000003c47844232c0";
    const PPS: &str = "68ce3c80";
    const IDR_ST7: &str = "6588842ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80";
    const IDR_ST2: &str = "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"; // idr_pic_id 0 -> 3
    const P_ST5: &str = "419a20197e10ffffffe15c15d2c5215e2a4701c055422b28c5403418035a6efb8100c0b85718352c80";
    // CABAC (High profile, Mesa radeonsi VA-API via gst vah264enc on a Linux handheld with AMD graphics): SPS, PPS, the IDR's first 48 bytes
    const VA_SPS: &str = "2764001facd3014016effc0004000440000003004000000f27c2211920";
    const VA_PPS: &str = "28ee3c30";
    const VA_IDR_ST7: &str = "258882005909ea0867dcff03c3ddf6a9015a03807dd7b7e265531ca6906dfa85ffb6352e6f89371e329ff228ec625638";
    const VA_IDR_ST2: &str = "25b808005909ea0867dcff03c3ddf6a9015a03807dd7b7e265531ca6906dfa85ffb6352e6f89371e329ff228ec625638"; // idr_pic_id 1 -> 7

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }
    fn frame(parts: &[&str]) -> Vec<u8> {
        parts.iter().flat_map(|p| [hex(SC), hex(p)].concat()).collect()
    }
    /// (rewritten?, bytes out)
    fn norm(input: &[u8]) -> (bool, Vec<u8>) {
        let mut out = vec![0u8; input.len() + 64];
        let mut len = 0usize;
        let r = unsafe { super::tinhat_h264_norm_frame(input.as_ptr(), input.len(), out.as_mut_ptr(), out.len(), &mut len) };
        assert!(r >= 0, "output buffer too small");
        out.truncate(len);
        (r == 1, out)
    }
    /// first_mb_in_slice, slice_type, pic_parameter_set_id of the IDR slice and the bit where pps_id ends
    fn slice_head(nal: &[u8]) -> (u32, u32, u32, usize) {
        let bits: Vec<u8> = nal[1..].iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1)).collect();
        let mut p = 0usize;
        let mut ue = || {
            let mut z = 0;
            while bits[p] == 0 {
                z += 1;
                p += 1;
            }
            p += 1;
            let mut v = 0u32;
            for _ in 0..z {
                v = (v << 1) | bits[p] as u32;
                p += 1;
            }
            ((1u32 << z) - 1 + v, p)
        };
        let (a, _) = ue();
        let (b, _) = ue();
        let (c, end) = ue();
        (a, b, c, end)
    }

    #[test]
    fn amf_key_picture_gets_the_safe_slice_type_and_keeps_every_other_bit() {
        let input = frame(&[SPS, PPS, IDR_ST7]);
        assert_eq!(slice_head(&hex(IDR_ST7)), (0, 7, 0, 9), "the AMF shape: pps_id ends at bit 9 (encrypted)");
        let (changed, out) = norm(&input);
        assert!(changed, "the AMF key picture must be rewritten");
        assert_eq!(out, frame(&[SPS, PPS, IDR_ST2]), "byte-exact against the reference");
        let idr_at = out.len() - hex(IDR_ST2).len();
        assert_eq!(slice_head(&out[idr_at..]), (0, 2, 0, 5), "pps_id now ends at bit 5: in the clear (2 bytes)");
        assert_eq!(&hex(IDR_ST2)[3..], &hex(IDR_ST7)[3..], "same header length: the slice data is untouched");
    }

    #[test]
    fn cabac_key_picture_is_rewritten_and_its_slice_data_copied_unchanged() {
        assert_eq!(slice_head(&hex(VA_IDR_ST7)).1, 7);
        let (changed, out) = norm(&frame(&[VA_SPS, VA_PPS, VA_IDR_ST7]));
        assert!(changed, "the CABAC key picture must be rewritten too");
        assert_eq!(out, frame(&[VA_SPS, VA_PPS, VA_IDR_ST2]), "byte-exact against the reference");
        // same header length: every byte after idr_pic_id (here from byte 3 on) is the original
        assert_eq!(&hex(VA_IDR_ST2)[3..], &hex(VA_IDR_ST7)[3..]);
        assert_eq!(slice_head(&hex(VA_IDR_ST2)).1, 2);
    }

    #[test]
    fn safe_shapes_and_other_pictures_are_left_alone() {
        // already safe (what OpenH264 / our VA-API packed headers write), a P picture, a CABAC PPS, an IDR before its PPS
        for (what, f) in [
            ("already slice_type 2", frame(&[SPS, PPS, IDR_ST2])),
            ("P picture (type 5 keeps pps_id at bit 7)", frame(&[P_ST5])),
            ("CABAC IDR without its SPS", frame(&[VA_PPS, VA_IDR_ST7])),
            ("IDR whose PPS came broken (truncated)", frame(&[SPS, "68c0", IDR_ST7])),
            ("IDR before any PPS", frame(&[IDR_ST7])),
        ] {
            assert!(!norm(&f).0, "{what}: must pass through unchanged");
        }
    }

    #[test]
    fn malformed_input_passes_through_and_never_crashes() {
        let good = frame(&[SPS, PPS, IDR_ST7]);
        // each of these must come out UNCHANGED (pass-through), never a rewrite
        let mut cases: Vec<(String, Vec<u8>)> = vec![
            ("empty".into(), vec![]),
            ("start code only".into(), vec![0, 0, 1]),
            ("no start code".into(), hex("6588842ffe")),
            ("junk".into(), hex("deadbeef")),
            ("IDR slice of type 5 (not allowed in an IDR NAL)".into(), {
                let mut f = frame(&[SPS, PPS]);
                f.extend(hex("00000001659a20197e10ff80"));
                f
            }),
            ("forbidden 00 00 03 04 inside the IDR".into(), {
                let mut f = frame(&[SPS, PPS]);
                f.extend(hex("000000016588842f00000304ff80"));
                f
            }),
            ("SPS with log2_max_frame_num_minus4 = 13 (max 12)".into(), frame(&["6742402a8e80", PPS, IDR_ST7])),
            ("SPS with a broken seq_parameter_set_id".into(), frame(&["6742402a0000ff80", PPS, IDR_ST7])),
            ("truncated SPS".into(), frame(&["6742402ad940", PPS, IDR_ST7])),
            ("all-zero IDR payload".into(), {
                let mut f = frame(&[SPS, PPS]);
                f.extend(hex("00000001650000000000"));
                f
            }),
        ];
        for cut in [5usize, 10, 39, 42] {
            cases.push((format!("cut at {cut}"), good[..cut].to_vec()));
        }
        for (what, c) in &cases {
            assert!(!norm(c).0, "{what}: must pass through unchanged");
        }
    }

    #[test]
    fn the_normaliser_is_on_by_default() {
        assert_eq!(unsafe { super::tinhat_h264_norm_enabled() }, 1, "a release has it ON (only a test switch turns it off)");
        assert_eq!(unsafe { super::tinhat_h264_keyflag_enabled() }, 1, "commit 2: IDRs flagged as key pictures in a release");
    }
}
