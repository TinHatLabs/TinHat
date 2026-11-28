//! 12.2.3 (item G, the Windows field escape hatch): Settings → Calls → Screen capture and Capture method on Windows.
//!
//! - **Screen capture** ("share-capture", the file the Linux row already uses): Automatic = the 12.2.3 path (D3D11 scale
//!   first, D3D11 NVENC session); **Compatible = the 12.2.2 path** (CUDA scale first + the CUDA NVENC session). A saved
//!   Linux "zerocopy" means nothing on Windows and reads as Automatic.
//! - **Capture method** ("share-capture-api", Windows monitors only; a window share is always Windows Graphics Capture):
//!   Automatic / Windows Graphics Capture / Desktop Duplication. Automatic = [`AUTO_MONITOR_CAPTURE_WGC`], the ONE
//!   constant to flip when the default should change. Under Compatible, Automatic means Desktop Duplication (12.2.2's).
//! - A test build's A/B switches (TINHAT_CAPTURE_CUDA_FIRST / TINHAT_NVENC_MODE / TINHAT_CAPTURE_API, compiled only with
//!   cfg tinhat_env_selftests) still win over the saved choices, so the PCs' A/B rows measure what they say.
//!
//! The mapping is pure ([`windows_share_path`]) and compiled on every platform, so its test runs on Linux too.
use std::path::PathBuf;

/// "Automatic" capture method for monitors on Windows: Windows Graphics Capture (true) or DXGI Desktop Duplication
/// (false). 12.2.3: Desktop Duplication. The one constant the lead flips if the PCs' numbers say so.
pub const AUTO_MONITOR_CAPTURE_WGC: bool = false;

/// Settings → Calls → Screen capture on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinCaptureMode {
    /// the 12.2.3 path
    Auto,
    /// the 12.2.2 path: CUDA scale first + CUDA NVENC session
    Compatible,
}

impl WinCaptureMode {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Compatible => "compatible",
        }
    }
    /// The saved tag; anything but "compatible" (also Linux's "zerocopy", junk, nothing) is Automatic.
    pub fn from_saved(t: Option<&str>) -> Self {
        match t.map(str::trim) {
            Some("compatible") => Self::Compatible,
            _ => Self::Auto,
        }
    }
    /// A tag from the Settings row (only the two Windows ones).
    pub fn from_tag(t: &str) -> Option<Self> {
        match t.trim() {
            "auto" => Some(Self::Auto),
            "compatible" => Some(Self::Compatible),
            _ => None,
        }
    }
}

/// Settings → Calls → Capture method on Windows (monitors).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureApiChoice {
    Auto,
    Wgc,
    Dxgi,
}

impl CaptureApiChoice {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Wgc => "wgc",
            Self::Dxgi => "dxgi",
        }
    }
    pub fn from_tag(t: &str) -> Option<Self> {
        match t.trim() {
            "auto" => Some(Self::Auto),
            "wgc" => Some(Self::Wgc),
            "dxgi" => Some(Self::Dxgi),
            _ => None,
        }
    }
    pub fn from_saved(t: Option<&str>) -> Self {
        t.and_then(Self::from_tag).unwrap_or(Self::Auto)
    }
}

/// A test build's A/B switches as read (all "not set" in a release).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AbSwitches<'a> {
    /// TINHAT_CAPTURE_CUDA_FIRST is set (TINHAT_NVENC_MODE is applied in webrtc-sys: lk_publish::apply_ab_switches)
    pub cuda_first: bool,
    /// TINHAT_CAPTURE_API's value
    pub capture_api: Option<&'a str>,
}

impl AbSwitches<'static> {
    pub const NONE: Self = AbSwitches { cuda_first: false, capture_api: None };
}

/// What a Windows share does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinSharePath {
    /// CUDA scale before D3D11 scale (the 12.2.2 order)
    pub cuda_scale_first: bool,
    /// the NVENC session the saved choice asks for: -1 = the default (tinhat_knobs.cpp kWindowsNvencInputDefault),
    /// 0 = CUDA session. A test build's TINHAT_NVENC_MODE pin is applied in webrtc-sys and wins over this.
    pub nvenc_choice: i32,
    /// monitors on Windows Graphics Capture (else DXGI Desktop Duplication)
    pub monitor_wgc: bool,
}

