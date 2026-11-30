// Tin Hat (12.2.4): the encoder factory puts this around EVERY H.264 encoder it hands out (NVENC,
// VA-API, AMF, Media Foundation, OpenH264 — whatever the backend), so each encoded picture passes the IDR slice-type
// normaliser (tinhat_h264_norm.h) before anything after the encoder (the frame cryptor, the packetizer) sees it. Keyed
// on the stream's parsed header, not on the encoder: a stream already in the safe shape goes through untouched.
#pragma once

#include <cstdio>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

#include "absl/strings/match.h"
#include "api/video/encoded_image.h"
#include "api/video_codecs/sdp_video_format.h"
#include "api/video_codecs/video_codec.h"
#include "api/video_codecs/video_encoder.h"
#include "modules/video_coding/include/video_codec_interface.h"
#include "tinhat_h264_norm.h"

extern "C" int tinhat_h264_norm_enabled();
extern "C" int tinhat_h264_keyflag_enabled();

namespace livekit_ffi {

class TinhatH264NormEncoder : public webrtc::VideoEncoder, public webrtc::EncodedImageCallback {
 public:
  explicit TinhatH264NormEncoder(std::unique_ptr<webrtc::VideoEncoder> inner) : inner_(std::move(inner)) {}
  // the inner encoder goes first, while this wrapper (its callback target) is still alive for any last frame; the
  // callback path never touches inner_
  ~TinhatH264NormEncoder() override {
    std::unique_ptr<webrtc::VideoEncoder> dying = std::move(inner_);
    dying.reset();
  }

  void SetFecControllerOverride(webrtc::FecControllerOverride* o) override { inner_->SetFecControllerOverride(o); }
  int InitEncode(const webrtc::VideoCodec* c, const webrtc::VideoEncoder::Settings& s) override {
    // a (re)initialised encoder starts new bitstreams: no parameter sets carried over (only the last sent idr_pic_id,
    // since the RTP stream goes on). Reset before (the old streams' state) and after (anything an old stream's last
    // callback put back while the adapter re-initialised)
    ResetStreams();
    const int r = inner_->InitEncode(c, s);
    ResetStreams();
    said_impl_ = false;  // encoder queue only
    return r;
  }
  int32_t RegisterEncodeCompleteCallback(webrtc::EncodedImageCallback* cb) override {
    {
      std::lock_guard<std::mutex> l(mu_);
      cb_ = cb;
    }
    return inner_->RegisterEncodeCompleteCallback(cb ? this : nullptr);  // null stays null (unregistration)
  }
  int32_t Release() override {
    const int32_t r = inner_->Release();
    PrintAll("released");
    ResetStreams();
    return r;
  }
  int32_t Encode(const webrtc::VideoFrame& f, const std::vector<webrtc::VideoFrameType>* types) override {
    if (!said_impl_) {  // which encoder really runs, read on the encoder queue (the adapter's name carries the backend's)
      said_impl_ = true;
      std::fprintf(stderr, "[h264-norm] H.264 encoder in use: %s\n", inner_->GetEncoderInfo().implementation_name.c_str());
    }
    return inner_->Encode(f, types);
  }
  void SetRates(const webrtc::VideoEncoder::RateControlParameters& p) override { inner_->SetRates(p); }
  void OnPacketLossRateUpdate(float r) override { inner_->OnPacketLossRateUpdate(r); }
  void OnRttUpdate(int64_t ms) override { inner_->OnRttUpdate(ms); }
  void OnLossNotification(const webrtc::VideoEncoder::LossNotification& n) override { inner_->OnLossNotification(n); }
  webrtc::VideoEncoder::EncoderInfo GetEncoderInfo() const override { return inner_->GetEncoderInfo(); }

