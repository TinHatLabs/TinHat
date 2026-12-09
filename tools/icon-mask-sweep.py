#!/usr/bin/env python3
# icon-mask-sweep.py: coloured symbolic Kirigami.Icon items get `isMask: true` (12.3, UI audit ws11).
#
# A bare Kirigami.Icon only takes its `color` under KDE's own Qt platform theme. On Windows, GNOME and inside the
# Flatpak it draws the icon file's own ink (the bundled icons' light grey), so under a light theme, including the new
# high-contrast-light built-in, those icons were close to invisible (the sign-in fields' server / person / lock / eye).
# ThIcon already defaults to isMask: true. This sweep adds `isMask: true` to every Kirigami.Icon block in
# crates/app/qml that sets a `color` and whose source is a symbolic icon name (a string literal ending in
# "-symbolic", or an expression listed in KNOWN_SYMBOLIC below). Dynamic or full-colour sources are left alone and
# printed by --list, so each one can be judged by hand.
#
#   python3 tools/icon-mask-sweep.py           add the line where missing (idempotent)
#   python3 tools/icon-mask-sweep.py --check   exit 1 when a block still needs it (the lint)
#   python3 tools/icon-mask-sweep.py --list    also print the blocks left alone, with their source
import os
import re
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "app", "qml")
# expressions whose every value is a symbolic name (checked at the call sites)
KNOWN_SYMBOLIC = {
    "field.icon",  # LoginField: every LoginView caller passes a *-symbolic name
}


def blocks(text):
    for m in re.finditer(r"Kirigami\.Icon\s*\{", text):
        i, depth = m.end(), 1
        while depth and i < len(text):
            depth += {"{": 1, "}": -1}.get(text[i], 0)
            i += 1
        yield m.end(), i - 1  # body start, index of the closing brace


def symbolic(source):
    lits = re.findall(r'"([^"]*)"', source)
    rest = re.sub(r'"[^"]*"', "", source)
    if source.strip() in KNOWN_SYMBOLIC:
        return True
    if not lits:
        return False
    # a literal, or a ternary of literals: every literal symbolic and nothing else but the condition
    return all(l.endswith("-symbolic") for l in lits) and ("?" in rest or rest.strip() == "")


def sweep(text):
    out, pos, todo, skipped = [], 0, 0, []
    for a, b in blocks(text):
        body = text[a:b]
        if not re.search(r"^\s*color\s*:", body, re.M) or re.search(r"^\s*isMask\s*:", body, re.M):
            continue
        sm = re.search(r"^([ \t]*)source[ \t]*:[ \t]*(.+)$", body, re.M)
        line = text[:a].count("\n") + 1
        if not sm or not symbolic(sm.group(2).split("//")[0].strip()):
            skipped.append((line, sm.group(2).strip() if sm else "(no source)"))
            continue
        todo += 1
        ins = a + sm.end()
        out.append(text[pos:ins])
        out.append(f"\n{sm.group(1)}isMask: true   // tools/icon-mask-sweep.py: tint outside KDE's platform theme too")
        pos = ins
    out.append(text[pos:])
    return "".join(out), todo, skipped


def main():
    check, listing = "--check" in sys.argv, "--list" in sys.argv
    bad = 0
    for name in sorted(os.listdir(ROOT)):
        if not name.endswith(".qml"):
            continue
        p = os.path.join(ROOT, name)
        with open(p, encoding="utf-8") as f:
            text = f.read()
        new, todo, skipped = sweep(text)
        if listing:
            for line, src in skipped:
                print(f"left alone: {name}:{line}: {src}")
        if not todo:
            continue
        if check:
            bad += todo
            print(f"icon-mask: {name}: {todo} coloured symbolic Kirigami.Icon without isMask (run tools/icon-mask-sweep.py)")
        else:
            with open(p, "w", encoding="utf-8") as f:
                f.write(new)
            print(f"icon-mask: {name}: added isMask to {todo}")
    if check:
        print(f"icon-mask: FAILED, {bad} block(s)" if bad else "icon-mask: PASS")
        sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
