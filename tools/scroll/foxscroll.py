#!/usr/bin/env python3
"""foxscroll.py — the house scroll behaviour for every scrollable QML view (UI audit ws04).

Every ListView / GridView / Flickable / ScrollView / TableView in crates/app/qml should scroll like the chat timeline
(FoxWheel: a fixed, eased distance per mouse-wheel notch, 1:1 for touchpads, hard stops at the ends) and show the
house scroll bar (FoxScrollBar). This tool finds them, applies that, and fails the build on a bare one.

  foxscroll.py inventory [--json]   list every scrollable view and what it uses today
  foxscroll.py sweep [--dry-run]    add FoxWheel {} and FoxScrollBar to every view that lacks them (re-runnable:
                                    a second run changes nothing; run it again after merging other branches)
  foxscroll.py lint                 exit 1 if a scrollable view lacks either and is not allow-listed

The allow-list (tools/scroll/allow.json) names views that are deliberately different, each with a reason. Keys are
"<file>#<id>" (or "<file>@<Type>#<n>" for a view without an id: the n-th view of that type in the file, counting
from 1).

How a view counts as handled:
  wheel   a `FoxWheel` child, or its own WheelHandler (the timeline: ConversationView#msgView), or the view is not
          interactive (`interactive: false`: an outer view scrolls it), or it is inside a view that has FoxWheel
          and scrolls the same way (nested non-interactive lists).
  bar     `ScrollBar.vertical: FoxScrollBar` (any qualifier), or a horizontal-only view with
          `ScrollBar.horizontal: FoxScrollBar`, or `ScrollBar.vertical: null`-style opt-out in the allow-list.

Python 3 standard library only; runs anywhere (no Qt needed).
"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
QML = os.path.join(REPO, "crates", "app", "qml")
ALLOW = os.path.join(HERE, "allow.json")

SCROLLABLE = {"ListView", "GridView", "Flickable", "ScrollView", "TableView", "TreeView", "ScrollablePage"}
# The wheel component and the bar component this tool installs.
WHEEL = "FoxWheel"
BAR = "FoxScrollBar"


# ---------------------------------------------------------------------------------------------------------------
# A small QML scanner: enough structure to find object declarations, their braces and their direct members.
# Strings, template strings, regexes-in-practice and comments are skipped so braces inside them never count.
# ---------------------------------------------------------------------------------------------------------------
def mask(text):
    """Same length as text, with comments and string bodies replaced by spaces (newlines kept)."""
    out = list(text)
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i)
            j = n if j < 0 else j
            for k in range(i, j):
                out[k] = " "
            i = j
        elif c == "/" and i + 1 < n and text[i + 1] == "*":
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            for k in range(i, j):
                if out[k] != "\n":
                    out[k] = " "
            i = j
        elif c in "\"'`":
            q = c
            j = i + 1
            while j < n and text[j] != q:
                if text[j] == "\\":
                    j += 1
                elif text[j] == "\n" and q != "`":
                    break
                j += 1
            for k in range(i + 1, min(j, n)):
                if out[k] != "\n":
                    out[k] = " "
            i = j + 1
        else:
            i += 1
    return "".join(out)


OBJ_RE = re.compile(r"(?<![\w.])((?:[A-Za-z_]\w*\.)*[A-Z]\w*)\s*\{")


class Obj:
    def __init__(self, file, type_, start, open_, close, parent):
        self.file, self.type, self.start, self.open, self.close, self.parent = file, type_, start, open_, close, parent
        self.children = []

    @property
    def base(self):
        return self.type.split(".")[-1]


def parse(path, text=None):
    text = open(path, encoding="utf-8").read() if text is None else text
    m = mask(text)
    # brace pairs
    pairs, stack = {}, []
    for i, c in enumerate(m):
        if c == "{":
            stack.append(i)
        elif c == "}" and stack:
            pairs[stack.pop()] = i
    objs = []
    for mo in OBJ_RE.finditer(m):
        # An object declaration starts a statement: preceded by start, '{', '}', ';', newline or ':' (property value)
        # or '[' / ',' (list property). JS blocks (`if (…) {`, `function f() {`) are preceded by ')' or a keyword.
        k = mo.start() - 1
        while k >= 0 and m[k] in " \t":
            k -= 1
        if k >= 0 and m[k] not in "{};\n:[,":
            continue
        tname = mo.group(1)
        if tname.split(".")[-1] in ("Component",) and False:
            continue
        open_ = mo.end() - 1
        if open_ not in pairs:
            continue
        objs.append(Obj(path, tname, mo.start(), open_, pairs[open_], None))
    objs.sort(key=lambda o: o.open)
    st = []
    for o in objs:
        while st and not (st[-1].open < o.open < st[-1].close):
            st.pop()
        o.parent = st[-1] if st else None
        if o.parent:
            o.parent.children.append(o)
        st.append(o)
    return text, m, objs


def direct_body(m, o):
    """The object's own text with every nested object's body blanked (direct members only)."""
    body = list(m[o.open + 1:o.close])
    for ch in o.children:
        for k in range(ch.open + 1 - (o.open + 1), ch.close - (o.open + 1)):
            if body[k] != "\n":
                body[k] = " "
    return "".join(body)


def line_of(text, pos):
    return text.count("\n", 0, pos) + 1


def prop(body, name):
    mo = re.search(r"(?:^|[;{\n])\s*" + re.escape(name) + r"\s*:\s*([^;\n]*)", body)
    return mo.group(1).strip() if mo else None


def view_info(text, m, o, counters):
    body = direct_body(m, o)
    oid = prop(body, "id")
    counters[o.base] = counters.get(o.base, 0) + 1
    rel = os.path.relpath(o.file, QML)
    key = f"{rel}#{oid}" if oid else f"{rel}@{o.base}#{counters[o.base]}"
    vbar = re.search(r"ScrollBar\.vertical\s*:\s*((?:[\w]+\.)*[A-Za-z_]\w*)", m[o.open:o.close])
    hbar = re.search(r"ScrollBar\.horizontal\s*:\s*((?:[\w]+\.)*[A-Za-z_]\w*)", m[o.open:o.close])
    # only count bar assignments that are direct members (not a nested view's)
    vb = hb = None
    for mo, slot in ((vbar, "v"), (hbar, "h")):
        if not mo:
            continue
        pos = o.open + mo.start()
        owner = innermost(o, pos)
        if owner is o:
            if slot == "v":
                vb = mo.group(1)
            else:
                hb = mo.group(1)
    # A bar attached inside the ScrollView's ScrollBar.vertical ... is also direct; nested views have their own.
    for slot in ("v", "h"):
        pass
    kids = [c.base for c in o.children]
    own_wheel = "WheelHandler" in kids
    fox_wheel = WHEEL in kids
    interactive = prop(body, "interactive")
    orient = prop(body, "orientation") or prop(body, "flickableDirection")
    return {
        "key": key, "file": rel, "line": line_of(text, o.start), "type": o.base, "id": oid,
        "vbar": vb, "hbar": hb, "foxWheel": fox_wheel, "ownWheel": own_wheel,
        "interactive": interactive, "orientation": orient,
        "boundsBehavior": prop(body, "boundsBehavior"),
        "anc": [a.base for a in ancestors(o)],
    }


def innermost(o, pos):
    for c in o.children:
        if c.open < pos < c.close:
            return innermost(c, pos)
        if c.start <= pos <= c.open:
            return o
    return o


def ancestors(o):
    out, p = [], o.parent
    while p:
        out.append(p)
        p = p.parent
    return out


def qml_files():
    out = []
    for root, _, files in os.walk(QML):
        for f in files:
            if f.endswith(".qml"):
                out.append(os.path.join(root, f))
    return sorted(out)


def scan(path_filter=None):
    views = []
    for f in qml_files():
        if path_filter and f not in path_filter:
            continue
        text, m, objs = parse(f)
        views += scan_file(f, text, m, objs)
    return views


def is_pair_flick(o):
    """A Flickable that is a ScrollView's content (its direct child, or `contentItem: Flickable { … }`)."""
    return o.base == "Flickable" and o.parent is not None and o.parent.base == "ScrollView"


