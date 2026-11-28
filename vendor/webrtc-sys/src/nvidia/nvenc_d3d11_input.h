// PATCH (Tin Hat 12.2.3, win-share-1223): D3D11-mode input for the NVENC encoders on Windows.
//
// Until 12.2.2 every NVENC encode on Windows ran a CUDA-mode session: a CUDA context (the card drops from P0 to P1
// next to a game) and a host-to-device copy of each I420 frame. Measured next to a GPU-bound DX11 game (RTX PRO 6000,
// 5120x2160, lab side-load, share 2560x1080@60 AV1): capture + download + CUDA-mode NVENC cost about -14 % avg / -30 %
// 1 % low, where the same capture feeding a D3D11-mode session cost -2.7 % / -2.5 % (zero-copy) and stayed in P0.
// This is the first step of that change: the encoder's session lives on a D3D11 device (no CUDA context at all), and
// the CPU frame the app already has is converted to NV12 into a staging texture and copied to the encoder's input
// texture on the GPU. Zero-copy (the capture's own texture into the session) is the next step; see the lane record.
//
// The process mode: D3D11 on Windows (tinhat_knobs.cpp kWindowsNvencInputDefault); test builds only can pin it with
// TINHAT_NVENC_MODE=cuda|d3d11 (read by the streamer under cfg tinhat_env_selftests). Any failure to open or start the
// D3D11 session falls back to the CUDA session for that encoder, and the log says why.
#ifndef WEBRTC_NVIDIA_NVENC_D3D11_INPUT_H_
#define WEBRTC_NVIDIA_NVENC_D3D11_INPUT_H_

#include <stdint.h>

#include <memory>
#include <string>

#include "NvEncoder/NvEncoder.h"
#include "api/video/video_frame_buffer.h"

// tinhat_knobs.cpp (always compiled): the mode policy. 0 = CUDA input, 1 = D3D11 input; `pin` -1 = the default.
extern "C" int tinhat_nvenc_input_mode_for(int windows, int pin);
// The process's mode: decided once at the first ask (and said once in the log). A test build's A/B switch pins it
// first (tinhat_pin_nvenc_input_mode, from the streamer's fenced Rust side); a release has no such switch.
extern "C" int tinhat_nvenc_input_mode();

#if defined(_WIN32)

struct ID3D11Device;
struct ID3D11DeviceContext;
struct ID3D11Texture2D;

namespace webrtc {

class NvencD3D11Input {
 public:
  // A D3D11 device on the NVIDIA adapter and a D3D11-mode NVENC encoder on it (NV12 input), or nullptr with `why`.
  // `encoder_out` receives the encoder; the returned object must outlive it (destroy the encoder first).
  static std::unique_ptr<NvencD3D11Input> Create(uint32_t width,
                                                 uint32_t height,
                                                 bool use_ivf_container,
                                                 std::unique_ptr<NvEncoder>* encoder_out,
                                                 std::string* why);
  ~NvencD3D11Input();
  NvencD3D11Input(const NvencD3D11Input&) = delete;
  NvencD3D11Input& operator=(const NvencD3D11Input&) = delete;

  // I420 (CPU) -> the encoder's input texture: libyuv I420ToNV12 into a mapped staging texture, then CopyResource.
  void Upload(const I420BufferInterface& src, const NvEncInputFrame& dst);

  const std::string& adapter() const { return adapter_; }

  // The upload on its own, for the self-test: any device (the self-test uses WARP when there is no GPU).
  NvencD3D11Input(ID3D11Device* device, std::string adapter);
  void UploadToTexture(const I420BufferInterface& src, ID3D11Texture2D* dst);

 private:
  ID3D11Device* device_ = nullptr;
  ID3D11DeviceContext* ctx_ = nullptr;
  ID3D11Texture2D* staging_ = nullptr;
  uint32_t staging_w_ = 0, staging_h_ = 0;
  std::string adapter_;
};

}  // namespace webrtc

#endif  // _WIN32
#endif  // WEBRTC_NVIDIA_NVENC_D3D11_INPUT_H_
