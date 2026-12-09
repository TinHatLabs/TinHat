#!/usr/bin/env python3
"""qml_i18n.py — the desktop app's translation sweep for QML (UI audit ws10c, 2026-12-06; docs/I18N.md).

Re-runnable and idempotent: a literal already inside qsTr()/qsTranslate()/QT_TR_NOOP() is never touched again, so the
integrator can run `wrap` on the merged tree as often as needed.

  qml_i18n.py scan  [--json OUT] [FILES|DIRS…]   count literals per class; nothing is written
  qml_i18n.py wrap  [--dry-run] [FILES|DIRS…]    wrap the SAFE user-visible literals in qsTr() in place
  qml_i18n.py hand  [FILES|DIRS…]                the hand-fix list: concatenations (→ "%1".arg()), plurals (→ %n),
                                                 template strings, model arrays, ListElements, unknown-context prose
  qml_i18n.py lint  [--baseline FILE] [--strict] [--write-baseline FILE] [FILES|DIRS…]
                                                 bare user-visible strings; report-only unless --strict, and with a
                                                 baseline only NEW ones count against --strict
  qml_i18n.py bisect --cmd CMD [--from-test TEST] [--record] [FILES|DIRS…]
                                                 on a WRAPPED tree whose test CMD fails: the fewest wraps it needs
                                                 bare (binary search, CMD re-run each step); --record adds them to
                                                 tools/i18n/pins.json, which every later `wrap` honours

Default target: crates/app/qml of the repo this script lives in.

How a literal is classed (a token walker, not a full JS parser: see docs/I18N.md "What the sweep can't see"):
  1. Its SINK is found by walking back from it over the expression it sits in: a QML binding or JS object key
     (`text:`), a property declaration, an assignment (`x.text =`), a `return` (the function's name), a call argument
     (`notify(…)`), an array/ListElement, a comparison/switch case/index (never text), or an unknown statement.
  2. Its VALUE must read like prose: letters, not an icon name, id, key, URL, path, colour, MIME type, format mask.
  3. `wrap` changes only literals whose sink is a known text sink (TEXT_KEYS, TEXT_CALLS, text-named functions'
     returns) AND that stand alone in their expression (no `+` neighbour, not in a template string, not a
     model/ListElement value, not compared). Everything else prose-like goes to the `hand` list.
"""
import argparse
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
DEFAULT_DIR = os.path.join(REPO, "crates", "app", "qml")

# Binding / object-key / property names whose value is shown to a person (last path segment, or the full path).
TEXT_KEYS = {
    "text", "title", "label", "placeholderText", "tip", "tooltip", "toolTip", "description", "dialogTitle",
    "confirmText", "cancelText", "okText", "message", "hint", "body", "placeholder", "shortText", "shortAction",
    "caption", "explanation", "info", "sub", "subtitle", "subTitle", "heading", "accessibleName", "loadingLabel",
    "tileText", "emptyText", "emptyTitle", "emptyBody", "helpText", "headline", "blurb", "summary", "detail",
    "details", "note", "notice", "warning", "error", "status", "statusText", "subText", "subLabel", "titleText",
    "labelText", "buttonText", "actionText", "actionLabel", "primaryText", "secondaryText", "confirmLabel",
    "cancelLabel", "okLabel", "doneText", "question", "prompt", "lead", "line", "line1", "line2", "reason",
    "why", "words", "sentence", "longText", "fullText", "header", "footer", "sectionTitle", "groupTitle",
    "menuText", "tipText", "toolTipText", "ariaLabel", "accessibleDescription", "busyText", "idleText", "badgeText",
    "verb", "noun", "phrase", "chipText", "bannerText", "toastText", "pillText", "hintText", "descText", "about",
}
# Of those, names that also carry state words in this tree (status: "yes", error: "network"): a single lowercase word
# there is a key, not text, so it goes to the review list instead of being wrapped.
WEAK_KEYS = {"status", "error", "reason", "message", "note", "notice", "warning", "info", "detail", "details", "line",
             "line1", "line2", "words", "sub", "verb", "noun", "phrase", "header", "footer", "lead", "why", "summary",
             "body", "label", "about"}
TEXT_PATHS = {"Accessible.name", "Accessible.description", "ToolTip.text", "Controls.ToolTip.text", "QQC2.ToolTip.text",
              "Kirigami.FormData.label", "FormData.label", "section.label"}
# Keys that are never text even when the value looks like it (ids, roles, icons, sources, colours, fonts, names).
NEVER_KEYS = {
    "objectName", "role", "textRole", "valueRole", "icon", "iconName", "icon.name", "icon.source", "source", "color",
    "anchorId", "id", "name", "kind", "tone", "variant", "rowId", "menuName", "islandRef", "ref", "glyph", "fillColor",
    "strokeColor", "sequence", "shortcut", "family", "font.family", "key", "type", "mode", "state", "when", "url",
    "path", "property", "section.property", "tileIcon", "tileId", "side", "roomId", "action", "size", "arrow",
    "rowKind", "style", "group", "category", "format", "inputMask", "validator", "mimeType", "playOnMount", "layoutPinHint",
}
# Functions whose string ARGUMENT is shown to a person (first argument unless noted).
# name -> the argument positions that are text (the others are durations, kinds, callbacks).
TEXT_CALLS = {"showPassiveNotification": {0}, "notify": {0}, "toast": {0}, "showToast": {0}, "flash": {0},
              "announce": {0}, "plain": {0}, "showError": {0}, "showMessage": {0}, "setText": {0}, "pickRoom": {0, 1}}
# camelCase names that end in a text word (summaryText, apiDescription, emptyHint): wrapped when the value is clear prose.
TEXT_SUFFIX_RE = re.compile(r"[a-z0-9](Text|Label|Title|Tip|Tooltip|Hint|Description|Message|Caption|Placeholder|"
                            r"Heading|Subtitle|Body|Prompt|Explanation|Line|Words|Sentence|Blurb|Note)$")
# Functions whose `return "…"` is shown to a person: by name.
TEXT_FN_RE = re.compile(r"(text|label|title|tip|hint|caption|message|summary|desc|word|line|status|reason|phrase|"
                        r"heading|blurb|sub|explain|why|verb|noun|says?|words|prompt|toast|note|notice|name)", re.I)
