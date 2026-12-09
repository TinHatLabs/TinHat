#!/usr/bin/env python3
"""ws06-popup-base-sweep.py — every menu, popup and dialog in the desktop QML is built on the house base types, so they
all share one enter / exit transition (ui-audit ws06; values in crates/app/qml/Motion.qml, popup*).

    Controls.Popup {              → ThPopup {
    Controls.Dialog {             → ThDialog {
    Controls.Menu {               → ThMenuBase {        (KeyMenu's own root included: ThMenu / NewMenu / … inherit it)
    Kirigami.PromptDialog {       → ThPromptDialog {
    Controls.Overlay.modal: Rectangle {  /  T.Overlay.modal: Rectangle {   → … ThVeil {   (the dim fades with the popup)

Re-runnable and idempotent: run it on any tree (the merged one included) and it rewrites only what is still bare.
    python3 tools/ws06-popup-base-sweep.py [QML_DIR]          apply (default: crates/app/qml of this repo)
    python3 tools/ws06-popup-base-sweep.py --check [QML_DIR]  change nothing; exit 1 and list every bare one left
    python3 tools/ws06-popup-base-sweep.py --selftest         prove the rewrite and the check on built-in samples
The base files themselves (ThPopup.qml, ThDialog.qml, ThMenuBase.qml, ThPromptDialog.qml) are skipped. A line may opt
out with a trailing `// ws06-bare: <reason>` comment (none needed today).
Only the type name at the start of an object declaration is rewritten (`Controls.Menu {` after optional `popup: ` /
`menu: ` style property prefixes is NOT touched: a property's value type is the template's, kept as written).
"""
import os
import re
import sys

BASE_FILES = {"ThPopup.qml", "ThDialog.qml", "ThMenuBase.qml", "ThPromptDialog.qml"}
TYPES = [
    (re.compile(r"^(\s*)Controls\.Popup(\s*\{)"), r"\1ThPopup\2"),
    (re.compile(r"^(\s*)Controls\.Dialog(\s*\{)"), r"\1ThDialog\2"),
    (re.compile(r"^(\s*)Controls\.Menu(\s*\{)"), r"\1ThMenuBase\2"),
    (re.compile(r"^(\s*)Kirigami\.PromptDialog(\s*\{)"), r"\1ThPromptDialog\2"),
    (re.compile(r"^(\s*(?:Controls|T)\.Overlay\.modal\s*:\s*)Rectangle(\s*\{)"), r"\1ThVeil\2"),
]
OPT_OUT = "// ws06-bare:"


def sweep_text(text):
    out, hits = [], []
    for n, line in enumerate(text.split("\n"), 1):
        new = line
        if OPT_OUT not in line:
            for rx, rep in TYPES:
                new = rx.sub(rep, new, count=1)
        if new != line:
            hits.append((n, line.strip()))
        out.append(new)
    return "\n".join(out), hits


def qml_files(root):
    for dp, _, fs in os.walk(root):
        for f in sorted(fs):
            if f.endswith(".qml") and f not in BASE_FILES:
                yield os.path.join(dp, f)


def run(root, check):
    total = 0
    for p in sorted(qml_files(root)):
        with open(p, encoding="utf-8") as fh:
            text = fh.read()
        new, hits = sweep_text(text)
        if not hits:
            continue
        total += len(hits)
        rel = os.path.relpath(p, root)
        for n, src in hits:
            print(f"{'BARE' if check else 'swept'} {rel}:{n}: {src}")
        if not check:
            with open(p, "w", encoding="utf-8") as fh:
                fh.write(new)
    if check:
        if total:
            print(f"ws06-popup-base: {total} bare menu/popup/dialog/veil line(s): run tools/ws06-popup-base-sweep.py "
                  f"(or mark one `{OPT_OUT} <reason>`)")
            return 1
        print("ws06-popup-base: OK (every menu, popup, dialog and modal veil is on the house base types)")
        return 0
    print(f"ws06-popup-base: {total} line(s) rewritten")
    return 0


def selftest():
    sample = "\n".join([
        "Controls.Dialog {",
        "    Controls.Overlay.modal: Rectangle { color: Th.dialogOverlayBg }",
        "    Controls.Menu {",
        "        Controls.Menu { title: \"Sub\" }",
        "    }",
        "    Controls.Popup {   // ws06-bare: test opt-out",
        "    popup: T.Popup {",
        "    Kirigami.PromptDialog {",
        "    T.Overlay.modal: Rectangle { color: Th.callbarPopoverOverlay }",
        "    Controls.MenuItem { text: \"x\" }",
        "    Controls.PopupX {",
    ])
    new, hits = sweep_text(sample)
    want = "\n".join([
        "ThDialog {",
        "    Controls.Overlay.modal: ThVeil { color: Th.dialogOverlayBg }",
        "    ThMenuBase {",
        "        ThMenuBase { title: \"Sub\" }",
        "    }",
        "    Controls.Popup {   // ws06-bare: test opt-out",
        "    popup: T.Popup {",
        "    ThPromptDialog {",
        "    T.Overlay.modal: ThVeil { color: Th.callbarPopoverOverlay }",
        "    Controls.MenuItem { text: \"x\" }",
        "    Controls.PopupX {",
    ])
    ok = new == want and len(hits) == 6
    again, hits2 = sweep_text(new)
    ok = ok and again == new and not hits2   # idempotent
    print(f"ws06-popup-base selftest: {'OK' if ok else 'FAIL'}")
    if not ok:
        print(new)
    return 0 if ok else 1


def main(argv):
    if "--selftest" in argv:
        return selftest()
    check = "--check" in argv
    args = [a for a in argv if not a.startswith("--")]
    root = args[0] if args else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "app", "qml")
    return run(os.path.normpath(root), check)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
