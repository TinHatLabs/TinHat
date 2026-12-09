#!/usr/bin/env python3
"""ts_tool.py — the .ts steps lupdate/lrelease don't do (UI audit ws10c, docs/I18N.md).

  ts_tool.py fill-en  TS        fill the English plural forms of a `lupdate -pluralonly` file in place:
                                "%n member(s)" -> "%n member" / "%n members" ("(s)", "(es)"; a {one|many} pair is
                                also understood: "%n {person|people}"). A form already filled by hand is kept.
  ts_tool.py pseudo   IN OUT    a pseudo-locale copy of a template: every message gets an accented, bracketed,
                                ~30 % longer translation with %1/%n/%L1, HTML tags, entities and \\n kept, so a run of
                                the app shows every string that went through qsTr as [Ŝàvé··] and everything else
                                (bare literals, strings from Rust) as plain English.
  ts_tool.py plurals  TS QMLDIR the English plural file's freshness, without Qt tools: every qsTr("…%n…", …, n) source
                                in QML must have a filled entry in TS. Exit 1 if not (prints what is missing).
"""
import os
import re
import sys
import xml.etree.ElementTree as ET

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from qml_i18n import tokenize, unquote  # noqa: E402  (the same tokenizer as the sweep)

ACCENT = dict(zip("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ",
                  "àƀçđéƒĝĥîĵķļɱñöþǫŕšţûṽŵẋýžÀßÇÐÉƑĜĤÎĴĶĻṀÑÖÞǪŔŠŢÛṼŴẊÝŽ"))
KEEP = re.compile(r"(%L?\d+|%n|<[^>]+>|&[a-zA-Z#0-9]+;|\\n|\n|https?://\S+)")


def pseudo(s):
    parts = KEEP.split(s)
    out = []
    letters = 0
    for i, p in enumerate(parts):
        if i % 2 == 1:
            out.append(p)
        else:
            out.append("".join(ACCENT.get(c, c) for c in p))
            letters += sum(c.isalpha() for c in p)
    pad = "·" * max(1, round(letters * 0.3))
    return "[" + "".join(out) + pad + "]"


def en_forms(src):
    m = re.search(r"\{([^{}|]*)\|([^{}|]*)\}", src)
    if m:
        one = src[:m.start()] + m.group(1) + src[m.end():]
        many = src[:m.start()] + m.group(2) + src[m.end():]
        return en_forms(one)[0], en_forms(many)[1]
    one = re.sub(r"\((?:e?s)\)", "", src)
    many = re.sub(r"\((e?s)\)", r"\1", src)
    return one, many


def load(path):
    ET.register_namespace("", "")
    tree = ET.parse(path)
    return tree


def write(tree, path):
    root = tree.getroot()
    body = ET.tostring(root, encoding="unicode")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write('<?xml version="1.0" encoding="utf-8"?>\n<!DOCTYPE TS>\n' + body + "\n")


def cmd_fill_en(ts):
    tree = load(ts)
    root = tree.getroot()
    root.set("language", "en")
    root.set("sourcelanguage", "en")
    n = 0
    for msg in root.iter("message"):
        if msg.get("numerus") != "yes":
            continue
        src = msg.findtext("source") or ""
        tr = msg.find("translation")
        forms = tr.findall("numerusform")
        if forms and all((f.text or "").strip() for f in forms) and tr.get("type") not in ("unfinished",):
            continue
        one, many = en_forms(src)
        for f in list(tr):
            tr.remove(f)
        for v in (one, many):
            e = ET.SubElement(tr, "numerusform")
            e.text = v
        if "type" in tr.attrib:
            del tr.attrib["type"]
        n += 1
    write(tree, ts)
    print(f"fill-en: {n} plural message(s) filled in {ts}")


def cmd_pseudo(src_ts, out_ts):
    tree = load(src_ts)
    root = tree.getroot()
    root.set("language", "en")   # two plural forms, like the source
    n = 0
    for msg in root.iter("message"):
        src = msg.findtext("source") or ""
        tr = msg.find("translation")
        if tr is None:
            tr = ET.SubElement(msg, "translation")
        for f in list(tr):
            tr.remove(f)
        if "type" in tr.attrib:
            del tr.attrib["type"]
        if msg.get("numerus") == "yes":
            one, many = en_forms(src)
            for v in (one, many):
                e = ET.SubElement(tr, "numerusform")
                e.text = pseudo(v)
        else:
            tr.text = pseudo(src)
        n += 1
    write(tree, out_ts)
    print(f"pseudo: {n} message(s) -> {out_ts}")


def cmd_plurals(ts, qml_dir):
    have = {}
    if os.path.exists(ts):
        for ctx in load(ts).getroot().iter("context"):
            name = ctx.findtext("name")
            for msg in ctx.iter("message"):
                forms = [f.text or "" for f in msg.iter("numerusform")]
                have[(name, msg.findtext("source"))] = all(forms) and len(forms) >= 2
    missing = []
    for root, _, files in os.walk(qml_dir):
        for f in sorted(files):
            if not f.endswith(".qml"):
                continue
            src = open(os.path.join(root, f), encoding="utf-8").read()
            toks = tokenize(src)   # code only: a qsTr in a comment is not a message
            for k in range(len(toks) - 3):
                if not (toks[k].kind == "id" and toks[k].val == "qsTr" and toks[k + 1].val == "("
                        and toks[k + 2].kind == "str" and toks[k + 3].val == ","):
                    continue
                text = unquote(toks[k + 2].val)
                if "%n" in text and not have.get((f[:-4], text)):
                    missing.append(f"{f}: {text}")
    for m in missing:
        print(f"I18N PLURAL MISSING: {m} (run tools/i18n/extract.sh --en)")
    print(f"plurals: {len(have)} English plural entries, {len(missing)} missing")
    return 1 if missing else 0


def main():
    if len(sys.argv) < 3:
        print(__doc__)
        sys.exit(2)
    cmd = sys.argv[1]
    if cmd == "fill-en":
        cmd_fill_en(sys.argv[2])
    elif cmd == "pseudo":
        cmd_pseudo(sys.argv[2], sys.argv[3])
    elif cmd == "plurals":
        sys.exit(cmd_plurals(sys.argv[2], sys.argv[3]))
    else:
        print(__doc__)
        sys.exit(2)


if __name__ == "__main__":
    main()