# Calls that take a key/id/format, not text — a literal there is never wrapped and never reported.
NON_TEXT_CALLS = {"console.log", "console.warn", "console.error", "console.debug", "console.info", "log", "indexOf",
                  "lastIndexOf", "startsWith", "endsWith", "includes", "split", "replace", "join", "match", "search",
                  "value", "setValue", "get", "set", "has", "contains", "resolvedUrl", "formatDate", "formatTime",
                  "formatDateTime", "toLocaleString", "toLocaleDateString", "toLocaleTimeString", "rgba", "hsla",
                  "darker", "lighter", "tint", "createQmlObject", "createComponent", "require", "import",
                  "openUrlExternally", "say", "word", "w", "t", "r2", "invoke", "call", "emit", "send", "setProperty",
                  "property", "hasOwnProperty", "getItem", "setItem", "querySelector", "padStart", "padEnd", "RegExp",
                  "Date", "Number", "parseInt", "parseFloat", "fromCharCode", "charAt", "toLowerCase", "toUpperCase",
                  "trim", "settingsGet", "settingsSet", "pref", "setPref", "track", "mark", "probe", "ev", "event",
                  "trigger", "action", "act", "run", "open", "openSettings", "openPage", "goTo", "go", "show",
                  "setLayout", "setMode", "setPack", "setLayoutStyle", "setNavMode", "litColor", "alpha", "mix",
                  "color", "qsTr", "qsTranslate", "qsTrId", "QT_TR_NOOP", "QT_TRANSLATE_NOOP", "QT_TRID_NOOP"}
WRAP_FUNCS = {"qsTr", "qsTranslate", "qsTrId", "QT_TR_NOOP", "QT_TRANSLATE_NOOP", "QT_TRID_NOOP"}

# --------------------------------------------------------------------------------------------- tokenizer
PUNCT3 = ("===", "!==", ">>>", "**=", "...", "<<=", ">>=", "&&=", "||=", "??=")
PUNCT2 = ("==", "!=", "<=", ">=", "&&", "||", "??", "?.", "=>", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=",
          "^=", "<<", ">>", "**")
KEYWORDS = {"return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do", "else",
            "if", "while", "for", "switch", "var", "let", "const", "function", "yield", "await"}


class Tok:
    __slots__ = ("kind", "val", "start", "end", "nl_before")

    def __init__(self, kind, val, start, end, nl_before):
        self.kind, self.val, self.start, self.end, self.nl_before = kind, val, start, end, nl_before

    def __repr__(self):
        return f"{self.kind}:{self.val!r}"


def tokenize(src):
    toks = []
    i, n = 0, len(src)
    nl = False

    def prev_sig():
        return toks[-1] if toks else None

    def regex_allowed():
        p = prev_sig()
        if p is None:
            return True
        if p.kind in ("str", "num", "tpl", "re"):
            return False
        if p.kind == "id":
            return p.val in KEYWORDS
        return p.val not in (")", "]", "}")

    while i < n:
        c = src[i]
        if c == "\n":
            nl = True; i += 1; continue
        if c in " \t\r\f\v﻿":
            i += 1; continue
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if src.startswith("/*", i):
            j = src.find("*/", i + 2)
            seg = src[i: (n if j < 0 else j + 2)]
            if "\n" in seg:
                nl = True
            i = n if j < 0 else j + 2
            continue
        if c in "\"'":
            j = i + 1
            while j < n and src[j] != c:
                if src[j] == "\\":
                    j += 2
                    continue
                if src[j] == "\n":  # unterminated: QML would refuse it; stop at the line
                    break
                j += 1
            toks.append(Tok("str", src[i: j + 1], i, j + 1, nl)); nl = False
            i = j + 1
            continue
        if c == "`":
            j, depth = i + 1, 0
            while j < n:
                if src[j] == "\\":
                    j += 2; continue
                if src[j] == "`" and depth == 0:
                    break
                if src.startswith("${", j):
                    depth += 1; j += 2; continue
                if src[j] == "}" and depth > 0:
                    depth -= 1
                j += 1
            toks.append(Tok("tpl", src[i: j + 1], i, j + 1, nl)); nl = False
            i = j + 1
            continue
        if c == "/" and regex_allowed():
            j, cls = i + 1, False
            while j < n and src[j] != "\n":
                if src[j] == "\\":
                    j += 2; continue
                if src[j] == "[":
                    cls = True
                elif src[j] == "]":
                    cls = False
                elif src[j] == "/" and not cls:
                    break
                j += 1
            j += 1
            while j < n and (src[j].isalnum()):
                j += 1
            toks.append(Tok("re", src[i:j], i, j, nl)); nl = False
            i = j
            continue
        if c.isdigit() or (c == "." and i + 1 < n and src[i + 1].isdigit()):
            m = re.compile(r"0[xX][0-9a-fA-F_]+|\d[\d_]*\.?\d*(?:[eE][+-]?\d+)?|\.\d+(?:[eE][+-]?\d+)?").match(src, i)
            j = m.end()
            toks.append(Tok("num", src[i:j], i, j, nl)); nl = False
            i = j
            continue
        if c.isalpha() or c in "_$":
            j = i + 1
            while j < n and (src[j].isalnum() or src[j] in "_$"):
                j += 1
            toks.append(Tok("id", src[i:j], i, j, nl)); nl = False
            i = j
            continue
        for p in PUNCT3 + PUNCT2:
            if src.startswith(p, i):
                toks.append(Tok("p", p, i, i + len(p), nl)); nl = False
                i += len(p)
                break
        else:
            toks.append(Tok("p", c, i, i + 1, nl)); nl = False
            i += 1
    return toks


def match_brackets(toks):
    """open index -> close index and back."""
    pair = {}
    stack = []
    opens, closes = {"(": ")", "[": "]", "{": "}"}, {")", "]", "}"}
    for k, t in enumerate(toks):
        if t.kind != "p":
            continue
        if t.val in opens:
            stack.append(k)
        elif t.val in closes:
            if stack:
                o = stack.pop()
                pair[o] = k
                pair[k] = o
    return pair


