// Tin Hat (12.2.4): the H.264 IDR slice-type normaliser.
//
// WHY. Media E2EE (libwebrtc's frame cryptor and livekit-client alike) leaves only the first slice NAL's header byte +
// ONE byte of the slice header in the clear (payload_start_offset + 2). Every receiver's libwebrtc parses the IDR's
// pic_parameter_set_id from the still-encrypted packet (video_rtp_depacketizer_h264 ParseSliceHeader ->
// h264_sps_pps_tracker): an id it has no PPS for = the key picture is DROPPED and a new one requested. With
// slice_type 7 ("all slices of this picture are I") the header is first_mb ue(0) '1', slice_type ue(7) '0001000',
// pps_id ue(0) '1': pps_id is the 9th bit = the first CIPHERTEXT bit, so about half of all key pictures are thrown
// away by every receiver at once (AMD AMF on Windows, Mesa radeonsi VA-API on Linux). With 2 (what
// OpenH264 and NVENC write) the same header is '1' '011' '1': five bits, in the clear.
//
// WHAT. Per picture, before the cryptor sees it: when EVERY IDR slice of the picture has slice_type 7 (or 9) and the
// same idr_pic_id, each gets slice_type 2 (or 4). That is always legal: 5..9 only ADDS the promise that every slice
// of the picture has that type. The 4 (or 2) bits the shorter code frees go to idr_pic_id through a remap into a code
// exactly that much longer (7.4.3: idr_pic_id only tells consecutive IDR pictures apart; one picture keeps one value),
// so the slice header keeps its exact bit length and EVERYTHING after idr_pic_id stays where it was, bit for bit:
// CAVLC or CABAC, alignment bits, I_PCM's byte alignment, cabac_zero_words. Emulation prevention is re-applied.
// Decoded pictures are bit-identical. Keyed on the parsed header, never on the encoder: a stream already in the safe
// shape is a no-op after three ue(v)s per IDR slice.
//
// NOT TOUCHED (the picture goes out as it came; never dropped): non-IDR pictures; any NAL but IDR slices; a picture
// whose IDR slices are not all 7 (or all 9) with one idr_pic_id; an IDR whose SPS + PPS this stream has not shown
// completely and valid (a broken replacement makes its id unusable); field (interlaced) streams; an id with no target
// <= 65535 that differs from the id the back-to-back previous IDR picture was SENT with (7.4.3: consecutive IDR access
// units differ; two candidates are tried); a stream that carries sub-sequence SEI (Annex D.2.12 ties sub_seq_id to
// idr_pic_id); single-NAL packetization when a NAL would grow by a re-escape byte; anything that does not parse or is
// not Annex-B; an SPS / PPS outside the whitelist of what our encoders emit (SPEC.md "Whitelist": also no key-picture
// promotion). Residuals: a passed-through IDR may carry the same id its back-to-back predecessor was sent with (mixed
// shapes, or every candidate would change an escaped length; counted as id_repeat_passed); a pps_id >= 3 needs more than 8 header
// bits even at slice_type 2 (counted as still_unsafe; encoders we know use 0).
#pragma once

#include <cstddef>
#include <cstdint>
#include <utility>
#include <vector>

namespace tinhat_h264 {

struct NormCounters {
  uint64_t frames = 0;               // pictures looked at
  uint64_t idr_rewritten = 0;        // IDR pictures rewritten
  uint64_t idr_already_safe = 0;     // IDR pictures already in the safe shape
  uint64_t skipped_mixed = 0;        // IDR pictures with mixed slice types / ids or an unrewritable slice (passed through)
  uint64_t skipped_idr_id = 0;       // no remap target <= 65535 different from the previous IDR's id (passed through)
  uint64_t id_repeat_passed = 0;     // passed through with the same id the back-to-back previous IDR was sent with
  uint64_t skipped_growth = 0;       // a rewritten NAL would differ in escaped length (passed through)
  int64_t first_growth_id = -1;     // the idr_pic_id of the first picture passed through for that (-1 = none yet)
  uint64_t skipped_ext = 0;          // a picture with auxiliary / SVC / MVC NALs (types 14, 15, 19, 20, 21): passed through
  uint64_t skipped_fields = 0;       // interlaced (field) streams: not handled (passed through)
  uint64_t skipped_outside_whitelist = 0;  // IDR slices whose SPS / PPS is outside the encoder-output whitelist (passed
                                           // through, never promoted; SPEC.md "Whitelist")
  uint64_t skipped_unknown_pps = 0;  // IDR slices whose SPS / PPS was not seen complete (passed through)
  uint64_t skipped_sub_seq_sei = 0;  // IDR pictures of a stream with sub-sequence or film-grain SEI (passed through)
  uint64_t skipped_unparsed = 0;     // NALs that did not parse (passed through)
  uint64_t still_unsafe = 0;         // IDR pictures whose pps_id ends past the clear byte even at slice_type 0..4
  uint64_t not_annexb = 0;           // pictures that are not Annex-B (passed through)
};

namespace detail {

class BitReader {
 public:
  BitReader(const uint8_t* d, size_t n) : d_(d), n_(n) {}
  bool ok() const { return ok_; }
  size_t pos() const { return p_; }
  uint32_t Bit() {
    if (p_ >= n_ * 8) {
      ok_ = false;
      return 0;
    }
    uint32_t v = (d_[p_ >> 3] >> (7 - (p_ & 7))) & 1u;
    p_++;
    return v;
  }
  uint32_t Bits(int n) {
    uint32_t v = 0;
    for (int i = 0; i < n; i++) v = (v << 1) | Bit();
    return v;
  }
  uint32_t Ue() {
    int zeros = 0;
    while (ok_ && Bit() == 0) {
      if (++zeros > 31) {
        ok_ = false;
        return 0;
      }
    }
    if (!ok_) return 0;
    uint64_t v = 0;
    for (int i = 0; i < zeros; i++) v = (v << 1) | Bit();
    if (!ok_) return 0;
    uint64_t r = ((uint64_t{1} << zeros) - 1) + v;
    if (r > 0xFFFFFFFFull) {
      ok_ = false;
      return 0;
    }
    return static_cast<uint32_t>(r);
  }
  int64_t Se() {
    const int64_t k = Ue();
    return (k & 1) ? (k + 1) / 2 : -(k / 2);
  }