/// The saved choices (+ a test build's switches) → the share path. `cuda_scale_default` = lk_publish's
/// WINDOWS_CUDA_SCALE_FIRST; `wgc_default` = [`AUTO_MONITOR_CAPTURE_WGC`] (parameters so the test can flip them).
pub fn windows_share_path(
    mode: WinCaptureMode,
    api: CaptureApiChoice,
    ab: AbSwitches<'_>,
    cuda_scale_default: bool,
    wgc_default: bool,
) -> WinSharePath {
    let compatible = mode == WinCaptureMode::Compatible;
    let ab_api = match ab.capture_api.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("wgc") => Some(true),
        Some(v) if v.eq_ignore_ascii_case("dxgi") => Some(false),
        _ => None,
    };
    let monitor_wgc = ab_api.unwrap_or(match api {
        CaptureApiChoice::Wgc => true,
        CaptureApiChoice::Dxgi => false,
        // 12.2.2 captured monitors with Desktop Duplication: Compatible keeps that whatever the default becomes
        CaptureApiChoice::Auto => !compatible && wgc_default,
    });
    WinSharePath {
        cuda_scale_first: ab.cuda_first || compatible || cuda_scale_default,
        nvenc_choice: if compatible { 0 } else { -1 },
        monitor_wgc,
    }
}

fn config_dir() -> PathBuf {
    // the same folder as capture.rs share_capture_mode_path (Windows: init_dirs exports XDG_CONFIG_HOME into the data root)
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("tinhat")
}

fn read(name: &str) -> Option<String> {
    std::fs::read_to_string(config_dir().join(name)).ok()
}

fn write(name: &str, tag: &str) -> std::io::Result<()> {
    let d = config_dir();
    std::fs::create_dir_all(&d)?;
    std::fs::write(d.join(name), tag)
}

/// The saved Windows screen-capture choice.
pub fn win_capture_mode() -> WinCaptureMode {
    WinCaptureMode::from_saved(read("share-capture").as_deref())
}

/// Save it; an error means the choice did not stick (the caller keeps the old one and says so).
pub fn set_win_capture_mode(m: WinCaptureMode) -> std::io::Result<()> {
    write("share-capture", m.tag())
}

/// The saved Windows capture method.
pub fn capture_api_choice() -> CaptureApiChoice {
    CaptureApiChoice::from_saved(read("share-capture-api").as_deref())
}

/// Save it; an error means the choice did not stick.
pub fn set_capture_api_choice(c: CaptureApiChoice) -> std::io::Result<()> {
    write("share-capture-api", c.tag())
}

/// A test build's switches, read now (nothing in a release).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn with_ab_switches<R>(f: impl FnOnce(AbSwitches<'_>) -> R) -> R {
    #[cfg(tinhat_env_selftests)]
    {
        let api = std::env::var("TINHAT_CAPTURE_API").ok();
        f(AbSwitches { cuda_first: std::env::var_os("TINHAT_CAPTURE_CUDA_FIRST").is_some(), capture_api: api.as_deref() })
    }
    #[cfg(not(tinhat_env_selftests))]
    f(AbSwitches::NONE)
}

/// The share path from the saved choices right now (each share start reads it, so a change applies at the next share).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn current_windows_share_path() -> WinSharePath {
    let (mode, api) = (win_capture_mode(), capture_api_choice());
    with_ab_switches(|ab| {
        windows_share_path(mode, api, ab, crate::lk_publish::WINDOWS_CUDA_SCALE_FIRST, AUTO_MONITOR_CAPTURE_WGC)
    })
}

#[cfg(test)]
mod tests {
    use super::{windows_share_path as path, AbSwitches, CaptureApiChoice as A, WinCaptureMode as M, WinSharePath as P};

    const NONE: AbSwitches<'static> = AbSwitches::NONE;

    fn p(cuda_scale_first: bool, nvenc_choice: i32, monitor_wgc: bool) -> P {
        P { cuda_scale_first, nvenc_choice, monitor_wgc }
    }

