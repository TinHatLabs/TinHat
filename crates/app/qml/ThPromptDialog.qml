// ThPromptDialog — Kirigami.PromptDialog on the house motion (ui-audit ws06). Kirigami's own dialog fades for
// Units.longDuration (200 ms) whatever Reduce motion says and slides 2 grid units (~36 px) with the fade (its `y` is
// tied to opacity), and its veil fades with a Behavior of the same length. Here: the house enter / exit (ThPopupEnter /
// ThPopupExit, Motion.qml) like ThDialog, centred without Kirigami's slide, and a veil (ThVeil, Kirigami's colour) that
// follows Motion too.
// Every `Kirigami.PromptDialog {` in the app is a ThPromptDialog (tools/ws06-popup-base-sweep.py).
import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import dev.tinhat.app

Kirigami.PromptDialog {
    id: pd
    enter: ThPopupEnter { fromScale: Motion.dialogEnterScale }
    exit: ThPopupExit {}
    property Item exitShield: ThExitShield { popup: pd }   // no clicks while it fades out
    y: parent ? Math.round((parent.height - height) / 2) : 0   // Kirigami ties a 2-grid-unit slide to the opacity
    Controls.Overlay.modal: ThVeil { color: Qt.rgba(0, 0, 0, 0.3) }
}