 private:
  const uint8_t* d_;
  size_t n_;
  size_t p_ = 0;
  bool ok_ = true;
};

class BitWriter {
 public:
  explicit BitWriter(std::vector<uint8_t>* out) : out_(out) {}
  void Bits(uint32_t v, int n) {  // n <= 24
    acc_ = (acc_ << n) | (v & ((1u << n) - 1u));
    nacc_ += n;
    while (nacc_ >= 8) {
      out_->push_back(static_cast<uint8_t>(acc_ >> (nacc_ - 8)));
      nacc_ -= 8;
    }
    acc_ &= (nacc_ ? ((uint64_t{1} << nacc_) - 1) : 0);
  }
  void Ue(uint32_t v) {
    uint64_t x = uint64_t{v} + 1;
    int len = 0;
    while ((x >> len) > 1) len++;
    for (int i = 0; i < len; i++) Bits(0, 1);
    for (int i = len; i >= 0; i--) Bits(static_cast<uint32_t>((x >> i) & 1u), 1);
  }

 private:
  std::vector<uint8_t>* out_;
  uint64_t acc_ = 0;
  int nacc_ = 0;
};

// NAL payload -> RBSP. False = a forbidden sequence (00 00 03 followed by a byte > 3, or 00 00 00/01/02 inside).
inline bool Unescape(const uint8_t* p, size_t n, std::vector<uint8_t>* out) {
  out->clear();
  out->reserve(n);
  int zeros = 0;
  for (size_t i = 0; i < n; i++) {
    uint8_t b = p[i];
    if (zeros >= 2) {
      if (b == 3) {
        if (i + 1 < n && p[i + 1] > 3) return false;
        zeros = 0;
        continue;
      }
      if (b <= 2) return false;
    }
    out->push_back(b);
    zeros = b == 0 ? zeros + 1 : 0;
  }
  return true;
}

inline void Escape(const std::vector<uint8_t>& rbsp, std::vector<uint8_t>* out) {
  int zeros = 0;
  for (uint8_t b : rbsp) {
    if (zeros >= 2 && b <= 3) {
      out->push_back(3);
      zeros = 0;
    }
    out->push_back(b);
    zeros = b == 0 ? zeros + 1 : 0;
  }
  // a NAL never ends in 0x00: an RBSP ending in cabac_zero_word(s) gets the final emulation_prevention_three_byte (7.4.1)
  if (!rbsp.empty() && rbsp.back() == 0) out->push_back(3);
}

// bit index of the rbsp_stop_one_bit (the last 1 bit); false when the RBSP has none
inline bool StopBit(const std::vector<uint8_t>& r, size_t* at) {
  size_t last = r.size();
  while (last > 0 && r[last - 1] == 0) last--;
  if (last == 0) return false;
  const uint8_t lb = r[last - 1];
  int low = 0;
  while (((lb >> low) & 1u) == 0) low++;
  *at = (last - 1) * 8 + static_cast<size_t>(7 - low);
  return true;
}

inline int UeBits(uint32_t v) {
  uint64_t x = uint64_t{v} + 1;
  int len = 0;
  while ((x >> len) > 1) len++;
  return 2 * len + 1;
}

}  // namespace detail

struct SpsInfo {
  bool ok = false;
  uint32_t bit_depth_luma_minus8 = 0;
  uint32_t pic_size_in_mbs = 0;  // PicWidthInMbs * FrameHeightInMbs (first_mb_in_slice must stay below it)
  bool separate_colour_plane = false;
  uint32_t log2_max_frame_num = 0;
  bool frame_mbs_only = true;
  bool allowed = false;  // inside the whitelist of what our encoders emit (SPEC.md "Whitelist")
};
// the fields that decide where the slice header bits lie (and whether the stream is inside the whitelist): a PPS
// bound to one of these and an SPS of the same id that differs in any of them do not belong together
inline bool SameLayout(const SpsInfo& a, const SpsInfo& b) {
  return a.ok && b.ok && a.separate_colour_plane == b.separate_colour_plane &&
         a.log2_max_frame_num == b.log2_max_frame_num && a.frame_mbs_only == b.frame_mbs_only &&
         a.pic_size_in_mbs == b.pic_size_in_mbs && a.bit_depth_luma_minus8 == b.bit_depth_luma_minus8 &&
         a.allowed == b.allowed;
}
struct PpsInfo {
  bool ok = false;
  bool allowed = false;  // redundant_pic_cnt_present_flag 0 (whitelist)
  uint32_t sps_id = 0;
  SpsInfo sps;  // the SPS this PPS was bound to when it arrived (a decoder binds it then; a later replacement of that
                // SPS id with another layout leaves this PPS unusable until it is sent again)
  int64_t pic_init_qp_minus26 = 0;  // checked against its SPS's bit depth when a slice uses the pair (7.4.2.2)
};

class IdrSliceTypeNormalizer {
 public:
  const NormCounters& counters() const { return c_; }
  // Did the last picture given to Process() carry an IDR slice NAL (nal_unit_type 5, forbidden bit clear)? Decided from
  // the encoded picture itself, by the same NAL scan the rewrite uses (commit 2: the key-picture flag follows it).
  bool last_had_idr() const { return last_had_idr_; }
  // Safe to send the last picture as a key picture: an ordinary AVC IDR (nal_ref_idc != 0, a parseable I/SI IDR
  // slice header) with no non-IDR VCL slice and no SVC/MVC/auxiliary NAL in the same access unit.
  bool last_promotable() const { return last_promotable_; }
  // The id the previous picture was sent with (see last_sent in SPEC.md). An encoder re-init keeps the RTP stream, so
  // the wrapper carries it into the fresh normaliser: the next rewrite still avoids it.
  int64_t last_sent_id() const { return last_sent_id_; }
  void carry_last_sent_id(int64_t id) { last_sent_id_ = id; }

