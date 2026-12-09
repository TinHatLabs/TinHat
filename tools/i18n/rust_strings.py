#!/usr/bin/env python3
"""rust_strings.py — count (never change) the user-visible strings the desktop app's Rust side hands to QML
(UI audit ws10c, docs/I18N.md "Strings from Rust").

  rust_strings.py [--list] [--json OUT] [DIR]      default DIR: crates/app/src of this repo

A heuristic census, not a converter: a Rust string literal counts as UI text when it reads like prose (a letter, a space
or an apostrophe/ellipsis, starts with a capital or is a sentence) and is NOT in a log/panic/assert macro, a test
module, a serde/JSON key, an env var name or a path. Literals inside format!() count once per format string. The
shared word tables (testvectors/**/words.json, byte-identical with the web) are counted separately: they are already
keyed and are the natural unit for translating both apps at once.
"""
import argparse
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))

LOG_MACROS = re.compile(r"\b(log::\w+|tracing::\w+|eprintln|println|eprint|print|panic|unreachable|todo|"
                        r"unimplemented|assert\w*|debug_assert\w*|debug|info|warn|error|trace|dbg|write|writeln|"
                        r"include_str|include_bytes|env|option_env|concat|stringify|cfg|doc|expect|bail|anyhow|context|"
                        r"with_context|ensure)\s*!?\s*\($")
STR_RE = re.compile(r'(?:b?r(#*)"(.*?)"\1)|(?:b?"((?:[^"\\]|\\.)*)")', re.S)


def strip_tests(src):
    m = re.search(r"#\[cfg\(test\)\]\s*(pub\s+)?mod\s+\w+\s*\{", src)
    return src[: m.start()] if m else src


def strip_comments(src):
    out = []
    i, n = 0, len(src)
    while i < n:
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if src.startswith("/*", i):
            j = src.find("*/", i + 2)
            i = n if j < 0 else j + 2
            continue
        m = STR_RE.match(src, i) if src[i] in 'rb"' else None
        if m and (src[i] == '"' or src[i:i + 2] in ('r"', 'r#', 'b"', 'br')):
            out.append(src[i:m.end()])
            i = m.end()
            continue
        if src[i] == "'" and i + 2 < n and (src[i + 2] == "'" or (src[i + 1] == "\\" and "'" in src[i + 2:i + 6])):
            j = src.find("'", i + 2 if src[i + 1] != "\\" else i + 3)
            out.append(" " * (j + 1 - i))
            i = j + 1
            continue
        out.append(src[i])
        i += 1
    return "".join(out)


def prose(v):
    t = v.strip()
    if len(t) < 2 or len(re.findall(r"[^\W\d_]", t)) < 2:
        return False
    if re.match(r"^(https?:|qrc:|file:|/|\.|[A-Z0-9_]+$|[a-z0-9_.\-:/]+$|\{|\[|<|#)", t):
        return False
    if re.search(r"\.(rs|qml|json|svg|png|so|dll|exe|toml|txt|log|sh)\b", t) and " " not in t:
        return False
    if " " not in t and not re.search(r"[…'’]", t) and not t[0].isupper():
        return False
    if " " not in t and re.match(r"^[A-Z][a-zA-Z0-9]+$", t) and re.search(r"[a-z][A-Z]", t):
        return False   # CamelCase type names
    if re.match(r"^[a-z]+(\.[a-z0-9_]+)+", t):
        return False   # dotted keys / event types
    return True


# Lab / gate harnesses and test-only modules: their words never reach a person.
SKIP_FILES = re.compile(r"(^|_)(test|tests|lab|gltest|probe|selftest)\.rs$|^wording\.rs$|^sas_test\.rs$")
# Calls whose string argument is a check, a match or a pattern, not text shown to anyone.
NOT_UI_CALLS = re.compile(r"^(check|contains|starts_with|ends_with|find|rfind|matches!|say!|split|replace|strip_prefix|"
                          r"strip_suffix|get|insert|remove|eq|ne|Regex::new|var|set_var|Command::new|arg|args|env|"
                          r"header|join|push_str|ends_with)\($")


