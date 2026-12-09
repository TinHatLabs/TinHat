// ComposerSpellBackend — the word checker behind the composer's spell check (ComposerSpellCheck.qml; docs/SPELLCHECK.md).
// Sonnet (KDE Frameworks) answers: hunspell / aspell / voikko with the system's dictionaries on Linux, the KDE runtime's
// in the Flatpak, and the Windows spell checking API through Sonnet's ispellchecker plugin once the Windows bundle
// carries Sonnet. Nothing here touches the network, and no word is logged.
//
// Loaded only through ComposerSpellCheck's Loader: where org.kde.sonnet is missing (today's Windows bundle) the Loader
// fails and spell check is simply unavailable; the composer itself never depends on this file.
//
// Sonnet's own highlighter is used only to ASK (active: false, on a hidden one-word document): its drawing recolours
// misspelled text red on Qt < 6.12 and shades the word at the caret, and its replaceWord trims by a stale length.
// ComposerSpellCheck draws the underline and does the replacing itself.
import QtQuick
import org.kde.sonnet as Sonnet

Item {
    id: be
    visible: false

    /** A dictionary was found for the current language. */
    readonly property bool ready: hl.spellCheckerFound
    /** The language Sonnet checks in (a dictionary code, e.g. "en_US"). */
    readonly property string language: hl.currentLanguage
    /** The installed dictionaries: [{ code, name }], in Sonnet's order. */
    readonly property var languages: {
        var out = []
        for (var i = 0; i < dicts.count; i++) {
            var o = dicts.objectAt(i)
            if (o && o.code.length > 0) out.push({ code: o.code, name: o.name.length > 0 ? o.name : o.code })
        }
        return out
    }

    function misspelled(word) { return hl.spellCheckerFound && hl.isWordMisspelled(String(word)) }
    /** Up to `max` suggestions for one word (empty when it is spelled right). */
    function suggest(word, max) {
        probe.text = String(word)
        return hl.spellCheckerFound ? hl.suggestions(1, max) : []
    }
    function setLanguage(code) { if (String(code).length > 0) hl.setCurrentLanguage(String(code)) }

    TextEdit { id: probe; visible: false; textFormat: TextEdit.PlainText }
    Sonnet.SpellcheckHighlighter {
        id: hl
        document: probe.textDocument
        active: false   // ask only, never draw (see the header)
    }
    Sonnet.Settings { id: sonnetSettings }   // read-only here: the dictionary list (never save()d)
    Instantiator {
        id: dicts
        model: sonnetSettings.dictionaryModel
        delegate: QtObject {
            required property string languageCode
            required property string display
            readonly property string code: languageCode || ""
            readonly property string name: display || ""
        }
    }
}
