#!/usr/bin/env python3
# vecgen_ids.py (12.2.4 id-boundary fix): independent generator (SPEC.md rule, no C++) for the VA-wrapper id vectors:
# our VA wrapper's SPS/PPS (67 42 c0 29 8d 95 81 40 5f f2 a0 / 68 ee 3c 30: log2_max_frame_num 16, poc lsb 8 bits, CABAC) and
# the post-id bits of a recorded test-call key picture. Prints JSON cases to stdout.
import json, sys
SPS = "6742c0298d9581405ff2a0"; PPS = "68ee3c30"
K271 = bytes.fromhex("888000040000efce2a5bfa80")  # RBSP of #271 (id 15) up to a stop bit
def bits(b): return "".join(f"{x:08b}" for x in b)
def ue(v): x = v + 1; n = x.bit_length() - 1; return "0" * n + format(x, "b")
TAIL = bits(K271)[34:]  # after '1' '0001000' '1' + 16 zero frame_num bits + ue(15) (9 bits)
def rbsp(st, idr): b = "1" + ue(st) + "1" + "0" * 16 + ue(idr) + TAIL; b += "0" * (-len(b) % 8); return bytes(int(b[i:i+8], 2) for i in range(0, len(b), 8))
def esc(r):
    o = bytearray(); z = 0
    for x in r:
        if z >= 2 and x <= 3: o.append(3); z = 0
        o.append(x); z = z + 1 if x == 0 else 0
    if r and r[-1] == 0: o.append(3)
    return bytes(o)
def idr_nal(st, idr): return "65" + esc(rbsp(st, idr)).hex()
def pic(idr, ps=True): return "00000001" + (SPS + "00000001" + PPS + "00000001" if ps else "") + idr_nal(7, idr)
def rewritten(idr, last, ps=True):
    k = (len(ue(idr)) - 1) // 2; base = idr + (1 << (k + 2)) - (1 << k)
    for c in (base, base + (1 << k)):
        if c <= 65535 and len(ue(c)) == len(ue(idr)) + 4 and c != last and len(esc(rbsp(2, c))) == len(esc(rbsp(7, idr))):
            return "00000001" + (SPS + "00000001" + PPS + "00000001" if ps else "") + idr_nal(2, c), c
    return None, idr
P = "00000001419a20197e10ff80"
def seq(name, items):
    pics, exp, last = [], [], -1
    for it in items:
        if it == "P": pics.append(P); exp.append(None); last = -1; continue
        o, sent = rewritten(it, last); pics.append(pic(it)); exp.append(o); last = sent
    return {"name": name, "pictures": pics, "expect": exp}
if __name__ == "__main__":
    cases = [
      seq("VA wrapper shape (our SPS, fn 16): id 126 -> 318 (the last id the old counter could rewrite)", [126]),
      seq("VA wrapper shape: id 127 passes through (escaped length would grow: 00 00 02 after the 16 zero frame_num bits)", [127]),
      seq("VA wrapper shape: id 255 passes through (same)", [255]),
      seq("VA wrapper shape: old counter wrap 254, 255, 0 (with P between): pass, pass, 0 -> 3", [254, "P", 255, "P", 0]),
      seq("VA wrapper shape: id 15 -> 63 (the class edge)", [15]),
      seq("VA wrapper alternation 0,1,0,1 back to back: 3, 7, 3, 7 (consecutive post ids differ)", [0, 1, 0, 1]),
      seq("VA wrapper alternation with P between: 0, P, 1, P, 0 -> 3, -, 7, -, 3", [0, "P", 1, "P", 0]),
      seq("old forced-IDR bug shape, same id back to back: 0, 0 -> 3, 4", [0, 0]),
    ]
    for c in cases: print(c["name"], "->", ["rewritten" if e else "unchanged" for e in c["expect"]], file=sys.stderr)
    json.dump(cases, sys.stdout, indent=1)