  // `in` = one encoded picture, Annex-B. Returns true when `out` holds the rewritten picture; false = send `in` as is.
  // `may_grow` = false for single-NAL-unit packetization (re-escaping can add a byte; then the picture passes through).
  bool Process(const uint8_t* in, size_t n, std::vector<uint8_t>* out, bool may_grow = true) {
    c_.frames++;
    last_had_idr_ = false;
    last_promotable_ = false;
    size_t z = 0;  // leading zero_byte(s) before the first start code are legal
    while (in && z < n && in[z] == 0) z++;
    if (!in || z < 2 || z >= n || in[z] != 1) {
      c_.not_annexb++;
      return false;
    }
    nals_.clear();
    size_t i = 0;
    while (i + 3 <= n) {
      if (in[i] == 0 && in[i + 1] == 0 && in[i + 2] == 1) {
        size_t b = i + 3;
        size_t j = b;
        while (j + 3 <= n && !(in[j] == 0 && in[j + 1] == 0 && in[j + 2] == 1)) j++;
        size_t e = (j + 3 <= n) ? j : n;
        while (e > b && in[e - 1] == 0) e--;
        nals_.push_back({b, e});
        i = (j + 3 <= n) ? j : n;
      } else {
        i++;
      }
    }
    // in decoding order: a parameter set counts only for the slices AFTER it (as for a decoder)
    slices_.clear();
    bool non_idr_vcl = false, broken_idr = false, ext = false;
    for (size_t k = 0; k < nals_.size(); k++) {
      const size_t b = nals_[k].first, e = nals_[k].second;
      if (e <= b) continue;
      const uint8_t h = in[b];
      const int type = h & 0x1f;
      if (type == 14 || type == 15 || type == 19 || type == 20 || type == 21) ext = true;
      if (type >= 1 && type <= 4) non_idr_vcl = true;  // also when its header is broken: it vetoes the key label
      const bool bad_header = (h & 0x80) != 0 || ((type == 7 || type == 8) && ((h >> 5) & 3) == 0);
      if (bad_header) {  // forbidden_zero_bit, or a parameter set with nal_ref_idc 0: unusable, and it spoils its id
        if (type == 7 && e - b >= 5) InvalidateSps(in + b + 1, e - b - 1);
        if (type == 8) InvalidatePps(in + b + 1, e - b - 1);
        if (type == 5) {
          broken_idr = true;
          slices_.emplace_back();  // a placeholder: the picture is an IDR whose id is unknown
          slices_.back().k = k;
        }
        c_.skipped_unparsed++;
        continue;
      }
      if (type == 7) NoteSps(in + b + 1, e - b - 1);
      else if (type == 8) NotePps(in + b + 1, e - b - 1);
      else if (type == 6) NoteSei(in + b + 1, e - b - 1);
      else if (type >= 1 && type <= 4) non_idr_vcl = true;
      else if (type == 5) {
        last_had_idr_ = true;
        slices_.emplace_back();
        Slice& sl = slices_.back();
        sl.k = k;
        sl.state = ((h >> 5) & 3) == 0 ? 2 : ParseIdr(in + b, e - b, &sl);  // an IDR has nal_ref_idc != 0
      }
    }
    if (slices_.empty()) {
      if (non_idr_vcl) last_sent_id_ = -1;  // a non-IDR picture in between: the next IDR is not back-to-back
      return false;
    }
    {
      bool ok = !broken_idr && !ext && !non_idr_vcl;
      bool has_mb0 = false;  // the picture starts somewhere in this access unit (no slice groups: first_mb 0)
      for (const auto& sl : slices_) {
        has_mb0 = has_mb0 || (sl.id_known && sl.first_mb == 0);
        // every IDR slice parsed through idr_pic_id (safe or candidate) and all of them name the same picture
        ok = ok && sl.state != 2 && sl.id_known && sl.idr_pic_id == slices_[0].idr_pic_id &&
             sl.pps_id == slices_[0].pps_id;  // 7.4.3: one picture, one PPS
      }
      last_promotable_ = ok && has_mb0;
    }
    if (broken_idr || ext) {
      for (auto& sl : slices_) {
        sl.state = 2;
        sl.id_known = false;
      }
      if (ext) c_.skipped_ext++;
    }
    return RewritePicture(in, n, out, may_grow);
  }

