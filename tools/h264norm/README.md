# tools/h264norm — the H.264 key picture normaliser's gate (12.2.4)

Why: `vendor/webrtc-sys/src/tinhat_h264_norm.h` (top comment). In short: under media E2EE only the NAL header + one
byte of the slice header are in the clear; every receiver reads the IDR's pps_id from that clear part, and a
slice_type of 5..9 (AMD AMF, "all slices of this picture have this type") pushes pps_id into the first encrypted bit,
so receivers drop about half of all key pictures. The normaliser rewrites IDR slices 5..9 -> 0..4 before the cryptor
and remaps idr_pic_id so the slice header keeps its exact bit length (nothing after it moves).

- `h264norm_tool.cpp`: runs the normaliser per access unit over an Annex-B file (`IN OUT`), prints counters + cost per
  IDR; `--fuzz N IN` mutates access units (build it with `-fsanitize=address,undefined`).
  `g++ -std=c++17 -O2 -I../../vendor/webrtc-sys/src -o h264norm_tool h264norm_tool.cpp`
- `check.sh DIR`: for every `.h264` in DIR: normalise, ffmpeg `framemd5` before = after (bit-exact pictures), no IDR
  slice left at 5..9, P slices untouched, cost; then the receiver model on one file (after: 0 %; PLANT = the original
  stream = normaliser off: about 50 % rejected — the gate must FAIL there), then the fuzz run.
- `slicebits.py FILE...`: slice_type / pps_id / the bit where pps_id ends, per NAL type.
- `sim.py FILE [EXTRA]`: the receiver model: each IDR (and 50 P) through the sender cryptor's shape (clear = first slice
  NAL payload_start + 2, AES-GCM over the rest, ciphertext ‖ IV ‖ trailer RBSP-escaped) and the receiver's
  ParseSliceHeader + SpsPpsTracker decision; `TRIALS` (default 2000). EXTRA = more clear bytes (a plant of the model).
  Needs python3-cryptography.
Real inputs (recorded sample streams, not in the repository: 11 MB+): AMD AMF streams from an AMD laptop on Windows
(CAVLC, slice_type 7) and streams from a Linux handheld with AMD graphics (Mesa radeonsi VA-API High = CABAC, slice_type 7;
NVENC constrained baseline, slice_type 2 = the no-op case). The Rust unit tests in crates/streamer/src/lk_publish.rs
(h264_norm_tests) carry header-sized vectors cut from them.
- `h264norm_walk.cpp` (12.2.4 id-boundary fix): the EXHAUSTIVE walk over idr_pic_id (SPEC.md "idr_pic_id reach").
  `--gate` (ids 0/1 = the VA wrapper's alternation, every shape and suffix: must be ALWAYS; `--gate 127,128` = plant,
  must FAIL), `--doc` (every id 0..65535 per shape), `--check N` / `--real FILE` (model vs the real normaliser),
  `--altseq N [--plant]` (the wrapper's id rule over N IDRs with random back-to-back requests; plant = old counter).
  `g++ -std=c++17 -O2 -I../../vendor/webrtc-sys/src -o h264norm_walk h264norm_walk.cpp`
- `vecgen_ids.py`: independent generator of the id-boundary vectors in vectors.json (our VA wrapper's SPS, ids 126/127/255,
  the wrap, 15 -> 63, the 0/1 alternation back to back).
