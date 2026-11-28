#include "h265_encoder_impl.h"

#include <algorithm>
#include <limits>
#include <string>

#include "i420_buffer_cuda.h"
#include "cuda_context.h"
#include "absl/strings/match.h"
#include "absl/types/optional.h"
#include "api/video/video_codec_constants.h"
#include "api/video_codecs/scalability_mode.h"
#include "common_video/libyuv/include/webrtc_libyuv.h"
#include "modules/video_coding/include/video_codec_interface.h"
#include "modules/video_coding/include/video_error_codes.h"
#include "modules/video_coding/svc/create_scalability_structure.h"
#include "modules/video_coding/utility/simulcast_rate_allocator.h"
#include "modules/video_coding/utility/simulcast_utility.h"
#include "rtc_base/checks.h"
#include "rtc_base/logging.h"
#include "rtc_base/time_utils.h"
#include "system_wrappers/include/metrics.h"
#include "third_party/libyuv/include/libyuv/convert.h"
#include "third_party/libyuv/include/libyuv/scale.h"

namespace webrtc {

// Used by histograms. Values of entries should not be changed.
enum H265EncoderImplEvent {
  kH265EncoderEventInit = 0,
  kH265EncoderEventError = 1,
  kH265EncoderEventMax = 16,
};

NvidiaH265EncoderImpl::NvidiaH265EncoderImpl(
    const webrtc::Environment& env,
    CUcontext context,
    CUmemorytype memory_type,
    NV_ENC_BUFFER_FORMAT nv_format,
    const SdpVideoFormat& format)
    : env_(env),
      encoder_(nullptr),
      cu_context_(context),
      cu_memory_type_(memory_type),
      cu_scaled_array_(nullptr),
      nv_format_(nv_format),
      format_(format) {
  RTC_CHECK_NE(cu_memory_type_, CU_MEMORYTYPE_HOST);
  // PATCH (Tin Hat 12.2.3): a null context = the factory took no reference (Windows D3D11 input preferred)
  cuda_ref_ = cu_context_ != nullptr;
  in_format_ = nv_format_;
}

NvidiaH265EncoderImpl::~NvidiaH265EncoderImpl() {
  Release();
  // PATCH (Tin Hat 12.2.2): the context reference this encoder holds (cuda_context.h Acquire); 12.2.3: only when
  // it holds one (a Windows encoder on D3D11 input never took one)
  if (cuda_ref_) {
    livekit_ffi::CudaContext::GetInstance()->ReleaseRef();
  }
}

void NvidiaH265EncoderImpl::ReportInit() {
  if (has_reported_init_)
    return;
  RTC_HISTOGRAM_ENUMERATION("WebRTC.Video.H265EncoderImpl.Event",
                            kH265EncoderEventInit, kH265EncoderEventMax);
  has_reported_init_ = true;
}

void NvidiaH265EncoderImpl::ReportError() {
  if (has_reported_error_)
    return;
  RTC_HISTOGRAM_ENUMERATION("WebRTC.Video.H265EncoderImpl.Event",
                            kH265EncoderEventError, kH265EncoderEventMax);
  has_reported_error_ = true;
}

// PATCH (Tin Hat 12.2.3): a CUDA context for the CUDA session. The factory already took one unless this is a Windows
// encoder that preferred D3D11 input; then the reference is taken here, once, and dropped in the destructor.
bool NvidiaH265EncoderImpl::EnsureCudaContext() {
  if (cu_context_) {
    return true;
  }
  cu_context_ = livekit_ffi::CudaContext::GetInstance()->Acquire();
  if (!cu_context_) {
    fprintf(stderr, "[nvenc-hevc] no CUDA context for the CUDA session\n");
    return false;
  }
  cuda_ref_ = true;
  return true;
}

int32_t NvidiaH265EncoderImpl::InitEncode(
    const VideoCodec* inst,
    const VideoEncoder::Settings& settings) {
  if (!inst || inst->codecType != kVideoCodecH265) {
    ReportError();
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;
  }
  if (inst->maxFramerate == 0) {
    ReportError();
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;
  }
  if (inst->width < 1 || inst->height < 1) {
    ReportError();
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;
  }

  int32_t release_ret = Release();
  if (release_ret != WEBRTC_VIDEO_CODEC_OK) {
    ReportError();
    return release_ret;
  }

  codec_ = *inst;

  if (codec_.numberOfSimulcastStreams == 0) {
    codec_.simulcastStream[0].width = codec_.width;
    codec_.simulcastStream[0].height = codec_.height;
  }

  const size_t new_capacity =
      CalcBufferSize(VideoType::kI420, codec_.width, codec_.height);
  encoded_image_.SetEncodedData(EncodedImageBuffer::Create(new_capacity));
  encoded_image_._encodedWidth = codec_.width;
  encoded_image_._encodedHeight = codec_.height;
  encoded_image_.set_size(0);

  configuration_.sending = false;
  configuration_.frame_dropping_on = codec_.GetFrameDropEnabled();
  configuration_.key_frame_interval = 0;

  configuration_.width = codec_.width;
  configuration_.height = codec_.height;

  configuration_.max_frame_rate = codec_.maxFramerate;
  configuration_.target_bps = codec_.startBitrate * 1000;
  configuration_.max_bps = codec_.maxBitrate * 1000;

  // PATCH (Tin Hat 12.2.3, win-share-1223): Windows opens a D3D11-mode session first (nvenc_d3d11_input.h); the CUDA
  // session below is the fallback there and the only path elsewhere.
  // 12.2.3 (review round 2): opening the session is a step of its own, so the P4/ULL retry below can take a fresh one.
  const auto open_session = [&]() -> int32_t {
    in_format_ = nv_format_;
#if defined(_WIN32)
    if (tinhat_nvenc_input_mode() == 1 && !d3d11_failed_) {
      std::string why;
      std::unique_ptr<NvEncoder> d3d_encoder;
      d3d11_input_ = NvencD3D11Input::Create(codec_.width, codec_.height, /*use_ivf_container=*/false, &d3d_encoder, &why);
      if (d3d11_input_) {
        encoder_ = std::move(d3d_encoder);
        in_format_ = NV_ENC_BUFFER_FORMAT_NV12;
        fprintf(stderr, "[nvenc-hevc] input: D3D11 session on %s (NV12 upload, no CUDA context) %ux%u\n",
                d3d11_input_->adapter().c_str(), codec_.width, codec_.height);
      } else {
        d3d11_failed_ = true;
        fprintf(stderr, "[nvenc-hevc] input: D3D11 session unavailable (%s) - CUDA session instead\n", why.c_str());
      }
    }
#endif
    if (!encoder_) {
      if (!EnsureCudaContext()) {
        return WEBRTC_VIDEO_CODEC_ENCODER_FAILURE;
      }
      const CUresult result = cuCtxSetCurrent(cu_context_);
      if (result != CUDA_SUCCESS) {
        return WEBRTC_VIDEO_CODEC_ENCODER_FAILURE;
      }

      try {
        if (cu_memory_type_ == CU_MEMORYTYPE_DEVICE) {
          encoder_ = std::make_unique<NvEncoderCuda>(cu_context_, codec_.width,
                                                     codec_.height, nv_format_, 0);
        } else {
          RTC_DCHECK_NOTREACHED();
        }
      } catch (const NVENCException& e) {
        RTC_LOG(LS_ERROR) << "Failed Initialize NvEncoder " << e.what();
        return WEBRTC_VIDEO_CODEC_ERROR;
      }
    }
    return WEBRTC_VIDEO_CODEC_OK;
  };
  if (const int32_t rc = open_session(); rc != WEBRTC_VIDEO_CODEC_OK) {
    return rc;
  }

  nv_initialize_params_.version = NV_ENC_INITIALIZE_PARAMS_VER;
  nv_encode_config_.version = NV_ENC_CONFIG_VER;
  nv_initialize_params_.encodeConfig = &nv_encode_config_;

  GUID encodeGuid = NV_ENC_CODEC_HEVC_GUID;

  // PATCH (Tin Hat): same shared-baseline + motion-quality attempt/retry shape as
  // h264_encoder_impl.cpp — see the comment there. HEVC AQ/multipass fields are the
  // same rcParams bits.
  const auto apply_baseline = [&]() {
    nv_initialize_params_.frameRateNum =
        static_cast<uint32_t>(configuration_.max_frame_rate);
    nv_initialize_params_.frameRateDen = 1;
    nv_initialize_params_.bufferFormat = in_format_;  // 12.2.3: NV12 on a D3D11 session

    nv_encode_config_.profileGUID = NV_ENC_HEVC_PROFILE_MAIN_GUID;
    nv_encode_config_.gopLength = NVENC_INFINITE_GOPLENGTH;
    nv_encode_config_.frameIntervalP = 1;
    nv_encode_config_.rcParams.version = NV_ENC_RC_PARAMS_VER;
    nv_encode_config_.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CBR;
    nv_encode_config_.rcParams.averageBitRate = configuration_.target_bps;
    nv_encode_config_.rcParams.vbvBufferSize =
        (nv_encode_config_.rcParams.averageBitRate *
         nv_initialize_params_.frameRateDen /
         nv_initialize_params_.frameRateNum) *
        5;
    nv_encode_config_.rcParams.vbvInitialDelay =
        nv_encode_config_.rcParams.vbvBufferSize;
  };

  try {
    encoder_->CreateDefaultEncoderParams(&nv_initialize_params_, encodeGuid,
                                         NV_ENC_PRESET_P5_GUID,
                                         NV_ENC_TUNING_INFO_LOW_LATENCY);
    apply_baseline();
    nv_encode_config_.rcParams.multiPass = NV_ENC_TWO_PASS_QUARTER_RESOLUTION;
    nv_encode_config_.rcParams.enableAQ = 1;
    nv_encode_config_.rcParams.aqStrength = 0;
    if (encoder_->GetCapabilityValue(encodeGuid,
                                     NV_ENC_CAPS_SUPPORT_TEMPORAL_AQ)) {
      nv_encode_config_.rcParams.enableTemporalAQ = 1;
    }
    encoder_->CreateEncoder(&nv_initialize_params_);
    fprintf(stderr,
            "[nvenc] hevc init %ux%u@%.0f: P5/LL two-pass spatialAQ%s\n",
            codec_.width, codec_.height, configuration_.max_frame_rate,
            nv_encode_config_.rcParams.enableTemporalAQ ? "+temporalAQ" : "");
  } catch (const NVENCException& e) {
    fprintf(stderr,
            "[nvenc] hevc quality config rejected (%s) — retrying baseline P4/ULL\n",
            e.what());
    // 12.2.3 (review round 2): the retry runs on a FRESH session. A rejected nvEncInitializeEncoder has already
    // destroyed this one (the base class nulls m_hEncoder, so a CreateEncoder on it could only throw: the P4 retry
    // never ran after such a rejection), and a failure later in CreateEncoder leaves completion events, bitstream
    // buffers and input frames that a second CreateEncoder on the same object would add to.
    encoder_->DestroyEncoder();
    encoder_.reset();
#if defined(_WIN32)
    d3d11_input_.reset();  // after the encoder: its session lived on this device
#endif
    if (const int32_t rc = open_session(); rc != WEBRTC_VIDEO_CODEC_OK) {
      return rc;
    }
    try {
      encoder_->CreateDefaultEncoderParams(&nv_initialize_params_, encodeGuid,
                                           NV_ENC_PRESET_P4_GUID,
                                           NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY);
      apply_baseline();
      encoder_->CreateEncoder(&nv_initialize_params_);
    } catch (const NVENCException& e2) {
      RTC_LOG(LS_ERROR) << "Failed Initialize NvEncoder " << e2.what();
#if defined(_WIN32)
      // 12.2.3 (review): the D3D11 session opened but did not start (its textures are allocated and registered in
      // CreateEncoder): drop it and start this encoder on the CUDA session instead, once.
      if (d3d11_input_) {
        fprintf(stderr, "[nvenc-hevc] input: the D3D11 session failed to start (%s) - retrying on the CUDA session\n", e2.what());
        Release();
        d3d11_failed_ = true;
        return InitEncode(inst, settings);
      }
#endif
      return WEBRTC_VIDEO_CODEC_ERROR;
    }
  }

  RTC_LOG(LS_INFO) << "NVIDIA H265/HEVC NVENC initialized: "
                   << codec_.width << "x" << codec_.height
                   << " @ " << codec_.maxFramerate << "fps, target_bps="
                   << configuration_.target_bps;

  SimulcastRateAllocator init_allocator(env_, codec_);
  VideoBitrateAllocation allocation =
      init_allocator.Allocate(VideoBitrateAllocationParameters(
          DataRate::KilobitsPerSec(codec_.startBitrate), codec_.maxFramerate));
  SetRates(RateControlParameters(allocation, codec_.maxFramerate));
  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t NvidiaH265EncoderImpl::RegisterEncodeCompleteCallback(
    EncodedImageCallback* callback) {
  encoded_image_callback_ = callback;
  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t NvidiaH265EncoderImpl::Release() {
  if (encoder_) {
    encoder_->DestroyEncoder();
    encoder_ = nullptr;
  }
#if defined(_WIN32)
  d3d11_input_.reset();  // after the encoder: its session lives on this device
#endif
  if (cu_scaled_array_) {
    cuArrayDestroy(cu_scaled_array_);
    cu_scaled_array_ = nullptr;
  }
  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t NvidiaH265EncoderImpl::Encode(
    const VideoFrame& input_frame,
    const std::vector<VideoFrameType>* frame_types) {
  if (!encoder_) {
    ReportError();
    return WEBRTC_VIDEO_CODEC_UNINITIALIZED;
  }
  if (!encoded_image_callback_) {
    RTC_LOG(LS_WARNING)
        << "InitEncode() has been called, but a callback function "
           "has not been set with RegisterEncodeCompleteCallback()";
    ReportError();
    return WEBRTC_VIDEO_CODEC_UNINITIALIZED;
  }

  webrtc::scoped_refptr<I420BufferInterface> frame_buffer =
      input_frame.video_frame_buffer()->ToI420();
  if (!frame_buffer) {
    RTC_LOG(LS_ERROR) << "Failed to convert "
                      << VideoFrameBufferTypeToString(
                             input_frame.video_frame_buffer()->type())
                      << " image to I420. Can't encode frame.";
    return WEBRTC_VIDEO_CODEC_ENCODER_FAILURE;
  }
  RTC_CHECK(frame_buffer->type() == VideoFrameBuffer::Type::kI420);

  bool is_keyframe_needed = false;
  if (configuration_.key_frame_request && configuration_.sending) {
    is_keyframe_needed = true;
  }

  bool send_key_frame =
      is_keyframe_needed ||
      (frame_types && (*frame_types)[0] == VideoFrameType::kVideoFrameKey);
  if (send_key_frame) {
    is_keyframe_needed = true;
    configuration_.key_frame_request = false;
  }

  RTC_DCHECK_EQ(configuration_.width, frame_buffer->width());
  RTC_DCHECK_EQ(configuration_.height, frame_buffer->height());

  if (!configuration_.sending) {
    return WEBRTC_VIDEO_CODEC_NO_OUTPUT;
  }

  if (frame_types != nullptr) {
    if ((*frame_types)[0] == VideoFrameType::kEmptyFrame) {
      return WEBRTC_VIDEO_CODEC_NO_OUTPUT;
    }
  }

  try {
    const NvEncInputFrame* nv_enc_input_frame = encoder_->GetNextInputFrame();

#if defined(_WIN32)
    if (d3d11_input_) {
      d3d11_input_->Upload(*frame_buffer, *nv_enc_input_frame);  // 12.2.3: D3D11 session
    } else
#endif
    if (cu_memory_type_ == CU_MEMORYTYPE_DEVICE) {
      CopyI420BufferToDeviceFrame(cu_context_, *frame_buffer,
                                  *nv_enc_input_frame);
    }

    NV_ENC_PIC_PARAMS pic_params = NV_ENC_PIC_PARAMS();
    pic_params.version = NV_ENC_PIC_PARAMS_VER;
    pic_params.encodePicFlags = 0;
    if (is_keyframe_needed) {
      pic_params.encodePicFlags = NV_ENC_PIC_FLAG_FORCEINTRA |
                                  NV_ENC_PIC_FLAG_FORCEIDR |
                                  NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
      configuration_.key_frame_request = false;
    }

    current_encoding_is_keyframe_ = is_keyframe_needed;

    std::vector<std::vector<uint8_t>> bit_stream;
    encoder_->EncodeFrame(bit_stream, &pic_params);

    for (std::vector<uint8_t>& packet : bit_stream) {
      int32_t result = ProcessEncodedFrame(packet, input_frame);
      if (result != WEBRTC_VIDEO_CODEC_OK) {
        return result;
      }
    }
    current_encoding_is_keyframe_ = false;
  } catch (const NVENCException& e) {
    RTC_LOG(LS_ERROR) << "Failed EncodeFrame NvEncoder " << e.what();
    return WEBRTC_VIDEO_CODEC_ENCODER_FAILURE;
  }

  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t NvidiaH265EncoderImpl::ProcessEncodedFrame(
    std::vector<uint8_t>& packet,
    const ::webrtc::VideoFrame& inputFrame) {
  encoded_image_._encodedWidth = encoder_->GetEncodeWidth();
  encoded_image_._encodedHeight = encoder_->GetEncodeHeight();
  encoded_image_.SetRtpTimestamp(inputFrame.rtp_timestamp());
  encoded_image_.SetSimulcastIndex(0);
  encoded_image_.ntp_time_ms_ = inputFrame.ntp_time_ms();
  encoded_image_.capture_time_ms_ = inputFrame.render_time_ms();
  encoded_image_.rotation_ = inputFrame.rotation();
  encoded_image_.content_type_ = VideoContentType::UNSPECIFIED;
  encoded_image_.timing_.flags = VideoSendTiming::kInvalid;
  encoded_image_._frameType =
      current_encoding_is_keyframe_ ? VideoFrameType::kVideoFrameKey
                                    : VideoFrameType::kVideoFrameDelta;
  encoded_image_.SetColorSpace(inputFrame.color_space());

  encoded_image_.SetEncodedData(
      EncodedImageBuffer::Create(packet.data(), packet.size()));
  encoded_image_.set_size(packet.size());

  encoded_image_.qp_ = -1;

  CodecSpecificInfo codecInfo;
  codecInfo.codecType = kVideoCodecH265;

  const auto result =
      encoded_image_callback_->OnEncodedImage(encoded_image_, &codecInfo);
  if (result.error != EncodedImageCallback::Result::OK) {
    RTC_LOG(LS_ERROR) << "Encode m_encodedCompleteCallback failed "
                      << result.error;
    return WEBRTC_VIDEO_CODEC_ERROR;
  }
  return WEBRTC_VIDEO_CODEC_OK;
}

VideoEncoder::EncoderInfo NvidiaH265EncoderImpl::GetEncoderInfo() const {
  EncoderInfo info;
  info.supports_native_handle = false;
  info.implementation_name = "NVIDIA H265 Encoder";
  info.scaling_settings = VideoEncoder::ScalingSettings::kOff;
  info.is_hardware_accelerated = true;
  info.supports_simulcast = false;
  info.preferred_pixel_formats = {VideoFrameBuffer::Type::kI420};
  return info;
}

void NvidiaH265EncoderImpl::SetRates(
    const RateControlParameters& parameters) {
  if (!encoder_) {
    RTC_LOG(LS_WARNING) << "SetRates() while uninitialized.";
    return;
  }

  if (parameters.framerate_fps < 1.0) {
    RTC_LOG(LS_WARNING) << "Invalid frame rate: " << parameters.framerate_fps;
    return;
  }

  if (parameters.bitrate.get_sum_bps() == 0) {
    configuration_.SetStreamState(false);
    return;
  }

  codec_.maxFramerate = static_cast<uint32_t>(parameters.framerate_fps);
  codec_.maxBitrate = parameters.bitrate.GetSpatialLayerSum(0);

  configuration_.target_bps = parameters.bitrate.GetSpatialLayerSum(0);
  configuration_.max_frame_rate = parameters.framerate_fps;

  if (configuration_.target_bps) {
    configuration_.SetStreamState(true);
  } else {
    configuration_.SetStreamState(false);
  }

  // PATCH (Tin Hat, NVENC live rate): actually apply the new rate to the HARDWARE.
  // This function used to update `configuration_` and stop — the NVENC session
  // kept the averageBitRate it was created with (webrtc's default start,
  // ~10 Mbps), so every share was pinned near 10 Mbps regardless of preset or
  // grant. A field log: grant 100 Mbps, send flat at ~10 for the whole
  // run. Reconfigure with the persistent init params (encodeConfig still
  // points at our member config); >10% delta or an fps change only, so the
  // allocator's per-second jitter doesn't spam the driver.
  const uint32_t applied_bps = nv_encode_config_.rcParams.averageBitRate;
  const uint32_t new_bps = configuration_.target_bps;
  const auto new_fps = static_cast<uint32_t>(parameters.framerate_fps);
  const bool bps_changed = new_bps > 0 &&
      (new_bps > applied_bps + applied_bps / 10 ||
       new_bps + new_bps / 10 < applied_bps);
  // >20% only: the allocator reports the MEASURED input rate, which jitters
  // +-1-3fps every second — reconfiguring on that meant a driver reconfigure
  // every single second (the field logs).
  const uint32_t applied_fps = nv_initialize_params_.frameRateNum;
  const bool fps_changed = new_fps > 0 && applied_fps > 0 &&
      (new_fps * 5 > applied_fps * 6 || new_fps * 6 < applied_fps * 5);
  if (bps_changed || fps_changed) {
    nv_initialize_params_.frameRateNum = new_fps;
    nv_initialize_params_.frameRateDen = 1;
    nv_encode_config_.rcParams.averageBitRate = new_bps;
    nv_encode_config_.rcParams.vbvBufferSize =
        (new_bps / (new_fps ? new_fps : 30)) * 5;
    nv_encode_config_.rcParams.vbvInitialDelay =
        nv_encode_config_.rcParams.vbvBufferSize;
    NV_ENC_RECONFIGURE_PARAMS rp = {};
    rp.version = NV_ENC_RECONFIGURE_PARAMS_VER;
    rp.reInitEncodeParams = nv_initialize_params_;
    rp.resetEncoder = 0;
    rp.forceIDR = 0;
    try {
      encoder_->Reconfigure(&rp);
      fprintf(stderr, "[nvenc] SetRates -> reconfigured to %u kbps @ %u fps\n",
              new_bps / 1000, new_fps);
    } catch (const NVENCException& e) {
      fprintf(stderr, "[nvenc] SetRates reconfigure FAILED: %s\n", e.what());
    }
  }
}

void NvidiaH265EncoderImpl::LayerConfig::SetStreamState(bool send_stream) {
  if (send_stream && !sending) {
    key_frame_request = true;
  }
  sending = send_stream;
}

}  // namespace webrtc

