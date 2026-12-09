#!/usr/bin/env python3
"""tools/ui-tokens/sweep.py — replace literal design values in the desktop QML with the Tokens singleton (UI audit ws08).

Re-runnable and idempotent: run it on any tree (a narrow branch or the merged one); a second run changes nothing.

    python3 tools/ui-tokens/sweep.py [--check] [--verbose] [QML_DIR]

  --include-owned  also sweep the files other workstreams own this round (OWNED below): for the integrator, after merging
  --check    change nothing; list what would change and exit 1 if anything would (scripts/ui-tokens-lint.py uses it)

What it replaces (only where the mapping is exact; everything else is left and reported by the lint's baseline):
  radius     `radius: N` (corners) on a Rectangle or a `property real|int radius: N` declaration, N in RADIUS below,
             unless the same object sets a width/height/implicit*/Layout.preferred* of 2N (a circle or pill: its
             radius is half its size, not a design token). 5 → radiusSm (6): the one outlier fold (5 and 6 were the
             same step; 6 was used four times as often).
  spacing    `spacing|rowSpacing|columnSpacing|margins|*Margin|padding|*Padding: N`, N in SPACE (2 … 16, 24)
  tooltips   a literal `ToolTip.delay: N` (N ≥ 300) and a ToolTip instance's `delay: N` → Tokens.tipDelay; an attached
             hover tooltip with no delay (= shown at once) gets `ToolTip.delay: Tokens.tipDelay` before its
             `ToolTip.visible:` — only when that expression is about the pointer (hovered / containsMouse)
  disabled   `opacity: <…enabled…> ? 1 : 0.N` and `opacity: <…disabled / enabled === false…> ? 0.N : 1`
             → Tokens.disabledOpacity
  EXACT      a table of exact one-line edits (the focus rings that followed activeFocus on Controls, the named scales
             in Main.qml / FallbackTheme / test hosts): applied when the old text is there, skipped when the new is.
"""
import os
import re
import sys

RADIUS = {4: "radiusXs", 5: "radiusSm", 6: "radiusSm", 8: "radius", 10: "radiusMd", 12: "radiusLg", 16: "radiusXl"}
SPACE = {2: "space1", 4: "space2", 6: "space3", 8: "space4", 10: "space5", 12: "space6", 14: "space7", 16: "space8",
         24: "space12"}
SPACE_PROPS = (r"spacing|rowSpacing|columnSpacing|margins|leftMargin|rightMargin|topMargin|bottomMargin|"
               r"padding|leftPadding|rightPadding|topPadding|bottomPadding|horizontalPadding|verticalPadding")
SIZE_PROPS = r"width|height|implicitWidth|implicitHeight|Layout\.preferredWidth|Layout\.preferredHeight|size"
SKIP_FILES = {"Tokens.qml", "Th.qml"}   # the token file itself; the generated theme
# Files other UI-audit workstreams own in this round (ws07: the house controls + their ThControlMetrics; ws06: the base
# menu / popup / dialog components). Skipped by default so the narrow branches don't collide; the integrator runs
# `sweep.py --include-owned` once those branches are merged (the hand-back gives the token mapping for them).
OWNED = set()   # integration (ui/audit-int): ws06 and ws07 are merged, so nobody owns a file any more