  webrtc::EncodedImageCallback::Result OnEncodedImage(const webrtc::EncodedImage& img,
                                                       const webrtc::CodecSpecificInfo* csi) override {
    webrtc::EncodedImageCallback* cb;
    bool changed = false;
    bool reflag = false;  // commit 2: an IDR the encoder flagged as a delta frame
    webrtc::EncodedImage fixed;
    webrtc::CodecSpecificInfo csi_fixed;
    std::vector<std::string> lines;  // printed after the lock is released
    {
      std::lock_guard<std::mutex> l(mu_);
      cb = cb_;
      const bool h264 = !csi || csi->codecType == webrtc::kVideoCodecH264;
      if (cb && h264 && tinhat_h264_norm_enabled() && img.data() && img.size() > 0) {
        const int si = img.SimulcastIndex().value_or(0);
        const int idx = (si >= 0 && si < webrtc::kMaxSimulcastStreams) ? si : 0;
        auto& norm = norm_[idx];
        // single NAL unit packetization has no fragmentation: a re-escape byte could push a NAL over the limit
        // (the normaliser keeps every NAL's escaped length anyway; this only documents the packetization mode)
        const bool may_grow = csi && csi->codecType == webrtc::kVideoCodecH264 &&
                              csi->codecSpecific.H264.packetization_mode != webrtc::H264PacketizationMode::SingleNalUnit;
        if (norm.Process(img.data(), img.size(), &buf_, may_grow)) {
          fixed = img;
          fixed.SetEncodedData(webrtc::EncodedImageBuffer::Create(buf_.data(), buf_.size()));
          changed = true;
        }
        // Commit 2 (key-picture flag): a picture that carries an IDR IS a key picture, whatever the encoder said. Some
        // encoders (our VA-API wrapper until this commit: its periodic IDRs) flagged their own IDRs as delta frames;
        // libwebrtc's sender then describes the picture as one that depends on the previous frame while receivers see
        // an IDR, and receivers stall until a requested key picture (measured: ~3 s, every ~5 s on VA-API).
        // (only the frame type triggers it: libwebrtc's send path reads _frameType; CodecSpecificInfo.H264.idr_frame is
        // not read there and NVENC never sets it, so it is set only on a picture corrected here)
        // promoted only when it can really serve as a key picture: an ordinary AVC IDR in this access unit, and no
        // temporal-layer or explicit reference metadata from the encoder that would still describe dependencies
        const bool plain_meta =
            img.TemporalIndex().value_or(0) == 0 &&
            (!csi || (csi->codecType == webrtc::kVideoCodecH264 &&
                     (csi->codecSpecific.H264.temporal_idx == webrtc::kNoTemporalIdx ||
                      csi->codecSpecific.H264.temporal_idx == 0) &&
                     (!csi->generic_frame_info || csi->generic_frame_info->encoder_buffers.empty())));
        if (tinhat_h264_keyflag_enabled() && norm.last_promotable() && plain_meta &&
            img._frameType != webrtc::VideoFrameType::kVideoFrameKey) {
          if (!changed) fixed = img;
          changed = true;
          reflag = true;
          fixed._frameType = webrtc::VideoFrameType::kVideoFrameKey;
          key_flag_corrected_[idx]++;
          if (csi) {
            csi_fixed = *csi;
            if (csi_fixed.codecType == webrtc::kVideoCodecH264) csi_fixed.codecSpecific.H264.idr_frame = true;
          }
          if (!said_reflag_) {
            said_reflag_ = true;
            lines.push_back("[h264-norm] an IDR the encoder flagged as a delta frame now goes out flagged as a key picture");
          }
        }
        OnceLinesLocked(norm.counters(), &lines);
        if (!said_growth_[idx] && norm.counters().skipped_growth > 0) {  // once per stream, with the id
          said_growth_[idx] = true;
          char g[256];
          std::snprintf(g, sizeof g,
                        "[h264-norm] stream %d: a key picture (idr_pic_id %lld) whose escaped NAL length would change "
                        "passed through unchanged (E2EE viewers may drop such key pictures; counted as \"length\")",
                        idx, (long long)norm.counters().first_growth_id);
          lines.push_back(g);
        }
        if ((img._frameType == webrtc::VideoFrameType::kVideoFrameKey || reflag) && ++idr_seen_[idx] % 30 == 0) {
          lines.push_back(CountersLineLocked(idx, "every 30 key pictures"));
        }
      }
    }
    for (const auto& s : lines) std::fprintf(stderr, "%s\n", s.c_str());
    if (!cb) return webrtc::EncodedImageCallback::Result(webrtc::EncodedImageCallback::Result::ERROR_SEND_FAILED);
    return cb->OnEncodedImage(changed ? fixed : img, (reflag && csi) ? &csi_fixed : csi);
  }
  void OnDroppedFrame(webrtc::EncodedImageCallback::DropReason reason) override {
    webrtc::EncodedImageCallback* cb;
    {
      std::lock_guard<std::mutex> l(mu_);
      cb = cb_;
    }
    if (cb) cb->OnDroppedFrame(reason);
  }

