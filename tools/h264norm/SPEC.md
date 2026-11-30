# H.264 IDR slice-type normaliser: the exact rule (for a port, e.g. the web E2EE worker)

Reference implementation: `vendor/webrtc-sys/src/tinhat_h264_norm.h`. Vectors: `vectors.json` (run any port through
`vectors.py`-style: one normaliser per case, pictures in order, output = rewritten bytes or "unchanged").

Input: one encoded picture, Annex-B. Output: the same bytes, or a rewritten copy. Never drop, never fail.

1. **Framing.** Leading 0x00 bytes allowed, then `00 00 01`; else unchanged. NAL ranges: after each `00 00 01` up to
   the next `00 00 01`, with trailing 0x00 bytes excluded from the NAL (they stay in the output where they were).
   `type = byte0 & 0x1f`; `forbidden_zero_bit` (0x80) set, or an SPS/PPS with nal_ref_idc 0 -> that NAL is unusable
   and an SPS/PPS also makes its id unusable; an IDR with it: picture unchanged, its id unknown. A picture with any
   NAL of type 14, 15, 19, 20 or 21 (SVC / MVC / auxiliary): unchanged, id unknown.
   NALs are handled IN ORDER: a parameter set counts only for slices after it.
2. **Readers.** ue(v): at most 31 leading zeros, value <= 2^32 - 2; se(v) from ue(k): k odd -> (k+1)/2, even -> -k/2.
   **RBSP:** unescape the NAL payload (after byte 0): drop each `03` that follows two `00`. If a dropped `03` is
   followed by a byte > 3, or two `00` are followed by 00/01/02: malformed -> that NAL is unusable.
   Stop bit = the last 1 bit of the RBSP.
3. **State per stream** (reset when the encoder is (re)initialised, except last_sent: the RTP stream goes on, so the
   fresh state keeps the id the previous picture was sent with):
   - **PPS (type 8):** take pps_id from the raw payload first (ue of the first bytes) and mark it unusable; then
     unescape and parse: pps_id ue (> 255 -> ignore), sps_id ue (<= 31), entropy u1, bottom_field_pic_order u1,
     num_slice_groups_minus1 ue (!= 0 -> stays unusable), num_ref_idx_l0/l1 ue ue (each <= 31), weighted_pred u1,
     weighted_bipred u2 (<= 2), pic_init_qp se (-62..25), pic_init_qs se (-26..25), chroma_qp_offset se (-12..12),
     deblocking u1, constrained_intra u1, redundant_pic_cnt_present u1 (whitelist: 0); if the reader is still before the stop bit: transform_8x8 u1, pic_scaling_matrix_present u1 (1 -> stays
     unusable), second_chroma_qp se (-12..12). Usable only if the parse ends EXACTLY at the stop bit
     AND its sps_id names an SPS that is usable at that moment (a decoder resolves the pair on receipt; a PPS that
     arrives before its SPS stays unusable until it is sent again after it). The PPS keeps the SPS it was bound to
     at arrival; if that SPS id is later replaced by one with another layout (separate_colour_plane,
     log2_max_frame_num, frame_mbs_only, PicSizeInMbs, bit_depth_luma_minus8 or the whitelist verdict differ) or an
     unusable one, the PPS becomes unusable AT THAT MOMENT and stays so until it is sent again (even if the old
     layout comes back). When a slice uses the pair:
     pic_init_qp_minus26 < -26 - 6 * bit_depth_luma_minus8 of that SPS -> the slice is unusable.
   - **SPS (type 7):** take sps_id from the raw payload (after its first 3 bytes) and mark it unusable; then parse:
     profile_idc u8, u8, u8, sps_id ue (> 31 -> ignore); for profile_idc in {100,110,122,244,44,83,86,118,128,138,139,
     134,135}: chroma_format_idc ue (> 3 -> stays unusable; 3 -> separate_colour_plane u1), bit_depth_luma_minus8 ue
     (<= 6), bit_depth_chroma_minus8 ue (<= 6), u1,
     seq_scaling_matrix_present u1 -> for i < (chroma != 3 ? 8 : 12): present u1 -> list of 16 (i < 6) or 64 entries,
     starting `last = next = 8`: `if next != 0: d = se (must be -128..127); next = (last + d + 256) % 256`;
     `last = next == 0 ? last : next`. Then log2_max_frame_num_minus4 ue (<= 12), poc_type ue (<= 2); poc_type 0:
     log2_max_poc_lsb_minus4 ue (<= 12); poc_type 1: u1, se, se, n = ue (<= 255), n x se. Then max_num_ref_frames ue
     (<= 16), u1, pic_width_in_mbs_minus1 ue, pic_height_in_map_units_minus1 ue (each + 1 <= 1024),
     frame_mbs_only u1, [mb_adaptive u1 if !frame_mbs_only], direct_8x8 u1, frame_cropping u1 (1 -> 4 x ue),
     vui_present u1 (1 -> vui_parameters per E.1.1 incl. hrd_parameters E.1.2; cpb_cnt <= 32; bitstream_restriction
     values: max_bytes_per_pic_denom, max_bits_per_mb_denom <= 16, log2_max_mv_length_* <= 16 (E.2.1 says 0..15 for
     AVC; 16 is kept because AMD AMF writes it and every decoder we have accepts it),
     max_num_reorder_frames <= max_dec_frame_buffering <= 16). Usable only if the whole SPS ends
     EXACTLY at its stop bit. Keep bit_depth_luma_minus8 (0 if absent) and PicSizeInMbs = width_mbs x height_map_units
     x (frame_mbs_only ? 1 : 2).
   - **SEI (type 6):** walk payloads up to (not including) the RBSP's last non-zero byte (the trailing bits):
     payloadType = sum of 0xFF bytes + the next byte (64-bit), payloadSize likewise; a type field that runs out of
     bytes ends the walk; payloadType 10 (sub-sequence info), 19 (film grain: decoders seed it from idr_pic_id) or
     > 0xFFFF -> the rewrite is OFF for the stream from then on (checked once the size field is read; a size that
     does not fit ends the walk).
   - **last_sent:** the idr_pic_id the previous picture was SENT with if that picture was an IDR whose id is known
     (rewritten: the new id; passed through or already safe: its own id if all its slices parse that far and agree);
     UNKNOWN-IDR if the previous picture was an IDR whose id could not be read; NONE after any picture with a non-IDR
     slice (types 1..4) and no IDR slice.
