// UI audit ws05 (2026-12-06): the tray icon — Windows: the notification area; Linux: a StatusNotifierItem on the
// session bus (KDE Plasma, GNOME with the AppIndicator extension, most panels). Main.qml creates it by URL
// (_makeTray), so a Qt without Qt.labs.platform only loses the tray and closing the window quits as before.
// The rules (what the ✕ does, which icon, the tooltip) are tray_ctl.rs; the actions are Main.qml's.
import QtQuick
import Qt.labs.platform as Platform

Platform.SystemTrayIcon {
    id: tray
    property var app: null
    // shown while the person keeps "Keep running in the tray when I close the window" on
    visible: tray.app !== null && tray.app.trayKeep
    readonly property string iconState: tray.app ? tray.app.trayState : "idle"
    icon.source: tray.app ? tray.app.trayIconUrl(tray.iconState) : ""
    tooltip: tray.app ? tray.app.trayTooltip : qsTr("Tin Hat")
    // a click (or double click) on the icon brings the window back; the menu is on the other button
    onActivated: (reason) => { if (reason !== Platform.SystemTrayIcon.Context && tray.app) tray.app.showFromTray() }
    // a click on the one-time notice ("Tin Hat is still running") opens Tin Hat too, like the icon. (Windows shows
    // that notice right above the notification area, over the hidden-icons flyout, until it times out.)
    onMessageClicked: if (tray.app) tray.app.showFromTray()

    menu: Platform.Menu {
        Platform.MenuItem {
            text: qsTr("Open Tin Hat")
            onTriggered: tray.app.showFromTray()
        }
        Platform.MenuSeparator { visible: tray.app !== null && tray.app.mInCall }
        Platform.MenuItem {
            // in a call only; a moderator's mute can't be lifted here (the call bar says why)
            visible: tray.app !== null && tray.app.mInCall
            enabled: tray.app !== null && !tray.app.mServerMuted
            text: tray.app === null ? "" : tray.app.mServerMuted ? qsTr("Muted by a moderator")
                : tray.app.mMicMuted ? qsTr("Unmute microphone") : qsTr("Mute microphone")
            onTriggered: tray.app.trayToggleMic()
        }
        Platform.MenuSeparator {}
        Platform.MenuItem {
            text: qsTr("Quit Tin Hat")
            onTriggered: tray.app.quitTinHat()
        }
    }
}
