// Tin Hat (12.2.4): the normaliser's on/off knob and a C entry for the Rust unit tests. Always
// compiled. ON by default; only a test build's switch (TINHAT_TEST_H264_NORM=0, read on the Rust side under cfg
// tinhat_env_selftests: lk_publish::apply_ab_switches) turns it off, as the lab's planted regression.
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <vector>

#include "tinhat_h264_norm.h"

namespace {
std::atomic<int> g_h264_norm{1};
}  // namespace

extern "C" void tinhat_set_h264_norm(int on) {
  g_h264_norm.store(on ? 1 : 0, std::memory_order_relaxed);
}

extern "C" int tinhat_h264_norm_enabled() {
  return g_h264_norm.load(std::memory_order_relaxed);
}

// One picture through a fresh normaliser. Returns 1 = rewritten (`out` holds it, `*out_len` set), 0 = unchanged,
// -1 = `out` too small. Tests only.
extern "C" int tinhat_h264_norm_frame(const uint8_t* in, size_t n, uint8_t* out, size_t cap, size_t* out_len) {
  tinhat_h264::IdrSliceTypeNormalizer z;
  std::vector<uint8_t> o;
  if (!z.Process(in, n, &o)) return 0;
  if (o.size() > cap) return -1;
  std::memcpy(out, o.data(), o.size());
  if (out_len) *out_len = o.size();
  return 1;
}

// Commit 2 (key-picture flag): ON by default; only a test build's switch (TINHAT_TEST_H264_KEYFLAG=0, Rust side under
// cfg tinhat_env_selftests) turns it off, as the planted regression.
namespace {
std::atomic<int> g_h264_keyflag{1};
}  // namespace
extern "C" void tinhat_set_h264_keyflag(int on) {
  g_h264_keyflag.store(on ? 1 : 0, std::memory_order_relaxed);
}
extern "C" int tinhat_h264_keyflag_enabled() {
  return g_h264_keyflag.load(std::memory_order_relaxed);
}