# Exact one-line edits: (file, old, new). Focus rings on Controls follow visualFocus (keyboard / shortcut focus), not
# activeFocus (which a mouse click also gives a Button, CheckBox, ComboBox …). Text inputs keep activeFocus (the
# caret is there either way); plain Items that only Tab can focus keep activeFocus (no click focuses them).
EXACT = [
    # the named radius scales point at the tokens (values: radiusSm 5 → 6, the fold; the rest unchanged)
    *[(f, f"readonly property real {n}: {v}", f"readonly property real {n}: Tokens.{n}")
      for f in ("Main.qml", "FallbackTheme.qml", "ButtonsTest.qml", "ThemeEditorGallery.qml")
      for n, v in (("radiusSm", 5), ("radius", 8), ("radiusLg", 12), ("radiusXl", 16))],
    ("ThemeEditorGallery.qml", "readonly property int radiusLg: 12", "readonly property int radiusLg: Tokens.radiusLg"),
    ("FallbackTheme.qml", "readonly property real pad: 8", "readonly property real pad: Tokens.space4"),
    ("FallbackTheme.qml", "readonly property real padLg: 12", "readonly property real padLg: Tokens.space6"),
    # house controls ws07 does not rebuild: ring + focus fill on visualFocus
    ("ThCheckBox.qml", "border.width: cb.activeFocus ? 2 : 1", "border.width: cb.visualFocus ? Tokens.focusRingWidth : 1"),
    ("ThCheckBox.qml", "border.color: cb.checked || cb.activeFocus ?", "border.color: cb.checked || cb.visualFocus ?"),
    ("ThRadioButton.qml", "border.width: rb.activeFocus ? 2 : 1", "border.width: rb.visualFocus ? Tokens.focusRingWidth : 1"),
    ("ThRadioButton.qml", "border.color: rb.checked || rb.activeFocus ?", "border.color: rb.checked || rb.visualFocus ?"),
    ("ThComboBox.qml", "color: box.activeFocus || box.popup.visible ?", "color: box.visualFocus || box.popup.visible ?"),
    ("ThComboBox.qml", "border.width: box.activeFocus || box.popup.visible ? 2 : 1",
     "border.width: box.visualFocus || box.popup.visible ? Tokens.focusRingWidth : 1"),
    ("ThComboBox.qml", "border.color: box.activeFocus || box.popup.visible ?", "border.color: box.visualFocus || box.popup.visible ?"),
    # screens: Controls whose own ring / reveal read activeFocus
    ("SettingsWindow.qml", "border.width: db.activeFocus ? 2 : 1", "border.width: db.visualFocus ? Tokens.focusRingWidth : 1"),
    ("SettingsWindow.qml", "border.color: db.activeFocus ? Th.buttonBorderFocus", "border.color: db.visualFocus ? Th.buttonBorderFocus"),
    ("RoomsIsland.qml", "opacity: (headerHover.hovered || hovered || activeFocus) ? 1 : 0",
     "opacity: (headerHover.hovered || hovered || visualFocus) ? 1 : 0"),
    ("WatchPartyWindow.qml", "|| qPlay.activeFocus || qNext.activeFocus || qRemove.activeFocus",
     "|| qPlay.visualFocus || qNext.visualFocus || qRemove.visualFocus"),
    ("VoiceRecorderRow.qml", "border.width: seek.activeFocus ? 1 : 0", "border.width: seek.visualFocus ? 1 : 0"),
    ("ThemeCard.qml", "readonly property bool wanted: cellHover.hovered || btn.activeFocus || more.activeFocus || menu.visible",
     "readonly property bool wanted: cellHover.hovered || btn.visualFocus || more.visualFocus || menu.visible"),
    # Tab stops that drew no focus ring at all (keyboard focus was invisible): a ring on visualFocus
    ("CalendarWindow.qml", "border.width: tabBtn.on ? 1 : 0", "border.width: tabBtn.visualFocus ? Tokens.focusRingWidth : (tabBtn.on ? 1 : 0)"),
    ("CalendarWindow.qml", "border.color: Th.calendarTabBorderActive", "border.color: tabBtn.visualFocus ? Th.borderFocus : Th.calendarTabBorderActive"),
    ("CalendarWindow.qml", "border.width: 1; border.color: Th.calendarPickGameBorder }",
     "border.width: pickBtn.visualFocus ? Tokens.focusRingWidth : 1; border.color: pickBtn.visualFocus ? Th.borderFocus : Th.calendarPickGameBorder }"),
    ("CalendarWindow.qml", "border.width: rsvpBtn.on ? 2 : 1", "border.width: rsvpBtn.visualFocus ? Tokens.focusRingWidth : (rsvpBtn.on ? 2 : 1)"),
    ("CalendarWindow.qml", "border.color: rsvpBtn.on ? rsvpBtn.modelData.c : Th.calendarRsvpBorder",
     "border.color: rsvpBtn.visualFocus ? Th.borderFocus : (rsvpBtn.on ? rsvpBtn.modelData.c : Th.calendarRsvpBorder)"),
    ("SpaceSettingsWindow.qml", "border.width: pill.on ? 1 : 0", "border.width: pill.visualFocus ? Tokens.focusRingWidth : (pill.on ? 1 : 0)"),
    ("SpaceSettingsWindow.qml", "border.color: Th.spaceSettingsFilterBorderSelected",
     "border.color: pill.visualFocus ? Th.spaceSettingsFilterBorderFocus : Th.spaceSettingsFilterBorderSelected"),
    ("ThemeColourPopover.qml", "                    background: Item {}\n                    contentItem: ThemeEditorSwatch {",
     "                    background: Rectangle { x: -3; y: -3; width: tchip.width + 6; height: tchip.height + 6; radius: Tokens.radiusMd + 3; color: \"transparent\"; border.width: Tokens.focusRingWidth; border.color: Th.borderFocus; visible: tchip.visualFocus }\n                    contentItem: ThemeEditorSwatch {"),
    ("ReelButton.qml", "        border.color: b.primary ? \"transparent\" : b.checked ? Th.reelButtonBorderChecked : Th.reelButtonBorder\n",
     "        border.width: b.visualFocus ? Tokens.focusRingWidth : 1\n        border.color: b.visualFocus ? Th.borderFocus : b.primary ? \"transparent\" : b.checked ? Th.reelButtonBorderChecked : Th.reelButtonBorder\n"),
    ("MyGamesEditor.qml", "border.color: flex.checked ? Th.reelCheckboxBorderChecked : Th.reelCheckboxBorder",
     "border.width: flex.visualFocus ? Tokens.focusRingWidth : 1; border.color: flex.visualFocus ? Th.reelCheckboxRingFocus : (flex.checked ? Th.reelCheckboxBorderChecked : Th.reelCheckboxBorder)"),
    ("GameNightAdmin.qml", "background: Rectangle { radius: app.radiusSm; color: Th.reelSpinboxBg; border.color: Th.reelSpinboxBorder }",
     "background: Rectangle { radius: app.radiusSm; color: Th.reelSpinboxBg; border.width: sb.visualFocus ? Tokens.focusRingWidth : 1; border.color: sb.visualFocus ? Th.borderFocus : Th.reelSpinboxBorder }"),
]