4. **Per IDR picture** (has type-5 NALs). Each type-5 NAL: nal_ref_idc == 0 -> unusable. Parse first_mb ue,
   slice_type ue (bit position after it: `A`), pps_id ue (<= 255). slice_type 2 or 4 = safe, 7 or 9 = candidate,
   else unusable. PPS[pps_id] and its SPS must be usable (a safe slice without them: still safe, id unknown); an SPS
   with frame_mbs_only 0 -> unusable (fields not handled); first_mb >= PicSizeInMbs -> unusable. Then
   [colour_plane_id u2 if separate_colour_plane],
   frame_num u(log2_max_frame_num) (must be 0), idr_pic_id ue (positions `I0`..`I1`, value <= 65535); the stop bit
   must be at least 3 bits after `I1`. Otherwise unusable (a safe slice: safe, id unknown).
   - all slices safe -> unchanged.
   - unless ALL slices are candidates with the same slice_type, the same pps_id AND the same idr_pic_id -> unchanged.
   - SEI-off stream -> unchanged. last_sent == UNKNOWN-IDR -> unchanged.
   - `give = bits(ue(st)) - bits(ue(st-5))` (7: 4, 9: 2); `k = (bits(ue(id)) - 1) / 2`;
     `base = id + 2^(k + give/2) - 2^k`; candidates `base`, `base + 2^k`; take the first that is <= 65535, whose
     code is exactly `give` bits longer than the old one, that differs from last_sent, and with which every rewritten
     NAL keeps its escaped length (next bullet); none -> unchanged.
   - each slice: new bits = ue(first_mb) ue(st-5) bits[A, I0) ue(new_id), then the ORIGINAL bits from I1 on (the
     prefix has exactly I1 bits: nothing after it moves). Re-escape (insert `03` before any byte <= 3 that follows
     two `00`; if the RBSP ends in `00`, append `03`). NAL = original byte 0 + escaped payload. A candidate with
     which any rewritten NAL's escaped length differs from the original's is not used (keeps byte-count limits and
     packet budgets); the other candidate is tried.
   - output = input with each rewritten NAL's range replaced; last_sent = new_id.
   - "unchanged" always also updates last_sent as in 3.
   `bits(ue(v)) = 2 * floor(log2(v + 1)) + 1`.
