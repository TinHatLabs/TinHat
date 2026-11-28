// Tin Hat 12.2.3: what each share encoder effort runs on the NVENC share encoders (AV1 and H.264), as one table in
// tinhat_knobs.cpp (always compiled, so the streamer's unit test reads the same numbers the encoders do).
#ifndef WEBRTC_NVIDIA_TINHAT_SHARE_EFFORT_H_
#define WEBRTC_NVIDIA_TINHAT_SHARE_EFFORT_H_

#include "nvEncodeAPI.h"

// effort 0 = quality, 1 = light -> the NVENC preset number (1..7), two-pass quarter resolution on/off, AQ on/off
extern "C" void tinhat_share_effort_config(int effort, int* preset, int* two_pass, int* aq);

inline GUID TinhatNvencPresetGuid(int preset) {
  switch (preset) {
    case 1: return NV_ENC_PRESET_P1_GUID;
    case 2: return NV_ENC_PRESET_P2_GUID;
    case 3: return NV_ENC_PRESET_P3_GUID;
    case 4: return NV_ENC_PRESET_P4_GUID;
    case 6: return NV_ENC_PRESET_P6_GUID;
    case 7: return NV_ENC_PRESET_P7_GUID;
    default: return NV_ENC_PRESET_P5_GUID;
  }
}

#endif  // WEBRTC_NVIDIA_TINHAT_SHARE_EFFORT_H_