# --------------------------------------------------------------------------------------------- literal value tests
def unquote(lit):
    body = lit[1:-1]
    try:
        return json.loads('"' + body.replace('\\\'', "'").replace('"', '\\"').replace('\\\\"', '\\"') + '"') \
            if lit[0] == "'" else json.loads(lit)
    except Exception:
        return body


ICON_RE = re.compile(r"^[a-z0-9]+([-_][a-z0-9]+)+(-symbolic)?$")
IDENT_RE = re.compile(r"^[A-Za-z_$][A-Za-z0-9_$]*$")
DOTTED_RE = re.compile(r"^[A-Za-z0-9_$]+(\.[A-Za-z0-9_$\-]+)+$")
NUMUNIT_RE = re.compile(r"^[\d.,:%+\- ]*(px|pt|em|ms|s|x|fps|kbps|Mbps|MB|KB|GB|Hz|kHz|dB)?$")


def is_prose(s, sink_is_text=False):
    """Does this literal read like words a person sees?"""
    if not s or not s.strip():
        return False
    if not re.search(r"[^\W\d_]", s):          # no letter at all: glyphs, digits, punctuation, separators
        return False
    t = s.strip()
    if not re.search(r"[^\W\d_]", re.sub(r"<[^>]*>?", "", t)):   # markup only: "<a href=\"", "</b>"
        return False
    low = t.lower()
    if re.match(r"^(qrc:|file:|https?:|mailto:|matrix:|tinhat:|image:|data:|#[0-9a-f]{3,8}$|rgba?\(|hsla?\()", low):
        return False
    if re.search(r"\.(qml|js|svg|png|jpe?g|webp|gif|ogg|wav|mp3|json|ts|qm|html?|css)$", low):
        return False
    if "/" in t and " " not in t:               # paths, MIME types, a/b keys
        return False
    if t.startswith("<") and t.endswith(">") and len(t) < 12:   # <b>, <br/>
        return False
    if NUMUNIT_RE.match(t):
        return False
    if re.match(r"^[dMyhHmsapAPzt:.,/\- ]+$", t) and re.search(r"(yy|MM|dd|hh|HH|mm|ss)", t):  # date/time masks
        return False
    if " " not in t:
        if ICON_RE.match(t) or DOTTED_RE.match(t):
            return False
        if IDENT_RE.match(t):
            if t[0].islower() and re.search(r"[A-Z_]", t):         # camelCase / snake_case = an id or key
                return False
            if t.isupper() and len(t) > 1 and t not in ("OK", "AFK", "DM", "DMs", "GIF", "ID", "LIVE", "NEW", "AV1"):
                return False                                       # ENUM_LIKE / codes (allow a few UI acronyms)
            if t[0].islower() and not sink_is_text:                # single lowercase word outside a text sink = key
                return False
    return True


# --------------------------------------------------------------------------------------------- sink analysis
class Lit:
    __slots__ = ("file", "line", "col", "tok_index", "lit", "value", "sink", "sink_name", "concat", "plural", "ctx",
                 "wrapped", "in_array", "listelement", "verdict", "why")

    def as_dict(self):
        return {k: getattr(self, k) for k in ("file", "line", "col", "lit", "sink", "sink_name", "concat", "plural",
                                                 "in_array", "listelement", "verdict", "why")}


def is_operator_tok(t):
    return t is not None and t.kind == "p" and t.val not in (")", "]", "}")


def statement_boundary_between(toks, a, b):
    """True when the newline before toks[b] ends a QML statement after toks[a]."""
    if not toks[b].nl_before:
        return False
    ta, tb = toks[a], toks[b]
    if ta.kind == "p" and ta.val not in (")", "]", "}"):
        return False   # previous line ends in an operator / opener / comma: continues
    if ta.kind == "id" and ta.val in KEYWORDS and ta.val not in ("return",):
        return False
    if tb.kind == "p" and tb.val in ("?", ":", "+", "-", "*", "/", "%", "&&", "||", "??", ".", "?.", "===", "!==",
                                     "==", "!=", "<", ">", "<=", ">=", ")", "]", ","):
        return False
    return True


def path_before_colon(toks, c):
    """If toks[c] == ':' is a QML binding / object key / property decl colon, return (name_path, start_index)."""
    k = c - 1
    if k < 0:
        return None
    t = toks[k]
    if t.kind == "str" and k - 1 >= 0 and toks[k - 1].kind == "p" and toks[k - 1].val in ("{", ","):
        return (unquote(t.val), k)   # "quoted key": value
    if t.kind != "id":
        return None
    parts = [t.val]
    k -= 1
    while k >= 1 and toks[k].kind == "p" and toks[k].val == "." and toks[k - 1].kind == "id":
        parts.insert(0, toks[k - 1].val)
        k -= 2
    start = k + 1
    # `property <type> name:` / `readonly property var name:` / `required property …`
    if k >= 1 and toks[k].kind == "id" and toks[k - 1].kind == "id" and toks[k - 1].val == "property":
        return (".".join(parts), k - 1)
    if k >= 0 and toks[k].kind == "id" and toks[k].val == "property":
        return (".".join(parts), k)
    if k >= 0 and toks[k].kind == "p" and toks[k].val == ">" :   # property list<…> name:
        return (".".join(parts), start)
    if k < 0:
        return (".".join(parts), start)
    p = toks[k]
    if p.kind == "p" and p.val in ("{", "}", ";", ","):
        return (".".join(parts), start)
    if p.kind == "id" and p.val == "case":
        return None
    if statement_boundary_between(toks, k, start):
        return (".".join(parts), start)
    return None