 private:
  struct Slice {
    size_t k = 0;
    int state = 2;  // 0 = candidate (7 / 9, parsed to idr_pic_id), 1 = already safe (2 / 4), 2 = cannot
    bool id_known = false;  // idr_pic_id parsed (candidates always; safe slices when their SPS/PPS are known)
    uint32_t first_mb = 0, slice_type = 0, pps_id = 0, idr_pic_id = 0;
    size_t after_type = 0, idr_at = 0, idr_end = 0;
    std::vector<uint8_t> rbsp;
  };

  // Parse one IDR slice NAL up to idr_pic_id. 0 = candidate, 1 = already safe, 2 = cannot (counted here).
  int ParseIdr(const uint8_t* nal, size_t n, Slice* s) {
    if (n < 2 || !detail::Unescape(nal + 1, n - 1, &s->rbsp)) {
      c_.skipped_unparsed++;
      return 2;
    }
    detail::BitReader r(s->rbsp.data(), s->rbsp.size());
    s->first_mb = r.Ue();
    s->slice_type = r.Ue();
    s->after_type = r.pos();
    s->pps_id = r.Ue();
    if (!r.ok() || s->pps_id > 255) {
      c_.skipped_unparsed++;
      return 2;
    }
    // an IDR slice is I (2, 7) or SI (4, 9); 7.4.3
    const bool safe = s->slice_type == 2 || s->slice_type == 4;
    if (!safe && s->slice_type != 7 && s->slice_type != 9) {
      c_.skipped_unparsed++;
      return 2;
    }
    const PpsInfo& pp = pps_[s->pps_id];
    // (a layout-changing SPS replacement already made this PPS unusable in NoteSps; checked again here)
    if (!pp.ok || !SameLayout(sps_[pp.sps_id], pp.sps)) {
      if (safe) return 1;  // safe either way; its id stays unknown
      c_.skipped_unknown_pps++;
      return 2;
    }
    const SpsInfo& sp = pp.sps;
    if (s->first_mb >= sp.pic_size_in_mbs) {  // 7.4.3: first_mb_in_slice < PicSizeInMbs
      if (safe) return 1;
      c_.skipped_unparsed++;
      return 2;
    }
    if (pp.pic_init_qp_minus26 < -26 - 6 * static_cast<int64_t>(sp.bit_depth_luma_minus8)) {  // invalid pair
      if (safe) return 1;
      c_.skipped_unknown_pps++;
      return 2;
    }
    if (!sp.frame_mbs_only) {  // field pictures (and their SEI rules): not handled
      if (safe) return 1;
      c_.skipped_fields++;
      return 2;
    }
    if (!sp.allowed || !pp.allowed) {  // outside the whitelist: untouched, its id stays unknown (never promoted)
      if (safe) return 1;
      c_.skipped_outside_whitelist++;
      return 2;
    }
    if (sp.separate_colour_plane) (void)r.Bits(2);                  // colour_plane_id
    const uint32_t frame_num = r.Bits(static_cast<int>(sp.log2_max_frame_num));
    s->idr_at = r.pos();
    s->idr_pic_id = r.Ue();
    s->idr_end = r.pos();
    size_t stop = 0;
    // an IDR has frame_num 0; after idr_pic_id at least dec_ref_pic_marking (2 bits) + slice_qp_delta (1+) follow
    if (!r.ok() || frame_num != 0 || s->idr_pic_id > 65535 || !detail::StopBit(s->rbsp, &stop) ||
        stop < s->idr_end + 3) {
      if (safe) return 1;
      c_.skipped_unparsed++;
      return 2;
    }
    s->id_known = true;
    return safe ? 1 : 0;
  }