 private:
  void ResetStreams() {
    std::lock_guard<std::mutex> l(mu_);
    for (auto& n : norm_) {  // a re-init continues the RTP stream: the next rewrite must still avoid the last sent id
      const int64_t last = n.last_sent_id();
      n = tinhat_h264::IdrSliceTypeNormalizer();
      n.carry_last_sent_id(last);
    }
    for (auto& k : idr_seen_) k = 0;
    for (auto& k : key_flag_corrected_) k = 0;
  }
  void PrintAll(const char* when) {
    std::vector<std::string> lines;
    {
      std::lock_guard<std::mutex> l(mu_);
      for (int i = 0; i < webrtc::kMaxSimulcastStreams; i++)
        if (norm_[i].counters().frames) lines.push_back(CountersLineLocked(i, when));
    }
    for (const auto& s : lines) std::fprintf(stderr, "%s\n", s.c_str());
  }
  // one line per stream: what the normaliser did so far
  std::string CountersLineLocked(int si, const char* when) {
    const auto& c = norm_[si].counters();
    const uint64_t idr = c.idr_rewritten + c.idr_already_safe + c.skipped_mixed + c.skipped_idr_id +
                         c.skipped_sub_seq_sei + c.skipped_growth;
    char b[512];
    std::snprintf(b, sizeof b,
                  "[h264-norm] stream %d (%s): pictures %llu, key pictures %llu: rewritten %llu, already safe %llu, "
                  "passed through %llu (mixed/unknown %llu, id %llu, sub-seq/film-grain SEI %llu, length %llu); NALs unparsed %llu, "
                  "no SPS/PPS %llu, fields %llu, outside whitelist %llu, not Annex-B %llu, still unsafe %llu, id repeats passed %llu; "
                  "IDR flagged delta by the encoder -> corrected %llu",
                  si, when, (unsigned long long)c.frames, (unsigned long long)idr, (unsigned long long)c.idr_rewritten,
                  (unsigned long long)c.idr_already_safe,
                  (unsigned long long)(idr - c.idr_rewritten - c.idr_already_safe), (unsigned long long)c.skipped_mixed,
                  (unsigned long long)c.skipped_idr_id, (unsigned long long)c.skipped_sub_seq_sei,
                  (unsigned long long)c.skipped_growth, (unsigned long long)c.skipped_unparsed,
                  (unsigned long long)c.skipped_unknown_pps, (unsigned long long)c.skipped_fields,
                  (unsigned long long)c.skipped_outside_whitelist, (unsigned long long)c.not_annexb, (unsigned long long)c.still_unsafe,
                  (unsigned long long)c.id_repeat_passed, (unsigned long long)key_flag_corrected_[si]);
    return b;
  }
  // one line per kind, the first time it happens in this encoder (a release log stays quiet otherwise)
  void OnceLinesLocked(const tinhat_h264::NormCounters& c, std::vector<std::string>* lines) {
    auto once = [&](bool& said, uint64_t n, const char* what) {
      if (!said && n > 0) {
        said = true;
        lines->push_back(std::string("[h264-norm] ") + what);
      }
    };
    once(said_rw_, c.idr_rewritten,
         "key picture slice_type 7/9 -> 2/4, idr_pic_id remapped to keep the header length (E2EE receivers read the "
         "PPS id in the clear; picture unchanged)");
    once(said_safe_, c.idr_already_safe, "key pictures already in the safe slice_type shape (nothing to do)");
    once(said_mixed_, c.skipped_mixed, "key picture with mixed / unknown slices passed through unchanged");
    once(said_idr_id_, c.skipped_idr_id, "key picture whose idr_pic_id cannot be remapped passed through unchanged");
    once(said_sei_, c.skipped_sub_seq_sei, "stream with sub-sequence or film-grain SEI: key pictures passed through unchanged");
    once(said_wl_, c.skipped_outside_whitelist,
         "key picture from a stream outside the encoder whitelist (profile / chroma / bit depth / ...) passed through "
         "unchanged");
    once(said_unsafe_, c.still_unsafe, "key picture whose pps_id is past the clear byte even in the safe shape (pps_id >= 3)");
  }

  std::unique_ptr<webrtc::VideoEncoder> inner_;
  std::mutex mu_;
  webrtc::EncodedImageCallback* cb_ = nullptr;
  // one per simulcast stream: each stream is its own H.264 bitstream with its own parameter sets
  tinhat_h264::IdrSliceTypeNormalizer norm_[webrtc::kMaxSimulcastStreams];
  std::vector<uint8_t> buf_;
  uint64_t idr_seen_[webrtc::kMaxSimulcastStreams] = {};
  uint64_t key_flag_corrected_[webrtc::kMaxSimulcastStreams] = {};
  bool said_reflag_ = false;
  bool said_impl_ = false;  // encoder queue only
  bool said_rw_ = false, said_safe_ = false, said_mixed_ = false, said_idr_id_ = false, said_sei_ = false,
       said_unsafe_ = false, said_wl_ = false;
  bool said_growth_[webrtc::kMaxSimulcastStreams] = {};  // per stream (the line carries the stream and the id)
};

// Wraps `enc` when `format` is H.264 (VideoEncoderFactory::Create, the one place every encoder of this process comes
// from, simulcast or not); anything else comes back as it was.
inline std::unique_ptr<webrtc::VideoEncoder> WrapH264Normalizer(std::unique_ptr<webrtc::VideoEncoder> enc,
                                                                const webrtc::SdpVideoFormat& format) {
  if (!enc) return enc;
  if (!absl::EqualsIgnoreCase(format.name, "H264")) return enc;  // SDP codec names are case-insensitive
  return std::make_unique<TinhatH264NormEncoder>(std::move(enc));
}

}  // namespace livekit_ffi