def split_code(line):
    """(code, comment) — the first // outside a string starts the comment."""
    q = None
    i = 0
    while i < len(line):
        c = line[i]
        if q:
            if c == "\\":
                i += 2
                continue
            if c == q:
                q = None
        elif c in "\"'`":
            q = c
        elif c == "/" and line[i + 1:i + 2] == "/":
            return line[:i], line[i:]
        i += 1
    return line, ""


def blank_strings(code):
    return re.sub(r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'', lambda m: '"' + " " * (len(m.group(0)) - 2) + '"', code)


def parse_objects(lines):
    """Per line: the innermost object (type, sizes set on it) the line's text sits in, by a light brace walk."""
    stack, objs, at = [], [], []
    for raw in lines:
        code = blank_strings(split_code(raw)[0])
        line_objs = []
        for j, ch in enumerate(code):
            if ch == "{":
                pre = code[:j]
                m = re.search(r"(?:^\s*|[;{:]\s*)([A-Z]\w*(?:\.[A-Z]\w*)?)\s*$", pre)
                o = {"type": m.group(1) if m else None, "sizes": set(), "radius_decl": False}
                stack.append(o)
                objs.append(o)
            elif ch == "}" and stack:
                stack.pop()
            if stack:
                line_objs.append((j, stack[-1]))
        top = stack[-1] if stack else None
        at.append((line_objs, top))
        for m in re.finditer(r"(?<![\w.])(" + SIZE_PROPS + r")\s*:\s*([0-9.]+)\s*(?=[;}]|$)", code):
            owner = owner_at(line_objs, m.start(), top)
            if owner is not None:
                owner["sizes"].add(float(m.group(2)))
    return at