  bool RewritePicture(const uint8_t* in, size_t n, std::vector<uint8_t>* out, bool /*may_grow*/) {
    size_t cand = 0, safe = 0;
    for (const auto& sl : slices_) {
      if (sl.state == 0) cand++;
      if (sl.state == 1) safe++;
    }
    const Slice& s0 = slices_[0];
    // the id this picture goes out with if nothing is rewritten (-1 = not known)
    int64_t orig_id = s0.id_known ? s0.idr_pic_id : -1;
    for (const auto& sl : slices_)
      if (!sl.id_known || sl.idr_pic_id != s0.idr_pic_id) orig_id = -1;
    auto pass = [&](uint64_t* counter) {
      if (counter) (*counter)++;
      if (orig_id >= 0 && orig_id == last_sent_id_) c_.id_repeat_passed++;
      last_sent_id_ = orig_id >= 0 ? orig_id : kUnknownIdr;
      return false;
    };
    if (safe == slices_.size()) {
      if (detail::UeBits(s0.first_mb) + detail::UeBits(s0.slice_type) + detail::UeBits(s0.pps_id) > 8) c_.still_unsafe++;
      return pass(&c_.idr_already_safe);
    }
    bool same = cand == slices_.size();
    for (const auto& sl : slices_)
      if (same && (sl.slice_type != s0.slice_type || sl.idr_pic_id != s0.idr_pic_id || sl.pps_id != s0.pps_id)) same = false;
    if (!same) return pass(&c_.skipped_mixed);
    if (sub_seq_sei_) return pass(&c_.skipped_sub_seq_sei);
    // the back-to-back previous IDR went out with an id we could not read: no rewrite can be shown to differ from it
    if (last_sent_id_ == kUnknownIdr) return pass(&c_.skipped_idr_id);
    // the new id: a code exactly `give` bits longer than the old one (so nothing after it moves), and different from
    // the id the previous back-to-back IDR picture was sent with (7.4.3). Two candidates in the longer class.
    const int give = detail::UeBits(s0.slice_type) - detail::UeBits(s0.slice_type - 5);  // 4 (7) or 2 (9)
    const int k = (detail::UeBits(s0.idr_pic_id) - 1) / 2;  // idr_pic_id's class: [2^k - 1, 2^(k+1) - 2]
    const uint64_t base = uint64_t{s0.idr_pic_id} + ((uint64_t{1} << (k + give / 2)) - (uint64_t{1} << k));
    // every slice of the picture: new prefix of the same bit length, then the original from idr_end on. A candidate
    // whose re-escaped NALs would change length is not used (byte-count limits, single-NAL packet budgets); the other
    // candidate is tried before the picture passes through.
    auto build = [&](uint64_t new_id) -> bool {
      repl_.assign(nals_.size(), {});
      for (auto& sl : slices_) {
        std::vector<uint8_t>& w = wbuf_;
        w.clear();
        w.reserve(sl.rbsp.size());
        detail::BitWriter bw(&w);
        bw.Ue(sl.first_mb);
        bw.Ue(sl.slice_type - 5);
        for (size_t p = sl.after_type; p < sl.idr_at; p++) bw.Bits((sl.rbsp[p >> 3] >> (7 - (p & 7))) & 1u, 1);
        bw.Ue(static_cast<uint32_t>(new_id));
        size_t p = sl.idr_end;
        while ((p & 7) != 0) {
          bw.Bits((sl.rbsp[p >> 3] >> (7 - (p & 7))) & 1u, 1);
          p++;
        }
        if (w.size() * 8 != p) return false;  // never: the prefix lengths are equal by construction
        w.insert(w.end(), sl.rbsp.begin() + static_cast<std::ptrdiff_t>(p / 8), sl.rbsp.end());
        auto& o = repl_[sl.k];
        o.reserve(w.size() + w.size() / 64 + 4);
        o.push_back(in[nals_[sl.k].first]);
        detail::Escape(w, &o);
        if (o.size() != nals_[sl.k].second - nals_[sl.k].first) return false;
      }
      return true;
    };
    uint64_t new_id = 0;
    bool found = false, length_changed = false;
    for (uint64_t cnd : {base, base + (uint64_t{1} << k)}) {
      if (cnd <= 65535 && detail::UeBits(static_cast<uint32_t>(cnd)) == detail::UeBits(s0.idr_pic_id) + give &&
          static_cast<int64_t>(cnd) != last_sent_id_) {
        if (build(cnd)) {
          new_id = cnd;
          found = true;
          break;
        }
        length_changed = true;
      }
    }
    if (!found && length_changed && c_.first_growth_id < 0) c_.first_growth_id = s0.idr_pic_id;
    if (!found) return pass(length_changed ? &c_.skipped_growth : &c_.skipped_idr_id);
    if (detail::UeBits(s0.first_mb) + detail::UeBits(s0.slice_type - 5) + detail::UeBits(s0.pps_id) > 8) c_.still_unsafe++;
    out->clear();
    out->reserve(n + 16);
    size_t at = 0;
    for (size_t m = 0; m < nals_.size(); m++) {
      if (repl_[m].empty()) continue;
      out->insert(out->end(), in + at, in + nals_[m].first);
      out->insert(out->end(), repl_[m].begin(), repl_[m].end());
      at = nals_[m].second;
    }
    out->insert(out->end(), in + at, in + n);
    last_sent_id_ = static_cast<int64_t>(new_id);
    c_.idr_rewritten++;
    return true;
  }

  // the first ue(v) of a parameter set read from the raw payload (no escape can occur in its first 3 bytes' worth)
  static int64_t LeadingId(const uint8_t* p, size_t n) {
    detail::BitReader r(p, n < 4 ? n : 4);
    const uint32_t v = r.Ue();
    return r.ok() ? v : -1;
  }

  void InvalidatePps(const uint8_t* p, size_t n) {
    const int64_t id = LeadingId(p, n);
    if (id >= 0 && id <= 255) pps_[id] = PpsInfo{};
  }
  void InvalidateSps(const uint8_t* p, size_t n) {
    const int64_t id = LeadingId(p + 3, n - 3);
    if (id >= 0 && id <= 31) sps_[id] = SpsInfo{};
  }