def func_name_for(toks, pair, idx):
    """Name of the function whose body contains toks[idx] (`function foo(`, `foo: function(`, `foo = (…) =>`)."""
    k = idx
    while k >= 0:
        t = toks[k]
        if t.kind == "p" and t.val in (")", "]", "}") and k in pair and pair[k] < k:
            k = pair[k] - 1
            continue
        if t.kind == "p" and t.val == "{":
            # body opener? look back for `function name(...)` or `) =>`
            j = k - 1
            if j >= 0 and toks[j].kind == "p" and toks[j].val == "=>":
                j -= 1
                if j >= 0 and toks[j].kind == "p" and toks[j].val == ")" and j in pair:
                    j = pair[j] - 1
                elif j >= 0 and toks[j].kind == "id":
                    j -= 1
                if j >= 0 and toks[j].kind == "p" and toks[j].val in (":", "="):
                    pb = path_before_colon(toks, j) if toks[j].val == ":" else None
                    if pb:
                        return pb[0].split(".")[-1]
                    if j - 1 >= 0 and toks[j - 1].kind == "id":
                        return toks[j - 1].val
                return "<arrow>"
            if j >= 0 and toks[j].kind == "p" and toks[j].val == ")" and j in pair:
                o = pair[j]
                f = o - 1
                if f >= 0 and toks[f].kind == "id" and toks[f].val != "function":
                    if f - 1 >= 0 and toks[f - 1].kind == "id" and toks[f - 1].val == "function":
                        return toks[f].val
                    if toks[f].val in ("if", "for", "while", "switch", "catch", "with"):
                        k = f - 1
                        continue
                    return toks[f].val  # method shorthand
                if f >= 0 and toks[f].kind == "id" and toks[f].val == "function":
                    g = f - 1
                    if g >= 0 and toks[g].kind == "p" and toks[g].val in (":", "="):
                        if toks[g].val == ":":
                            pb = path_before_colon(toks, g)
                            if pb:
                                return pb[0].split(".")[-1]
                        if g - 1 >= 0 and toks[g - 1].kind == "id":
                            return toks[g - 1].val
                    return "<anon>"
            # a block of an if/else/for or a QML object: keep walking outward
        k -= 1
    return None


TERNARY_COLON = "ternary"


def concat_forward(toks, pair, i):
    """Is toks[i] followed, within its own operand chain, by a `+` (also after leaving grouping parens)?"""
    k = i + 1
    n = len(toks)
    while k < n:
        t = toks[k]
        if statement_boundary_between(toks, k - 1, k):
            return False
        if t.kind == "p":
            if t.val in ("(", "[", "{") and k in pair:
                k = pair[k] + 1
                continue
            if t.val in ("+", "+="):
                return True
            if t.val == ")" and k in pair:
                o = pair[k]
                f = o - 1
                if f >= 0 and toks[f].kind == "id" and toks[f].val not in KEYWORDS:
                    return False   # end of a call's argument list
                k += 1             # leaving a grouping paren: the group may itself be an operand of +
                continue
            if t.val in ("]", "}", ",", ";", ":", "?", "=", "=>"):
                return False
        k += 1
    return False


def classify(toks, pair, i):
    """Return (sink, sink_name, concat, plural, in_array, listelement, argpos) for the string token toks[i]."""
    plural = False
    in_array = False
    listelement = False
    commas = 0
    prev = toks[i - 1] if i > 0 else None
    nxt = toks[i + 1] if i + 1 < len(toks) else None
    cmp_ops = ("===", "!==", "==", "!=", "<", ">", "<=", ">=", "in", "instanceof")
    none = (False, False, False, False, 0)
    if prev is not None and ((prev.kind == "p" and prev.val in cmp_ops) or (prev.kind == "id" and prev.val in ("case", "in", "typeof"))):
        return ("compare", None) + none
    if nxt is not None and ((nxt.kind == "p" and nxt.val in cmp_ops) or (nxt.kind == "id" and nxt.val == "in")):
        return ("compare", None) + none
    if nxt is not None and nxt.kind == "p" and nxt.val == ":" and prev is not None and prev.kind == "p" and prev.val in ("{", ","):
        return ("objkey", None) + none
    if nxt is not None and nxt.kind == "p" and nxt.val == "." and i + 2 < len(toks) and toks[i + 2].kind == "id" \
            and toks[i + 2].val in ("indexOf", "includes", "split", "startsWith", "endsWith", "charAt", "length", "repeat"):
        return ("method", toks[i + 2].val) + none
    concat = concat_forward(toks, pair, i)
    k = i - 1
    while k >= 0:
        t = toks[k]
        if k + 1 <= i and statement_boundary_between(toks, k, k + 1):
            return ("statement", None, concat, plural, in_array, False, commas)
        if t.kind == "p" and t.val in (")", "]", "}") and k in pair and pair[k] < k:
            k = pair[k] - 1
            continue
        if t.kind == "p" and t.val == "?":
            cond = toks[max(0, k - 4): k]
            if any(c.kind == "num" and c.val == "1" for c in cond) and any(
                    c.kind == "p" and c.val in ("===", "==", "!==", "!=", ">", "<=") for c in cond):
                plural = True
            k -= 1
            continue
        if t.kind == "p" and t.val in ("+", "+="):
            concat = True
            if t.val == "+=":
                j = k - 1
                return ("assign", toks[j].val if j >= 0 and toks[j].kind == "id" else None, True, plural, in_array, False, 0)
            k -= 1
            continue
        if t.kind == "p" and t.val == ",":
            commas += 1
            k -= 1
            continue
        if t.kind == "p" and t.val == ":":
            pb = path_before_colon(toks, k)
            if pb is not None:
                name = pb[0]
                o = k
                while o >= 0:
                    tt = toks[o]
                    if tt.kind == "p" and tt.val in (")", "]", "}") and o in pair and pair[o] < o:
                        o = pair[o] - 1; continue
                    if tt.kind == "p" and tt.val == "{":
                        listelement = o - 1 >= 0 and toks[o - 1].kind == "id" and toks[o - 1].val == "ListElement"
                        break
                    o -= 1
                return ("key", name, concat, plural, in_array, listelement, 0)
            k -= 1
            continue
        if t.kind == "p" and t.val in ("=", "||=", "??="):
            j = k - 1
            name = toks[j].val if j >= 0 and toks[j].kind == "id" else None
            if j >= 0 and toks[j].kind == "p" and toks[j].val == "]":
                return ("index-assign", None) + none
            return ("assign", name, concat, plural, in_array, False, 0)
        if t.kind == "id" and t.val == "return":
            return ("return", func_name_for(toks, pair, k), concat, plural, in_array, False, 0)
        if t.kind == "p" and t.val == "(":
            f = k - 1
            if f >= 0 and toks[f].kind == "id" and toks[f].val not in KEYWORDS:
                name = toks[f].val
                full = name
                if f - 2 >= 0 and toks[f - 1].kind == "p" and toks[f - 1].val == "." and toks[f - 2].kind == "id":
                    full = toks[f - 2].val + "." + name
                if name in WRAP_FUNCS:
                    return ("wrapped", name, concat, plural, in_array, False, commas)
                return ("call", full, concat, plural, in_array, False, commas)
            if f >= 0 and toks[f].kind == "id" and toks[f].val in ("if", "while", "switch", "for"):
                return ("condition", None) + none
            commas = 0
            k -= 1
            continue
        if t.kind == "p" and t.val == "[":
            f = k - 1
            if f >= 0 and (toks[f].kind in ("id", "str") or (toks[f].kind == "p" and toks[f].val in (")", "]"))) \
                    and not (toks[f].kind == "id" and toks[f].val in KEYWORDS):
                return ("index", None) + none
            in_array = True
            commas = 0
            k -= 1
            continue
        if t.kind == "p" and t.val in ("{", ";"):
            return ("statement", None, concat, plural, in_array, False, 0)
        if t.kind == "p" and t.val == "=>":
            return ("arrow", None, concat, plural, in_array, False, 0)
        k -= 1
    return ("statement", None, concat, plural, in_array, False, 0)