def scan_file(f, text, m, objs):
    views, counters = [], {}
    for o in objs:
        if o.base in SCROLLABLE:
            v = view_info(text, m, o, counters)
            v["insideView"] = next((a.base for a in ancestors(o) if a.base in SCROLLABLE), None)
            v["pairBar"] = is_pair_flick(o)
            pf = [c for c in o.children if is_pair_flick(c)] if o.base == "ScrollView" else []
            v["pairWheel"] = bool(pf) and all(WHEEL in [g.base for g in c.children] for c in pf)
            v["_obj"] = o
            views.append(v)
    return views


def load_allow():
    if not os.path.exists(ALLOW):
        return {}
    return json.load(open(ALLOW, encoding="utf-8"))


def horizontal(v):
    o = (v["orientation"] or "")
    return "Horizontal" in o and "Vertical" not in o


def is_fox(name):
    return bool(name) and name.split(".")[-1] == BAR


def status(v, allow):
    """('ok'|'allowed'|'missing', what is missing)."""
    a = allow.get(v["key"], {})
    miss = []
    non_interactive = (v["interactive"] or "").strip() == "false"
    # wheel: FoxWheel; or (a ScrollView given its own Flickable) that Flickable has it; a view's own WheelHandler only
    # with an allow-list reason
    if not (v["foxWheel"] or non_interactive or v.get("pairWheel") or a.get("wheel")):
        miss.append("wheel" + (" (own WheelHandler: allow-list it or use FoxWheel)" if v["ownWheel"] else ""))
    bar = v["hbar"] if horizontal(v) else v["vbar"]
    # bar: FoxScrollBar; a Flickable that is a ScrollView's content uses the ScrollView's bar
    if not (is_fox(bar) or non_interactive or v.get("pairBar") or a.get("bar")):
        miss.append("bar")
    if not miss:
        return ("allowed" if a else "ok"), []
    return "missing", miss


