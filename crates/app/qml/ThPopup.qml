// ThPopup — the base popup (ui-audit ws06): a Controls.Popup that fades + scales in and out (ThPopupEnter / ThPopupExit,
// values in Motion.qml). Everything else is the platform style's Popup, unchanged. Every `Controls.Popup {` in the app
// is a ThPopup (tools/ws06-popup-base-sweep.py keeps it so; qml-lint's popup-base check refuses a new bare one).
import QtQuick
import QtQuick.Controls as Controls

Controls.Popup {
    id: p
    enter: ThPopupEnter {}
    exit: ThPopupExit {}
    Controls.Overlay.modal: ThVeil { kind: "popup"; shadow: p.palette.shadow }   // the style's dim, fading (ThVeil)
    property Item exitShield: ThExitShield { popup: p }   // no clicks while it fades out
}