def owner_at(line_objs, col, top):
    """The object a column of a line belongs to: the last object opened/open before that column on the line."""
    best = None
    for j, o in line_objs:
        if j <= col:
            best = o
    return best if best is not None else top


HOVER = re.compile(r"\bhovered\b|containsMouse|\bhovering\b|\bhover\b")


def sweep_file(path, check):
    name = os.path.basename(path)
    src = open(path, encoding="utf-8").read()
    lines = src.split("\n")
    at = parse_objects(lines)
    changes = []
    out = []
    for i, raw in enumerate(lines):
        code, comment = split_code(raw)
        blanked = blank_strings(code)
        line_objs, top = at[i]
        new = code

        def sub_at(pattern, repl_fn, text, ref):
            # apply on `text` where the match position in `ref` (strings blanked) is real code
            res, last = [], 0
            for m in re.finditer(pattern, ref):
                r = repl_fn(m)
                if r is None:
                    continue
                res.append(text[last:m.start()])
                res.append(r)
                last = m.end()
            res.append(text[last:])
            return "".join(res)

        # radius
        def rad(m):
            v = float(m.group(3))
            if v != int(v) or int(v) not in RADIUS:
                return None
            owner = owner_at(line_objs, m.start(), top)
            decl = m.group(1) is not None
            if not decl:
                if owner is None or owner["type"] not in ("Rectangle", "ThButton", "ThComboBox", "ThTextArea",
                                                          "ThTextField", "ReelButton", "CornerMask", "WidgetCover",
                                                          "ThemeEditorSwatch"):
                    return None
                if 2 * v in owner["sizes"]:
                    return None
            return m.group(0)[:m.start(3) - m.start()] + "Tokens." + RADIUS[int(v)]
        new = sub_at(r"(?<![\w.])(property\s+(?:real|int)\s+)?(radius)\s*:\s*([0-9.]+)(?=\s*(?:[;}]|$))", rad, new, blanked)
        blanked = blank_strings(new)
        # spacing / margins / paddings
        def spc(m):
            v = float(m.group(3))
            if v != int(v) or int(v) not in SPACE:
                return None
            return m.group(0)[:m.start(3) - m.start()] + "Tokens." + SPACE[int(v)]
        new = sub_at(r"(?<![\w])((?:anchors\.|Layout\.)?(" + SPACE_PROPS + r"))\s*:\s*([0-9.]+)(?=\s*(?:[;}]|$))", spc, new, blanked)
        blanked = blank_strings(new)
        # tooltip delays
        def tipd(m):
            v = float(m.group(2))
            if v < 300:
                return None
            return m.group(0)[:m.start(2) - m.start()] + "Tokens.tipDelay"
        new = sub_at(r"(ToolTip\.delay)\s*:\s*([0-9]+)(?=\s*(?:[;}]|$))", tipd, new, blanked)
        new = new.replace("ToolTip.delay: Kirigami.Units.toolTipDelay", "ToolTip.delay: Tokens.tipDelay")
        blanked = blank_strings(new)
        owner = top
        if owner is not None and owner["type"] in ("Controls.ToolTip", "ToolTip", "T.ToolTip"):
            new = sub_at(r"(?<![\w.])(delay)\s*:\s*([0-9]+)(?=\s*(?:[;}]|$))", tipd, new, blanked)
            blanked = blank_strings(new)
        # disabled opacity
        def dis1(m):
            cond = m.group(1)
            if "nabled" not in cond or "!" in cond.replace("!=", ""):
                return None
            return f"opacity: {cond} ? 1 : Tokens.disabledOpacity"
        new = sub_at(r"opacity:\s*([^?;{}]+?)\s*\?\s*1(?:\.0)?\s*:\s*0?\.[0-9]+(?=\s*(?:[;}]|$))", dis1, new, blanked)
        blanked = blank_strings(new)
        def dis2(m):
            cond = m.group(1)
            if not re.search(r"isDisabled|enabled\s*===\s*false|!\s*[\w.]*enabled\b", cond):
                return None
            return f"opacity: {cond} ? Tokens.disabledOpacity : 1"
        new = sub_at(r"opacity:\s*([^?;{}]+?)\s*\?\s*0?\.[0-9]+\s*:\s*1(?:\.0)?(?=\s*(?:[;}]|$))", dis2, new, blanked)
        blanked = blank_strings(new)
        if new != code:
            changes.append((i + 1, code.strip(), new.strip()))
        out.append(new + comment)
    # hover tooltips with no delay: insert one before ToolTip.visible (whole-object view)
    out = add_tip_delays(out, changes)
    # exact table
    text = "\n".join(out)
    for f, old, new in EXACT:
        if f != name:
            continue
        if old in text:
            text = text.replace(old, new)
            changes.append(("exact", old, new))
    if "Tokens." in text and not re.search(r"^import dev\.tinhat\.app\b", text, re.M):
        imps = list(re.finditer(r"^import [^\n]*$", text, re.M))
        at = imps[-1].end() if imps else 0
        text = text[:at] + "\nimport dev.tinhat.app   // Tokens (UI audit ws08)" + text[at:]
        changes.append(("import", "", "import dev.tinhat.app"))
    if text != src and not check:
        open(path, "w", encoding="utf-8").write(text)
    return changes


