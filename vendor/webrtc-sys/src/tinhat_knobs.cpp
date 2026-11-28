// Tin Hat (12.2.2, share encoder effort): process-wide knobs the app sets from Rust and the NVIDIA encoders read at
// InitEncode. Always compiled (the NVIDIA sources are not, on a build without CUDA), so the Rust side links everywhere.
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace {
// 0 = quality (the shipped share config: P5, LOW_LATENCY, two-pass quarter resolution, spatial + temporal AQ),
// 1 = light (12.2.3: P5, LOW_LATENCY, one pass, no AQ; 12.2.2: P1). Screen shares only; a camera always gets the
// quality config.
std::atomic<int> g_share_encoder_effort{0};
}  // namespace

extern "C" void tinhat_set_share_encoder_effort(int effort) {
  g_share_encoder_effort.store(effort == 1 ? 1 : 0, std::memory_order_relaxed);
}

extern "C" int tinhat_share_encoder_effort() {
  return g_share_encoder_effort.load(std::memory_order_relaxed);
}

// 12.2.3 (Light = P5 single pass): what each effort runs on the NVENC share encoders (AV1 and H.264; nvidia/
// tinhat_share_effort.h). 12.2.2's light was P1, one pass, no AQ. Measured (lane win-share-1223, VMAF.md): on a moving
// game clip P5 one pass no AQ kept the quality config's VMAF within 0.2 at 6 and 12 Mbit/s where P1 lost 0.75-1.1, and
// the lab put its game cost at P1's level (-9.0 % vs -9.2 % full chain): the second pass is what costs a GPU-bound game.
extern "C" void tinhat_share_effort_config(int effort, int* preset, int* two_pass, int* aq) {
  const bool light = effort == 1;
  if (preset) *preset = 5;
  if (two_pass) *two_pass = light ? 0 : 1;
  if (aq) *aq = light ? 0 : 1;
}

// 12.2.3 (win-share-1223): where the NVENC encoders' input frames live. 0 = a CUDA-mode session (the only one before
// 12.2.3, and the only one off Windows), 1 = a D3D11-mode session on Windows (nvidia/nvenc_d3d11_input.h: no CUDA
// context, so the card stays in P0 next to a game). The Windows default is this one constant (the lead decides it
// from the PCs' numbers). A release reads no environment here: the A/B switch of the test builds is read on the Rust
// side, compiled only with cfg tinhat_env_selftests (streamer lk_publish::apply_ab_switches), and it pins the mode
// through tinhat_pin_nvenc_input_mode before the first encoder or factory asks. Same arrangement as the effort knob.
constexpr int kWindowsNvencInputDefault = 1;
std::atomic<int> g_nvenc_input_pin{-1};  // -1 = not pinned; 0 / 1 = pinned by a test build's switch

extern "C" void tinhat_pin_nvenc_input_mode(int mode) {
  g_nvenc_input_pin.store(mode == 0 || mode == 1 ? mode : -1, std::memory_order_relaxed);
}

// The pin as set (-1 = none): for the streamer's handoff test (the mode itself is cached and means nothing off Windows)
extern "C" int tinhat_nvenc_input_pin() {
  return g_nvenc_input_pin.load(std::memory_order_relaxed);
}

// Pure, so the Rust side unit-tests it on every platform: `pin` = -1 (none), 0 (CUDA) or 1 (D3D11).
extern "C" int tinhat_nvenc_input_mode_for(int windows, int pin) {
  if (!windows) {
    return 0;
  }
  if (pin == 0 || pin == 1) {
    return pin;
  }
  return kWindowsNvencInputDefault;
}

// 12.2.3 (item G): the session the user's saved Settings choice asks for (Settings → Calls → Screen capture on
// Windows: Compatible = 0, the 12.2.2 CUDA session; -1 = the default), set by the streamer at each share start
// (lk_publish::apply_windows_share_choice). A test build's pin wins over it.
std::atomic<int> g_nvenc_input_choice{-1};

extern "C" void tinhat_set_nvenc_input_choice(int mode) {
  g_nvenc_input_choice.store(mode == 0 || mode == 1 ? mode : -1, std::memory_order_relaxed);
}

extern "C" int tinhat_nvenc_input_choice() {
  return g_nvenc_input_choice.load(std::memory_order_relaxed);
}

// Read at each ask (item G: no per-process cache, so a changed Settings choice applies at the next share); logged on
// Windows whenever the answer or its reason changes.
extern "C" int tinhat_nvenc_input_mode() {
#if defined(_WIN32)
  const int windows = 1;
#else
  const int windows = 0;
#endif
  const int pin = g_nvenc_input_pin.load(std::memory_order_relaxed);
  const int choice = g_nvenc_input_choice.load(std::memory_order_relaxed);
  const int m = tinhat_nvenc_input_mode_for(windows, pin >= 0 ? pin : choice);
  if (windows) {
    static std::atomic<int> logged{-1};
    const int why = pin >= 0 ? 2 : (choice >= 0 ? 1 : 0);
    const int key = m * 4 + why;
    if (logged.exchange(key, std::memory_order_relaxed) != key) {
      std::fprintf(stderr, "[nvenc] input mode: %s%s\n", m == 1 ? "D3D11 session first" : "CUDA session",
                   why == 2 ? " (pinned by a test-build A/B switch)"
                   : why == 1 ? (m == 0 ? " (Settings: Screen capture -> Compatible)" : " (Settings choice)") : " (default)");
    }
  }
  return m;
}

// 12.2.3 (win-share-1223): Windows ICE gathers with no listening TCP socket (peer_connection_factory.cpp
// NoListenPacketSocketFactory) unless a test build's A/B switch asks for libwebrtc's own listening behaviour (read on
// the Rust side under cfg tinhat_env_selftests, like the NVENC pin above). Read when a PeerConnectionFactory is made.
std::atomic<int> g_ice_tcp_listen{0};

extern "C" void tinhat_set_ice_tcp_listen(int on) {
  g_ice_tcp_listen.store(on == 1 ? 1 : 0, std::memory_order_relaxed);
}

extern "C" int tinhat_ice_tcp_listen() {
  return g_ice_tcp_listen.load(std::memory_order_relaxed);
}

// 12.2.3: the D3D11 upload self-test lives in nvidia/nvenc_d3d11_input.cpp, compiled only on a Windows build with the
// NVIDIA sources (build.rs defines TINHAT_NVENC_D3D11 there). Everywhere else this stub answers 3 = not built here, so
// the streamer's unit test links on every platform.
#if !defined(TINHAT_NVENC_D3D11)
extern "C" int tinhat_nvenc_d3d11_upload_selftest(int, int, int) {
  return 3;
}
// 12.2.3 (review round 2): the input-texture ownership self-test, same arrangement
extern "C" int tinhat_nvenc_d3d11_texture_owner_selftest() {
  return 3;
}
#endif
