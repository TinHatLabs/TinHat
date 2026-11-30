#!/usr/bin/env python3
# vectors.py TOOL [vectors.json]: run tools/h264norm/vectors.json through `TOOL --seq` (one normaliser per case,
# pictures in order) and compare. Exit 0 = all cases match. A TypeScript port runs the same JSON.
import json, subprocess, sys, os
tool = sys.argv[1]
vf = sys.argv[2] if len(sys.argv) > 2 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "vectors.json")
cases = json.load(open(vf))["cases"]
inp = "".join("#\n" + "".join(p + "\n" for p in c["pictures"]) for c in cases)
out = subprocess.run([tool, "--seq"], input=inp, capture_output=True, text=True, check=True).stdout.split("\n")
groups, cur = [], None
for l in out:
    if l == "#":
        cur = []; groups.append(cur)
    elif l and cur is not None:
        cur.append(None if l == "-" else l)
bad = 0
for c, g in zip(cases, groups):
    ok = g == c["expect"]
    bad += not ok
    print(("ok  " if ok else "FAIL"), c["name"])
print(f"{len(cases) - bad}/{len(cases)} vectors match")
sys.exit(1 if bad or len(groups) != len(cases) else 0)
