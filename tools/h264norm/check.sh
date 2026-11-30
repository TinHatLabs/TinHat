#!/bin/bash
# tools/h264norm/check.sh DIR [TOOL_DIR] — see README.md. Exit 0 = PASS.
set -u
DIR=${1:?dir of .h264 files}; T=${2:-$(dirname "$0")}
OUT=$(mktemp -d /tmp/h264norm-check.XXXXXX)
fail=0; first=""
"$T/h264norm_tool" --selftest || fail=1
python3 "$T/vectors.py" "$T/h264norm_tool" "$T/vectors.json" | tail -1; python3 "$T/vectors.py" "$T/h264norm_tool" "$T/vectors.json" >/dev/null || fail=1
if [ -x "$T/h264norm_walk" ]; then  # 12.2.4 id-boundary fix: the exhaustive id walk, the wrapper sequence, their plants
  "$T/h264norm_walk" --gate | tail -1; "$T/h264norm_walk" --gate >/dev/null || fail=1
  "$T/h264norm_walk" --gate 127,128 >/dev/null && { echo "PLANT gate (ids 127,128) did not fail"; fail=1; }
  "$T/h264norm_walk" --altseq 10000 | tail -1; "$T/h264norm_walk" --altseq 10000 >/dev/null || fail=1
  "$T/h264norm_walk" --altseq 10000 --plant >/dev/null && { echo "PLANT altseq (old counter) did not fail"; fail=1; }
  "$T/h264norm_walk" --altseq 10000 --plant-reinit >/dev/null && { echo "PLANT altseq (phase reset on re-init) did not fail"; fail=1; }
  "$T/h264norm_walk" --altseq 10000 --plant-advance >/dev/null && { echo "PLANT altseq (id advances on a failed encode) did not fail"; fail=1; }
  "$T/h264norm_walk" --check 40 | tail -1; "$T/h264norm_walk" --check 40 >/dev/null || fail=1
else
  echo "h264norm_walk: not built (g++ -std=c++17 -O2 -I../../vendor/webrtc-sys/src -o h264norm_walk h264norm_walk.cpp)"; fail=1
fi
for f in "$DIR"/*.h264; do
  b=$(basename "$f" .h264); [ -n "$first" ] || first=$f
  "$T/h264norm_tool" "$f" "$OUT/$b.norm.h264" > "$OUT/$b.tool.txt" || { echo "TOOL FAIL $b"; fail=1; continue; }
  ffmpeg -v error -i "$f" -f framemd5 - 2>/dev/null | grep -v '^#' > "$OUT/$b.orig.md5"
  ffmpeg -v error -i "$OUT/$b.norm.h264" -f framemd5 - 2>/dev/null | grep -v '^#' > "$OUT/$b.norm.md5"
  n=$(wc -l < "$OUT/$b.orig.md5")
  if [ "$n" -gt 0 ] && cmp -s "$OUT/$b.orig.md5" "$OUT/$b.norm.md5"; then same="IDENTICAL($n frames)"; else same=DIFFERENT; fail=1; fi
  st=$(python3 "$T/slicebits.py" "$OUT/$b.norm.h264" | grep -c "nal=5 slice_type=[5-9]")
  pchg=$(cmp -s <(python3 "$T/slicebits.py" "$f" | grep "nal=1") <(python3 "$T/slicebits.py" "$OUT/$b.norm.h264" | grep "nal=1") && echo same || echo CHANGED)
  echo "$b: pictures $same; IDR slices left at 5..9: $st; P slices $pchg; $(grep idr_ms "$OUT/$b.tool.txt")"
  [ "$st" = 0 ] && [ "$pchg" = same ] || fail=1
done
if python3 -c "import cryptography" 2>/dev/null; then
  a=$(TRIALS=2000 python3 "$T/sim.py" "$OUT/$(basename "$first" .h264).norm.h264" | grep " IDR:")
  p=$(TRIALS=2000 python3 "$T/sim.py" "$first" | grep " IDR:")
  echo "receiver model AFTER: $a"; echo "receiver model PLANT (normaliser off): $p"
  echo "$a" | grep -q " 0/2000 " || fail=1
  echo "$p" | grep -q " 0/2000 " && { echo "PLANT did not fail: the gate cannot see the fault"; fail=1; }
else
  echo "receiver model: SKIPPED (no python3-cryptography here)"
fi
if [ -x "$T/h264norm_tool_asan" ]; then
  for f in "$DIR"/*.h264; do
    r=$("$T/h264norm_tool_asan" --fuzz 5000 "$f" 2>&1 | tail -1); echo "fuzz $(basename "$f"): $r"
    echo "$r" | grep -q "contract_violations=0" || fail=1
  done
fi
echo "overall: $([ $fail = 0 ] && echo PASS || echo FAIL)"
rm -rf "${OUT:?}"
exit $fail