def add_tip_delays(lines, changes):
    """An object (light brace walk) that sets `X.ToolTip.visible: <hover expr>` and no `ToolTip.delay` gets
    `X.ToolTip.delay: Tokens.tipDelay; ` right before the visible assignment."""
    stack = []
    objs = []
    vis = []
    for i, raw in enumerate(lines):
        code = blank_strings(split_code(raw)[0])
        line_objs = []
        for j, ch in enumerate(code):
            if ch == "{":
                o = {"delay": False, "vis": None}
                stack.append(o)
                objs.append(o)
            elif ch == "}" and stack:
                stack.pop()
            if stack:
                line_objs.append((j, stack[-1]))
        top = stack[-1] if stack else None
        for m in re.finditer(r"((?:\w+\.)*)ToolTip\.delay\s*:", code):
            o = owner_at(line_objs, m.start(), top)
            if o is not None:
                o["delay"] = True
        for m in re.finditer(r"((?:[A-Za-z]\w*\.)*)ToolTip\.visible\s*:\s*([^;{}]*)", code):
            o = owner_at(line_objs, m.start(), top)
            if o is not None and o["vis"] is None:
                o["vis"] = (i, m.start(), m.group(1), m.group(2))
    edits = {}
    for o in objs:
        if o["vis"] is None or o["delay"]:
            continue
        i, col, prefix, expr = o["vis"]
        if not HOVER.search(expr):
            continue
        edits.setdefault(i, []).append((col, prefix))
    for i, cols in edits.items():
        line = lines[i]
        for col, prefix in sorted(cols, reverse=True):
            if line[:col].strip() == "":   # the assignment starts the line: its own line above, same indent
                line = line[:col] + f"{prefix}ToolTip.delay: Tokens.tipDelay\n" + line
            else:
                line = line[:col] + f"{prefix}ToolTip.delay: Tokens.tipDelay; " + line[col:]
        changes.append((i + 1, lines[i].strip(), line.strip()))
        lines[i] = line
    return lines


def main(argv):
    check = "--check" in argv
    owned = "--include-owned" in argv
    verbose = "--verbose" in argv
    args = [a for a in argv if not a.startswith("--")]
    here = os.path.dirname(os.path.abspath(__file__))
    qml = args[0] if args else os.path.normpath(os.path.join(here, "..", "..", "crates", "app", "qml"))
    total = 0
    files = 0
    for fn in sorted(os.listdir(qml)):
        if not fn.endswith(".qml") or fn in SKIP_FILES or (fn in OWNED and not owned):
            continue
        ch = sweep_file(os.path.join(qml, fn), check)
        if ch:
            files += 1
            total += len(ch)
            if verbose or check:
                for c in ch:
                    print(f"{fn}:{c[0]}: {c[1][:110]}\n    -> {c[2][:110]}")
    print(f"ui-tokens sweep: {total} line(s) in {files} file(s) {'would change' if check else 'changed'}")
    return 1 if (check and total) else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