def scan(d):
    res = []
    for root, _, files in os.walk(d):
        for f in sorted(files):
            if not f.endswith(".rs") or SKIP_FILES.search(f):
                continue
            p = os.path.join(root, f)
            raw = open(p, encoding="utf-8").read()
            src = strip_comments(strip_tests(raw))
            for m in STR_RE.finditer(src):
                val = m.group(2) if m.group(2) is not None else m.group(3)
                if val is None or not prose(val.replace("\\n", " ")):
                    continue
                before = src[max(0, m.start() - 160): m.start()]
                # the innermost open call before the literal
                depth, j = 0, len(before) - 1
                call = ""
                while j >= 0:
                    c = before[j]
                    if c == ")":
                        depth += 1
                    elif c == "(":
                        if depth == 0:
                            mm = re.search(r"([A-Za-z_][\w:]*!?)\s*$", before[:j])
                            call = (mm.group(1) if mm else "") + "("
                            break
                        depth -= 1
                    elif c in ";{}" and depth == 0:
                        break
                    j -= 1
                if call and (LOG_MACROS.search(call) or NOT_UI_CALLS.match(call.split("::")[-1] if "::" in call and not call.startswith("Regex::") and not call.startswith("Command::") else call)):
                    continue
                if 'extern "C++"' in src[max(0, m.start() - 8): m.end() + 1] or val in ("C++", "Rust"):
                    continue
                line = raw.count("\n", 0, raw.find(m.group(0))) + 1 if m.group(0) in raw else 0
                kind = "format" if call.startswith("format!(") else ("qstring" if "QString::from" in call else "other")
                res.append({"file": os.path.relpath(p, REPO), "line": line, "call": call, "kind": kind,
                            "value": val[:120]})
    return res


def words_tables():
    out = []
    for root, _, files in [w for d in (os.path.join(REPO, "testvectors"), os.path.join(REPO, "crates", "app", "src", "testvectors"))
                           for w in os.walk(d)]:
        for f in files:
            if f == "words.json":
                p = os.path.join(root, f)
                n = 0

                def walk(o, top=True):
                    nonlocal n
                    if isinstance(o, dict):
                        for k, v in o.items():
                            if top and k in ("v", "about"):
                                continue
                            walk(v, False)
                    elif isinstance(o, list):
                        for v in o:
                            walk(v, False)
                    elif isinstance(o, str):
                        n += 1
                walk(json.load(open(p, encoding="utf-8")))
                out.append((os.path.relpath(p, REPO), n))
    return sorted(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--json")
    ap.add_argument("dir", nargs="?", default=os.path.join(REPO, "crates", "app", "src"))
    a = ap.parse_args()
    res = scan(a.dir)
    per = {}
    for r in res:
        per[r["file"]] = per.get(r["file"], 0) + 1
    kinds = {}
    for r in res:
        kinds[r["kind"]] = kinds.get(r["kind"], 0) + 1
    print(f"rust prose literals (non-test, non-log) in {os.path.relpath(a.dir, REPO)}: {len(res)} in {len(per)} files; "
          + ", ".join(f"{k}={v}" for k, v in sorted(kinds.items())))
    for f, n in sorted(per.items(), key=lambda x: -x[1])[:15]:
        print(f"  {n:4d}  {f}")
    wt = words_tables()
    print(f"shared words.json tables: {len(wt)} files, {sum(n for _, n in wt)} strings")
    for f, n in wt:
        print(f"  {n:4d}  {f}")
    if a.list:
        for r in res:
            print(f"{r['file']}:{r['line']}: [{r['kind']}] {r['call']} {json.dumps(r['value'], ensure_ascii=False)}")
    if a.json:
        json.dump({"rust": res, "words": wt}, open(a.json, "w"), indent=1, ensure_ascii=False)


if __name__ == "__main__":
    main()