def text_sink_strength(sink, name, argpos):
    """'strong' = wrap any prose; 'weak' = wrap only clear prose (a space, an ellipsis, a capital); None = not a text sink."""
    if sink == "key":
        if name in TEXT_PATHS:
            return "strong"
        last = name.split(".")[-1]
        if name in NEVER_KEYS or last in NEVER_KEYS:
            return None
        if last in TEXT_KEYS:
            return "weak" if last in WEAK_KEYS else "strong"
        if TEXT_SUFFIX_RE.search(last):
            return "weak"
        return None
    if sink == "assign":
        if name in TEXT_KEYS:
            return "weak" if name in WEAK_KEYS else "strong"
        if name and TEXT_SUFFIX_RE.search(name):
            return "weak"
        return None
    if sink == "call":
        last = name.split(".")[-1]
        return "weak" if argpos in TEXT_CALLS.get(last, ()) else None
    if sink == "return":
        ok = bool(name) and name not in ("<anon>", "<arrow>") and bool(TEXT_FN_RE.search(name)) \
            and not re.search(r"(icon|key|id$|Id$|color|colour|url|path|kind|mode|role|style|source|font|theme)", name, re.I)
        return "weak" if ok else None
    return None


def clear_prose(s):
    t = s.strip()
    return " " in t or "\u2026" in t or "…" in t or t[:1].isupper() or not t.isascii()


def never_text_sink(sink, name):
    if sink in ("compare", "objkey", "index", "index-assign", "condition", "method", "wrapped"):
        return True
    if sink == "key":
        last = name.split(".")[-1]
        return name in NEVER_KEYS or last in NEVER_KEYS
    if sink == "call":
        last = name.split(".")[-1]
        return last in NON_TEXT_CALLS or name in NON_TEXT_CALLS
    return False


def analyse(path, src=None):
    if src is None:
        with open(path, encoding="utf-8") as fh:
            src = fh.read()
    toks = tokenize(src)
    pair = match_brackets(toks)
    line_starts = [0] + [m.end() for m in re.finditer("\n", src)]

    def pos(off):
        import bisect
        ln = bisect.bisect_right(line_starts, off)
        return ln, off - line_starts[ln - 1] + 1

    out = []
    in_import = set()
    for k, t in enumerate(toks):   # `import "foo.js" as Bar` and pragma lines are not text
        if t.kind == "id" and t.val in ("import", "pragma") and (k == 0 or t.nl_before):
            j = k + 1
            while j < len(toks) and not toks[j].nl_before:
                in_import.add(j)
                j += 1
    for k, t in enumerate(toks):
        if t.kind not in ("str", "tpl") or k in in_import:
            continue
        L = Lit()
        L.file = path
        L.line, L.col = pos(t.start)
        L.tok_index = k
        L.lit = t.val
        if t.kind == "tpl":
            L.value = t.val[1:-1]
            sink, name, concat, plural, in_array, le, argpos = classify(toks, pair, k)
            concat = True if "${" in t.val else concat
        else:
            L.value = unquote(t.val)
            sink, name, concat, plural, in_array, le, argpos = classify(toks, pair, k)
        L.sink, L.sink_name, L.concat, L.plural, L.in_array, L.listelement = sink, name, concat, plural, in_array, le
        L.wrapped = sink == "wrapped"
        strength = text_sink_strength(sink, name or "", argpos)
        text_sink = strength is not None
        if strength == "weak" and not clear_prose(L.value):
            text_sink = False
        if L.wrapped:
            L.verdict, L.why = "wrapped", "already in " + str(name)
        elif never_text_sink(sink, name or ""):
            L.verdict, L.why = "not-text", f"{sink}:{name}"
        elif not is_prose(L.value, sink_is_text=text_sink):
            L.verdict, L.why = "not-text", "value is not prose"
        elif t.kind == "tpl":
            L.verdict, L.why = "hand", "template string: rewrite as qsTr(\"…%1…\").arg(…)"
        elif text_sink and le:
            L.verdict, L.why = "hand", "ListElement value: QT_TR_NOOP + qsTr at the delegate, or a JS model"
        elif in_array and (text_sink or (sink == "key" and (name or "").split(".")[-1] == "model")):
            L.verdict, L.why = "hand", "array/model value: check the value isn't also compared, then wrap"
        elif text_sink and plural:
            L.verdict, L.why = "hand", "plural: qsTr(\"%n thing(s)\", \"\", n)"
        elif text_sink and concat:
            L.verdict, L.why = "hand", "concatenation: one qsTr(\"…%1…\").arg(…) for the whole sentence"
        elif text_sink:
            L.verdict, L.why = "wrap", f"{sink}:{name}"
        elif plural:
            L.verdict, L.why = "hand", f"plural in unknown context {sink}:{name}"
        elif concat:
            L.verdict, L.why = "hand", f"concatenation in unknown context {sink}:{name}"
        else:
            L.verdict, L.why = "unknown", f"{sink}:{name}"
        out.append(L)
    return src, toks, out


