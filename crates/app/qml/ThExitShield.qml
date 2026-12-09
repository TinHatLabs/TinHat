// ThExitShield — keeps a base menu / popup / dialog from taking clicks while it fades out (ui-audit ws06).
// During its exit transition (ThPopupExit) a popup is still on screen and Qt still delivers pointer input to it, so a
// click meant for what is underneath could trigger a fading menu row or dialog button. The shield covers the popup's
// whole item (background, header, content, footer) from `aboutToHide` until `closed` / the next `aboutToShow` and
// swallows presses, releases and clicks. It changes nothing else: no `enabled` (a submenu's row follows its menu's
// `enabled`), no styling, no keys (ThMenuBase clears the current row for those), hover passes through. The enter is
// left clickable like the platform styles' own (the web's popups do the same). Use, in a base type:
//     property Item exitShield: ThExitShield { popup: <the popup's id> }
import QtQuick

MouseArea {
    id: shield
    required property var popup
    property bool armed: false
    parent: popup && popup.contentItem ? popup.contentItem.parent : null   // the popup's own item
    anchors.fill: parent
    z: 1000000
    enabled: armed
    visible: armed
    acceptedButtons: Qt.AllButtons
    hoverEnabled: false
    preventStealing: true
    Connections {
        target: shield.popup
        function onAboutToHide() { shield.armed = true }
        function onAboutToShow() { shield.armed = false }
        function onClosed() { shield.armed = false }
    }
}
