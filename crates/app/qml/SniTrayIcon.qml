// 2026-12-06: the tray icon on Linux — SniTray (tray_sni.rs), our own StatusNotifierItem + menu over D-Bus.
// Qt's tray (TrayIcon.qml, Qt.labs.platform) stays on Windows: on Linux it goes through the running platform theme, and
// KDE's builds a QWidget menu that aborts our QGuiApplication at start. Same surface for Main.qml as the Windows icon:
// visible (the setting), available (live here), shown (registered right now; Main.qml hides on the X only then),
// showMessage(), a click opens, the menu Open · Mute (in a call) · Quit.
import QtQuick
import dev.tinhat.app

SniTray {
    id: tray
    property var app: null
    // shown while the person keeps "Keep running in the tray when I close the window" on
    visible: tray.app !== null && tray.app.trayKeep
    iconState: tray.app ? tray.app.trayState : "idle"
    tooltip: tray.app ? tray.app.trayTooltip : qsTr("Tin Hat")
    inCall: tray.app !== null && tray.app.mInCall
    // a moderator's mute can't be lifted here (the call bar says why)
    muteEnabled: tray.app !== null && !tray.app.mServerMuted
    openText: qsTr("Open Tin Hat")
    muteText: tray.app === null ? "" : tray.app.mServerMuted ? qsTr("Muted by a moderator")
        : tray.app.mMicMuted ? qsTr("Unmute microphone") : qsTr("Mute microphone")
    quitText: qsTr("Quit Tin Hat")

    // every change goes to the D-Bus side (unchanged values send nothing)
    onVisibleChanged: tray.sync()
    onIconStateChanged: tray.sync()
    onTooltipChanged: tray.sync()
    onInCallChanged: tray.sync()
    onMuteEnabledChanged: tray.sync()
    onOpenTextChanged: tray.sync()
    onMuteTextChanged: tray.sync()
    onQuitTextChanged: tray.sync()

    // a click on the icon, Open in its menu, or a click on the one-time notice bring the window back
    onActivated: if (tray.app) tray.app.showFromTray()
    onOpenClicked: if (tray.app) tray.app.showFromTray()
    onMessageClicked: if (tray.app) tray.app.showFromTray()
    onMuteClicked: if (tray.app) tray.app.trayToggleMic()
    onQuitClicked: if (tray.app) tray.app.quitTinHat()

    // the icon went away while the window was hidden in it (Plasma's panel restarting, the AppIndicator extension
    // turned off, the bus gone): if it is not back within 10 s, bring the window back — never leave Tin Hat running
    // with no window and no icon
    function _orphaned() { return tray.app !== null && tray.visible && !tray.shown && !tray.app.visible && !tray.app._trayQuitting }
    // the setting turned off while the window was hidden in the tray (Settings stays open on its own): the icon goes, so
    // the window comes back at once (keyed to the setting, not to `visible`, which a quit also clears)
    readonly property bool keepOn: tray.app !== null && tray.app.trayKeep
    onKeepOnChanged: if (!tray.keepOn && tray.app !== null && !tray.app.visible && !tray.app._trayQuitting) {
        console.log("[tray] the tray was turned off while the window was hidden: showing the window")
        tray.app.showFromTray()
    }
    onShownChanged: if (tray._orphaned()) tray._lostTimer.restart()
    // a property, not a child: SniTray is a plain QObject (no default property to take children)
    readonly property Timer _lostTimer: Timer {
        interval: 10000
        onTriggered: if (tray._orphaned()) {
            console.warn("[tray] the icon went away while the window was hidden: showing the window")
            tray.app.showFromTray()
        }
    }
    Component.onCompleted: tray.start()
}
