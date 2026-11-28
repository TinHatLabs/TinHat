// PATCH (Tin Hat 12.2.3, win-share-1223): a D3D11-mode NVENC session (Windows only).
//
// The vendored NvCodec had only NvEncoderCuda: every encode on Windows opened a CUDA context, and any CUDA context
// moves an NVIDIA card from P0 to P1 next to a game (memory clock 14001 -> 13365 MHz on an RTX PRO 6000). This class
// opens the session on an ID3D11Device instead (NV_ENC_DEVICE_TYPE_DIRECTX) and registers its input frames as D3D11
// textures (NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX). Same shape as NvEncoderCuda: the base class does everything else.
// Written for Tin Hat against the NvEncoder base API (not copied from NVIDIA's SDK sample of the same name).
#pragma once

#if defined(_WIN32)

#include <d3d11.h>
#include <stdint.h>

#include <vector>

#include "NvEncoder.h"

// 12.2.3 (review round 2): the input textures, owned independently of NVENC. A texture is adopted the moment
// CreateTexture2D returns it, so neither a failed registration (the base class records a frame only after its
// registration succeeds) nor a session the base class already destroyed (a failed nvEncInitializeEncoder nulls
// m_hEncoder) can lose one. ReleaseAll unregisters only while a session exists and releases every texture either way.
// Header-only and NVENC-free so the D3D11 self-test (nvenc_d3d11_input.cpp) runs it on a GPU-less machine.
class D3D11TextureOwner {
 public:
  D3D11TextureOwner() = default;
  D3D11TextureOwner(const D3D11TextureOwner&) = delete;
  D3D11TextureOwner& operator=(const D3D11TextureOwner&) = delete;
  ~D3D11TextureOwner() { ReleaseAll(false, [] {}); }

  // Takes the caller's reference. If recording it throws (allocation), the texture is released before rethrowing.
  void Adopt(ID3D11Texture2D* t) {
    if (!t) return;
    try {
      m_textures.push_back(t);
    } catch (...) {
      t->Release();
      throw;
    }
  }
  size_t size() const { return m_textures.size(); }

  template <typename Unregister>
  void ReleaseAll(bool session_alive, Unregister&& unregister) {
    if (session_alive) {
      unregister();
    }
    for (ID3D11Texture2D* t : m_textures) {
      t->Release();
    }
    m_textures.clear();
  }

 private:
  std::vector<ID3D11Texture2D*> m_textures;
};

class NvEncoderD3D11 : public NvEncoder {
 public:
  // `device` stays owned by the caller (one AddRef is held for the encoder's life). Input textures are created
  // here: DXGI format from the NVENC buffer format (NV12 or B8G8R8A8), D3D11_USAGE_DEFAULT, bind RENDER_TARGET.
  NvEncoderD3D11(ID3D11Device* device,
                 uint32_t nWidth,
                 uint32_t nHeight,
                 NV_ENC_BUFFER_FORMAT eBufferFormat,
                 uint32_t nExtraOutputDelay = 3,
                 bool bMotionEstimationOnly = false,
                 bool bOutputInVideoMemory = false,
                 bool bUseIVFContainer = true);
  ~NvEncoderD3D11() override;

  ID3D11Device* GetDevice() const { return m_pD3D11Device; }
  ID3D11DeviceContext* GetDeviceContext() const { return m_pD3D11DeviceContext; }

  // NV_ENC_BUFFER_FORMAT -> DXGI_FORMAT (DXGI_FORMAT_UNKNOWN = not a texture format NVENC takes here)
  static DXGI_FORMAT GetD3D11Format(NV_ENC_BUFFER_FORMAT eBufferFormat);

 private:
  void AllocateInputBuffers(int32_t numInputBuffers) override;
  void ReleaseInputBuffers() override;
  void ReleaseD3D11Resources();

  ID3D11Device* m_pD3D11Device = nullptr;
  ID3D11DeviceContext* m_pD3D11DeviceContext = nullptr;
  D3D11TextureOwner m_textures;  // every input/reference texture this encoder created
};

#endif  // _WIN32