Why it is safe: slice_type 2 means the same picture as 7 (7 only adds "all slices are I"); idr_pic_id only tells two
back-to-back IDR pictures apart (7.4.3): one picture keeps one id, and a rewritten id never equals the id the
back-to-back previous IDR was sent with. Residual: a PASSED-THROUGH IDR can carry the id the previous, rewritten
one was sent with (e.g. type-7 id 0 sent as 3, then back to back an IDR with id 3 that passes through: type 2, or
type 7 with an unsupported PPS); or, with one shape and one PPS, when every eligible candidate would change an
escaped NAL length (review r8 reproduced it: two type-7 slices, 16-bit frame_num, ids 7 then 31). Counted
as id_repeat_passed when the passed-through id could be read. It needs back-to-back IDR access units with no picture
between them. Our encoders: AMF type 7, id 0 (rewritten to 3, then 4 back to back); Mesa via our VA wrapper: type 7,
ids alternating 0/1 (recorded Mesa streams show it writes the wrapper's id); NVENC/OpenH264: type 2, never
rewritten. The coded pictures are unchanged: the rewritten stream decodes to the same pixels (gate: ffmpeg framemd5
on real streams), except for the film-grain case in the notes below.

## idr_pic_id reach: which ids the rewrite can take (12.2.4 id-boundary fix)
The rewrite moves idr_pic_id to a code exactly `give` bits longer and keeps every NAL's escaped length (review r3/r4:
packet budget in single-NAL mode, VCL byte-count limits). The bit budget is never the limit for ids < 16383 (16383 has
one candidate, 65535; larger ids have none). The escaped length is the limit: an IDR has frame_num 0, so
log2_max_frame_num zero bits run straight into the new code's leading zeros, and once that run covers two whole bytes
followed by a byte <= 3 the rewrite needs an emulation-prevention byte that the original did not need.
- Our VA wrapper's SPS (67 42 c0 29 8d 95 81 40 5f f2 a0: log2_max_frame_num 16): after the rewrite the run starts at
  bit 5 and has 16 + k + 2 zeros (k = the old id's class, ue length 2k + 1). From k = 7 (ids >= 127) it covers bits
  8..29: bytes 00 00 0x02/0x03 -> one more byte -> passed through ("length"). Every choice inside the longer class has
  the same leading zeros, so no other id helps there. Not every larger id fails: once the ORIGINAL also needs
  escapes (e.g. 8191 -> 32767 on this shape) lengths can match again; `h264norm_walk --doc` lists the exact ranges
  per shape. In a 26-minute test call, ids 127..255 of the old 0..255 counter (129 key pictures of 356) went out unrewritten.
- **Fix (commit 1): the VA wrapper alternates idr_pic_id 0, 1, 0, 1** (`VaNextIdrPicId` in tinhat_h264_norm.h; x264
  does the same). 7.4.3 only asks that consecutive IDR pictures differ; every PRODUCED IDR toggles, a forced one too;
  a failed IDR encode does not advance it, and the phase survives an encoder re-init. AMD AMF
  writes 0 always (Windows, unshipped); NVENC and OpenH264 write slice_type 2 (never rewritten).
- **Gate (`h264norm_walk --gate`): for raw ids 0 and 1, ONE remap candidate keeps the escaped length (ALWAYS: for
  every possible remainder of the slice) for every first_mb_in_slice 0..1048575, slice_type 7 and 9, pps_id 0..2
  (3+ cannot be made safe by any rewrite), log2_max_frame_num 4..16, and every suffix grammar**: candidate 2
  (4 for raw 0, 9 for raw 1; type 9: 2 and 5); candidate 1 (3 / 7) does not always. The code tries 1 then 2 for the
  whole access unit, so every picture gets one id for all its slices (pic_order_cnt_type 2, or 0 with a 4..16-bit lsb of any
  value, with or without delta_pic_order_cnt_bottom; dec_ref_pic_marking any; slice_qp_delta / slice_qs_delta;
  deblocking fields absent / idc 1 / idc 0-2 + offsets; CAVLC data or CABAC alignment + data; the NAL may end at any
  byte). 8,617,752 combinations. Plant: `--gate 127,128` FAILS. `--altseq` runs the wrapper's rule with back-to-back
  requested IDRs, encoder re-inits and failed encodes (plants: old counter, phase reset on re-init, id advancing on a
  failed encode: all FAIL).
- `--doc` lists, per shape, the ids that are ALWAYS / DEPENDS / NEVER rewritable (the fallback's reach for an encoder
  that counts its own ids up); `--check` and `--real` compare the model with the REAL normaliser on synthetic and real
  pictures (decision and output bytes; start-code re-scan gives the same NAL list; length equal).
- A picture that cannot be rewritten goes out unchanged (never dropped), counted as "length", and the first one per
  stream logs `[h264-norm] stream N: a key picture (idr_pic_id X) whose escaped NAL length would change passed through
  unchanged …` once.

## Whitelist (review r9; both the rewrite and the key-picture promotion)
Both act only on IDR slices whose SPS and PPS are inside this list; anything else goes out untouched, is never
promoted, and is counted (`skipped_outside_whitelist`, logged once per encoder). The list is what every real stream we
have shares (67 files: AMD AMF old and new shape, Mesa VA-API via GStreamer vah264enc and via our wrapper, NVENC on
two Linux PCs, OpenH264 on a lab server, x264 Baseline and High test streams), and nothing more:
- profile_idc 66 or 100, any constraint_set flags (seen: 66 with 0x40 AMF, 0xc0 NVENC Linux / OpenH264 / x264 / our VA
  wrapper; 100 with 0x00 VA via GStreamer / NVENC on a Linux PC / x264 High). The flags change no syntax, and a VA
  driver that writes its own SPS may set other flags than our writer. Other profiles change which SPS fields exist
  and which tools a decoder enables; no encoder of ours writes them (Main 77 included: none seen; follow-up: consider
  77 for the next regular release).
- chroma_format_idc 1 (4:2:0): 0, 2, 3 change the macroblock layout and (3) add colour_plane_id to the slice header.
- bit_depth_luma = bit_depth_chroma = 8: other depths change QP ranges, and decoders disagree on mixed depths (r9).
- qpprime_y_zero_transform_bypass 0: lossless macroblocks; not used by any encoder of ours.
- seq_scaling_matrix_present 0 (the PPS scaling matrix already makes a PPS unusable): no encoder of ours sends them.
- frame_mbs_only 1: already enforced before the whitelist (field streams pass through, counted as fields).
- pic_order_cnt_type 0 or 2: type 1 is the rarely used cycle form; nobody of ours writes it.
- if the VUI has bitstream_restriction: max_num_ref_frames <= max_dec_frame_buffering (Chromium rejects the SPS
  otherwise).
- PPS: num_slice_groups 1 (already enforced: FMO makes the PPS unusable) and redundant_pic_cnt_present 0 (redundant
  slices would let one access unit carry two codings of a picture).
Proof: all 67 streams give byte-identical output, identical counters and identical promotion before and after the
whitelist (cmp-r10.sh, promo-r10.sh); `vectors.json` holds one case just outside each edge (must pass through) and
one inside each new edge (must still be rewritten).

## Commit 2: the key-picture flag (12.2.4)
For every picture the wrapper hands on: if it is an ordinary AVC IDR picture (a type-5 NAL with nal_ref_idc != 0;
every IDR slice parsed through idr_pic_id (its SPS/PPS usable and inside the whitelist) and all with the same
idr_pic_id and the same pps_id; one of them with first_mb 0 (the picture starts in this access unit); no non-IDR slice
(even one with a broken header), no SVC/MVC/auxiliary NAL in the access unit; the same
scan as above, whatever the rewrite decided) and neither the encoded image nor the codec info carries a temporal-layer
index > 0 and the codec info has no explicit reference buffers, it goes out as a key picture (`_frameType = key`; the H.264 codec info's idr_frame set
too when the wrapper corrects it). Pictures without a type-5 NAL keep the encoder's flag. Only the frame type triggers
a correction. Reason: an encoder that flags its own periodic IDRs as delta frames (our VA-API wrapper before 12.2.4)
makes libwebrtc's sender describe an IDR as a frame that depends on the previous one; receivers stall until a
requested key picture.

## Notes for ports and test plans
- Residual of the id rule: a passed-through IDR can carry the id its back-to-back predecessor was sent with when
  that predecessor was rewritten (e.g. a type-7 id 0 sent as 3, then a type-7 id 3 passed through because its access
  unit brings film-grain SEI). Film-grain SEI that first appears AFTER a rewritten IDR changes the grain seed of a
  decoder that applies film grain (the coded picture's pixels are unchanged). None of our encoders emits film-grain
  or sub-sequence SEI.
- Test switches: TINHAT_TEST_H264_NORM=0 turns the whole hook off (rewrite AND the hook's key-label correction); the
  VA wrapper's own key label stays on. TINHAT_TEST_H264_KEYFLAG=0 turns both key-label parts off. To isolate the
  rewrite on VA hardware use NORM=0 with KEYFLAG on; for 12.2.3 behaviour use both.
