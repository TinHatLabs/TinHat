// PATCH (Tin Hat 12.2.3, win-share-1223): see nvenc_d3d11_input.h. Windows only (compiled in the Windows NVIDIA block).
#include "nvenc_d3d11_input.h"

#if defined(_WIN32)

#include <d3d11.h>
#include <d3d11_4.h>
#include <dxgi1_2.h>

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>

#include "NvEncoder/NvEncoderD3D11.h"
#include "api/video/i420_buffer.h"
#include "libyuv/convert_from.h"

namespace webrtc {

namespace {

constexpr UINT kNvidiaVendorId = 0x10DE;

std::string Narrow(const wchar_t* w) {
  std::string s;
  for (; w && *w; ++w) s.push_back(*w < 128 ? static_cast<char>(*w) : '?');
  return s;
}

// The first NVIDIA adapter's D3D11 device (feature level 11.0+), with multithread protection on. nullptr + why.
ID3D11Device* CreateNvidiaDevice(std::string* adapter_name, std::string* why) {
  IDXGIFactory1* factory = nullptr;
  if (FAILED(CreateDXGIFactory1(__uuidof(IDXGIFactory1), reinterpret_cast<void**>(&factory))) || !factory) {
    *why = "CreateDXGIFactory1 failed";
    return nullptr;
  }
  ID3D11Device* device = nullptr;
  *why = "no NVIDIA adapter";
  IDXGIAdapter1* adapter = nullptr;
  for (UINT i = 0; factory->EnumAdapters1(i, &adapter) != DXGI_ERROR_NOT_FOUND; ++i) {
    DXGI_ADAPTER_DESC1 desc = {};
    adapter->GetDesc1(&desc);
    if (desc.VendorId == kNvidiaVendorId && !(desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE)) {
      const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0};
      HRESULT hr = D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr, 0, levels, 2, D3D11_SDK_VERSION,
                                     &device, nullptr, nullptr);
      if (SUCCEEDED(hr) && device) {
        *adapter_name = Narrow(desc.Description);
        adapter->Release();
        break;
      }
      char buf[96];
      snprintf(buf, sizeof(buf), "D3D11CreateDevice on the NVIDIA adapter failed (0x%08lx)", static_cast<unsigned long>(hr));
      *why = buf;
    }
    adapter->Release();
  }
  factory->Release();
  if (device) {
    // ID3D11Multithread lives on the immediate context, not the device (review: the device query was a no-op)
    ID3D11DeviceContext* ctx = nullptr;
    device->GetImmediateContext(&ctx);
    ID3D11Multithread* mt = nullptr;
    if (ctx && SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11Multithread), reinterpret_cast<void**>(&mt))) && mt) {
      mt->SetMultithreadProtected(TRUE);
      mt->Release();
    } else {
      fprintf(stderr, "[nvenc-d3d11] no ID3D11Multithread on the context: multithread protection is off\n");
    }
    if (ctx) ctx->Release();
  }
  return device;
}

}  // namespace

std::unique_ptr<NvencD3D11Input> NvencD3D11Input::Create(uint32_t width,
                                                         uint32_t height,
                                                         bool use_ivf_container,
                                                         std::unique_ptr<NvEncoder>* encoder_out,
                                                         std::string* why) {
  std::string adapter;
  ID3D11Device* device = CreateNvidiaDevice(&adapter, why);
  if (!device) {
    return nullptr;
  }
  std::unique_ptr<NvencD3D11Input> input(new NvencD3D11Input(device, adapter));
  device->Release();  // the input object holds its own reference now
  try {
    encoder_out->reset(new NvEncoderD3D11(input->device_, width, height, NV_ENC_BUFFER_FORMAT_NV12, 0,
                                          /*bMotionEstimationOnly=*/false, /*bOutputInVideoMemory=*/false,
                                          use_ivf_container));
  } catch (const NVENCException& e) {
    *why = std::string("NVENC refused a D3D11 session: ") + e.what();
    return nullptr;
  }
  return input;
}

NvencD3D11Input::NvencD3D11Input(ID3D11Device* device, std::string adapter)
    : device_(device), adapter_(std::move(adapter)) {
  device_->AddRef();
  device_->GetImmediateContext(&ctx_);
}

