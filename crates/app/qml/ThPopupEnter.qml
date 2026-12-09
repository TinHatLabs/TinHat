// ThPopupEnter — the enter transition of every base menu / popup / dialog (ui-audit ws06): fade in while growing from
// `fromScale` to full size. All values live in Motion.qml (popup*); 0 ms under Reduce motion (`Motion.animate`).
// Use: `enter: ThPopupEnter {}` (a dialog: `enter: ThPopupEnter { fromScale: Motion.dialogEnterScale }`).
// Popup.enter animates the popup's own opacity / scale, which Qt restores after an exit, so no state leaks between
// openings. The scale origin is the popup's transformOrigin (Item.Center unless the popup sets it).
import QtQuick
import dev.tinhat.app

Transition {
    property real fromScale: Motion.popupEnterScale
    ParallelAnimation {
        NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Motion.popupEnterDur; easing.type: Motion.popupEnterEasing }
        NumberAnimation { property: "scale"; from: fromScale; to: 1; duration: Motion.popupEnterDur; easing.type: Motion.popupEnterEasing }
    }
}
