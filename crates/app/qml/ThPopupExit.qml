// ThPopupExit — the exit transition of every base menu / popup / dialog (ui-audit ws06): fade out while shrinking a
// little. Values in Motion.qml (popup*); 0 ms under Reduce motion. Use: `exit: ThPopupExit {}`.
// While it runs the popup is no longer `opened` and Qt has already handed the focus back to where it was.
import QtQuick
import dev.tinhat.app

Transition {
    ParallelAnimation {
        NumberAnimation { property: "opacity"; to: 0; duration: Motion.popupExitDur; easing.type: Motion.popupExitEasing }
        NumberAnimation { property: "scale"; to: Motion.popupExitScale; duration: Motion.popupExitDur; easing.type: Motion.popupExitEasing }
    }
}
