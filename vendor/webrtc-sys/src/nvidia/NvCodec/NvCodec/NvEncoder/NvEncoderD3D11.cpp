// PATCH (Tin Hat 12.2.3, win-share-1223): see NvEncoderD3D11.h.
#if defined(_WIN32)

#include "NvEncoderD3D11.h"

DXGI_FORMAT NvEncoderD3D11::GetD3D11Format(NV_ENC_BUFFER_FORMAT eBufferFormat) {
  switch (eBufferFormat) {
    case NV_ENC_BUFFER_FORMAT_NV12:
      return DXGI_FORMAT_NV12;
    case NV_ENC_BUFFER_FORMAT_ARGB:
      return DXGI_FORMAT_B8G8R8A8_UNORM;
    default:
      return DXGI_FORMAT_UNKNOWN;
  }
}

NvEncoderD3D11::NvEncoderD3D11(ID3D11Device* device,
                               uint32_t nWidth,
                               uint32_t nHeight,
                               NV_ENC_BUFFER_FORMAT eBufferFormat,
                               uint32_t nExtraOutputDelay,
                               bool bMotionEstimationOnly,
                               bool bOutputInVideoMemory,
                               bool bUseIVFContainer)
    : NvEncoder(NV_ENC_DEVICE_TYPE_DIRECTX,
                device,
                nWidth,
                nHeight,
                eBufferFormat,
                nExtraOutputDelay,
                bMotionEstimationOnly,
                bOutputInVideoMemory,
                false,
                bUseIVFContainer) {
  if (!device) {
    NVENC_THROW_ERROR("Invalid D3D11 device", NV_ENC_ERR_INVALID_DEVICE);
  }
  if (!m_hEncoder) {
    NVENC_THROW_ERROR("Encoder Initialization failed", NV_ENC_ERR_INVALID_DEVICE);
  }
  if (GetD3D11Format(eBufferFormat) == DXGI_FORMAT_UNKNOWN) {
    NVENC_THROW_ERROR("Unsupported buffer format for D3D11 input", NV_ENC_ERR_INVALID_PARAM);
  }
  m_pD3D11Device = device;
  m_pD3D11Device->AddRef();
  m_pD3D11Device->GetImmediateContext(&m_pD3D11DeviceContext);
}

NvEncoderD3D11::~NvEncoderD3D11() {
  ReleaseD3D11Resources();
  // The session itself is destroyed by ~NvEncoder after this; the caller holds its own device reference until then.
  if (m_pD3D11DeviceContext) {
    m_pD3D11DeviceContext->Release();
    m_pD3D11DeviceContext = nullptr;
  }
  if (m_pD3D11Device) {
    m_pD3D11Device->Release();
    m_pD3D11Device = nullptr;
  }
}

void NvEncoderD3D11::AllocateInputBuffers(int32_t numInputBuffers) {
  if (!IsHWEncoderInitialized()) {
    NVENC_THROW_ERROR("Encoder intialization failed", NV_ENC_ERR_ENCODER_NOT_INITIALIZED);
  }
  // MEOnly mode needs a second set of buffers for the reference frames (as NvEncoderCuda)
  const int numCount = m_bMotionEstimationOnly ? 2 : 1;
  for (int count = 0; count < numCount; count++) {
    std::vector<void*> inputFrames;
    for (int i = 0; i < numInputBuffers; i++) {
      D3D11_TEXTURE2D_DESC desc = {};
      desc.Width = GetMaxEncodeWidth();
      desc.Height = GetMaxEncodeHeight();
      desc.MipLevels = 1;
      desc.ArraySize = 1;
      desc.Format = GetD3D11Format(GetPixelFormat());
      desc.SampleDesc.Count = 1;
      desc.Usage = D3D11_USAGE_DEFAULT;
      desc.BindFlags = D3D11_BIND_RENDER_TARGET;
      desc.CPUAccessFlags = 0;
      ID3D11Texture2D* tex = nullptr;
      if (FAILED(m_pD3D11Device->CreateTexture2D(&desc, nullptr, &tex)) || !tex) {
        // the textures made so far are in m_textures: ReleaseD3D11Resources (or the destructor) releases them
        NVENC_THROW_ERROR("Failed to create D3D11 input texture", NV_ENC_ERR_OUT_OF_MEMORY);
      }
      m_textures.Adopt(tex);  // owned from here on, registered or not (review round 2)
      inputFrames.push_back(tex);
    }
    // pitch 0: NVENC reads a D3D11 texture's layout from the resource itself. A registration that throws leaves its
    // texture (and the ones after it) unregistered but owned by m_textures.
    RegisterInputResources(inputFrames, NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX, GetMaxEncodeWidth(),
                           GetMaxEncodeHeight(), 0, GetPixelFormat(), count == 1);
  }
}

void NvEncoderD3D11::ReleaseInputBuffers() {
  ReleaseD3D11Resources();
}

void NvEncoderD3D11::ReleaseD3D11Resources() {
  // Unregister only while the session exists; the textures are ours either way (review: a failed CreateEncoder
  // retry nulls m_hEncoder in the base class, and an early return here leaked every texture).
  m_textures.ReleaseAll(m_hEncoder != nullptr, [this] { UnregisterInputResources(); });
  // the base class's frame lists point at the textures just released
  m_vInputFrames.clear();
  m_vReferenceFrames.clear();
}

#endif  // _WIN32
