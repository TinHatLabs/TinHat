// ThDialog — the base dialog (ui-audit ws06): a Controls.Dialog that fades in while growing from 95 % and fades out
// (ThPopupEnter / ThPopupExit, values in Motion.qml). Everything else is the platform style's Dialog, unchanged.
// Every `Controls.Dialog {` in the app is a ThDialog (tools/ws06-popup-base-sweep.py).
import QtQuick
import QtQuick.Controls as Controls
import dev.tinhat.app

Controls.Dialog {
    id: d
    enter: ThPopupEnter { fromScale: Motion.dialogEnterScale }
    exit: ThPopupExit {}
    Controls.Overlay.modal: ThVeil { kind: "dialog"; shadow: d.palette.shadow }   // the style's dim, fading (ThVeil)
    property Item exitShield: ThExitShield { popup: d }   // no clicks while it fades out
}