NvencD3D11Input::~NvencD3D11Input() {
  if (staging_) staging_->Release();
  if (ctx_) ctx_->Release();
  if (device_) device_->Release();
}

void NvencD3D11Input::Upload(const I420BufferInterface& src, const NvEncInputFrame& dst) {
  if (dst.resourceType != NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX || dst.bufferFormat != NV_ENC_BUFFER_FORMAT_NV12) {
    NVENC_THROW_ERROR("NVENC D3D11 upload needs an NV12 D3D11 input frame", NV_ENC_ERR_INVALID_PARAM);
  }
  UploadToTexture(src, static_cast<ID3D11Texture2D*>(dst.inputPtr));
}

void NvencD3D11Input::UploadToTexture(const I420BufferInterface& src, ID3D11Texture2D* dst) {
  D3D11_TEXTURE2D_DESC desc = {};
  dst->GetDesc(&desc);
  if (!staging_ || staging_w_ != desc.Width || staging_h_ != desc.Height) {
    if (staging_) {
      staging_->Release();
      staging_ = nullptr;
    }
    D3D11_TEXTURE2D_DESC sd = desc;
    sd.Usage = D3D11_USAGE_STAGING;
    sd.BindFlags = 0;
    sd.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
    sd.MiscFlags = 0;
    if (FAILED(device_->CreateTexture2D(&sd, nullptr, &staging_)) || !staging_) {
      staging_ = nullptr;
      NVENC_THROW_ERROR("Failed to create the D3D11 staging texture", NV_ENC_ERR_OUT_OF_MEMORY);
    }
    staging_w_ = desc.Width;
    staging_h_ = desc.Height;
  }
  D3D11_MAPPED_SUBRESOURCE m = {};
  if (FAILED(ctx_->Map(staging_, 0, D3D11_MAP_WRITE, 0, &m)) || !m.pData) {
    NVENC_THROW_ERROR("Failed to map the D3D11 staging texture", NV_ENC_ERR_MAP_FAILED);
  }
  // NV12 in a mapped texture: the Y rows, then the interleaved UV rows starting at RowPitch * Height (the
  // texture's height, not the frame's).
  uint8_t* y = static_cast<uint8_t*>(m.pData);
  uint8_t* uv = y + static_cast<size_t>(m.RowPitch) * desc.Height;
  const int w = std::min<int>(src.width(), static_cast<int>(desc.Width)) & ~1;
  const int h = std::min<int>(src.height(), static_cast<int>(desc.Height)) & ~1;
  libyuv::I420ToNV12(src.DataY(), src.StrideY(), src.DataU(), src.StrideU(), src.DataV(), src.StrideV(), y,
                     static_cast<int>(m.RowPitch), uv, static_cast<int>(m.RowPitch), w, h);
  ctx_->Unmap(staging_, 0);
  ctx_->CopyResource(dst, staging_);
}

}  // namespace webrtc

