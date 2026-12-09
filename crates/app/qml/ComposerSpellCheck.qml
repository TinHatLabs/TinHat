// ComposerSpellCheck — spell checking in the message composer (UI audit ws10b, docs/SPELLCHECK.md). Sits inside the
// composer's TextArea (anchors.fill) and owns three things:
//   • the underline: misspelled words get a wavy line under them (state.dangerBright); the text itself is untouched.
//     The word being typed (the caret at its end) waits until you move on. Links, @mentions, :emoji:, `code`,
//     e-mail addresses, ALL-CAPS words, words with digits and one-letter words are never checked (spellWords below).
//   • the composer's right-click / Menu-key menu (the same on every Qt style): up to five suggestions, "Add … to
//     dictionary", then Undo / Redo / Cut / Copy / Paste / Select all and the "Check spelling" switch.
//   • the settings: Settings → Appearance → Spelling ("Check spelling as you type", pref `spell-check`, default on;
//     "Spelling language", pref `spell-lang`, "" = the system's) and your own words (blob `spell-words`).
// The checking itself is ComposerSpellBackend (Sonnet), loaded by a Loader: no Sonnet module = no spell check, never a
// broken composer. Nothing typed is logged or sent anywhere; checked words are cached in memory for this window only.
import QtQuick
import QtQuick.Controls as Controls
import dev.tinhat.app   // Th, LinkGate

