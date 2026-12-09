#!/usr/bin/env python3
"""house-controls-sweep.py [--check] [QML_DIR] — replace stock push buttons, tool buttons and fields with the house ones.

ui/ws07-controls (2026-12-06). Re-runnable: on a tree that is already swept it changes nothing (prints 0). Run it again
after merging any branch that added a stock control; scripts/house-controls-lint.py fails until it has run.
  Controls.Button {      → ThButton {        (T.Button: text, icon.name, highlighted, flat, checkable/checked, …)
  Controls.ToolButton {  → ThToolButton {    (T.ToolButton: icon.name, text, display, checkable/checked, …)
  Controls.TextField {   → ThTextField {     (T.TextField: placeholderText, echoMode, validator, …)
  Controls.RoundButton { → ThButton {
  Controls.Switch {      → ThSwitch {        (theme-lint rule 4 already refuses a stock one)
  Controls.Slider {      → ThSlider {        (theme-lint rule 5 already refuses a stock one)
`Controls` stands for any alias the file gives `import QtQuick.Controls`. Every house control takes the stock API
(they are the same templates the styles build on), so a swap is a type-name change; call sites that replace
`background` / `contentItem` keep their own. Files in scripts/house-controls-allow.json keep the allow-listed types;
the house controls' own files are never touched. --check: change nothing, exit 1 when something would change.
"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
args = [a for a in sys.argv[1:] if a != "--check"]
CHECK = "--check" in sys.argv[1:]
QML_DIR = args[0] if args else os.path.join(HERE, "..", "crates", "app", "qml")
ALLOW = json.load(open(os.path.join(HERE, "..", "scripts", "house-controls-allow.json"), encoding="utf-8"))
MAP = {"Button": "ThButton", "ToolButton": "ThToolButton", "TextField": "ThTextField", "RoundButton": "ThButton",
       "Switch": "ThSwitch", "Slider": "ThSlider"}
HOUSE_FILES = {"ThButton.qml", "ThToolButton.qml", "ThTextField.qml", "ThSwitch.qml", "ThSlider.qml",
               "ThControlMetrics.qml"}


def aliases(text):
    return {m.group(1) or "" for m in re.finditer(
        r"^\s*import\s+QtQuick\.Controls(?:\.\w+)?(?:\s+[\d.]+)?(?:\s+as\s+(\w+))?\s*$", text, re.M)}


def protected_spans(text):
    """Comments and string literals: never rewritten."""
    return [m.span() for m in re.finditer(r'/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\\n])*"', text, re.S)]


def sweep(text, allowed):
    spans = protected_spans(text)
    inside = lambda i: any(a <= i < b for a, b in spans)
    n = 0
    for alias in aliases(text):
        prefix = re.escape(alias) + r"\." if alias else ""
        rx = re.compile(r"(?<![\w.])" + prefix + r"(" + "|".join(MAP) + r")(\s*\{)")
        out, last = [], 0
        for m in rx.finditer(text):
            if inside(m.start()) or m.group(1) in allowed:
                continue
            out.append(text[last:m.start()]); out.append(MAP[m.group(1)] + m.group(2)); last = m.end(); n += 1
        out.append(text[last:])
        text = "".join(out)
        spans = protected_spans(text)
    return text, n


def main():
    total, touched = 0, []
    for root, _dirs, names in os.walk(QML_DIR):
        for name in sorted(names):
            if not name.endswith(".qml") or name in HOUSE_FILES:
                continue
            path = os.path.join(root, name)
            rel = os.path.relpath(path, QML_DIR)
            src = open(path, encoding="utf-8").read()
            new, n = sweep(src, set(ALLOW.get(rel, {})))
            if n:
                total += n
                touched.append(f"{rel}: {n}")
                if not CHECK:
                    open(path, "w", encoding="utf-8").write(new)
    for t in touched:
        print(("would swap " if CHECK else "swapped ") + t)
    print(f"[house-controls-sweep] {total} stock control(s) {'to swap' if CHECK else 'swapped'} in {len(touched)} file(s)")
    return 1 if (CHECK and total) else 0


if __name__ == "__main__":
    sys.exit(main())