  // A PPS replaces its id only when it parses completely (to its stop bit, every value in range); a broken one makes
  // the id unusable.
  void NotePps(const uint8_t* p, size_t n) {
    const int64_t raw_id = LeadingId(p, n);
    if (raw_id >= 0 && raw_id <= 255) pps_[raw_id] = PpsInfo{};
    if (!detail::Unescape(p, n, &rbsp_)) {
      c_.skipped_unparsed++;
      return;
    }
    detail::BitReader r(rbsp_.data(), rbsp_.size());
    const uint32_t pps_id = r.Ue();
    if (!r.ok() || pps_id > 255) {
      c_.skipped_unparsed++;
      return;
    }
    pps_[pps_id] = PpsInfo{};
    size_t stop = 0;
    if (!detail::StopBit(rbsp_, &stop)) {
      c_.skipped_unparsed++;
      return;
    }
    const uint32_t sps_id = r.Ue();
    (void)r.Bit();                    // entropy_coding_mode_flag
    (void)r.Bit();                    // bottom_field_pic_order_in_frame_present_flag
    if (r.Ue() != 0) return;          // num_slice_groups_minus1: FMO is not handled (id stays unusable)
    const uint32_t l0 = r.Ue(), l1 = r.Ue();  // num_ref_idx_l0/l1_default_active_minus1: 0..31
    (void)r.Bit();                    // weighted_pred_flag
    const uint32_t bipred = r.Bits(2);  // weighted_bipred_idc: 0..2
    const int64_t qp = r.Se(), qs = r.Se(), cqp = r.Se();  // -26..25 (wider for high bit depth: -(26+6*6)..25), -12..12
    (void)r.Bits(2);                  // deblocking_filter_control_present, constrained_intra_pred
    const bool redundant = r.Bit() != 0;  // redundant_pic_cnt_present_flag (whitelist: 0)
    bool ok = l0 <= 31 && l1 <= 31 && bipred <= 2 && qp >= -62 && qp <= 25 && qs >= -26 && qs <= 25 && cqp >= -12 &&
              cqp <= 12;
    if (r.ok() && r.pos() < stop) {   // more_rbsp_data(): the High-profile extension
      (void)r.Bit();                  // transform_8x8_mode_flag
      if (r.Bit()) return;            // pic_scaling_matrix_present_flag: not handled (id stays unusable)
      const int64_t c2 = r.Se();      // second_chroma_qp_index_offset
      ok = ok && c2 >= -12 && c2 <= 12;
    }
    if (!ok || !r.ok() || r.pos() != stop || sps_id > 31) {
      c_.skipped_unparsed++;
      return;
    }
    // a decoder resolves the PPS against its SPS when it receives it: a PPS naming an SPS not (validly) seen yet is
    // discarded there, so it stays unusable here too until it comes again after its SPS
    if (!sps_[sps_id].ok) {
      c_.skipped_unknown_pps++;
      return;
    }
    pps_[pps_id].sps_id = sps_id;
    pps_[pps_id].sps = sps_[sps_id];
    pps_[pps_id].pic_init_qp_minus26 = qp;
    pps_[pps_id].allowed = !redundant;
    pps_[pps_id].ok = true;
  }