Item {
    id: sc
    /** The composer (a TextArea). */
    required property Item target
    /** The app (settings + the shared spelling prefs); null in tests (then the local properties below are used). */
    property var app: null
    /** Paste through the composer's own path (images become attachments); returns true when it handled the paste. */
    property var pasteHandler: null
    /** Names picked from the @mention list: "@Name" spans are never checked. */
    property var mentionNames: []

    readonly property bool on: sc.app ? sc.app.mSpellCheck !== false : sc._localOn
    readonly property string lang: sc.app ? String(sc.app.mSpellLang || "") : ""
    readonly property var personal: sc.app && sc.app.mSpellWords ? sc.app.mSpellWords : sc._localWords
    property bool _localOn: true
    property var _localWords: []

    readonly property var backend: loader.status === Loader.Ready ? loader.item : null
    /** A checker with a dictionary is loaded. */
    readonly property bool available: sc.backend !== null && sc.backend.ready
    /** The Sonnet module is missing (spell check can't run in this build). */
    readonly property bool missing: loader.status === Loader.Error

    // ---- the checked words of the last scan: [{ s, e, w, bad }] and the underline segments [{ x, y, w }]
    property var words: []
    property var marks: []
    property var _cache: ({})
    property int _cacheSize: 0

    function setOn(v) {
        if (sc.app) { sc.app.mSpellCheck = !!v; sc.app.settings.applyUiPref("spell-check", v ? "1" : "0") }
        else sc._localOn = !!v
    }
    function addWord(w) {
        w = String(w)
        if (w.length === 0 || w.length > 64 || sc.personal.indexOf(w) >= 0) return
        var next = sc.personal.concat([w]).slice(-2000)
        if (sc.app) { sc.app.mSpellWords = next; sc.app.settings.applyUiBlob("spell-words", JSON.stringify(next)) }
        else sc._localWords = next
        sc.scan()
    }
    function isBad(w) {
        if (sc.personal.indexOf(w) >= 0 || sc.personal.indexOf(w.toLowerCase()) >= 0) return false
        var c = sc._cache[w]
        if (c === undefined) {
            if (sc._cacheSize > 5000) { sc._cache = ({}); sc._cacheSize = 0 }
            c = sc.backend.misspelled(w)
            sc._cache[w] = c; sc._cacheSize++
        }
        return c
    }
    function _resetCache() { sc._cache = ({}); sc._cacheSize = 0 }

    // BEGIN spell-words pure (tools/spell-words-test.mjs runs this block on testvectors/spell-words/vectors.json)
    // The words of `text` to check: [{ s, e, w }] (UTF-16 offsets, e exclusive). Skipped: links, e-mail addresses,
    // @mentions (and the picked "@Display Name" spans in `names`), #room:aliases, :emoji: codes, `code` and ```blocks```,
    // ALL-CAPS words, words with a digit or an underscore, one-letter words, and the word the caret is at the end of
    // (still being typed). Apostrophes inside a word belong to it ("don't"); hyphens split ("well-known" = 2 words).
    function spellWords(text, caret, names) {
        text = String(text || "")
        var skip = []
        function mark(re) { re.lastIndex = 0; var m; while ((m = re.exec(text)) !== null) { skip.push([m.index, m.index + m[0].length]); if (m[0].length === 0) re.lastIndex++ } }
        mark(/```[\s\S]*?(?:```|$)/g)
        mark(/`[^`\n]*`/g)
        mark(/\b(?:[a-z][a-z0-9+.-]*:\/\/|www\.)\S+/gi)
        mark(/[^\s@<>()]+@[^\s@<>()]+\.[^\s@<>()]+/g)
        mark(/[@#!+][^\s:]*:[^\s]+/g)
        mark(/(?:^|\s)@\S+/g)
        mark(/:[a-z0-9_+-]+:/gi)
        var ns = names || []
        for (var n = 0; n < ns.length; n++) {
            var tag = "@" + String(ns[n]), from = 0, at
            if (tag.length < 2) continue
            while ((at = text.indexOf(tag, from)) >= 0) { skip.push([at, at + tag.length]); from = at + tag.length }
        }
        function skipped(s, e) { for (var k = 0; k < skip.length; k++) if (s < skip[k][1] && e > skip[k][0]) return true; return false }
        var out = []
        var re = /[A-Za-zÀ-ÖØ-öø-ɏͰ-ϿЀ-ӿḀ-ỿ0-9_]+(?:['’][A-Za-zÀ-ÖØ-öø-ɏͰ-ϿЀ-ӿḀ-ỿ]+)*/g
        var m2
        while ((m2 = re.exec(text)) !== null) {
            var w = m2[0], s = m2.index, e = s + w.length
            if (w.length < 2 || /[0-9_]/.test(w)) continue
            if (w === w.toUpperCase() && w !== w.toLowerCase()) continue
            if (caret === e) continue   // still being typed: checked once the caret moves on
            if (skipped(s, e)) continue
            out.push({ s: s, e: e, w: w })
            if (out.length >= 400) break
        }
        return out
    }
    // END spell-words pure

    /** Re-check the composer's text and lay the underlines out again (debounced by the timer below). */
    function scan() {
        if (!sc.on || !sc.available || !sc.target) { sc.words = []; sc.marks = []; return }
        var ws = sc.spellWords(sc.target.text, sc.target.cursorPosition, sc.mentionNames)
        var segs = []
        for (var i = 0; i < ws.length; i++) {
            ws[i].bad = sc.isBad(ws[i].w)
            if (!ws[i].bad) continue
            var a = sc.target.positionToRectangle(ws[i].s), b = sc.target.positionToRectangle(ws[i].e)
            var base = a.y + a.height - 1
            if (Math.abs(b.y - a.y) < 1) segs.push({ x: a.x, y: base, w: Math.max(4, b.x - a.x) })
            else {   // a word broken over two lines (only a very long one wraps inside itself)
                var right = sc.target.width - sc.target.rightPadding
                segs.push({ x: a.x, y: base, w: Math.max(4, right - a.x) })
                segs.push({ x: sc.target.leftPadding, y: b.y + b.height - 1, w: Math.max(4, b.x - sc.target.leftPadding) })
            }
        }
        sc.words = ws
        sc.marks = segs
    }
    Timer { id: scanTimer; interval: 120; onTriggered: sc.scan() }
    function _soon() { scanTimer.restart() }
    Connections {
        target: sc.target
        function onTextChanged() { sc._soon() }
        function onCursorPositionChanged() { sc._soon() }
        function onWidthChanged() { sc._soon() }
        function onContentHeightChanged() { sc._soon() }
        function onFontChanged() { sc._soon() }
    }
    onOnChanged: sc.scan()
    onAvailableChanged: { sc._resetCache(); sc.scan() }
    onPersonalChanged: sc._soon()
    onLangChanged: sc._applyLang(true)
    function _applyLang(changed) {
        if (!sc.backend) return
        if (sc.lang.length > 0) sc.backend.setLanguage(sc.lang)
        else if (changed) { loader.active = false; loader.active = Qt.binding(function () { return sc.on }) }   // back to the system's
        sc._resetCache(); sc.scan()
    }

    Loader {
        id: loader
        active: sc.on
        source: "ComposerSpellBackend.qml"
        onLoaded: sc._applyLang(false)
    }

    // ---- the underline
    Repeater {
        model: sc.marks
        delegate: Canvas {
            required property var modelData
            x: modelData.x; y: modelData.y; width: modelData.w; height: 4
            readonly property color ink: Th.stateDangerBright
            onInkChanged: requestPaint()
            onWidthChanged: requestPaint()
            onPaint: {
                var ctx = getContext("2d")
                ctx.clearRect(0, 0, width, height)
                ctx.strokeStyle = ink
                ctx.lineWidth = 1.2
                ctx.beginPath()
                ctx.moveTo(0, 3)
                for (var px = 0, up = true; px <= width; px += 2, up = !up) ctx.lineTo(px, up ? 1 : 3)
                ctx.stroke()
            }
        }
    }

    // ---- the menu (right click; the Menu key / Shift+F10 from the composer: openAtCaret)
    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.RightButton
        cursorShape: Qt.IBeamCursor
        onPressed: (mouse) => { mouse.accepted = true; sc.openAt(mouse.x, mouse.y, true) }
    }
    // Qt 6.9+ also opens the style's stock menu from the context-menu event the window synthesizes on the Menu key's
    // RELEASE (the composer accepts the press and opens ours). Named through a string Binding, not `ContextMenu.menu:
    // null`: on Qt 6.8 (Windows) that attached type does not exist; this form is then ignored, the attached form would
    // stop the whole conversation view loading.
    Binding {
        target: sc.target
        property: "Controls.ContextMenu.menu"
        value: null
        when: sc.target !== null
    }
    function wordAt(pos) {
        for (var i = 0; i < sc.words.length; i++) if (pos >= sc.words[i].s && pos <= sc.words[i].e) return sc.words[i]
        return null
    }
    function openAt(x, y, byPointer) {
        var t = sc.target
        if (!t) return
        t.forceActiveFocus()
        var pos = byPointer ? t.positionAt(x, y) : t.cursorPosition
        var inSel = t.selectionStart !== t.selectionEnd && pos >= t.selectionStart && pos <= t.selectionEnd
        if (byPointer && !inSel) t.cursorPosition = pos
        sc.scan()   // now, not in 120 ms: the word under the pointer may have been the one being typed
        var w = inSel ? null : sc.wordAt(pos)
        menu.word = w && w.bad ? w.w : ""
        menu.ws = w ? w.s : -1
        menu.we = w ? w.e : -1
        menu.sugg = menu.word.length > 0 ? sc.backend.suggest(menu.word, 5) : []
        menu.popup(sc, x, y)
    }
    function openAtCaret() {
        var r = sc.target.positionToRectangle(sc.target.cursorPosition)
        sc.openAt(r.x, r.y + r.height, false)
    }
    function replace(s, e, word) {
        var t = sc.target
        if (s < 0 || e > t.length || s >= e) return
        t.remove(s, e)
        t.insert(s, word)
        t.cursorPosition = s + word.length
    }

    ThMenu {
        id: menu
        property string word: ""
        property int ws: -1
        property int we: -1
        property var sugg: []
        onClosed: if (sc.target) sc.target.forceActiveFocus()
        // five fixed rows, not a Repeater: a Menu adds a Repeater's rows after the static ones that follow it
        Controls.MenuItem {
            readonly property string w: menu.sugg.length > 0 ? String(menu.sugg[0]) : ""
            text: LinkGate.plain(w)
            font.bold: true
            visible: w.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: sc.replace(menu.ws, menu.we, w)
        }
        Controls.MenuItem {
            readonly property string w: menu.sugg.length > 1 ? String(menu.sugg[1]) : ""
            text: LinkGate.plain(w)
            font.bold: true
            visible: w.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: sc.replace(menu.ws, menu.we, w)
        }
        Controls.MenuItem {
            readonly property string w: menu.sugg.length > 2 ? String(menu.sugg[2]) : ""
            text: LinkGate.plain(w)
            font.bold: true
            visible: w.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: sc.replace(menu.ws, menu.we, w)
        }
        Controls.MenuItem {
            readonly property string w: menu.sugg.length > 3 ? String(menu.sugg[3]) : ""
            text: LinkGate.plain(w)
            font.bold: true
            visible: w.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: sc.replace(menu.ws, menu.we, w)
        }
        Controls.MenuItem {
            readonly property string w: menu.sugg.length > 4 ? String(menu.sugg[4]) : ""
            text: LinkGate.plain(w)
            font.bold: true
            visible: w.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: sc.replace(menu.ws, menu.we, w)
        }
        Controls.MenuItem {
            text: qsTr("No suggestions")
            enabled: false
            visible: menu.word.length > 0 && menu.sugg.length === 0
            height: visible ? implicitHeight : 0
        }
        Controls.MenuItem {
            text: LinkGate.plain("Add “" + menu.word + "” to dictionary")
            icon.name: "list-add-symbolic"
            visible: menu.word.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: sc.addWord(menu.word)
        }
        Controls.MenuSeparator { visible: menu.word.length > 0; height: visible ? implicitHeight : 0 }
        Controls.MenuItem {
            text: qsTr("Undo"); icon.name: "edit-undo-symbolic"
            enabled: !!sc.target && sc.target.canUndo
            onTriggered: sc.target.undo()
        }
        Controls.MenuItem {
            text: qsTr("Redo"); icon.name: "edit-redo-symbolic"
            enabled: !!sc.target && sc.target.canRedo
            onTriggered: sc.target.redo()
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: qsTr("Cut"); icon.name: "edit-cut-symbolic"
            enabled: !!sc.target && sc.target.selectedText.length > 0 && !sc.target.readOnly
            onTriggered: sc.target.cut()
        }
        Controls.MenuItem {
            text: qsTr("Copy"); icon.name: "edit-copy-symbolic"
            enabled: !!sc.target && sc.target.selectedText.length > 0
            onTriggered: sc.target.copy()
        }
        Controls.MenuItem {
            text: qsTr("Paste"); icon.name: "edit-paste-symbolic"
            enabled: !!sc.target && !sc.target.readOnly
            onTriggered: { if (!(sc.pasteHandler && sc.pasteHandler())) sc.target.paste() }
        }
        Controls.MenuItem {
            text: qsTr("Select all"); icon.name: "edit-select-all-symbolic"
            enabled: !!sc.target && sc.target.length > 0
            onTriggered: sc.target.selectAll()
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: sc.missing ? qsTr("Spell check isn't available in this build")
                : (sc.on && sc.backend && !sc.available ? qsTr("No spelling dictionary found") : qsTr("Check spelling"))
            checkable: !sc.missing
            checked: sc.on && !sc.missing
            enabled: !sc.missing
            onTriggered: sc.setOn(!sc.on)
        }
    }
}
