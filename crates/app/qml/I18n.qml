pragma Singleton
// I18n.qml — translation helpers for QML (UI audit ws10c, 2026-12-06; docs/I18N.md).
//
// A sentence with names in it is ONE translatable string with %1, %2 … (a translator may need another word order):
//   text: I18n.fmt(qsTr("<b>%1</b> invited you to <b>%2</b>"), [card.esc(card.inviter), card.esc(name)])
// fmt() fills every %N in one pass. Chained .arg() fills them one at a time, so a name that itself contains "%2"
// would be filled in again by the next .arg(); use .arg() only for a single argument.
// Plurals: qsTr("%n member(s)", "", n) — the English forms come from crates/app/i18n/tinhat_en.qm
// (tools/i18n/extract.sh --en), never from `n === 1 ? … : …`.
import QtQuick

QtObject {
    function fmt(s, args) {
        var a = args || []
        return String(s).replace(/%([1-9][0-9]?)/g, function (m, n) {
            var i = parseInt(n, 10) - 1
            return i < a.length ? String(a[i]) : m
        })
    }
}