def cmd_inventory(argv):
    views = scan()
    allow = load_allow()
    if "--json" in argv:
        for v in views:
            v["status"], v["missing"] = status(v, allow)
        for v in views:
            v.pop("_obj", None)
        json.dump(views, sys.stdout, indent=1)
        print()
        return 0
    files = sorted({v["file"] for v in views})
    print(f"{len(views)} scrollable views in {len(files)} files")
    for v in views:
        st, miss = status(v, allow)
        print(f"{v['file']}:{v['line']}\t{v['type']}\t{v['id'] or '-'}\tvbar={v['vbar']}\thbar={v['hbar']}\t"
              f"wheel={'Fox' if v['foxWheel'] else ('own' if v['ownWheel'] else '-')}\tinteractive={v['interactive']}\t"
              f"orient={v['orientation']}\tin={v['insideView']}\t{st} {','.join(miss)}")
    return 0


def cmd_lint(argv):
    views = scan()
    allow = load_allow()
    keys = {v["key"] for v in views}
    bad = 0
    for v in views:
        st, miss = status(v, allow)
        if st == "missing":
            bad += 1
            print(f"SCROLL-LINT FAIL: {v['file']}:{v['line']} {v['type']} {v['id'] or ''} lacks {' + '.join(miss)} "
                  f"(add `{WHEEL} {{}}` / `ScrollBar.vertical: {BAR} {{}}` — run tools/scroll/foxscroll.py sweep — "
                  f"or allow-list {v['key']} in tools/scroll/allow.json with a reason)")
    for k, a in allow.items():
        if not a.get("reason"):
            bad += 1
            print(f"SCROLL-LINT FAIL: allow-list entry {k} has no reason")
        if k not in keys:
            bad += 1
            print(f"SCROLL-LINT FAIL: allow-list entry {k} matches no scrollable view (stale; remove it)")
    print(f"scroll-lint: {len(views)} views, {bad} problem(s)")
    return 1 if bad else 0


STOCK_BAR_RE = re.compile(r"((?:\w+\.)?ScrollBar\.(?:vertical|horizontal)\s*:\s*)((?:\w+\.)?ScrollBar)(\s*\{)")


def controls_alias(text):
    mo = re.search(r"^import QtQuick\.Controls\s+as\s+(\w+)", text, re.M)
    if mo:
        return mo.group(1)
    mo = re.search(r"^import QtQuick\.Templates\s+as\s+(\w+)", text, re.M)
    return mo.group(1) if mo else None


