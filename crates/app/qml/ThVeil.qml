// ThVeil — the dim behind a modal menu / popup / dialog (ui-audit ws06): a plain rectangle whose opacity follows the
// popup in and out. Qt writes the veil's opacity (1 on open, 0 on close) through the property system so a Behavior can
// animate it; its length is the popup's enter (Motion.popupEnterDur, 0 under Reduce motion).
// Use: `Controls.Overlay.modal: ThVeil { color: Th.dialogOverlayBg }`.
import QtQuick
import dev.tinhat.app

Rectangle {
    id: veil
    // UI audit integration (ws06 question 1): ThPopup / ThDialog put a veil behind EVERY modal popup / dialog, in the
    // colour the running Quick style draws (`kind` "popup" | "dialog", `shadow` = the control's palette.shadow), so the
    // dim fades on Basic (Windows) as on KDE. A site that sets `color` itself keeps its own.
    property string kind: ""
    property color shadow: "black"
    color: dimFor(Motion.quickStyle, kind, shadow)
    // org.kde.desktop: a Popup draws no dim, a Dialog black at 30 % (qqc2-desktop-style Dialog.qml); Basic and any other
    // style: the control's palette.shadow at 50 % (QtQuick/Controls/Basic/Popup.qml, Dialog.qml)
    function dimFor(style, kind, shadow) {
        if (style === "org.kde.desktop") return kind === "dialog" ? Qt.rgba(0, 0, 0, 0.3) : Qt.rgba(0, 0, 0, 0)
        return Qt.rgba(shadow.r, shadow.g, shadow.b, 0.5)
    }
    Behavior on opacity {
        NumberAnimation { duration: Motion.popupEnterDur; easing.type: Easing.OutQuad }
    }
}