# --------------------------------------------------------------------------------------------- test pins
# Tests and gates that read QML source text (Rust include_str!/code_lines, tools/*.mjs, scripts/*.py|sh) can pin a
# literal exactly as written (`text: "Later"`), or evaluate a block of QML JS in a node vm where qsTr does not exist.
# A literal a test pins is NOT wrapped: it goes to the hand list as "pinned", to be wrapped together with its test.
PIN_SOURCES = (("crates", (".rs",)), ("tools", (".mjs", ".js", ".py")), ("scripts", (".py", ".sh", ".mjs", ".js")))
EVAL_RE = re.compile(r"createContext|runInContext|runInNewContext|new Function|\beval\(")


def _js_regex(body):
    m = re.match(r"^/(.*)/([a-z]*)$", body, re.S)
    if not m:
        return None
    pat, fl = m.group(1), m.group(2)
    pat = pat.replace("(?<", "(?P<").replace("(?P<=", "(?<=").replace("(?P<!", "(?<!").replace("\\/", "/")
    flags = (re.S if "s" in fl else 0) | (re.I if "i" in fl else 0) | (re.M if "m" in fl else 0)
    try:
        return re.compile(pat, flags)
    except re.error:
        return None


_RS_STR = re.compile(r'r(#*)"(.*?)"\1|"((?:[^"\\]|\\.)*)"', re.S)
_TQ = '"' * 3
_PY_STR = re.compile(r'(?:[rRbBuUfF]{0,2})(' + _TQ + r'(.*?)' + _TQ + r"|'''(.*?)'''" + r'|"((?:[^"\\\n]|\\.)*)"'
                     + r"|'((?:[^'\\\n]|\\.)*)')", re.S)


def _unescape(v):
    return v.replace('\\"', '"').replace("\\'", "'").replace("\\n", "\n").replace("\\t", "\t").replace("\\\\", "\\")


def load_pins(repo=REPO):
    """basename.qml -> [(test file, kind 'str'|'re', needle, evaluates)]"""
    pins = {}
    for top, exts in PIN_SOURCES:
        base = os.path.join(repo, top)
        for root, dirs, files in os.walk(base):
            dirs[:] = [d for d in dirs if d not in ("target", "node_modules", "i18n", "testvectors", "qml")]
            for f in files:
                if not f.endswith(exts):
                    continue
                p = os.path.join(root, f)
                try:
                    text = open(p, encoding="utf-8").read()
                except (OSError, UnicodeDecodeError):
                    continue
                targets = set(re.findall(r"([A-Za-z0-9_]+)\.qml", text))
                if not targets:
                    continue
                ev = bool(EVAL_RE.search(text))
                needles = []
                if f.endswith(".rs"):
                    text = re.sub(r"'(?:\\.|[^\\'\n])'", "' '", text)   # char literals ('"') are not string starts
                    for m in _RS_STR.finditer(text):
                        v = m.group(2) if m.group(2) is not None else _unescape(m.group(3) or "")
                        needles.append(("str", v))
                elif f.endswith((".mjs", ".js")):
                    for t in tokenize(text):
                        if t.kind == "str":
                            needles.append(("str", unquote(t.val)))
                        elif t.kind == "tpl" and "${" not in t.val:
                            needles.append(("str", t.val[1:-1]))
                        elif t.kind == "re":
                            r = _js_regex(t.val)
                            if r is not None:
                                needles.append(("re", r))
                else:
                    for m in _PY_STR.finditer(text):
                        v = next((g for g in m.groups()[1:] if g is not None), "")
                        needles.append(("str", _unescape(v)))
                rp = os.path.relpath(p, repo)
                for kind, nd in needles:
                    # a string needle can only be broken by a wrap if it holds a quote that delimits (not an apostrophe)
                    # a bare `text: "` style needle (no word of its own) says nothing about which literal it means
                    if kind == "str" and re.fullmatch(r"""\s*[\w.]*\s*[:=(,]?\s*["']\s*""", nd):
                        continue
                    if kind == "str" and (len(nd) < 3 or not (re.search(r"""(?<![^\W\d_])["']|["'](?![^\W\d_])""", nd)
                                                              or (ev and re.search(r"function |property |id: ", nd)))):
                        continue
                    for tname in targets:
                        pins.setdefault(tname + ".qml", []).append((rp, kind, nd, ev))
    return pins


def _block_end(src, at):
    """From `at`, the end of the QML/JS block that starts on that line (its matching brace), else the end of the line."""
    eol = src.find("\n", at)
    eol = len(src) if eol < 0 else eol
    br = src.find("{", at, eol)
    if br < 0:
        return eol
    depth = 0
    for k in range(br, len(src)):
        if src[k] == "{":
            depth += 1
        elif src[k] == "}":
            depth -= 1
            if depth == 0:
                return k + 1
    return len(src)


def pinned_spans(src, pins_for_file):
    """[(start, end, test file, evaluates)]: the regions of this QML file a test reads."""
    spans = []
    for rp, kind, nd, ev in pins_for_file:
        if kind == "str":
            o = src.find(nd)
            while o >= 0:
                spans.append((o, o + len(nd), rp, False))
                if ev and re.search(r"function |property |id: ", nd):
                    spans.append((o, _block_end(src, o), rp, True))
                o = src.find(nd, o + 1)
        else:
            for m in nd.finditer(src):
                if m.end() > m.start():
                    spans.append((m.start(), m.end(), rp, ev))
    return spans


def apply_pins(src, toks, lits, spans):
    """A `wrap` literal a test pins becomes `pinned`: a needle that crosses its quotes, or any region a test evaluates."""
    for L in lits:
        if L.verdict != "wrap":
            continue
        t = toks[L.tok_index]
        for a, b, rp, ev in spans:
            if b <= t.start or a >= t.end:
                continue
            inside = a >= t.start + 1 and b <= t.end - 1
            if ev or not inside:
                L.verdict, L.why = "pinned", f"read by {rp}: wrap it together with that test"
                break