    /// The escape hatch: Compatible is the 12.2.2 path (CUDA scale first, CUDA NVENC, Desktop Duplication), Automatic
    /// the 12.2.3 defaults, the capture method a choice of its own, a test build's switches still win.
    #[test]
    fn windows_share_choices_map_to_the_right_path() {
        // 12.2.3 defaults: D3D11 scale first, the default NVENC session, Desktop Duplication
        assert_eq!(path(M::Auto, A::Auto, NONE, false, false), p(false, -1, false));
        // Compatible = 12.2.2
        assert_eq!(path(M::Compatible, A::Auto, NONE, false, false), p(true, 0, false));
        // ... also once the Automatic capture method flips to WGC
        assert_eq!(path(M::Compatible, A::Auto, NONE, false, true), p(true, 0, false));
        // the capture method on its own
        assert_eq!(path(M::Auto, A::Wgc, NONE, false, false), p(false, -1, true));
        assert_eq!(path(M::Auto, A::Dxgi, NONE, false, true), p(false, -1, false));
        assert_eq!(path(M::Auto, A::Auto, NONE, false, true), p(false, -1, true), "Automatic follows the one constant");
        assert_eq!(path(M::Compatible, A::Wgc, NONE, false, false), p(true, 0, true), "an explicit WGC holds under Compatible");
        // a test build's switches win over the saved choices
        let ab = AbSwitches { cuda_first: true, capture_api: Some(" WGC\n") };
        assert_eq!(path(M::Auto, A::Dxgi, ab, false, false), p(true, -1, true));
        let ab = AbSwitches { cuda_first: false, capture_api: Some("dxgi") };
        assert_eq!(path(M::Auto, A::Wgc, ab, false, true), p(false, -1, false));
        let ab = AbSwitches { cuda_first: false, capture_api: Some("wgc2") };
        assert_eq!(path(M::Auto, A::Wgc, ab, false, false), p(false, -1, true), "an unknown switch value: the saved choice");
        // the scale default constant still reaches it
        assert_eq!(path(M::Auto, A::Auto, NONE, true, false), p(true, -1, false));
        // the shipped defaults: Desktop Duplication, D3D11 scale first
        assert!(!super::AUTO_MONITOR_CAPTURE_WGC, "12.2.3: Automatic capture method = Desktop Duplication");
        assert!(!crate::lk_publish::WINDOWS_CUDA_SCALE_FIRST);
    }

    /// 12.2.3 lane gate (moved here from capture_windows.rs so it runs on every platform): monitors stay on Desktop
    /// Duplication unless the capture method, a test build's TINHAT_CAPTURE_API=wgc or the default constant asks.
    #[test]
    fn monitors_take_wgc_only_when_asked() {
        let wgc = |api: Option<&str>, default: bool| {
            path(M::Auto, A::Auto, AbSwitches { cuda_first: false, capture_api: api }, false, default).monitor_wgc
        };
        assert!(!wgc(None, false), "default: DXGI Desktop Duplication");
        assert!(wgc(Some("wgc"), false));
        assert!(wgc(Some(" WGC\n"), false));
        assert!(!wgc(Some("dxgi"), false));
        assert!(!wgc(Some(""), false));
        assert!(!wgc(Some("wgc2"), false), "anything else: the default");
        assert!(wgc(None, true), "if the default ever flips");
        assert!(!wgc(Some("dxgi"), true), "dxgi still pins DXGI then");
    }

    /// What the saved files may hold: Linux's "zerocopy", junk or nothing read as Automatic; Settings sends only known tags.
    #[test]
    fn saved_windows_capture_tags_read_safely() {
        assert_eq!(M::from_saved(Some("compatible")), M::Compatible);
        assert_eq!(M::from_saved(Some(" compatible\n")), M::Compatible);
        for t in [None, Some("auto"), Some("zerocopy"), Some(""), Some("COMPAT")] {
            assert_eq!(M::from_saved(t), M::Auto, "{t:?}");
        }
        assert_eq!(M::from_tag("zerocopy"), None, "no zero-copy on Windows");
        for c in [A::Auto, A::Wgc, A::Dxgi] {
            assert_eq!(A::from_saved(Some(c.tag())), c);
        }
        assert_eq!(A::from_saved(Some("dxgi2")), A::Auto);
        assert_eq!(A::from_saved(None), A::Auto);
        for m in [M::Auto, M::Compatible] {
            assert_eq!(M::from_tag(m.tag()), Some(m));
        }
    }
}