// Self-test of the upload (12.2.3 gate): I420 pattern -> NvencD3D11Input::UploadToTexture -> read back -> compare
// every Y and UV byte. Uses the NVIDIA adapter when there is one, else WARP (the build VM has no GPU), so it proves the
// NV12 layout and the copy, not NVENC. 0 = pass, 1 = mismatch (the first one is printed), 2 = could not run here.
// `plant` = 1 shifts the UV plane by one row (the gate's plant: must fail; the Rust test passes it from its own
// environment, so no switch name is in this library).
extern "C" int tinhat_nvenc_d3d11_upload_selftest(int w, int h, int plant) {
  using namespace webrtc;
  std::string adapter, why;
  ID3D11Device* device = CreateNvidiaDevice(&adapter, &why);
  if (!device) {
    const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0};
    if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, 0, levels, 2, D3D11_SDK_VERSION, &device,
                                 nullptr, nullptr)) || !device) {
      fprintf(stderr, "[nvenc-d3d11 selftest] no device (%s; WARP failed too)\n", why.c_str());
      return 2;
    }
    adapter = "WARP (" + why + ")";
  }
  UINT support = 0;
  if (FAILED(device->CheckFormatSupport(DXGI_FORMAT_NV12, &support)) || !(support & D3D11_FORMAT_SUPPORT_TEXTURE2D)) {
    fprintf(stderr, "[nvenc-d3d11 selftest] %s: no NV12 textures\n", adapter.c_str());
    device->Release();
    return 2;
  }
  D3D11_TEXTURE2D_DESC desc = {};
  desc.Width = w;
  desc.Height = h;
  desc.MipLevels = 1;
  desc.ArraySize = 1;
  desc.Format = DXGI_FORMAT_NV12;
  desc.SampleDesc.Count = 1;
  desc.Usage = D3D11_USAGE_DEFAULT;
  desc.BindFlags = (support & D3D11_FORMAT_SUPPORT_RENDER_TARGET) ? D3D11_BIND_RENDER_TARGET : 0;
  ID3D11Texture2D* dst = nullptr;
  if (FAILED(device->CreateTexture2D(&desc, nullptr, &dst)) || !dst) {
    fprintf(stderr, "[nvenc-d3d11 selftest] %s: CreateTexture2D NV12 %dx%d failed\n", adapter.c_str(), w, h);
    device->Release();
    return 2;
  }
  webrtc::scoped_refptr<I420Buffer> src = I420Buffer::Create(w, h);
  for (int r = 0; r < h; ++r)
    for (int c = 0; c < w; ++c) src->MutableDataY()[r * src->StrideY() + c] = static_cast<uint8_t>(c * 3 + r * 7);
  for (int r = 0; r < h / 2; ++r)
    for (int c = 0; c < w / 2; ++c) {
      src->MutableDataU()[r * src->StrideU() + c] = static_cast<uint8_t>(c * 5 + r);
      src->MutableDataV()[r * src->StrideV() + c] = static_cast<uint8_t>(c + r * 11 + 64);
    }
  int rc = 0;
  {
    NvencD3D11Input up(device, adapter);
    try {
      up.UploadToTexture(*src, dst);
    } catch (const NVENCException& e) {
      fprintf(stderr, "[nvenc-d3d11 selftest] %s: upload threw: %s\n", adapter.c_str(), e.what());
      rc = 1;
    }
    if (rc == 0) {
      D3D11_TEXTURE2D_DESC rd = desc;
      rd.Usage = D3D11_USAGE_STAGING;
      rd.BindFlags = 0;
      rd.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
      ID3D11Texture2D* rb = nullptr;
      ID3D11DeviceContext* ctx = nullptr;
      device->GetImmediateContext(&ctx);
      D3D11_MAPPED_SUBRESOURCE m = {};
      if (FAILED(device->CreateTexture2D(&rd, nullptr, &rb)) || !rb) {
        rc = 2;
      } else {
        ctx->CopyResource(rb, dst);
        if (FAILED(ctx->Map(rb, 0, D3D11_MAP_READ, 0, &m))) {
          rc = 2;
        } else {
          const uint8_t* y = static_cast<const uint8_t*>(m.pData);
          const size_t uv_off = static_cast<size_t>(m.RowPitch) * (h + (plant == 1 ? 1 : 0));
          const uint8_t* uv = y + uv_off;
          for (int r = 0; r < h && rc == 0; ++r)
            for (int c = 0; c < w; ++c)
              if (y[r * m.RowPitch + c] != src->DataY()[r * src->StrideY() + c]) {
                fprintf(stderr, "[nvenc-d3d11 selftest] Y mismatch at %d,%d\n", c, r);
                rc = 1;
                break;
              }
          for (int r = 0; r < h / 2 && rc == 0; ++r)
            for (int c = 0; c < w / 2; ++c)
              if (uv[r * m.RowPitch + 2 * c] != src->DataU()[r * src->StrideU() + c] ||
                  uv[r * m.RowPitch + 2 * c + 1] != src->DataV()[r * src->StrideV() + c]) {
                fprintf(stderr, "[nvenc-d3d11 selftest] UV mismatch at %d,%d\n", c, r);
                rc = 1;
                break;
              }
          ctx->Unmap(rb, 0);
        }
        rb->Release();
      }
      ctx->Release();
    }
  }
  fprintf(stderr, "[nvenc-d3d11 selftest] %s %dx%d: %s\n", adapter.c_str(), w, h,
          rc == 0 ? "PASS" : rc == 1 ? "FAIL" : "could not run");
  dst->Release();
  device->Release();
  return rc;
}