def iter_files(targets):
    if not targets:
        targets = [DEFAULT_DIR]
    for t in targets:
        if os.path.isdir(t):
            for root, _, files in os.walk(t):
                for f in sorted(files):
                    if f.endswith(".qml") or f.endswith(".js"):
                        yield os.path.join(root, f)
        else:
            yield t


GENERATED = {"Th.qml"}   # build.rs writes it from tokens.json: theme names are data, translated with the theme work
PINS_FILE = os.path.join(HERE, "pins.json")


def load_recorded_pins():
    """(basename.qml, literal text) -> the test that needs it bare (found by `bisect`, kept in tools/i18n/pins.json)."""
    if not os.path.exists(PINS_FILE):
        return {}
    with open(PINS_FILE, encoding="utf-8") as fh:
        return {(p["file"], p["text"]): p.get("test", "?") for p in json.load(fh).get("pins", [])}


def collect(targets, use_pins=True):
    res = []
    pins = load_pins() if use_pins else {}
    rec = load_recorded_pins() if use_pins else {}
    for f in sorted(set(iter_files(targets))):
        if os.path.basename(f) in GENERATED:
            continue
        src, toks, lits = analyse(f)
        pf = pins.get(os.path.basename(f))
        if pf:
            apply_pins(src, toks, lits, pinned_spans(src, pf))
        for L in lits:
            t = rec.get((os.path.basename(f), L.value)) if L.verdict == "wrap" else None
            if t:
                L.verdict, L.why = "pinned", f"read by {t} (pins.json): wrap it together with that test"
        res.append((f, src, toks, lits))
    return res


def rel(p):
    try:
        return os.path.relpath(p, REPO)
    except ValueError:
        return p


def cmd_scan(args):
    res = collect(args.targets)
    tot = {}
    per_file = {}
    sinks = {}
    for f, src, toks, lits in res:
        c = {}
        for L in lits:
            c[L.verdict] = c.get(L.verdict, 0) + 1
            tot[L.verdict] = tot.get(L.verdict, 0) + 1
            if L.verdict in ("unknown", "hand", "wrap"):
                key = f"{L.verdict} {L.sink}:{(L.sink_name or '').split('.')[-1] if L.sink in ('key','call') else (L.sink_name or '')}"
                sinks[key] = sinks.get(key, 0) + 1
        per_file[rel(f)] = c
    users = tot.get("wrap", 0) + tot.get("pinned", 0) + tot.get("hand", 0) + tot.get("unknown", 0)
    print(f"files: {len(res)}  string literals: {sum(tot.values())}")
    for k in ("wrapped", "wrap", "pinned", "hand", "unknown", "not-text"):
        print(f"  {k:9s} {tot.get(k, 0)}")
    print(f"  user-visible candidates (wrap+pinned+hand+unknown): {users}; already in qsTr: {tot.get('wrapped', 0)}")
    hand = {}
    for f, src, toks, lits in res:
        for L in lits:
            if L.verdict == "hand":
                hand[L.why.split(":")[0]] = hand.get(L.why.split(":")[0], 0) + 1
    print("  hand-fix kinds: " + ", ".join(f"{k}={v}" for k, v in sorted(hand.items(), key=lambda x: -x[1])))
    if args.sinks:
        for k, v in sorted(sinks.items(), key=lambda x: -x[1])[: args.sinks]:
            print(f"    {v:5d}  {k}")
    if args.json:
        with open(args.json, "w") as fh:
            json.dump({"totals": tot, "files": per_file,
                       "literals": [dict(L.as_dict(), file=rel(L.file)) for _, _, _, ls in res for L in ls
                                    if L.verdict != "not-text"]}, fh, indent=1, ensure_ascii=False)
    return 0


def apply_wrap(src, toks, lits):
    out = src
    n = 0
    for L in sorted((L for L in lits if L.verdict == "wrap"), key=lambda L: -toks[L.tok_index].start):
        t = toks[L.tok_index]
        out = out[: t.start] + "qsTr(" + t.val + ")" + out[t.end:]
        n += 1
    return out, n


def cmd_wrap(args):
    total = 0
    files = 0
    for f, src, toks, lits in collect(args.targets):
        new, n = apply_wrap(src, toks, lits)
        if n:
            files += 1
            total += n
            if not args.dry_run:
                with open(f, "w", encoding="utf-8") as fh:
                    fh.write(new)
            if args.verbose:
                print(f"{rel(f)}: {n}")
    print(f"wrap: {total} literal(s) in {files} file(s){' (dry run)' if args.dry_run else ''}")
    return 0


def cmd_hand(args):
    for f, src, toks, lits in collect(args.targets):
        for L in lits:
            if L.verdict in ("hand", "pinned") or (args.unknown and L.verdict == "unknown"):
                v = L.lit if len(L.lit) < 90 else L.lit[:87] + "…"
                print(f"{rel(f)}:{L.line}:{L.col}: [{L.verdict}] {L.why} :: {v}")
    return 0


def lint_items(res):
    items = []
    for f, src, toks, lits in res:
        for L in lits:
            if L.verdict in ("wrap", "hand", "pinned"):
                items.append((rel(f), L.value, L.verdict))
    return items