  // An SPS replaces its id only when the fields up to frame_mbs_only_flag parse and end before its stop bit.
  void NoteSps(const uint8_t* p, size_t n) {
    parsed_sps_id_ = -1;
    const int64_t raw_id = n >= 4 ? LeadingId(p + 3, n - 3) : -1;
    NoteSpsParse(p, n);
    // a PPS stays bound to the SPS it arrived with: once its SPS id holds another layout (or nothing usable), the PPS
    // is unusable until it is sent again, even if the old layout comes back later (a decoder drops it on replacement)
    for (const int64_t id : {raw_id, parsed_sps_id_}) {
      if (id < 0 || id > 31) continue;
      for (auto& pp : pps_) {
        if (pp.ok && pp.sps_id == static_cast<uint32_t>(id) && !SameLayout(sps_[id], pp.sps)) pp = PpsInfo{};
      }
    }
  }
  void NoteSpsParse(const uint8_t* p, size_t n) {
    if (n >= 4) {  // sps_id from the raw bytes (after profile, constraints, level), before anything can fail
      const int64_t raw_id = LeadingId(p + 3, n - 3);
      if (raw_id >= 0 && raw_id <= 31) sps_[raw_id] = SpsInfo{};
    }
    if (!detail::Unescape(p, n, &rbsp_)) {
      c_.skipped_unparsed++;
      return;
    }
    detail::BitReader r(rbsp_.data(), rbsp_.size());
    const uint32_t profile_idc = r.Bits(8);
    const uint32_t constraints = r.Bits(8);  // constraint_set0..5 flags + reserved_zero_2bits
    (void)r.Bits(8);  // level_idc
    const uint32_t sps_id = r.Ue();
    if (!r.ok() || sps_id > 31) {
      c_.skipped_unparsed++;
      return;
    }
    sps_[sps_id] = SpsInfo{};
    parsed_sps_id_ = sps_id;
    SpsInfo si;
    // whitelist inputs (defaults = the values the syntax implies when the fields are absent)
    uint32_t chroma = 1, depth_chroma = 0;
    bool bypass = false, scaling = false;
    switch (profile_idc) {
      case 100: case 110: case 122: case 244: case 44: case 83: case 86: case 118: case 128: case 138: case 139:
      case 134: case 135: {
        const uint32_t chroma_format_idc = r.Ue();
        chroma = chroma_format_idc;
        if (chroma_format_idc > 3) {
          c_.skipped_unparsed++;
          return;
        }
        if (chroma_format_idc == 3) si.separate_colour_plane = r.Bit() != 0;
        si.bit_depth_luma_minus8 = r.Ue();
        depth_chroma = r.Ue();
        if (si.bit_depth_luma_minus8 > 6 || depth_chroma > 6) {  // bit_depth_luma_minus8, bit_depth_chroma_minus8: 0..6
          c_.skipped_unparsed++;
          return;
        }
        bypass = r.Bit() != 0;  // qpprime_y_zero_transform_bypass_flag
        scaling = r.Bit() != 0;
        if (scaling) {  // seq_scaling_matrix_present_flag
          const int lists = chroma_format_idc != 3 ? 8 : 12;
          for (int i = 0; i < lists && r.ok(); i++) {
            if (!r.Bit()) continue;
            const int size = i < 6 ? 16 : 64;
            int last = 8, next = 8;
            for (int j = 0; j < size && r.ok(); j++) {
              if (next != 0) {
                const int64_t delta_scale = r.Se();
                if (delta_scale < -128 || delta_scale > 127) {
                  c_.skipped_unparsed++;
                  return;
                }
                next = static_cast<int>((last + delta_scale + 256) % 256);
              }
              last = next == 0 ? last : next;
            }
          }
        }
        break;
      }
      default:
        break;
    }
    const uint32_t l2fn = r.Ue();  // log2_max_frame_num_minus4: 0..12
    const uint32_t poc_type = r.Ue();
    if (!r.ok() || l2fn > 12 || poc_type > 2) {
      c_.skipped_unparsed++;
      return;
    }
    si.log2_max_frame_num = l2fn + 4;
    if (poc_type == 0) {
      if (r.Ue() > 12) {  // log2_max_pic_order_cnt_lsb_minus4: 0..12
        c_.skipped_unparsed++;
        return;
      }
    } else if (poc_type == 1) {
      (void)r.Bit();  // delta_pic_order_always_zero_flag
      (void)r.Se();   // offset_for_non_ref_pic
      (void)r.Se();   // offset_for_top_to_bottom_field
      const uint32_t cycle = r.Ue();
      if (cycle > 255) {
        c_.skipped_unparsed++;
        return;
      }
      for (uint32_t i = 0; i < cycle && r.ok(); i++) (void)r.Se();
    }
    const uint32_t max_num_ref_frames = r.Ue();  // 0..16 (A.3.1: MaxDpbFrames <= 16)
    (void)r.Bit();  // gaps_in_frame_num_value_allowed_flag
    const uint32_t w_mbs = r.Ue() + 1;  // pic_width_in_mbs_minus1
    const uint32_t h_map = r.Ue() + 1;  // pic_height_in_map_units_minus1
    si.frame_mbs_only = r.Bit() != 0;
    if (!r.ok() || max_num_ref_frames > 16 || w_mbs > 1024 || h_map > 1024) {  // 16k x 16k pixels: beyond every level
      c_.skipped_unparsed++;
      return;
    }
    si.pic_size_in_mbs = w_mbs * h_map * (si.frame_mbs_only ? 1u : 2u);
    if (!si.frame_mbs_only) (void)r.Bit();  // mb_adaptive_frame_field_flag
    (void)r.Bit();                          // direct_8x8_inference_flag
    if (r.Bit()) {                          // frame_cropping_flag
      for (int i = 0; i < 4; i++) (void)r.Ue();
    }
    const bool vui = r.Bit() != 0;          // vui_parameters_present_flag
    int64_t dec_buf = -1;                   // max_dec_frame_buffering if the VUI carries bitstream_restriction
    if (vui && !SkipVui(&r, &dec_buf)) {
      c_.skipped_unparsed++;
      return;
    }
    size_t stop = 0;
    // the whole SPS (VUI included, E.1.1) must end exactly at its stop bit
    if (!r.ok() || !detail::StopBit(rbsp_, &stop) || r.pos() != stop) {
      c_.skipped_unparsed++;
      return;
    }
    si.ok = true;
    // the whitelist (SPEC.md): what AMD AMF, Mesa VA-API (GStreamer and our wrapper), NVENC, OpenH264 and x264 emit
    // profile 66 or 100 with any constraint_set flags: the flags change no syntax (a driver that writes its own SPS
    // may set others than our writer's 0xc0)
    (void)constraints;
    const bool profile_ok = profile_idc == 66 || profile_idc == 100;
    si.allowed = profile_ok && chroma == 1 && si.bit_depth_luma_minus8 == 0 && depth_chroma == 0 && !bypass &&
                 !scaling && si.frame_mbs_only && (poc_type == 0 || poc_type == 2) &&
                 (dec_buf < 0 || max_num_ref_frames <= dec_buf);
    sps_[sps_id] = si;
  }

