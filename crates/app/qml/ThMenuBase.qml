// ThMenuBase — the base menu (ui-audit ws06): a Controls.Menu that fades + scales in and out (ThPopupEnter /
// ThPopupExit, values in Motion.qml). KeyMenu (and so ThMenu, NewMenu, …) is
// built on it; a plain `Controls.Menu {` (submenus, the few menus without KeyMenu's keyboard handling) is a ThMenuBase
// too (tools/ws06-popup-base-sweep.py). Everything else is the platform style's Menu, unchanged.
import QtQuick
import QtQuick.Controls as Controls

Controls.Menu {
    id: mb
    enter: ThPopupEnter {}
    exit: ThPopupExit {}
    property Item exitShield: ThExitShield { popup: mb }   // no clicks while it fades out
    // While it fades out the menu can still hold the keys (a KeyMenu opened from the keyboard keeps the focus until
    // `closed`, after the exit): with no current row from `aboutToHide` on, a Return / Space in those 100 ms triggers
    // nothing. (Basic had no exit, so the menu was gone at once; KeyMenu's own focus hand-back is unchanged.)
    onAboutToHide: mb.currentIndex = -1
}