def cmd_lint(args):
    res = collect(args.targets)
    items = lint_items(res)
    if args.write_baseline:
        counts = {}
        for f, v, _ in items:
            counts.setdefault(f, {})
            counts[f][v] = counts[f].get(v, 0) + 1
        with open(args.write_baseline, "w", encoding="utf-8") as fh:
            json.dump({"about": "qml_i18n.py lint baseline: bare user-visible strings per file at the time it was written "
                                "(docs/I18N.md). New ones beyond these counts are reported.", "files": counts},
                      fh, indent=1, ensure_ascii=False, sort_keys=True)
        print(f"i18n-lint: baseline written ({len(items)} bare strings)")
        return 0
    base = {}
    if args.baseline and os.path.exists(args.baseline):
        with open(args.baseline, encoding="utf-8") as fh:
            base = json.load(fh).get("files", {})
    seen = {}
    new = []
    for f, v, verdict in items:
        seen.setdefault(f, {})
        seen[f][v] = seen[f].get(v, 0) + 1
        if seen[f][v] > base.get(f, {}).get(v, 0):
            new.append((f, v, verdict))
    by_line = {}
    for f, src, toks, lits in res:
        for L in lits:
            if L.verdict in ("wrap", "hand", "pinned"):   # bare ones only: a wrapped twin is not the new string
                by_line.setdefault((rel(f), L.value), []).append(L.line)
    for f, v, verdict in new:
        lines = by_line.get((f, v), ["?"])
        print(f"I18N {'FAIL' if args.strict else 'REPORT'}: {f}:{lines[-1]}: bare user-visible string ({verdict}): {json.dumps(v, ensure_ascii=False)[:100]}")
    mode = "strict" if args.strict else "report-only"
    print(f"i18n-lint ({mode}): {len(items)} bare user-visible strings, {len(new)} new vs the baseline"
          f"{'' if base else ' (no baseline: all count as new)'}")
    return 1 if (args.strict and new) else 0


def wrapped_calls(src):
    """[(start, end, literal token text)] of every single-literal qsTr("…") call in src."""
    toks = tokenize(src)
    out = []
    for k in range(len(toks) - 3):
        if toks[k].kind == "id" and toks[k].val == "qsTr" and toks[k + 1].val == "(" and toks[k + 2].kind == "str" \
                and toks[k + 3].kind == "p" and toks[k + 3].val == ")":
            out.append((toks[k].start, toks[k + 3].end, toks[k + 2].val))
    return out


def cmd_bisect(args):
    """Find the fewest qsTr() wraps whose removal makes CMD pass again (CMD must pass on the unwrapped tree), and record
    them in pins.json. Assumes removing a wrap never makes a test fail (true for tests that read QML source)."""
    import subprocess
    files = sorted(set(iter_files(args.targets)))
    if args.from_test:
        names = set(re.findall(r"([A-Za-z0-9_]+)\.qml", open(args.from_test, encoding="utf-8").read()))
        files = [f for f in files if os.path.basename(f)[:-4] in names]
    orig = {f: open(f, encoding="utf-8").read() for f in files}
    cands = [(f, a, b, lit) for f in files for (a, b, lit) in wrapped_calls(orig[f])]
    runs = [0]

    def state(unwrap):
        by = {}
        for c in unwrap:
            by.setdefault(c[0], []).append(c)
        for f in files:
            s = orig[f]
            for (_, a, b, lit) in sorted(by.get(f, []), key=lambda c: -c[1]):
                s = s[:a] + lit + s[b:]
            with open(f, "w", encoding="utf-8") as fh:
                fh.write(s)

    def passes(unwrap):
        state(unwrap)
        runs[0] += 1
        r = subprocess.run(args.cmd, shell=True, cwd=REPO, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                           timeout=args.timeout)
        return r.returncode == 0

    try:
        print(f"bisect: {len(cands)} wrapped literal(s) in {len(files)} file(s); cmd: {args.cmd}")
        if passes([]):
            print("bisect: CMD passes with every wrap in place: nothing to pin")
            return 0
        if not passes(cands):
            print("bisect: CMD fails even with every wrap removed: not caused by the wraps")
            return 1
        found = []
        rest = list(cands)
        while not passes(found):
            lo, hi = 1, len(rest)
            while lo < hi:
                mid = (lo + hi) // 2
                if passes(found + rest[:mid]):
                    hi = mid
                else:
                    lo = mid + 1
            found.append(rest[lo - 1])
            rest = rest[:lo - 1]
        print(f"bisect: {len(found)} wrap(s) the test needs bare ({runs[0]} runs):")
        test = args.test_name or args.from_test or args.cmd
        new = []
        for (f, a, b, lit) in found:
            print(f"  {rel(f)}: {lit}")
            new.append({"file": os.path.basename(f), "text": unquote(lit), "test": test})
        if args.record:
            data = {"about": "Literals the sweep must leave bare until their test reads qsTr() (qml_i18n.py bisect). "
                             "Wrap each together with its test, then delete its entry.", "pins": []}
            if os.path.exists(PINS_FILE):
                data = json.load(open(PINS_FILE, encoding="utf-8"))
            have = {(p["file"], p["text"]) for p in data["pins"]}
            data["pins"] += [p for p in new if (p["file"], p["text"]) not in have]
            data["pins"].sort(key=lambda p: (p["file"], p["text"]))
            with open(PINS_FILE, "w", encoding="utf-8") as fh:
                json.dump(data, fh, indent=1, ensure_ascii=False)
                fh.write("\n")
            print(f"bisect: recorded in {rel(PINS_FILE)}")
        return 0
    finally:
        state([])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("scan"); s.add_argument("--json"); s.add_argument("--sinks", type=int, default=0)
    s.add_argument("targets", nargs="*"); s.set_defaults(fn=cmd_scan)
    w = sub.add_parser("wrap"); w.add_argument("--dry-run", action="store_true"); w.add_argument("-v", "--verbose", action="store_true")
    w.add_argument("targets", nargs="*"); w.set_defaults(fn=cmd_wrap)
    h = sub.add_parser("hand"); h.add_argument("--unknown", action="store_true"); h.add_argument("targets", nargs="*")
    h.set_defaults(fn=cmd_hand)
    li = sub.add_parser("lint"); li.add_argument("--baseline"); li.add_argument("--strict", action="store_true")
    li.add_argument("--write-baseline"); li.add_argument("targets", nargs="*"); li.set_defaults(fn=cmd_lint)
    bi = sub.add_parser("bisect"); bi.add_argument("--cmd", required=True); bi.add_argument("--from-test")
    bi.add_argument("--test-name"); bi.add_argument("--record", action="store_true")
    bi.add_argument("--timeout", type=int, default=300); bi.add_argument("targets", nargs="*"); bi.set_defaults(fn=cmd_bisect)
    a = ap.parse_args()
    sys.exit(a.fn(a))


if __name__ == "__main__":
    main()