  // E.1.2 hrd_parameters
  static bool SkipHrd(detail::BitReader* r) {
    const uint32_t cpb_cnt = r->Ue() + 1;
    if (!r->ok() || cpb_cnt > 32) return false;
    (void)r->Bits(4);  // bit_rate_scale
    (void)r->Bits(4);  // cpb_size_scale
    for (uint32_t i = 0; i < cpb_cnt && r->ok(); i++) {
      (void)r->Ue();   // bit_rate_value_minus1
      (void)r->Ue();   // cpb_size_value_minus1
      (void)r->Bit();  // cbr_flag
    }
    (void)r->Bits(5);  // initial_cpb_removal_delay_length_minus1
    (void)r->Bits(5);  // cpb_removal_delay_length_minus1
    (void)r->Bits(5);  // dpb_output_delay_length_minus1
    (void)r->Bits(5);  // time_offset_length
    return r->ok();
  }
  // E.1.1 vui_parameters
  static bool SkipVui(detail::BitReader* r, int64_t* dec_buf_out) {
    if (r->Bit()) {                       // aspect_ratio_info_present_flag
      if (r->Bits(8) == 255) {            // aspect_ratio_idc == Extended_SAR
        (void)r->Bits(16);
        (void)r->Bits(16);
      }
    }
    if (r->Bit()) (void)r->Bit();         // overscan_info_present_flag -> overscan_appropriate_flag
    if (r->Bit()) {                       // video_signal_type_present_flag
      (void)r->Bits(3);                   // video_format
      (void)r->Bit();                     // video_full_range_flag
      if (r->Bit()) (void)r->Bits(24);    // colour_description_present_flag -> primaries, transfer, matrix
    }
    if (r->Bit()) {                       // chroma_loc_info_present_flag
      (void)r->Ue();
      (void)r->Ue();
    }
    if (r->Bit()) {                       // timing_info_present_flag
      (void)r->Bits(16);
      (void)r->Bits(16);                  // num_units_in_tick (32)
      (void)r->Bits(16);
      (void)r->Bits(16);                  // time_scale (32)
      (void)r->Bit();                     // fixed_frame_rate_flag
    }
    const bool nal_hrd = r->Bit() != 0;
    if (nal_hrd && !SkipHrd(r)) return false;
    const bool vcl_hrd = r->Bit() != 0;
    if (vcl_hrd && !SkipHrd(r)) return false;
    if (nal_hrd || vcl_hrd) (void)r->Bit();  // low_delay_hrd_flag
    (void)r->Bit();                       // pic_struct_present_flag
    if (r->Bit()) {                       // bitstream_restriction_flag (E.2.1 value ranges)
      (void)r->Bit();                     // motion_vectors_over_pic_boundaries_flag
      const uint32_t bytes_denom = r->Ue(), bits_denom = r->Ue();  // 0..16 each
      const uint32_t mv_h = r->Ue(), mv_v = r->Ue();               // log2_max_mv_length_*: 0..15 (16 tolerated)
      const uint32_t reorder = r->Ue(), dec_buf = r->Ue();         // max_num_reorder_frames <= max_dec_frame_buffering <= 16
      // (log2_max_mv_length_* = 16 is written by real encoders, AMD AMF among them, and accepted by decoders: kept)
      if (bytes_denom > 16 || bits_denom > 16 || mv_h > 16 || mv_v > 16 || dec_buf > 16 || reorder > dec_buf) {
        return false;
      }
      *dec_buf_out = dec_buf;
    }
    return r->ok();
  }

  // Any sub-sequence information SEI (payloadType 10, Annex D.2.12: sub_seq_id ties to idr_pic_id) turns the
  // rewrite off for this stream.
  void NoteSei(const uint8_t* p, size_t n) {
    if (!detail::Unescape(p, n, &rbsp_)) return;
    size_t end = rbsp_.size();
    while (end > 0 && rbsp_[end - 1] == 0) end--;
    if (end > 0) end--;  // the rbsp_trailing_bits byte
    size_t i = 0;
    while (i < end) {
      uint64_t type = 0, size = 0;
      while (i < end && rbsp_[i] == 0xFF) type += 255, i++;
      if (i >= end) return;
      type += rbsp_[i++];
      while (i < end && rbsp_[i] == 0xFF) size += 255, i++;
      if (i >= end) return;
      size += rbsp_[i++];
      // sub-sequence information (D.2.12: sub_seq_id ties to idr_pic_id), film grain characteristics (decoders seed
      // the grain from idr_pic_id), or nonsense: the rewrite is off for this stream
      if (type == 10 || type == 19 || type > 0xFFFF) sub_seq_sei_ = true;
      if (size > end - i) return;
      i += size;
    }
  }

  NormCounters c_;
  bool last_had_idr_ = false;
  bool last_promotable_ = false;
  PpsInfo pps_[256];
  SpsInfo sps_[32];
  bool sub_seq_sei_ = false;
  static constexpr int64_t kUnknownIdr = -2;
  // idr_pic_id as sent by the previous picture if that was an IDR; -1 = the previous picture was not an IDR (or none);
  // kUnknownIdr = it was an IDR whose id could not be read
  int64_t last_sent_id_ = -1;
  int64_t parsed_sps_id_ = -1;
  std::vector<std::pair<size_t, size_t>> nals_;
  std::vector<Slice> slices_;
  std::vector<std::vector<uint8_t>> repl_;
  std::vector<uint8_t> rbsp_, wbuf_;
};

// The VA-API wrapper's idr_pic_id rule (vaapi_h264_encoder_wrapper.cpp render_slice; kept here so
// tools/h264norm tests the exact rule): the first IDR of an encoder object gets 0, every later one the other of 0 / 1
// (the wrapper carries the phase across a re-init). Consecutive IDR pictures then always differ (7.4.3), and for 0 and
// 1 one remap candidate is rewritable for every header shape the rewrite accepts with pps_id 0..2 (pps_id 3+ ends past
// the clear byte at any slice type, so no rewrite helps there) (tools/h264norm/h264norm_walk --gate;
// larger ids can need an emulation-prevention byte that the original did not need).
inline uint32_t VaNextIdrPicId(bool idr_seen, uint32_t prev) { return idr_seen ? ((prev & 1u) ^ 1u) : 0u; }

}  // namespace tinhat_h264