def member_indent(text, o):
    """Indentation of the object's members (its first member line), else its own line's + 4."""
    body = text[o.open + 1:o.close]
    for ln in body.split("\n")[1:]:
        if ln.strip() and not ln.strip().startswith("}"):
            return re.match(r"[ \t]*", ln).group(0)
    own = text[text.rfind("\n", 0, o.start) + 1:o.start]
    return re.match(r"[ \t]*", own).group(0) + "    "


def plan_file(f, allow):
    """The edits (pos, delete-length, insert) the sweep makes in one file, and notes for views it cannot do."""
    text, m, objs = parse(f)
    alias = controls_alias(text)
    edits, notes = [], []
    for v in scan_file(f, text, m, objs):
        st, miss = status(v, allow)
        if st != "missing":
            continue
        o = v.pop("_obj")
        one_line = "\n" not in text[o.open:o.close]
        if any(x == "bar" for x in miss):
            # a stock bar: same attachment, the house type
            seg = m[o.open:o.close]
            done = False
            for mo in STOCK_BAR_RE.finditer(seg):
                pos = o.open + mo.start(2)
                if innermost(o, pos) is o:
                    edits.append((pos, len(mo.group(2)), BAR))
                    done = True
                    break
            if not done:
                if not alias:
                    notes.append(f"{v['key']}: no QtQuick.Controls/Templates import; add the bar by hand")
                elif one_line:
                    notes.append(f"{v['key']}: one-line view; add the bar by hand")
                else:
                    slot = "horizontal" if horizontal(v) else "vertical"
                    ind = member_indent(text, o)
                    line = f"{ind}{alias}.ScrollBar.{slot}: {BAR} {{}}\n"
                    # after the id line when there is one, else first member
                    body = text[o.open + 1:o.close]
                    mo = re.search(r"\n([ \t]*)id:\s*\w+[^\n]*\n", body)
                    pos = o.open + 1 + (mo.end() if mo and innermost(o, o.open + 1 + mo.start(1)) is o else body.find("\n") + 1)
                    edits.append((pos, 0, line))
        if any(x.startswith("wheel") for x in miss):
            if v["ownWheel"]:
                notes.append(f"{v['key']}: has its own WheelHandler; move it to FoxWheel or allow-list it (by hand)")
            elif one_line:
                notes.append(f"{v['key']}: one-line view; add FoxWheel by hand")
            elif v["type"] == "ScrollView" and any(is_pair_flick(c) for c in o.children):
                pass   # its Flickable gets FoxWheel (it is a view of its own in this list)
            else:
                ind = member_indent(text, o)
                # last member: in a ScrollView the first child must stay the content
                close_line_start = text.rfind("\n", 0, o.close) + 1
                if text[close_line_start:o.close].strip():
                    notes.append(f"{v['key']}: closing brace shares a line; add FoxWheel by hand")
                else:
                    edits.append((close_line_start, 0, f"{ind}{WHEEL} {{}}\n"))
    return text, edits, notes


def cmd_sweep(argv):
    dry = "--dry-run" in argv
    allow = load_allow()
    total, notes = 0, []
    for f in qml_files():
        text, edits, n = plan_file(f, allow)
        notes += n
        if not edits:
            continue
        out = text
        for pos, dl, ins in sorted(edits, key=lambda e: e[0], reverse=True):
            out = out[:pos] + ins + out[pos + dl:]
        total += len(edits)
        print(f"{'would edit' if dry else 'edited'} {os.path.relpath(f, REPO)}: {len(edits)} change(s)")
        if not dry:
            st = os.stat(f)
            with open(f, "w", encoding="utf-8") as fh:
                fh.write(out)
            try:
                os.chown(f, st.st_uid, st.st_gid)
            except OSError:
                pass
    for n in notes:
        print("BY HAND: " + n)
    print(f"sweep: {total} change(s){' (dry run)' if dry else ''}, {len(notes)} left for a person")
    return 0


def main(argv):
    if not argv or argv[0] not in ("inventory", "sweep", "lint"):
        print(__doc__)
        return 2
    return {"inventory": cmd_inventory, "sweep": cmd_sweep, "lint": cmd_lint}[argv[0]](argv[1:])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