// Self-test of the input-texture ownership (12.2.3, review round 2: textures leaked when the P4 retry failed after the
// base class had already destroyed the session). Real D3D11 textures (NVIDIA adapter or WARP) go through
// D3D11TextureOwner, the class NvEncoderD3D11 keeps its textures in, along each way an encoder ends:
//   a) the session is gone (m_hEncoder null): no unregister, and every texture released;
//   b) the session is alive: unregister once (while every texture is still held), then every texture released;
//   c) the owner is destroyed without ReleaseAll (an exception out of AllocateInputBuffers, then ~NvEncoderD3D11).
// The test holds one extra reference per texture, so its own Release() must return 0 afterwards: 1 would be the leak.
// 0 = pass, 1 = a texture leaked or unregister ran wrong, 2 = could not run here.
extern "C" int tinhat_nvenc_d3d11_texture_owner_selftest() {
  using namespace webrtc;
  std::string adapter, why;
  ID3D11Device* device = CreateNvidiaDevice(&adapter, &why);
  if (!device) {
    const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0};
    if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, 0, levels, 2, D3D11_SDK_VERSION, &device,
                                 nullptr, nullptr)) || !device) {
      fprintf(stderr, "[nvenc-d3d11 owner selftest] no device (%s; WARP failed too)\n", why.c_str());
      return 2;
    }
    adapter = "WARP (" + why + ")";
  }
  D3D11_TEXTURE2D_DESC desc = {};
  desc.Width = 64;
  desc.Height = 32;
  desc.MipLevels = 1;
  desc.ArraySize = 1;
  desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
  desc.SampleDesc.Count = 1;
  desc.Usage = D3D11_USAGE_DEFAULT;
  desc.BindFlags = D3D11_BIND_RENDER_TARGET;
  int rc = 0;
  for (int way = 0; way < 3 && rc == 0; ++way) {
    constexpr int kN = 4;
    ID3D11Texture2D* tex[kN] = {};
    int unregistered = 0;
    bool order_bad = false;
    {
      D3D11TextureOwner owner;
      for (int i = 0; i < kN; ++i) {
        if (FAILED(device->CreateTexture2D(&desc, nullptr, &tex[i])) || !tex[i]) {
          fprintf(stderr, "[nvenc-d3d11 owner selftest] %s: CreateTexture2D failed\n", adapter.c_str());
          rc = 2;
          break;
        }
        tex[i]->AddRef();  // the test's own reference
        owner.Adopt(tex[i]);
      }
      if (rc == 0 && way < 2) {
        owner.ReleaseAll(/*session_alive=*/way == 1, [&] {
          ++unregistered;
          // unregister must run while the owner still holds every texture (the test's ref + the owner's = 2)
          for (int i = 0; i < kN; ++i) {
            tex[i]->AddRef();
            if (tex[i]->Release() < 2) {
              fprintf(stderr, "[nvenc-d3d11 owner selftest] unregister ran after texture %d was released\n", i);
              order_bad = true;
            }
          }
        });
        if (owner.size() != 0) rc = 1;
      }
    }
    const int want_unregistered = way == 1 ? 1 : 0;
    if (rc == 0 && order_bad) rc = 1;
    if (rc == 0 && unregistered != want_unregistered) {
      fprintf(stderr, "[nvenc-d3d11 owner selftest] way %c: unregister ran %d times (want %d)\n", 'a' + way,
              unregistered, want_unregistered);
      rc = 1;
    }
    for (int i = 0; i < kN; ++i) {
      if (!tex[i]) continue;
      const ULONG left = tex[i]->Release();
      if (left != 0 && rc != 2) {
        fprintf(stderr, "[nvenc-d3d11 owner selftest] way %c: texture %d still has %lu reference(s): leaked\n",
                'a' + way, i, static_cast<unsigned long>(left));
        rc = 1;
        while (tex[i]->Release() != 0) {
        }
      }
    }
  }
  fprintf(stderr, "[nvenc-d3d11 owner selftest] %s: %s\n", adapter.c_str(),
          rc == 0 ? "PASS" : rc == 1 ? "FAIL" : "could not run");
  device->Release();
  return rc;
}

#endif  // _WIN32
