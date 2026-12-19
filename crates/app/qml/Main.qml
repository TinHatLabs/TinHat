// Tin Hat — native Matrix client (Kirigami). Talks to the Rust controllers
// over CXX-Qt: LoginController (auth + room list), RoomController (timeline + send),
// StreamController (NVENC screen-share publish into a room's Element Call).
//
// NOTE: cxx-qt 0.8 property NOTIFY signals do not reliably drive QML bindings in
// this setup (the UI got stuck on the login screen even though login + room load
// succeeded on the Rust side). So instead of binding the UI directly to
// `login.loggedIn` etc., a short Timer mirrors the controller getters into plain
// QML properties (`m*`), and the UI binds to those — QML's own property system
// propagates those reliably. Method calls (login(), open(), startShare()) read
// getters at call time, so they work regardless.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Window
import QtMultimedia
import org.kde.kirigami as Kirigami
import dev.tinhat.app
// NOTE: the GstGLQt6VideoItem type is registered PROGRAMMATICALLY at runtime by the
// gst qml6 plugin (tinhat_video_preinit), with no QML module on disk — so a STATIC
// import + `GstGLQt6VideoItem {}` is invisible to qmlcachegen at build time and never
// instantiates. We create the item at runtime via Qt.createQmlObject instead.

Kirigami.ApplicationWindow {
    id: root
    // push to talk: a hold key whose release never reaches us (the window lost focus or was minimised mid-hold) ends the
    // hold — the web's window blur / page hidden (review round 4, UI-1 r2)
    onActiveChanged: if (!active) { root._pttHeldKey = ""; if (callctl && callctl.pttSpeaking) callctl.pttHold(false) }
    // 12.1.8 (docs/KEYS-IN-WINDOWS.md): this window's own Shortcuts only while IT has the keyboard. Qt counts the main window
    // as active while one of its transient children (Calendar, Media Party, …) has focus, so an ungated Shortcut here
    // collided with that window's (Escape there was ambiguous: nothing closed).
    readonly property bool keysHere: root.activeFocusItem !== null
    // (the same for push to talk: a transient child taking the keyboard leaves `active` true, and the key's release goes there)
    onKeysHereChanged: if (!keysHere) { root._pttHeldKey = ""; if (callctl && callctl.pttSpeaking) callctl.pttHold(false) }
    // ===================== AppCore: controllers + glue (9.0 hoist) =====================
    // Everything that is NOT this window's look lives in AppCore.qml so a second shell could
    // share it. Every moved property/function comes back here as an alias/forwarder so the
    // Legacy shell below stays exactly as it was. See docs/SHELLS.md.
    AppCore {
        id: core
        shell: root
        navOpened: cornerNav.opened
        memoriesWanted: memoriesWindow.visible
        onNotify: (m, t) => { if (t === undefined || t === null) root.showPassiveNotification(LinkGate.plain(m)); else root.showPassiveNotification(LinkGate.plain(m), t) }
        onNotifyAction: (m, t, a, cb) => root.showPassiveNotification(LinkGate.plain(m), t, a, cb)   // themes 1b: a toast with an action
        onOpenIconGallery: iconGallery.openOrRaise()
        onFocusCalendarEvent: (id) => calendarWindow.focusEvent(id)
        onOpenCalendarWindow: calendarWindow.openOrRaise()
        onMirrored: root._maybeAutoShowTour()
        onSrAnnounce: (t, u) => srVoice.say(t, u)   // a11y round 2 (M3): call events said to a screen reader
        onBootReveal: (why) => { if (mainMemo.wantMaximized) root.showMaximized(); else root.visible = true; root.raise(); root.requestActivate(); bootctl.finish() }
        onThemeEditorOpened: settingsWindow.close()   // THEMES-UI §13.1: the editor works on the live app
    }
    // 10.1 (TH-SHELL-08 / TH-CONV-11 / TH-VIS-01): the verify / offline / update banners are ONE
    // window-wide strip above everything, not InlineMessages wedged into the sidebar column
    // (which sliced the Spaces rail + room list and were invisible in corner mode).
    header: ColumnLayout {
        id: bannerStrip
        // 11.0.1 (the Windows idle-CPU loop): the strip's width is the window's, SET here. ApplicationWindow sizes its
        // header with an implicit width (it sets the width, then clears the item's "width set" flag), so each time this
        // layout's size hints changed, setImplicitSize() put the width back to the implicit one — the banners' side
        // margins, 12 px (an InlineMessage has no implicit width). Qt 6.8 (the Windows builds) then re-arranged the strip
        // at that stale width after the window had already restored it (QQuickLayout::geometryChange; fixed in Qt 6.10,
        // 9352ef3c / QTBUG-87708): the banner laid out 0 px wide, its text wrapped a word per line (330 px tall), the strip
        // grew, the next pass laid it out full width again, and so on — 10,000 polish passes a frame (~0.8 core while the
        // unverified banner shows), InlineMessage.qml "Binding loop … implicitHeight" by the ten thousand, and the empty
        // band under the banner. A width that is set is never reset, so every pass settles at once. Linux (Qt 6.11)
        // already settled: the same width, the same pixels.
        width: root.width
        spacing: 0
        visible: (bootctl.safeMode && !safeModeBanner.dismissed)
                 || (root.mLoggedIn && ((!root.mVerified && !login.firstDevicePending && !root.mGuestAccount) || login.syncDown || root.updateBannerUp))
                 || root.uiScalePending
                 || updater.restartFailed.length > 0   // 12.1.8: e.g. Windows "Open the installed app" failed with nothing else up
                 || root.restartAfterCall               // 12.1.8: an update restart waits for the call to end
        height: visible ? implicitHeight : 0
        // Safe mode (0.8.25, boot.rs): this start runs with software rendering because the
        // previous one never reached the main window. Say so; OK = normal mode next start.
        // 10.1 (TH-SHELL-09): part of the strip (pushes the UI down) instead of a z:9998 overlay.
        Rectangle {
            id: safeModeBanner
            property bool dismissed: false
            Layout.fillWidth: true
            implicitHeight: 34
            visible: bootctl.safeMode && !dismissed
            color: Th.bannerSafeModeBg
            RowLayout {
                anchors { fill: parent; leftMargin: Tokens.space6; rightMargin: Tokens.space4 }
                spacing: Tokens.space5
                Kirigami.Icon {
                    source: "dialog-warning"
                    Layout.preferredWidth: 16; Layout.preferredHeight: 16
                    color: Th.bannerSafeModeIcon
                }
                Controls.Label {
                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    color: Th.bannerSafeModeFg
                    font.bold: true
                    text: "Safe mode — " + bootctl.safeReason + ". Running with software rendering; "
                        + "the failed start's log has been sent. The next start returns to normal."
                }
                ThButton {
                    app: root
                    text: qsTr("OK")
                    onClicked: { bootctl.clearSafeMode(); safeModeBanner.dismissed = true }
                }
            }
        }
        // Device-verification prompt (E2EE rooms can't decrypt until verified).
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            // 10.8: in the islands look the strip lines up with the islands (their margin; the host's own margin is the
            // gap below it); Flat keeps the 4 px all round it always had
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            // F1: not while a brand-new account's first device is still setting its encryption up (it ends verified);
            // never for a temporary guest account (docs/GUESTS.md: no encryption set-up, no verify prompt)
            visible: root.mLoggedIn && !root.mVerified && !login.firstDevicePending && !root.mGuestAccount
            type: Kirigami.MessageType.Warning
            // keyFirst (moved.rs): no identity to verify against (a moved server): the Security Key is the way in
            text: login.keyFirst
                  ? qsTr("Encrypted messages can't be read on this device yet. Unlock them with your Security Key.")
                  : qsTr("This device isn't verified, so encrypted messages can't be read. Verify it from a device you're already signed in to.")
            actions: [
                Kirigami.Action {
                    text: login.keyFirst ? qsTr("Unlock…") : qsTr("Verify…")
                    onTriggered: verifySheet.open()
                }
            ]
        }

        // 10.1 (TH-FIRST-03 / TH-STATE-01): the app's only "are we online?" signal outside a
        // call. Three sync failures in a row; clears itself on the first success.
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            // 10.8: in the islands look the strip lines up with the islands (their margin; the host's own margin is the
            // gap below it); Flat keeps the 4 px all round it always had
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: root.mLoggedIn && login.syncDown
            type: Kirigami.MessageType.Warning
            text: qsTr("Can't reach the server — reconnecting… New messages will catch up when it's back.")
        }

        // 11.0 edit mode (EDITMODE-UI §9): the device-local reset — Keep for all devices / Restore
        Kirigami.InlineMessage {
            objectName: "resetBanner"
            Layout.fillWidth: true
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: root.mLoggedIn && layoutStoreObj.overrideOn && !editModeObj.open
            type: Kirigami.MessageType.Information
            text: qsTr("Layout reset on this device.")
            actions: [
                Kirigami.Action {
                    text: qsTr("Keep for all devices")
                    onTriggered: {
                        var r = layoutStoreObj.keepOverride()
                        if (r !== "saved" && r !== "noop") root.showPassiveNotification(LinkGate.plain("That didn't work (" + r + ")."), 5000)
                    }
                },
                Kirigami.Action { text: qsTr("Restore"); onTriggered: layoutStoreObj.clearOverride() }
            ]
        }
        // 11.0 (EDITMODE-UI §13): this device's layout save was replaced by a newer one from another device
        Kirigami.InlineMessage {
            objectName: "conflictBanner"
            Layout.fillWidth: true
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: root.mLoggedIn && layoutStoreObj.view.conflict === true && !layoutStoreObj.overrideOn && !editModeObj.open
            type: Kirigami.MessageType.Warning
            text: qsTr("Your layout change was replaced by a newer one from another device.")
            actions: [
                Kirigami.Action { text: qsTr("Restore mine"); onTriggered: layoutStoreObj.resolveConflict(true) },
                Kirigami.Action { text: qsTr("Dismiss"); onTriggered: layoutStoreObj.resolveConflict(false) }
            ]
        }

        // 2026-11-01 App size where it can't change live (Wayland — docs/UI-ZOOM.md "Where it changes live"): the size
        // waits for a restart; Restart now goes through the updater's own restart (updater.restart(): the Flatpak
        // relaunches through the portal, a binary re-execs itself; session and data are kept as after every update).
        // Never mid-call: in a call it offers "Restart after the call" and restarts once the call is over.
        Kirigami.InlineMessage {
            id: uiScaleRestartBanner
            Layout.fillWidth: true
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: root.uiScalePending
            type: Kirigami.MessageType.Information
            text: LinkGate.plain(root.uiScaleRestartAfterCall
                ? ("App size " + root.uiScale + "%: Tin Hat restarts when this call ends.")
                : ("App size " + root.uiScale + "% applies when Tin Hat restarts."
                   + (root.uiScaleCallUp ? " Restarting now would end your call." : "")))
            actions: [
                Kirigami.Action {
                    text: qsTr("Restart now")
                    visible: !root.uiScaleCallUp
                    enabled: !updater.restarting
                    // disarm first: a manual restart replaces the after-call one (a failure must not bring a second, automatic one)
                    onTriggered: { root.uiScaleRestartAfterCall = false; console.log("[ui-scale] restart now for " + root.uiScale + "%"); updater.restart() }
                },
                Kirigami.Action {
                    text: qsTr("Restart after the call")
                    visible: root.uiScaleCallUp && !root.uiScaleRestartAfterCall
                    onTriggered: { root.uiScaleRestartAfterCall = true; console.log("[ui-scale] restart after the call") }
                },
                Kirigami.Action {
                    text: qsTr("Don't restart")
                    visible: root.uiScaleRestartAfterCall
                    onTriggered: root.uiScaleRestartAfterCall = false
                }
            ]
        }

        // 12.1.8 (assembly-044 review): an update restart that was called off because a call started waits for its end
        Kirigami.InlineMessage {
            id: restartAfterCallBanner
            Layout.fillWidth: true
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: root.restartAfterCall
            type: Kirigami.MessageType.Information
            text: LinkGate.plain(qsTr("Tin Hat restarts to finish the update when this call ends."))
            actions: [
                Kirigami.Action { text: qsTr("Don't restart"); onTriggered: root.restartAfterCall = false }
            ]
        }

        // 12.1.8: a restart that did not happen (relaunch.rs: the new instance never ran): Tin Hat stays up and says so
        Kirigami.InlineMessage {
            id: restartFailedBanner
            Layout.fillWidth: true
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: updater.restartFailed.length > 0
            onVisibleChanged: if (visible) console.log("[relaunch] banner: " + updater.restartFailed)
            type: Kirigami.MessageType.Warning
            text: LinkGate.plain(updater.restartFailed)
            actions: [
                Kirigami.Action { text: qsTr("Dismiss"); onTriggered: updater.restartFailed = "" }
            ]
        }

        // Auto-update banner: surfaces a newer build + one-click pull/restart.
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            // 10.8: in the islands look the strip lines up with the islands (their margin; the host's own margin is the
            // gap below it); Flat keeps the 4 px all round it always had
            Layout.leftMargin: root.bannerMargin
            Layout.rightMargin: root.bannerMargin
            Layout.topMargin: root.bannerMargin
            Layout.bottomMargin: root.flatLayout ? Kirigami.Units.smallSpacing : 0
            visible: root.updateBannerUp
            type: root.mUpdateReady ? Kirigami.MessageType.Positive : Kirigami.MessageType.Information
            text: LinkGate.plain(root.mUpdateReady
                ? ((Qt.platform.os === "windows" ? "Update downloaded and checked (v" : "Update installed (v") + root.mLatestVersion + ") — restart to apply.")
                : (root.mUpdateDownloading
                   ? (updater.channel === "flatpak" ? root.mUpdateStatus : qsTr("Downloading update…"))   // 10.0.2: the portal path narrates itself
                   : ("Update available: v" + root.mAppVersion + " → v" + root.mLatestVersion
                      + (root.mCanSelfUpdate ? "" : " — " + root.manualUpdateHint))))
            actions: [
                Kirigami.Action {
                    text: qsTr("What's new")
                    // P17: still offered once the update is downloaded (the Restart-now strip)
                    visible: (root.mUpdateAvailable || root.mUpdateReady) && root.mReleaseNotes.length > 0
                    onTriggered: updateNotesSheet.open()
                },
                // Self-update path (AppImage / user-writable install).
                Kirigami.Action {
                    text: qsTr("Update now")
                    visible: root.mUpdateAvailable && !root.mUpdateDownloading && (root.mCanSelfUpdate || updater.channel === "flatpak")
                    onTriggered: updater.downloadAndApply()
                },
                // A zip run can't swap itself — install once, then it can.
                Kirigami.Action {
                    text: qsTr("Install to your apps…")
                    visible: root.mUpdateAvailable && !root.mCanSelfUpdate && root.mPortableRun && !root.mInstalling
                    onTriggered: installDialog.open()
                },
                Kirigami.Action {
                    text: qsTr("Restart now")
                    visible: root.mUpdateReady
                    enabled: !updater.restarting
                    onTriggered: updater.restart()
                },
                // P17: hide the strip until a newer version than this one appears (Settings → About still offers it)
                Kirigami.Action {
                    text: "Later"
                    visible: !root.mUpdateDownloading && (root.mUpdateAvailable || root.mUpdateReady)
                    enabled: !updater.restarting
                    onTriggered: root.hideUpdateUntilNext()
                }
            ]
        }
    }
    readonly property var login: core.c_login
    readonly property var bootctl: core.c_bootctl
    readonly property var room: core.c_room
    readonly property var stream: core.c_stream
    readonly property var callctl: core.c_callctl
    readonly property var settings: core.c_settings
    readonly property var diagnostics: core.c_diagnostics
    readonly property var updater: core.c_updater
    readonly property var activityCtl: core.c_activityCtl
    readonly property var statusCtl: core.c_statusCtl
    readonly property var gifCtl: core.c_gifCtl
    readonly property var audioPrefsCtl: core.c_audioPrefsCtl
    readonly property var soundboardCtl: core.c_soundboardCtl
    readonly property var joinSoundCtl: core.c_joinSoundCtl
    readonly property var watchCtl: core.c_watchCtl
    readonly property var nav: core.c_nav
    readonly property var afkCtl: core.c_afkCtl
    readonly property var floatingCtl: core.c_floatingCtl
    readonly property var calCtl: core.c_calCtl
    readonly property var iconPack: core.c_iconPack
    readonly property var gamesCtl: core.c_gamesCtl
    readonly property var spaceCtl: core.c_spaceCtl   // RBAC (docs/RBAC.md §5.3)
    readonly property var invitesCtl: core.c_invitesCtl   // 10.4 invite codes (docs/INVITES.md)
    readonly property var guestsCtl: core.c_guestsCtl   // selfhost: the guest room (docs/GUESTS.md)
    readonly property var gameServersCtl: core.c_gameServers   // 11.1 the Game servers widget (docs/GAMESERVERS.md)
    readonly property var padCtl: core.c_padCtl   // Pad: the phone as a remote for my call (docs/PAD.md)
    // mini games v1 (GAMES-V1-SPEC.md): the play controller, both apps' words, and the game panel (over the timeline
    // island while a table is open or the Games picker is up; GamePanel.qml)
    readonly property var playCtl: core.c_play
    readonly property var playWords: { try { return JSON.parse(core.c_play.words()) } catch (e) { return ({}) } }
    property bool gamePanelOpen: false
    // games round 2, B4 (GAMES-V1.1-ADDENDUM §1.1): while a table is open in my call the call's stage IS the table
    // ("table"), or the normal tiles with the compact table in the corner ("call"); the Table | Call pill and G switch.
    // Per call session, not saved: STAGE_DEFAULT "table" when a table opens, "call" when it closes.
    readonly property string stageDefault: "table"
    property string gameStage: "call"
    // B2: "Show here" on this computer for the open table (show_here_next: until a Pad attaches again or the table closes)
    property bool gameShowHere: false
    Connections {
        target: root.playCtl
        ignoreUnknownSignals: true
        function onTableIdChanged() {
            root.gameStage = root.playCtl && root.playCtl.tableId !== "" ? root.stageDefault : "call"
            root.gameShowHere = false
        }
    }
    function setGameStage(s) {
        if (s !== "table" && s !== "call") return
        root.gamePanelOpen = false   // the Games picker never covers the stage the person just chose
        root.gameStage = s
    }
    function toggleGameStage() {
        if (!root.playCtl || root.playCtl.tableId === "") return
        root.setGameStage(root.gameStage === "table" ? "call" : "table")
    }
    readonly property var playArt: { try { return JSON.parse(core.c_play.art()) } catch (e) { return ({}) } }   // ui.json art (both apps)
    function openGames(tableId) {
        root.gamePanelOpen = true
        if (tableId && tableId.length > 0) root.playCtl.openTable(tableId)
    }
    // A chat card's "Join the call" (spec §4.5): join (or switch to) this room's call through the normal path (its gates
    // and consent sheets), then open the table once that call's games are up. Given up after a minute.
    property var pendingGame: null   // {room, table, at}
    function joinCallForGame(roomId, tableId) {
        if (!roomId) return
        root.pendingGame = { room: String(roomId), table: String(tableId || ""), at: Date.now() }
        if (root.mInCall && root.mCallRoomId === roomId) { root.openGames(root.pendingGame.table); root.pendingGame = null; return }
        if (root.mInCall && root.mCallRoomId !== roomId) root.callctl.switchCall(roomId)
        else root.callctl.joinCallPressed(roomId)
    }
    Timer {
        interval: 500
        repeat: true
        running: root.pendingGame !== null
        onTriggered: {
            var p = root.pendingGame
            if (!p) return
            if (Date.now() - p.at > 60000) { root.pendingGame = null; return }
            if (root.mInCall && root.mCallRoomId === p.room && root.playCtl.available) {
                root.pendingGame = null
                root.openGames(p.table)
            }
        }
    }
    property alias mPadOn: core.mPadOn
    property alias mPadChips: core.mPadChips
    property alias mPadTargets: core.mPadTargets
    property alias mPadRemote: core.mPadRemote
    property alias mPadSounds: core.mPadSounds
    // My other devices in `roomId`'s call, ready ones first ([] = none): {device, name, ready, why, createdTs}.
    function padTargetsIn(roomId) {
        var rs = (root.mPadTargets && root.mPadTargets.rooms) ? root.mPadTargets.rooms : ({})
        var l = (roomId && rs[roomId]) ? rs[roomId].slice() : []
        l.sort(function (a, b) { return (a.ready === b.ready) ? 0 : (a.ready ? -1 : 1) })   // stable: newest first within each
        return l
    }
    function padTargetIn(roomId) { var l = root.padTargetsIn(roomId); return l.length > 0 ? l[0] : null }
    // The one line under a greyed Pad (DESIGN §1): Verify this device / Verify {device} / Update Tin Hat on {device}.
    function padWhyLine(t) { return t && !t.ready ? String(padCtl.whyText(t.why, t.name, "")) : "" }
    // Pad → the Pad window for that device's call (a greyed one explains in a toast; "Verify this device…" offers
    // Devices & security).
    function openPad(roomId, t) {
        if (!t) return
        if (!t.ready) {
            if (t.why === "unverified") root.showPassiveNotification(LinkGate.plain(root.padWhyLine(t)), 4000, "Devices & security", function () { settingsWindow.openAt("security") })
            else root.showPassiveNotification(LinkGate.plain(root.padWhyLine(t)), 4000)
            return
        }
        padWindow.openFor(String(roomId), String(t.device))
    }
    readonly property var presenceCtl: core.c_presenceCtl   // 10.6 opt-in presence (docs/REACH.md §2)
    // 11.0 step 3 (buttons, ACTIONS.md): the actions engine, its table, and the runtime (the live snapshot, the one run
    // path, the id → command map — ActionsHost.qml; its `ui` below names the surfaces it opens)
    readonly property var actionsCtl: core.c_actionsCtl
    readonly property var actionsTable: JSON.parse(core.c_actionsCtl.tableJson())
    readonly property alias actions: actionsHost
    // 11.0 step 5 (THEMES-UI.md §13–§15): the theme editor, the share cards' Try / Keep, Share to a room
    readonly property var themeCtl: core.c_themeCtl
    readonly property var editorCtl: core.c_editorCtl
    property alias themeTrial: core.themeTrial
    // Media Party 11.4: a chat card's "Add to Media Party" / "Play now" — join `roomId`'s party first when not in one
    // (joinParty is destructive — never re-join while watching), then the link pipeline (watchCtl.addLink → linkJson,
    // the window's onLinkInfoChanged shows the toast).
    function mediaPartyAdd(roomId, url, playNow) {
        if (!watchCtl.inParty) watchCtl.joinParty(roomId)
        else if (String(watchCtl.roomId) !== String(roomId)) { root.showPassiveNotification(qsTr("You're in another room's Media Party — leave it first."), 3000); return }
        watchCtl.addLink(url, playNow)
    }
    function tryTheme(key, docJson, name) { return core.tryTheme(key, docJson, name) }
    function endThemeTrial(back) { core.endTrial(back) }
    function keepTheme(themeJson) { core.keepTheme(themeJson) }
    function openThemeEditor(docJson, mineId, baseName) { return core.openThemeEditor(docJson, mineId, baseName) }
    /// Share to a room… (§14.5): the quick switcher's pick mode, then the card as an m.room.message
    function shareThemeToRoom(docJson, name) {
        // from Settings → Appearance: the room picker is this window's — Settings steps aside and comes back after
        if (settingsWindow.visible) root.settingsHandOff("appearance", "roomPicker", "")
        quickSwitcher.pickRoom("Share " + name + " to…", "Search rooms", function (roomId) {
            var err = core.c_editorCtl.shareToRoom(roomId, docJson)
            if (err.length > 0) root.showPassiveNotification(LinkGate.plain(err), "long")
        })
    }
    readonly property string mIconStyle: core.mIconStyle   // themes 1b: "duotone" | "mono" (ThIcon's accent tone)
    readonly property var tileModel: core.c_tileModel
    property alias themeName: core.themeName
    property alias soundsDir: core.soundsDir
    property alias fakeCall: core.fakeCall
    property alias callShown: core.callShown
    property alias fakeTiles: core.fakeTiles
    property alias callTiles: core.callTiles
    property alias zoomProbe: core.zoomProbe
    property alias tileSyncProbe: core.tileSyncProbe
    property alias noVerifyPrompt: core.noVerifyPrompt
    property alias _tileCreated: core._tileCreated
    property alias _tileDestroyed: core._tileDestroyed
    property alias mHiddenTiles: core.mHiddenTiles
    property alias hiddenKeys: core.hiddenKeys
    property alias tileViews: core.tileViews
    property alias selfViewMode: core.selfViewMode
    property alias selfPip: core.selfPip
    property alias selfPipEffective: core.selfPipEffective   // 10.1 (TH-CALL-24)
    property alias recOnlyHiddenIds: core.recOnlyHiddenIds
    property alias altCameraIds: core.altCameraIds
    property alias visibleShareIds: core.visibleShareIds
    property alias watchedShareIds: core.watchedShareIds
    property alias liveCallParts: core.liveCallParts
    property alias recActive: core.recActive
    property alias hiddenTileCount: core.hiddenTileCount
    property alias navMode: core.navMode
    property alias navReordering: core.navReordering
    property alias _pips: core._pips
    property alias _overlayWin: core._overlayWin
    property alias mOverlayUnavailable: core.mOverlayUnavailable
    property alias _chimeArmAt: core._chimeArmAt
    property alias mResolvedMedia: core.mResolvedMedia
    property alias mLoggedIn: core.mLoggedIn
    // 10.1: the pref store handed to component files (they must not reach for `settings` themselves).
    readonly property var prefStore: settings
    // 10.1: the mounted room-page ConversationView (null until a room page exists) — the
    // window-level file drop stages into it.
    property var conversationView: null
    property alias mVerified: core.mVerified
    property alias mBusy: core.mBusy
    property alias mStatus: core.mStatus
    property alias mResetStage: core.mResetStage
    property alias mResetStatus: core.mResetStatus
    property alias mResetMode: core.mResetMode
    property alias mResetNote: core.mResetNote
    property alias mRegisterStage: core.mRegisterStage     // 10.4
    property alias mRegisterStatus: core.mRegisterStatus
    property alias mUserId: core.mUserId
    property alias mRooms: core.mRooms
    // 9.3: per-room draft / scroll memory for ConversationView (lives here so it survives
    // the view being recreated).
    property alias chatMemory: core.chatMemory
    property alias soundboardPanel: soundboardPanel
    property alias _roomsRaw: core._roomsRaw
    property alias mRoomName: core.mRoomName
    property alias mTyping: core.mTyping
    property alias _typingRaw: core._typingRaw
    property alias mLoadingOlder: core.mLoadingOlder
    property alias mHasMore: core.mHasMore
    property alias mRoomBusy: core.mRoomBusy
    property alias mCallActive: core.mCallActive
    property alias mRoomStatus: core.mRoomStatus
    property alias mSharing: core.mSharing
    property alias mPreparing: core.mPreparing
    property alias mStreamStatus: core.mStreamStatus
    property alias mInCall: core.mInCall
    property alias shareResList: core.shareResList
    property alias shareBwList: core.shareBwList
    property alias mConnecting: core.mConnecting
    property alias mCallSharing: core.mCallSharing
    property alias mMicMuted: core.mMicMuted
    property alias mCallStatus: core.mCallStatus
    property alias mUnmuteAsks: core.mUnmuteAsks   // 12.1.17: hands up for me
    function unmuteAskOn(t) { return core.unmuteAskOn(t) }
    property alias mOutputs: core.mOutputs
    property alias _outputsRaw: core._outputsRaw
    property alias mOutputName: core.mOutputName
    property alias mInputs: core.mInputs
    property alias _inputsRaw: core._inputsRaw
    property alias mInputName: core.mInputName
    property alias mCameraOn: core.mCameraOn
    property alias mCameras: core.mCameras
    property alias _camerasRaw: core._camerasRaw
    property alias mCameraName: core.mCameraName
    property alias mShareQuality: core.mShareQuality
    property alias mCamQuality: core.mCamQuality
    property alias mRecvQuality: core.mRecvQuality
    property alias mChatBackgrounds: core.mChatBackgrounds     // docs/AMBIENCE.md (AppearancePane)
    property alias mChatEffects: core.mChatEffects
    property alias mChatEffectsPause: core.mChatEffectsPause
    // the "Game art backgrounds" switch + the feature's words, read as app.* by AppearancePane, BackgroundSheet
    // and ConversationView (they lived on AppCore only: undefined here, so the switch showed off, did nothing, and the
    // row + the sheet's tile had no words; r6)
    property alias mChatGameArt: core.mChatGameArt
    readonly property string gameArtWords: core.gameArtWords
    readonly property AmbienceController ambience: core.c_ambience
    property alias mCallUnfocusedSaver: core.mCallUnfocusedSaver   // 10.8.1: the unfocused master switch (AppearancePane)
    property alias mMusicPlaying: core.mMusicPlaying
    property alias mMusicOwned: core.mMusicOwned       // 12.3.1 (testvectors/share-sound): the screen button's tip reads it
    property alias mNcAvailable: core.mNcAvailable
    property alias mEcDegraded: core.mEcDegraded
    property alias mEcNote: core.mEcNote
    property alias mEcOutputs: core.mEcOutputs
    property alias _ecOutputsRaw: core._ecOutputsRaw
    property alias mMicDenoise: core.mMicDenoise
    property alias mMicAec: core.mMicAec
    property alias mMicAgc: core.mMicAgc
    property alias mMicNsMode: core.mMicNsMode
    property alias mAecEngine: core.mAecEngine
    property alias mMicSilent: core.mMicSilent
    property alias mOutputMissing: core.mOutputMissing
    property alias mLogship: core.mLogship
    property alias mOverlayEnabled: core.mOverlayEnabled
    property alias mOverlayMode: core.mOverlayMode
    property alias mOverlayCorner: core.mOverlayCorner
    property alias mOverlayHideShare: core.mOverlayHideShare
    property alias mOverlayDemo: core.mOverlayDemo
    property alias mReconnecting: core.mReconnecting
    property alias mCallFailed: core.mCallFailed
    property alias mCallFailReason: core.mCallFailReason
    property alias mAudioSources: core.mAudioSources
    property alias _audioSourcesRaw: core._audioSourcesRaw
    property alias mMusicSourceName: core.mMusicSourceName
    property alias mAudioApps: core.mAudioApps
    property alias _audioAppsRaw: core._audioAppsRaw
    property alias mShareRecOnly: core.mShareRecOnly
    property alias mRecOnlyFlags: core.mRecOnlyFlags
    property alias _recOnlyRaw: core._recOnlyRaw
    property alias mGameChat: core.mGameChat
    property alias mGameChatPeers: core.mGameChatPeers
    property alias _gameChatRaw: core._gameChatRaw
    property alias mCorner: core.mCorner           // 9.4 corners
    property alias _cornerRaw: core._cornerRaw
    property alias mAside: core.mAside
    property alias mCallRoomId: core.mCallRoomId
    property alias _navPartAt: core._navPartAt
    property alias listenTiles: core.listenTiles
    property alias _pipsRev: core._pipsRev
    property alias mLocalAfk: core.mLocalAfk
    property alias _afkApplied: core._afkApplied
    property alias _afkMutedMic: core._afkMutedMic
    property alias mAwayUsers: core.mAwayUsers
    property alias _awayRaw: core._awayRaw
    property alias _afkPollAt: core._afkPollAt
    property alias mVideoTiles: core.mVideoTiles
    property alias _videoTilesRaw: core._videoTilesRaw
    property alias mAudioLevels: core.mAudioLevels
    property alias _audioLevelsRaw: core._audioLevelsRaw
    property alias mSpeakers: core.mSpeakers
    // 10.5 "can they hear me?" (AppCore: mHear + helpers)
    property alias mHear: core.mHear
    property alias mSameRoom: core.mSameRoom   // 11.3 same room
    property alias mMutedTalkBubble: core.mMutedTalkBubble
    function hearPeer(identity) { return core.hearPeer(identity) }
    function hearName(identity) { return core.hearName(identity) }
    // 11.3 same room helpers (AppCore) — CallIsland / ParticipantVolumeMenu reach them through the Main root
    function sameRoomSuggest(hear, sr) { return core.sameRoomSuggest(hear, sr) }
    function sameRoomGroupOf(identity, sr) { return core.sameRoomGroupOf(identity, sr) }
    function sameRoomTip(isSelf, identity, sr) { return core.sameRoomTip(isSelf, identity, sr) }
    function hearNames(ids) { return core.hearNames(ids) }
    function hearReason(st, aboutMe) { return core.hearReason(st, aboutMe) }
    function hearProblem(st) { return core.hearProblem(st) }
    function heardSummary() { return core.heardSummary() }
    // The echo pill after a fix: "Checking the echo…" until it clears (then "Echo gone ✓") or 90 s pass.
    property bool _echoChecking: false
    Timer { id: echoCheckTimer; interval: 90000; onTriggered: root._echoChecking = false }
    property alias _speakersRaw: core._speakersRaw
    property alias mPublishStats: core.mPublishStats
    property alias _publishStatsRaw: core._publishStatsRaw
    property alias mMicLevel: core.mMicLevel
    property alias mMicLevelPre: core.mMicLevelPre
    property alias mOutputLevel: core.mOutputLevel
    property alias mDeafened: core.mDeafened
    property alias mHangingUp: core.mHangingUp
    property alias callMaximized: core.callMaximized
    // 9.3.1: the call/chat seam.
    property alias callPaneFrac: core.callPaneFrac
    property alias callCollapsed: core.callCollapsed
    function setCallPaneFrac(f) { core.setCallPaneFrac(f) }
    function setCallCollapsed(on) { core.setCallCollapsed(on) }
    property alias callBarPinned: core.callBarPinned   // 11.0.2: "Keep call buttons visible" (AppCore)
    function setCallBarPinned(on) { core.setCallBarPinned(on) }
    property alias callLayout: core.callLayout
    property alias pinnedTile: core.pinnedTile
    // Pad QOL (2026-10-31): a share full screen (CallIsland's ⛶): the call stage pinned to it, filling an OS
    // full-screen window; Esc, the button, the share ending or the call ending put the window back as it was
    property alias shareFullscreen: core.shareFullscreen
    function enterShareFullscreen(tileId) {
        if (core.shareFullscreen.length === 0) {
            core._fsPrevVisibility = root.visibility
            core._fsPrevMaximized = root.callMaximized
            core._fsPrevPinned = root.pinnedTile
        }
        core.shareFullscreen = String(tileId)
        root.pinnedTile = String(tileId)
        root.callMaximized = true
        root.showFullScreen()
    }
    // keepWindow: the OS changed the window itself (minimised, hidden, its own full-screen exit) — put the call layout
    // back but leave the window as the OS put it (review pass 2)
    function leaveShareFullscreen(keepWindow) {
        core._fsHeld = null
        if (core.shareFullscreen.length === 0) return
        core.shareFullscreen = ""
        root.pinnedTile = core._fsPrevPinned
        root.callMaximized = core._fsPrevMaximized
        if (keepWindow === true) return
        // put the window back exactly as it was (review #13: one already full screen stays full screen)
        if (core._fsPrevVisibility === Window.FullScreen) root.showFullScreen()
        else if (core._fsPrevVisibility === Window.Maximized) root.showMaximized()
        else root.showNormal()
    }
    Shortcut { sequence: "Esc"; enabled: root.keysHere && core.shareFullscreen.length > 0; onActivated: root.leaveShareFullscreen() }
    // Pad QOL: this computer's Media Party window on `room`'s party (the call bar's Join + open; another room's party:
    // switch) — the Pad window's "Watch on this computer"
    function openWatchPartyFor(partyRoom) {
        var pr = String(partyRoom || "")
        if (pr.length === 0) return
        if (watchCtl.inParty && String(watchCtl.roomId) !== pr) watchCtl.leaveParty()
        if (!watchCtl.inParty || String(watchCtl.roomId) !== pr) watchCtl.joinParty(pr)
        if (watchPartyWindow.openOrRaise) watchPartyWindow.openOrRaise(); else watchPartyWindow.show()
    }
    Connections {
        target: callctl
        function onInCallChanged() { if (!callctl.inCall) { fsCarryTimer.stop(); core._fsHeld = null; root.leaveShareFullscreen() } }
        function onVideoTilesChanged() {
            if (core.shareFullscreen.length === 0) return
            if (String(callctl.videoTiles).indexOf("\"" + core.shareFullscreen + "\"") !== -1) {
                // (review) the same tile came back inside the grace: the hold is over
                if (core._fsHeld) { fsCarryTimer.stop(); core._fsHeld = null }
                return
            }
            // D02.3: the full-screen share left — hold the full screen for the grace; the same participant's share coming
            // back in that time takes it (a blip), else the window goes back as before (fsCarryTimer)
            if (!core._fsHeld) {
                core._fsHeld = core._heldOf(core.shareFullscreen)
                if (!core._fsHeld) { root.leaveShareFullscreen(); return }
                fsCarryTimer.restart()
            }
            var to = String(callctl.carryTile(core._fsHeld.participant, core._fsHeld.kind, core._fsHeld.until, String(callctl.videoTiles), Date.now()))
            if (to.length > 0) {
                fsCarryTimer.stop()
                core._fsHeld = null
                core.shareFullscreen = to
                root.pinnedTile = to
            }
        }
    }
    Timer {
        id: fsCarryTimer
        interval: 5050
        onTriggered: if (core._fsHeld) { core._fsHeld = null; root.leaveShareFullscreen() }
    }
    property alias callSideFrac: core.callSideFrac
    property alias callAnimate: core.callAnimate
    property alias mMembers: core.mMembers
    property alias _membersRaw: core._membersRaw
    property alias mRoomSummary: core.mRoomSummary
    property alias _roomSummaryRaw: core._roomSummaryRaw
    property alias mMyPower: core.mMyPower
    property alias mCanChangeName: core.mCanChangeName
    property alias mCanChangeTopic: core.mCanChangeTopic
    property alias mCanInvite: core.mCanInvite
    property alias mCanKick: core.mCanKick
    property alias mCanBan: core.mCanBan
    property alias mCanChangePower: core.mCanChangePower
    property alias mModError: core.mModError
    property alias profileMxid: core.profileMxid
    property alias mAppVersion: core.mAppVersion
    property alias mUniversalVersion: core.mUniversalVersion
    property alias mBuildHash: core.mBuildHash
    property alias mLatestVersion: core.mLatestVersion
    property alias mUpdateAvailable: core.mUpdateAvailable
    property alias mUpdateDownloading: core.mUpdateDownloading
    property alias mUpdateReady: core.mUpdateReady
    property alias mCanSelfUpdate: core.mCanSelfUpdate
    property alias manualUpdateHint: core.manualUpdateHint
    property alias mPortableRun: core.mPortableRun
    property alias mInstalledVersion: core.mInstalledVersion
    property alias mInstallPromptDue: core.mInstallPromptDue
    property alias mInstalling: core.mInstalling
    property alias mUpdateStatus: core.mUpdateStatus
    property alias mReleaseNotes: core.mReleaseNotes
    // P17: "Later" on the update strip hides it until a NEWER version shows up (the version is stored; web: update.ts
    // updateLaterHides, the same rule). A download the user started always shows.
    property string updateLaterFor: settings ? settings.uiPref("update-later-for") : ""
    readonly property bool updateBannerUp: (mUpdateAvailable || mUpdateDownloading || mUpdateReady)
        && (mUpdateDownloading || updateLaterFor.length === 0 || updateLaterFor !== mLatestVersion)
    function hideUpdateUntilNext() {
        updateLaterFor = mLatestVersion
        if (settings) settings.applyUiPref("update-later-for", mLatestVersion)
    }
    property alias mActivity: core.mActivity
    property alias _activityRaw: core._activityRaw
    property alias mStatuses: core.mStatuses
    property alias _statusesRaw: core._statusesRaw
    property alias mMyStatus: core.mMyStatus
    property alias mStatusIsDm: core.mStatusIsDm
    property alias mActivityError: core.mActivityError
    property alias mStatusError: core.mStatusError
    property alias _gamePollAt: core._gamePollAt
    property alias mGifs: core.mGifs
    property alias _gifsRaw: core._gifsRaw
    property alias mGifLoading: core.mGifLoading
    property alias mGifError: core.mGifError
    property alias mRoomSounds: core.mRoomSounds
    property alias _roomSoundsRaw: core._roomSoundsRaw
    property alias mPersonalSounds: core.mPersonalSounds
    property alias _personalSoundsRaw: core._personalSoundsRaw
    property alias mSoundSearch: core.mSoundSearch
    property alias _soundSearchRaw: core._soundSearchRaw
    property alias mSoundSearching: core.mSoundSearching
    property alias mSoundError: core.mSoundError
    property alias mSoundCallPlaying: core.mSoundCallPlaying
    property alias mSoundUploading: core.mSoundUploading
    property alias mSbRecent: core.mSbRecent
    property alias mJoinSoundSearch: core.mJoinSoundSearch
    property alias _joinSoundSearchRaw: core._joinSoundSearchRaw
    property alias mJoinSoundSearching: core.mJoinSoundSearching
    property alias mWatchInParty: core.mWatchInParty
    property alias mWatchAdvancer: core.mWatchAdvancer
    property alias mWatchParty: core.mWatchParty
    property alias _watchPartyRaw: core._watchPartyRaw
    property alias mWatchPlayback: core.mWatchPlayback
    property alias _watchPlaybackRaw: core._watchPlaybackRaw
    property alias mWatchViewers: core.mWatchViewers
    property alias _watchViewersRaw: core._watchViewersRaw
    property alias mWatchSearch: core.mWatchSearch
    property alias _watchSearchRaw: core._watchSearchRaw
    property alias mWatchSearching: core.mWatchSearching
    property alias mWatchError: core.mWatchError
    property alias mCallParty: core.mCallParty   // 11.4 (Media Party): the call room's party (button dot + strip)
    property alias mWatchLink: core.mWatchLink   // 11.4: the one box's last addLink outcome
    property alias mWatchAdding: core.mWatchAdding
    property alias mWatchBrowse: core.mWatchBrowse     // 11.4 Browse pane
    property alias mWatchBrowsing: core.mWatchBrowsing
    property alias mWatchSuggest: core.mWatchSuggest
    property alias mWatchHistory: core.mWatchHistory
    property alias mMemories: core.mMemories
    property alias mMemoriesError: core.mMemoriesError
    property alias _memoriesRaw: core._memoriesRaw
    property alias mClips: core.mClips
    property alias _clipsRaw: core._clipsRaw
    property alias mNavSpaces: core.mNavSpaces
    property alias _navSpacesRaw: core._navSpacesRaw
    property alias mNavRooms: core.mNavRooms
    property alias mMyAvatar: core.mMyAvatar
    property alias _myAvatarAsked: core._myAvatarAsked
    property alias _navRoomsRaw: core._navRoomsRaw
    property alias mNavActiveSpace: core.mNavActiveSpace
    // RBAC (docs/RBAC.md): the space-settings + call-moderation mirrors.
    property alias mSpaceId: core.mSpaceId
    property alias mSpaceBusy: core.mSpaceBusy
    property alias mSpaceSummary: core.mSpaceSummary
    property alias mSpaceMembers: core.mSpaceMembers
    property alias mSpaceRoles: core.mSpaceRoles
    property alias mSpacePerms: core.mSpacePerms
    property alias mSpaceRooms: core.mSpaceRooms
    property alias mSpaceUserSearch: core.mSpaceUserSearch
    property alias mSpaceRolesActive: core.mSpaceRolesActive
    property alias mInviteOperator: core.mInviteOperator   // 10.4 invite codes (docs/INVITES.md)
    property alias mInviteBusy: core.mInviteBusy
    property alias mInvites: core.mInvites
    property alias mGuests: core.mGuests   // selfhost: the guest room (guests_ctl.rs view_json)
    property alias mGuestsHere: core.mGuestsHere   // the open room is THE Guests room
    property alias mInviteServer: core.mInviteServer
    // selfhost: what the user's server offers (server_offer.rs). Off = hidden, never dimmed.
    property alias mServerOffer: core.mServerOffer
    function serverOn(f) { return core.serverOn(f) }
    function widgetOffered(id) { return core.widgetOffered(id) }
    function permOffered(key) { return core.permOffered(key) }
    function settingOffered(id) { return core.settingOffered(id) }
    function paneOffered(key) { return core.paneOffered(key) }
    function serverPredicates() { return core.serverPredicates() }
    function isRecorder(id) { return core.isRecorder(id) }
    readonly property bool mGuestAccount: core.mGuestAccount
    readonly property bool serverMemories: core.serverOn("memories")
    readonly property bool serverSoundboard: core.serverOn("soundboard")
    // the signed-in account's server name ("@me:server" → "server"); "" signed out
    function myServer() { var u = String(root.mUserId || ""); var i = u.indexOf(":"); return i >= 0 ? u.substring(i + 1) : "" }
    property alias mSpaceMyRank: core.mSpaceMyRank
    property alias mPermissionCatalog: core.mPermissionCatalog
    property alias mSpaceStatus: core.mSpaceStatus
    property alias mSpaceStatusRev: core.mSpaceStatusRev
    property alias mSpaceError: core.mSpaceError
    property alias mSpaceErrorRev: core.mSpaceErrorRev
    property alias mRoomSpaceId: core.mRoomSpaceId
    property alias mCallPerms: core.mCallPerms
    property alias mCanModerateCall: core.mCanModerateCall
    property alias mServerMuted: core.mServerMuted
    property alias mServerMutedBy: core.mServerMutedBy
    property alias mRemovedBy: core.mRemovedBy
    property alias mServerMutedMap: core.mServerMutedMap
    function serverMutedByFor(identity, mxid) { return core.serverMutedByFor(identity, mxid) }
    function identityForMxid(mxid) { return core.identityForMxid(mxid) }
    property alias mNavActiveLabel: core.mNavActiveLabel
    property alias mNavBadge: core.mNavBadge
    // 10.6 (docs/REACH.md): the DM strip + presence mirrors, for ThSpaceRail / ThRoomList / RightPanel.
    property alias mNavDmStrip: core.mNavDmStrip
    property alias mPresence: core.mPresence
    property alias mPresenceKnown: core.mPresenceKnown
    property alias mPresenceSharing: core.mPresenceSharing
    property alias mPresenceAsked: core.mPresenceAsked
    property alias mPresenceTurningOff: core.mPresenceTurningOff
    property alias mPresenceBusy: core.mPresenceBusy
    property alias mPresenceMine: core.mPresenceMine
    property alias mPresenceMyRoom: core.mPresenceMyRoom
    property alias mMyPresenceStatus: core.mMyPresenceStatus
    property alias mStatusPresets: core.mStatusPresets
    property alias mStatusPalette: core.mStatusPalette
    function presenceOf(mxid) { return core.presenceOf(mxid) }
    function presenceWord(state) { return core.presenceWord(state) }
    function roomNameOf(id) { return core.roomNameOf(id) }
    function announceIncoming(roomName, who) { core.announceIncoming(roomName, who) }   // a11y round 2 (M3)
    function helpKey(id, def) { return actionsHost.helpKey(id, def) }   // A12.2: the call bar's tooltips name the key it has now
    function incomingCardJson(dm, room, who, namesJson, other) { return core.incomingCardJson(dm, room, who, namesJson, other) }   // A15.2/A15.6
    property alias mCalEvents: core.mCalEvents
    property alias _calEventsRaw: core._calEventsRaw
    property alias mCalGames: core.mCalGames
    property alias _calGamesRaw: core._calGamesRaw
    property alias mCalUpcoming: core.mCalUpcoming
    property alias _calUpcomingRaw: core._calUpcomingRaw
    property alias mCalContainers: core.mCalContainers
    property alias _calContainersRaw: core._calContainersRaw
    property alias mCalContainer: core.mCalContainer
    property alias mCalContainerLabel: core.mCalContainerLabel
    property alias mCalCanEdit: core.mCalCanEdit
    property alias mCalIsMod: core.mCalIsMod
    property alias mCalMyId: core.mCalMyId
    property alias mCalBusy: core.mCalBusy
    property alias mCalReminders: core.mCalReminders
    property alias mCalError: core.mCalError
    property alias mCalMissing: core.mCalMissing
    property alias _calMissingRaw: core._calMissingRaw
    property alias mCalCanInvite: core.mCalCanInvite
    property alias mCalUnjoinedParent: core.mCalUnjoinedParent
    property alias mCalSourceLabel: core.mCalSourceLabel
    property alias _calRoom: core._calRoom
    property alias _calStarted: core._calStarted
    property alias _calAutoOpened: core._calAutoOpened
    property alias mIconPack: core.mIconPack
    property alias mReducedMotion: core.mReducedMotion
    // 12.3 (UI audit ws11): Settings → Appearance → Reduce motion / High contrast (0 Follow the system · 1 On · 2 Off)
    readonly property alias mReduceMotionPref: core.mReduceMotionPref
    readonly property alias mHighContrastPref: core.mHighContrastPref
    readonly property alias highContrast: core.highContrast
    readonly property alias platformReducedMotion: core.platformReducedMotion
    function setReduceMotionPref(i) { core.setReduceMotionPref(i) }
    function setHighContrastPref(i) { core.setHighContrastPref(i) }
    function toggleReduceMotion() { core.toggleReduceMotion() }
    property alias mSpellCheck: core.mSpellCheck   // ws10b spell check (AppCore; docs/SPELLCHECK.md)
    property alias mSpellLang: core.mSpellLang
    property alias mSpellWords: core.mSpellWords
    // 2026-10-31 App size (docs/UI-ZOOM.md; ui_scale.rs): this device's size in percent, 70–200 in steps of 10, on top
    // of the OS scaling. settings.applyUiScale stores it and changes Qt's scale factor for every window at once (crisp:
    // everything is drawn again at the new resolution). Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 (the Shortcuts below, the
    // actions app.zoom.*) and Settings → Appearance → Size (the slider) both go through setUiScale.
    property int uiScale: settings.uiScalePercent()
    // false: a restart-only build / platform (Settings says so); 12.1.9: the Wayland opt-in changes it (setUiScaleLiveOptIn)
    property bool uiScaleLiveCapable: settings.uiScaleLiveCapable()
    property bool uiScalePending: settings.uiScalePending(uiScale)   // true: this Qt can't change it live, it applies at the next start
    // "Restart after the call" (the banner above): restart once the call is over, only while the size still waits
    property bool uiScaleRestartAfterCall: false
    // any call state counts (joined, joining, the call layer's own flag, or a failed call still on screen): a restart is
    // never offered as "now" while one of them is up (lab 2026-11-01: a call whose mic failed showed "In call" with
    // mInCall false)
    // 12.1.15 (review A3-5): a call that is reconnecting after a drop, or whose leave is still tearing down, is a call too
    // (inCall, connecting and callFailed are all false then): no deferred restart (update, App size, the Flatpak hand-over)
    // may run while it would rejoin, only after the real end. scripts/restart-after-call-test.qml
    readonly property bool uiScaleCallUp: root.mInCall || root.mConnecting || root.mCallFailed || core.mReconnecting || core.mHangingUp || (callctl ? (callctl.inCall === true || callctl.reconnecting === true || callctl.hangingUp === true) : false)
    // 12.1.8 (assembly-044 review): an update restart (not App size) that waits for the call to end
    property bool restartAfterCall: false
    onUiScalePendingChanged: if (!uiScalePending) uiScaleRestartAfterCall = false
    // 12.1.8 (assembly-044 review): the updater never ends a call at a Flatpak hand-over; it is told when one is up, and
    // a hand-over called off for a call re-arms the restart for after the call (App size or update). callUp also reads
    // the call controller's own flags: join_call sets `connecting` at once, the m* mirrors follow only on the next poll.
    Binding { target: updater; property: "callUp"
              value: root.uiScaleCallUp || (callctl ? (callctl.connecting === true || callctl.inCall === true) : false) }
    Connections {
        target: updater
        function onRestartWaitsForCallChanged() {
            if (!updater.restartWaitsForCall) return
            console.log("[relaunch] a call started during the hand-over: restarting after the call")
            if (root.uiScalePending) root.uiScaleRestartAfterCall = true
            else root.restartAfterCall = true
            updater.restartWaitsForCall = false
        }
        // any restart that starts (every Restart now: banner, update banner, Settings, actions) or fails replaces the
        // armed after-call one: a failure must never be followed by a second, automatic restart
        function onRestartingChanged() { if (updater.restarting) { root.uiScaleRestartAfterCall = false; root.restartAfterCall = false } }
        function onRestartFailedChanged() { if (updater.restartFailed.length > 0) { root.uiScaleRestartAfterCall = false; root.restartAfterCall = false } }
    }
    Timer {
        // a beat after the call ends (the leave is sent and the chime has played), and only if nothing rejoined
        interval: 1500
        running: ((root.uiScaleRestartAfterCall && root.uiScalePending) || root.restartAfterCall) && !root.uiScaleCallUp && !updater.restarting
        onTriggered: {
            // disarm first: if the restart is refused or fails, the banner must not keep promising one
            var update = root.restartAfterCall && !(root.uiScaleRestartAfterCall && root.uiScalePending)
            root.uiScaleRestartAfterCall = false; root.restartAfterCall = false
            if (update) console.log("[relaunch] the call ended: restarting to finish the update")
            else console.log("[ui-scale] the call ended: restarting for " + root.uiScale + "%")
            updater.restart()
        }
    }
    // P22 (12.1.17): Settings → Appearance → Text size / Density (the person's own, over every theme: AppCore)
    readonly property var personalLook: core.personalLook
    readonly property string layoutDensity: core.layoutDensity   // round 2: the layout form's density ("" = none)
    function setPersonalLook(size, density) { core.setPersonalLook(size, density) }
    function setUiScale(p) {
        var n = settings.uiScaleNormalize(p)
        if (n === root.uiScale) return
        root.uiScale = n            // first, so a nested request (a handler during the change) compares with the new size
        settings.applyUiScale(n)
        root.uiScalePending = settings.uiScalePending(n)
    }
    /** Settings → Appearance "Change size instantly" (12.1.9 opt-in, 12.1.11 on by default on Wayland). Turning it on
     *  applies a size that was waiting for a restart at once; turning it off leaves the size as shown. */
    function setUiScaleLiveOptIn(on) {
        root.uiScaleLiveCapable = settings.setUiScaleLiveOptIn(on)
        root.uiScalePending = settings.uiScalePending(root.uiScale)
        if (on && root.uiScaleLiveCapable) {
            console.log("[ui-scale] Change size instantly is on")
            settings.applyUiScale(root.uiScale)
            root.uiScalePending = settings.uiScalePending(root.uiScale)
        } else if (!on) {
            console.log("[ui-scale] Change size instantly is off: new sizes apply at the next start")
        }
    }
    /** A key press (or the palette): dir > 0 bigger, < 0 smaller, 0 = 100 %; the toast says the size. */
    function zoomStep(dir) {
        var prev = root.uiScale
        root.setUiScale(settings.uiScaleStep(prev, dir))
        var t = settings.uiScaleToast(root.uiScale, prev, dir)
        // in the Settings window its own toast strip (the main window may be behind it); else the main window's
        if (settingsWindow.visible && settingsWindow.active) settingsWindow.toast(t, 1800)
        else zoomToast.show(t)
    }
    property alias _iconPackRaw: core._iconPackRaw
    property alias _galleryOpened: core._galleryOpened
    property alias appIconUrl: core.appIconUrl
    property alias _bootShown: core._bootShown
    function _tileRow(t) { return core._tileRow(t) }
    function _syncTileModel() { return core._syncTileModel() }
    function _rebuildSelfviewRow() { return core._rebuildSelfviewRow() }
    function tileMxid(p) { return core.tileMxid(p) }
    function tileWords() { return core.tileWords() }
    function tileDoubleAction(t) { return core.tileDoubleAction(t) }
    function tileViewItems(t) { return core.tileViewItems(t) }
    // P9: a tile's double-click / menu row, done (fullscreen toggles; reset = the tile's own view reset, done by the tile)
    function tileViewRun(what, tileId) {
        if (what === "pin") root.pinnedTile = tileId
        else if (what === "unpin") { if (root.pinnedTile === tileId) root.pinnedTile = "" }
        else if (what === "fullscreen") root.enterShareFullscreen(tileId)
        else if (what === "leaveFullscreen") root.leaveShareFullscreen()
    }
    function isParticipantOf(p, mxid) { return core.isParticipantOf(p, mxid) }
    function sameParticipant(a, b) { return core.sameParticipant(a, b) }
    function tileKey(md) { return core.tileKey(md) }
    function isKeyHidden(md) { return core.isKeyHidden(md) }
    function defaultFillModeFor(md) { return core.defaultFillModeFor(md) }
    function restoreTileView(t) { return core.restoreTileView(t) }
    function saveTileView(t) { return core.saveTileView(t) }
    function saveTileViewLater(t) { return core.saveTileViewLater(t) }
    function setSelfViewMode(m) { return core.setSelfViewMode(m) }
    function _persistHiddenKeys() { return core._persistHiddenKeys() }
    function isRecOnly(id) { return core.isRecOnly(id) }
    function isTunedIn(id) { return core.isTunedIn(id) }
    function isRecOnlyHidden(id) { return core.isRecOnlyHidden(id) }
    function isTileHidden(id) { return core.isTileHidden(id) }
    function isTileOut(id) { return core.isTileOut(id) }
    function isGameChat(identity) { return core.isGameChat(identity) }
    function isGameChatMuted(identity) { return core.isGameChatMuted(identity) }
    function isGameChatMxid(mxid) { return core.isGameChatMxid(mxid) }
    function cornerOf(identity) { return core.cornerOf(identity) }
    function cornerOfMxid(mxid) { return core.cornerOfMxid(mxid) }
    function isAside(identity) { return core.isAside(identity) }
    function isAsideMxid(mxid) { return core.isAsideMxid(mxid) }
    function inMyCorner(identity) { return core.inMyCorner(identity) }
    function cornerNames(ids) { return core.cornerNames(ids) }
    function cornerMatesOf(identity) { return core.cornerMatesOf(identity) }
    // 9.4 gate hook: the first participant in the call who is not me (a full identity).
    function _firstOtherParticipant() {
        var out = []
        for (var i = 0; i < root.mVideoTiles.length; i++) {
            var t = root.mVideoTiles[i]
            var p = t.participant || ""
            // The self tile carries participant "You"; real peers are full "@…" identities.
            if (t.id === "vid_selfview" || p.charAt(0) !== "@") continue
            if (root.tileMxid(p) !== login.userId && out.indexOf(p) === -1) out.push(p)
        }
        out.sort()   // deterministic: the gate's roles depend on it (test2 before test3)
        return out.length > 0 ? out[0] : ""
    }
    function isShareTile(t) { return core.isShareTile(t) }
    function isShareTileId(id) { return core.isShareTileId(id) }
    function isWatched(id) { return core.isWatched(id) }
    function isListening(id) { return core.isListening(id) }
    function setListening(id, on) { return core.setListening(id, on) }
    function _syncWatched() { return core._syncWatched() }
    function _hookArg(flag) { return core._hookArg(flag) }
    function _navHasCall() { return core._navHasCall() }
    function hideTile(id) { return core.hideTile(id) }
    function hideTileRemember(md) { return core.hideTileRemember(md) }
    function unhideTile(id) { return core.unhideTile(id) }
    function unhideAllTiles() { return core.unhideAllTiles() }
    function _applyHiddenMemory() { return core._applyHiddenMemory() }
    function _applyVisibilityPause() { return core._applyVisibilityPause() }
    function openPip(tileId, participant, name, isShare) { return core.openPip(tileId, participant, name, isShare) }
    function persistChatMemory() { core.persistChatMemory() }
    function markLocalCorner() { core._cornerLocal = true }   // 10.1 (TH-FLOAT-02)
    function refreshDeviceMenus() { return core.refreshDeviceMenus() }
    function ensureOverlay() { return core.ensureOverlay() }
    function playCallChime(kind) { return core.playCallChime(kind) }
    function playUiSound(kind) { return core.playUiSound(kind) }
    function previewSound(file, restart) { return core.previewSound(file, restart) }
    function startRing() { return core.startRing() }
    function stopRing() { return core.stopRing() }
    // 10.6 (REACH A5.6, audit 15d): the OS notification only when the window is NOT active — the
    // in-app card and the ring already cover a focused window (the web posts it only when hidden).
    function notifyIncomingCall(roomId, roomName, who) { if (settings.pref("notify.calls") !== "0" && !root.active) login.notifyIncomingCall(roomId, roomName, who) }
    // Islands C2 gate hook: --tinhat-fracprobe lists, 12 s after start (and again at 24 s), every visible item whose
    // window-space top or height is not a whole pixel — the lengths the dock host will measure must be integers (the
    // solver is integer-only; ISLANDS-ARCH §4.2 C2). Never on for users.
    Timer {
        interval: 12000; repeat: true; running: Qt.application.arguments.indexOf("--tinhat-fracprobe") >= 0
        property int n: 0
        onTriggered: {
            n++; if (n > 2) { stop(); return }
            var out = [], seen = 0
            function frac(v) { return Math.abs(v - Math.round(v)) > 0.001 }
            function walk(it, depth) {
                if (!it || !it.visible || depth > 40) return
                seen++
                var p = it.mapToItem(null, 0, 0)
                if ((frac(p.y) || frac(it.height)) && it.height > 0.5 && it.width > 0.5)
                    out.push(depth + " " + String(it).replace(/_QMLTYPE_\d+|\(0x[0-9a-f]+\)/g, "") + (it.objectName ? " '" + it.objectName + "'" : "")
                             + " y=" + p.y.toFixed(3) + " h=" + it.height.toFixed(3) + " x=" + p.x.toFixed(1) + " w=" + it.width.toFixed(1))
                for (var i = 0; i < it.children.length; i++) walk(it.children[i], depth + 1)
            }
            walk(root.contentItem, 0)
            console.log("[fracprobe] pass " + n + ": " + out.length + " of " + seen + " visible items fractional")
            for (var j = 0; j < Math.min(out.length, 400); j++) console.log("[fracprobe] " + out[j])
        }
    }

    // 11.0 GPU gate hooks (modular/gpu/desktop/idle-gate.sh --extra; never on for users):
    //   --tinhat-busymark   the house busy mark, no progress, over the window (the "busy indicator 60 s" row)
    //   --tinhat-ring=SECS  a test incoming-call card SECS after the main window shows (the ring rows; no call exists)
    readonly property bool _busyProbe: Qt.application.arguments.indexOf("--tinhat-busymark") >= 0
    readonly property int _ringProbe: {
        var a = Qt.application.arguments
        for (var i = 0; i < a.length; i++) if (String(a[i]).indexOf("--tinhat-ring=") === 0) return parseInt(String(a[i]).substring("--tinhat-ring=".length)) || 20
        return 0
    }
    ThBusyIndicator {
        visible: root._busyProbe
        running: visible
        anchors.centerIn: parent
        z: 900
        size: 36
        color: Th.loaderSpinnerFg
        label: qsTr("Loading…")
    }
    Timer {
        interval: Math.max(1, root._ringProbe) * 1000
        running: root._ringProbe > 0
        onTriggered: { console.log("[gpugate] ring probe: presenting a test incoming-call card"); incomingToast.present("!gpugate-ring:test", "Ring test", "jordan") }
    }

    // Calls round M1: the call in this room runs on another server — ask before any token goes there
    CallHostDialog {
        id: callHostDialog
        app: root
        promptJson: String(callctl.callHostPrompt || "")
    }

    // 10.0 incoming calls: the card over everything + the ring; Join/Switch opens the room and
    // hands the call controller the switch (leave-then-join when already in a call).
    // a11y round 2 (M3): the screen-reader voice of the window (AppCore.srAnnounce): an accessibility announcement
    // (polite, or assertive when urgent) — the web's live regions (ui/announce.tsx). Draws nothing.
    Item {
        id: srVoice
        width: 1; height: 1
        Accessible.role: Accessible.StaticText
        function say(t, urgent) { Accessible.announce(t, urgent ? Accessible.Assertive : Accessible.Polite) }
    }
    // games round 2 (F7): table reactions are announced politely through the same voice (HoldemTable coalesces them)
    function gameAnnounce(t) { srVoice.say(String(t), false) }
    IncomingCallToast {
        id: incomingToast
        app: root
        parent: Controls.Overlay.overlay
        z: 1000
        // A15.3 (2026-11-13): once the ring is over the card settles into the top-right corner, narrower and one line
        // (it stayed big at top centre until Join, Dismiss or the call's end)
        width: incomingToast.settled ? Math.min(parent.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 20)
                                     : Math.min(parent.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 28)
        x: incomingToast.settled ? parent.width - width - Kirigami.Units.gridUnit : (parent.width - width) / 2
        anchors.top: parent.top
        anchors.topMargin: Kirigami.Units.gridUnit
        onJoinRequested: function (roomId) {
            root.openRoomId(roomId)
            callctl.switchCall(roomId)
        }
    }
    Connections {
        target: login
        function onIncomingCall(roomId, roomName, who) { incomingToast.present(roomId, roomName, who) }
        function onIncomingCallEnded(roomId) { incomingToast.ended(roomId) }
        // DM ringing (ringglue.rs): the person I'm calling declined — the words + the end tone (the web: the same)
        // shownMs = ringglue.rs DECLINED_SHOWN_MS (= the web's); gates read the stderr line (tools/README-gates.md)
        function onCallDeclined(roomId, text, shownMs) { core.notify(text, shownMs); root.playCallChime("leave") }
        // selfhost/firstrun §5: accepting a DM invite (room list or DM strip) opens that DM
        function onDmAccepted(roomId) { root.openRoomId(roomId) }
        // fix/verify-request: one of my devices asked to verify but its request couldn't be used (a clock, or keys not in yet)
        function onVerifyNotice(text) { core.notify(text, 15000) }
        function onToastAction(action) {
            if (action === "sound:notify") { root.playUiSound("notify"); return }
            // games round 2 §8.3: a "your turn" notice clicked: the window up, that room's call stage on the table
            if (action.indexOf("game-turn:") === 0) {
                root.raise(); root.requestActivate()
                var gr = action.substring(10)
                if (gr.length > 0 && !(root.mInCall && root.mCallRoomId === gr)) root.openRoomId(gr)
                if (root.playCtl && root.playCtl.tableId !== "") root.setGameStage("table")
                return
            }
            // 10.6 (REACH A5.6): a new DM / DM invite / mention flashes the taskbar button while the
            // window is not active (desktop notifications on — Rust decides).
            if (action === "alert") { if (!root.active) root.alert(0); return }
            // 10.6 (REACH A5.1): a NEW DM invite — the notify sound (the OS notification "<inviter>
            // wants to chat" and the "alert" flash come from Rust). A NEW room invite also gets the
            // in-app toast.
            if (action.indexOf("invite-dm:") === 0) { root.playUiSound("notify"); return }
            // selfhost (docs/GUESTS.md, the web's watch.ts): "Ana is waiting to come in as a guest" — the in-app toast
            // with Open (the chime and the OS notification come from Rust, guests_ctl.rs announce)
            if (action.indexOf("guest-waiting:") === 0) {
                var gt = action.indexOf("\t"), gRoom = action.substring(14, gt > 0 ? gt : action.length)
                // A27.4 (Sunday QoL): a third field = the waiting id → Let in on the notice (guests_ctl.rs announce)
                var gRest = gt > 0 ? action.substring(gt + 1) : "", gt2 = gRest.indexOf("\t")
                var gText = gt2 >= 0 ? gRest.substring(0, gt2) : gRest, gId = gt2 >= 0 ? gRest.substring(gt2 + 1) : ""
                if (gt > 0 && gId.length > 0) root.showPassiveNotification(LinkGate.plain(gText), 8000, "Let in", function () { root.guestsCtl.letIn(gId) })
                else if (gt > 0) root.showPassiveNotification(LinkGate.plain(gText), 8000, "Open", function () { root.openRoomId(gRoom) })
                return
            }
            if (action.indexOf("invite-room:") === 0) {
                var tab = action.indexOf("\t")
                if (tab > 0) root.showPassiveNotification(LinkGate.plain(action.substring(tab + 1)), 4000)
                root.playUiSound("notify")
                return
            }
            // A clicked invite notification: "invite:people:<id>" (a DM → People, where it waits
            // with Accept / Decline) or "invite:home:<id>" (a room → Home).
            if (action.indexOf("invite:") === 0) {
                var inv = action.substring(7), c = inv.indexOf(":")
                root.bringToFront()
                if (c > 0 && nav.activeSpace !== inv.substring(0, c)) nav.selectSpace(inv.substring(0, c))
                return
            }
            if (action.indexOf("join:") === 0) { root.bringToFront(); incomingToast.join(action.substring(5)); return }
            // 10.1 (TH-GAP-06 / TH-CAL-11): a clicked message toast opens the room; a clicked
            // reminder opens the event.
            if (action.indexOf("open:") === 0) {
                root.bringToFront()
                root.openRoomId(action.substring(5))
                return
            }
            // threads (docs/THREADS.md): a thread reply's toast opens the room and the thread ("thread:<room>\t<root>")
            if (action.indexOf("thread:") === 0) {
                var tr = action.substring(7), tk = tr.indexOf("\t")
                root.bringToFront()   // L2 A33.2: un-minimised, like every other notification click
                if (tk > 0) root.openThread(tr.substring(0, tk), tr.substring(tk + 1))
                else root.openRoomId(tr)
                return
            }
            // docs/NOTIF-ACTIONS.md: Reply where no inline field (or not trusted) — the room with the composer focused
            if (action.indexOf("compose:") === 0) {
                root.bringToFront()
                root.openRoomId(action.substring(8))
                Qt.callLater(function () { if (root.roomShown && root.conversationView) root.conversationView.focusComposer() })
                return
            }
            if (action.indexOf("calendar:") === 0) {
                var rest = action.substring(9), k = rest.indexOf("/")
                root.bringToFront()
                if (k > 0) root.openCalendarEvent(rest.substring(0, k), rest.substring(k + 1))
                return
            }
        }
    }
    // selfhost: the guest room's answers (guests_ctl.rs): its toasts where the person is looking, the guest link onto the
    // clipboard, "Open the Guests room" (joined first when needed) — Settings steps aside for the room
    // A11.2 / D03.8: what Mark all as read did ("Marked 3 rooms in Home as read", "Nothing to mark as read in Home")
    Connections {
        target: nav
        function onMarkedRead(text) { root.showPassiveNotification(LinkGate.plain(text), "short") }
    }
    Connections {
        target: guestsCtl
        function onToast(text, timeoutMs) { root.settingsToast(text, timeoutMs) }
        function onCopyReady(link, text) { root.copyToClipboard(link); root.settingsToast(text, 5000) }
        function onOpenReady(roomId) {
            settingsWindow.close()
            root.bringToFront()
            root.openRoomId(roomId)
        }
    }
    function ecOutputLabels() { return core.ecOutputLabels() }
    function toggleEcOutput(node) { return core.toggleEcOutput(node) }
    function shareCurRes() { return core.shareCurRes() }
    function shareCurTier() { return core.shareCurTier() }
    function setCallLayout(m) { return core.setCallLayout(m) }
    function verNewerOrSame(a, b) { return core.verNewerOrSame(a, b) }
    function _bootReveal(why) { return core._bootReveal(why) }
    function _sqTokens() { return core._sqTokens() }
    function _sqParts() { return core._sqParts() }
    function _sqW() { return core._sqW() }
    function _sqH() { return core._sqH() }
    function _sqFps() { return core._sqFps() }
    function _sqKbps() { return core._sqKbps() }
    function _sqEnc() { return core._sqEnc() }
    function _cqTokens() { return core._cqTokens() }
    function _cqParts() { return core._cqParts() }
    function _cqW() { return core._cqW() }
    function _cqH() { return core._cqH() }
    function _cqSim() { return core._cqSim() }
    function tileAudioLevel(participant, isSelf, selfMuted) { return core.tileAudioLevel(participant, isSelf, selfMuted) }
    function localpart(mxid) { return core.localpart(mxid) }
    function senderColor(mxid) { return core.senderColor(mxid) }
    function dayLabel(ms) { return core.dayLabel(ms) }
    function sameDay(a, b) { return core.sameDay(a, b) }
    // A33.2: a click on a notification (or a toast's Open) brings the window back for real — un-minimised (a minimised
    // window that was only raised stayed in the taskbar), and maximised / full screen again if it was. Best effort on
    // Wayland, where the minimised state isn't reported to the app.
    property int _lastShownVisibility: Window.Windowed
    function bringToFront() {
        if (root.visibility === Window.Minimized || root.visibility === Window.Hidden) {
            if (root._lastShownVisibility === Window.Maximized) root.showMaximized()
            else if (root._lastShownVisibility === Window.FullScreen) root.showFullScreen()
            else root.showNormal()
        } else {
            root.visible = true
        }
        root.raise(); root.requestActivate()
    }
    onVisibilityChanged: {
        if (root.visibility === Window.Windowed || root.visibility === Window.Maximized || root.visibility === Window.FullScreen)
            root._lastShownVisibility = root.visibility
        root._applyVisibilityPause()   // Window signal; the work lives in the core
        // Pad QOL: the OS took the window out of full screen (its own key / gesture): a share's full screen is over too
        if (core.shareFullscreen.length > 0 && root.visibility !== Window.FullScreen) root.leaveShareFullscreen(true)
    }
    title: qsTr("Tin Hat")
    // 0.8.24: hidden until the session is restored and the rooms are in (or there is no
    // session) — the StartupWindow narrates the wait; _bootReveal() shows us + closes it.
    visible: false
    width: 980
    height: 720
    minimumWidth: 480
    minimumHeight: 520
    // 10.1 (TH-SHELL-05 / TH-PREF-07): the window comes back the size (and, off Wayland, the place)
    // you left it, maximised if it was maximised. Every launch used to be 980×720.
    WindowMemory { id: mainMemo; target: root; key: "main"; store: settings }

    // Closing the main window must QUIT the process — not just hide it — unless the tray keeps Tin Hat (below). cxx-qt-lib
    // 0.8 can't set quitOnLastWindowClosed from Rust, and secondary top-level windows (PiP / floating chats / WebEngine
    // surfaces) keep the auto-quit from firing, so the event loop would run forever with the call still publishing (the
    // zombie-camera-broadcast bug). Qt.quit() makes app.exec() return regardless; main.rs then runs the (bounded)
    // leave_on_exit() teardown which releases the camera + disconnects the SFU.
    // UI audit ws05: with a tray icon shown (Windows, Linux with a StatusNotifier host) and "Keep running in the tray when
    // I close the window" on (the default), the ✕ hides the window and everything goes on — a call too (never a silent
    // hang-up). Quit Tin Hat in the tray's menu always quits. With no tray, or the setting off, the ✕ is what it was:
    // quit, asking first in a call (10.1 TH-SHELL-04). The rules: tray_ctl.rs close_action.
    onClosing: (close) => {
        // the tray is asked again now (Qt answers live: a StatusNotifier watcher on Linux); the call state is read live too
        var act = trayCtl.closeAction(root._trayShownNow(), root.trayKeep, root._trayQuitting, root._callUpNow(), root._quitConfirmed)
        if (act === "hide") {
            close.accepted = false
            root._hideToTray()
            return
        }
        // 10.1 (TH-SHELL-04): mid-call, the ✕ asks first; quitConfirm re-enters with the flag set.
        if (act === "confirm") {
            close.accepted = false
            quitConfirm.open()
            return
        }
        root._quitNow()
    }
    function _quitNow() {
        // Close secondary top-level Windows FIRST. cxx-qt-lib 0.8 can't set
        // quitOnLastWindowClosed from Rust, so a lingering secondary window (soundboard /
        // watch-party) can keep the event loop alive even after Qt.quit() — leaving a zombie
        // that never runs leave_on_exit (the SFU-socket ghost). Closing them makes quit reliable.
        soundboardPanel.close()
        watchPartyWindow.quietClose = true   // 11.3 QOL: no Rejoin toast while quitting
        if (watchPartyWindow.close) watchPartyWindow.close()
        if (memoriesWindow.close) memoriesWindow.close()   // Y3: leaves a synced replay cleanly
        if (calendarWindow.close) calendarWindow.close(); gameReelWindow.close()   // 0.8.26
        if (iconGallery.close) iconGallery.close()
        if (_overlayWin) _overlayWin.close()
        if (root.trayIcon) root.trayIcon.visible = false   // ws05: the icon goes with us, not a moment later
        Qt.quit()
    }

    // ---- UI audit ws05: the tray icon (TrayIcon.qml) and close-to-tray (tray_ctl.rs) ----
    TrayController { id: trayCtl }
    readonly property bool traySupported: trayCtl.supported(Qt.platform.os)
    // the setting "Keep running in the tray when I close the window" (ui-close-to-tray: "0" = off; never set = on)
    property bool trayKeep: trayCtl.keepInTray(settings ? settings.uiPref("close-to-tray") : "")
    function setTrayKeep(on) {
        root.trayKeep = on; settings.applyUiPref("close-to-tray", on ? "1" : "0")
        if (!on && !root.visible && core._bootShown) root.bringToFront()   // the icon goes: a hidden window comes back
    }
    property var trayIcon: null
    // a tray host is there (Windows always; Linux: a StatusNotifier watcher — not plain GNOME). Windows (Qt's
    // `available`) is a CONSTANT property: this binding is the answer at start, _trayShownNow() asks again; Linux
    // (SniTray, tray_sni.rs) is live
    readonly property bool trayAvailable: root.trayIcon !== null && root.trayIcon.available === true
    // Linux tray: why there is no tray, for Settings: "guard" (the start guard turned it off for this build), "error"
    // (it failed to start), or the Linux host's answer (SniTray.reason: "no-watcher", "no-host", "error: …")
    property string _trayOff: ""
    readonly property string trayWhy: root._trayOff !== "" ? root._trayOff
        : (root.trayIcon !== null && root.trayIcon.reason !== undefined ? root.trayIcon.reason : "")
    // Linux also needs `shown` (SniTray: registered with a watcher right now — not pending, failed or lost); Windows'
    // icon has no such property (undefined), so its rule is unchanged
    function _trayShownNow() { return root.trayIcon !== null && root.trayIcon.available === true && root.trayIcon.visible === true
        && root.trayIcon.shown !== false }
    // a LIVE call state (joining, in it, reconnecting, hanging up): the quit question's rule. Not the restart guard's
    // uiScaleCallUp, which also counts a failed join (mCallFailed: only the "Couldn't join the call" banner is left,
    // nothing to hang up) — that made a Quit after a failed join ask "Leave the call and quit?" and the Windows
    // installer's quit request wait out its 12 s and force-close (12.3, found on Windows). The m* mirrors lag up
    // to a second while hidden, so the controller's own flags count too.
    function _callUpNow() {
        return root.mInCall || root.mConnecting || core.mReconnecting || core.mHangingUp
            || (callctl ? (callctl.inCall === true || callctl.connecting === true || callctl.reconnecting === true
                           || callctl.hangingUp === true) : false)
    }
    readonly property string trayState: trayCtl.iconState(root.mNavBadge, root.mInCall, root.mMicMuted)
    readonly property string trayTooltip: trayCtl.tooltip(root.mNavBadge, root.mInCall, root.mMicMuted)
    function trayIconUrl(state) {
        var f = state === "unread" ? "tinhat-tray-unread.png" : state === "call" ? "tinhat-tray-call.png"
              : state === "call-muted" ? "tinhat-tray-muted.png" : "tinhat-tray.png"
        return "file://" + login.assetsPath + "/appicon/" + f
    }
    property bool _trayQuitting: false
    // Linux tray (2026-12-06): the tray is made once the main window is on screen (the 1 s timer below), never while the
    // QML loads, and under the start guard (tray_ctl.rs guardBegin/guardDone): if creating it ever takes the process
    // down, the next start of that build has no tray and the X quits as in 12.2.4. Linux: SniTrayIcon.qml (our own
    // StatusNotifierItem, no Qt platform theme involved); Windows: TrayIcon.qml (Qt.labs.platform).
    property bool _trayTried: false
    function _makeTray() {
        if (!root.traySupported || root._trayTried) return
        root._trayTried = true
        var why = trayCtl.guardBegin()
        if (why !== "") { root._trayOff = why; console.warn("[tray] no tray icon: the start guard (" + why + ")"); return }
        var c = Qt.createComponent(Qt.platform.os === "linux" ? "SniTrayIcon.qml" : "TrayIcon.qml")
        if (c.status !== Component.Ready) {
            trayCtl.guardDone()
            root._trayOff = "error"
            console.warn("[tray] no tray icon: " + c.errorString())
            return
        }
        var t = c.createObject(root, { app: root })
        trayCtl.guardDone()
        if (t === null) { root._trayOff = "error"; console.warn("[tray] no tray icon: it could not be created"); return }
        root.trayIcon = t
        console.log("[tray] icon created; available=" + root.trayAvailable + " shown=" + root._trayShownNow())
    }
    function showFromTray() { root.bringToFront() }
    function _hideToTray() {
        console.log("[tray] window hidden to the tray (inCall=" + root.mInCall + ")")
        root.hide()
        // the first time only: say where Tin Hat went and how to quit (an OS notification; the window is gone)
        if (settings.uiPref("close-to-tray-told") !== "1") {
            settings.applyUiPref("close-to-tray-told", "1")
            if (root.trayIcon) root.trayIcon.showMessage(qsTr("Tin Hat is still running"),
                "It's in the tray, so calls and messages keep coming. To quit, use Quit Tin Hat in the tray icon's menu. "
                + "You can change this in Settings → Notifications.")
        }
    }
    // Quit Tin Hat — the tray's Quit, the sign-in screen's Quit, the installer's quit request: never hides to the tray
    function quitTinHat() {
        root._trayQuitting = true
        // in a call the question comes first (never a silent hang-up); it needs the window
        if (root._callUpNow() && !root._quitConfirmed) {
            root.bringToFront()
            quitConfirm.open()
            return
        }
        root._quitNow()
    }
    function trayToggleMic() {
        if (!root.mInCall) return
        if (root.mServerMuted) return   // RBAC §7.4: locked (the menu item says so and is disabled)
        callctl.toggleMic()
    }
    // a second launch asked for the window (tray_ctl.rs request_show): it comes back, wherever it was; the Windows
    // installer's helper asked Tin Hat to quit (Repair / Uninstall, tinhat-maint.ps1): it quits
    Timer {
        interval: 1000; repeat: true; running: true
        onTriggered: {
            if (core._bootShown && !root._trayTried) root._makeTray()   // Linux tray: after the window is on screen
            if (trayCtl.takeQuitRequest()) { root.quitTinHat(); return }
            if (core._bootShown && trayCtl.takeShowRequest()) root.bringToFront()
        }
    }

    // ---- Theming (desktop C1, docs/MIGRATING-THEME.md): every colour comes from the Th singleton — the ACTIVE theme,
    // one colour per role and element token (qml/Th.qml, generated from crates/theme/tokens.json), filled by
    // AppCore.applyTheme() through the Rust engine at start and on every switch. Paint an element with its token
    // (Th.composerBorderFocus); a status colour (danger/warning/success/onAccent) is a token too — never a literal.

    property string baseFontFamily: Qt.application.font.family
    font.family: baseFontFamily

    // ---- Global polish design tokens (shared with the component .qml files,
    // which receive `root` as their `app` property). Radii grow a touch for furry.
    readonly property real radiusSm: Tokens.radiusSm
    readonly property real radius: Tokens.radius
    readonly property real radiusLg: Tokens.radiusLg
    readonly property real radiusXl: Tokens.radiusXl
    readonly property real pad: Kirigami.Units.largeSpacing
    readonly property real padLg: Kirigami.Units.largeSpacing * 1.5
    // 11.0 (GPU.md §1, R3): THE duration token and its steps come from the Motion singleton — 0 while the motion
    // switch is off (window not focused, or Reduce motion — the app's or the platform's), so every Behavior in the
    // app snaps then, and the reel jumps. Steps: dur 120 · durShort 100 · durSlow 180 · durLong 200 · durVeryLong 400.
    readonly property int dur: Motion.dur
    readonly property int durShort: Motion.durShort
    readonly property int durLong: Motion.durLong
    readonly property int durVeryLong: Motion.durVeryLong
    readonly property bool animate: Motion.animate
    readonly property string winState: Motion.winState
    readonly property bool reducedMotion: Motion.reducedMotion
    // 11.0 (GPU.md): the low-GPU contract's rules (lowgpu_ctl.rs) for components that take `app`
    readonly property LowGpuController lowgpu: core.c_lowgpu
    // 11.0 (GPU.md §1): this window's REAL exposure — written by the C++ input filter (video_bridge.cpp) on every
    // expose / show / hide event; AppCore's window state reads it (KWin Wayland never reports a minimise).
    property bool thExposed: true
    // 11.0 (GPU.md §1): the in-app frame meter — TINHAT_FRAME_METER=1 logs this window's drawn frames every 5 s ("[frames]
    // main …"), for the gates on a GPU machine or under Wayland where the scene-graph log isn't available. Off: nothing runs.
    property int _frames: 0
    Connections { target: root; enabled: root.lowgpu.frameMeter; function onFrameSwapped() { root._frames++ } }
    Timer {
        interval: 5000; repeat: true; running: root.lowgpu.frameMeter
        onTriggered: { root.lowgpu.logFrames("main", root._frames, 5); root._frames = 0 }
    }
    // 10.1 (TH-PREF-11): one clock for the app — "system" | "12" | "24" (Appearance pane).
    property string clockMode: "system"
    function setClockMode(m) { root.clockMode = m; settings.applyUiPref("clock", m) }
    function fmtClock(ms) {
        var d = new Date(ms)
        return root.clockMode === "12" ? Qt.formatTime(d, "h:mm AP")
             : root.clockMode === "24" ? Qt.formatTime(d, "HH:mm")
             : Qt.formatTime(d, Locale.ShortFormat)
    }
    // A05.5: a message's full date (the stamp's tooltip) follows the same clock setting — "Wed, Sep 23, 2026 6:06:30 AM"
    // with 12 h, "… 06:06:30" with 24 h (the web's fmtFull); the system clock keeps the system's long format.
    function fmtFull(ms) {
        var d = new Date(ms)
        if (root.clockMode === "12") return Qt.formatDate(d, "ddd, MMM d, yyyy") + " " + Qt.formatTime(d, "h:mm:ss AP")
        if (root.clockMode === "24") return Qt.formatDate(d, "ddd, MMM d, yyyy") + " " + Qt.formatTime(d, "HH:mm:ss")
        return Qt.formatDateTime(d, Locale.LongFormat)
    }
    readonly property int durSlow: Motion.durSlow


    // 0.8.31: right-click / long-press a call tile → that person's volume dials, the
    // SAME menu the left bar opens (ParticipantVolumeMenu). Own tile: nothing to set. The menu
    // is anchored to the window content, not the delegate — tiles are rebuilt on roster
    // changes and a Menu whose parent dies closes with it.
    function openTileVolumeMenu(tile, pos) {
        if (!tile || tile.isSelf || !tile.modelData) return
        var md = tile.modelData
        var mxid = root.tileMxid(md.participant || "")
        if (mxid.length === 0) return
        tileVolMenu.mxid = mxid
        tileVolMenu.participant = md.participant || ""   // 9.4: corners target a full identity
        // Same fallback as the tile's name strip: display name, else the localpart.
        tileVolMenu.name = (md.name && md.name.length > 0) ? md.name : root.localpart(md.participant || "")
        tileVolMenu.viewTile = { id: String(md.id || ""), share: md.screenshare === true, self: false, fake: root.fakeCall === true }   // P9
        // Mapped INTO root.contentItem, the item it pops at (fix/sliders-volume): mapToItem(null) gave window coordinates,
        // and the content sits under the window-wide banner strip (header), so with a banner up (unverified device,
        // update, offline, safe mode) the menu opened one banner-height (~50 px) below the pointer.
        var pt = tile.mapToItem(root.contentItem, pos.x, pos.y)
        tileVolMenu.popup(root.contentItem, pt.x, pt.y)
    }

    // Navigation view mode (saved, like the theme) — ONE view type or the other:
    //   "persistent" = the Discord-style Spaces rail + room panel pinned as a left
    //                  sidebar, with the selected room as context (default);
    //   "corner"     = the SAME nav tucked into a top-left hover dock, no static
    //                  sidebar at all (for OLED users avoiding burn-in).
    // DynamicColumns shows sidebar+conversation side-by-side; SingleColumn = conversation
    // fills the window (the nav lives only in the corner dock).
    readonly property bool sidebarCollapsed: navMode === "corner"
    // 11.0 (islands C5): the dock host reads the mode through its view state (root.dockView: corner = the nav
    // collapsed into the drawer; "fill the app" collapses it too), so nothing here touches a page row any more.
    function setNavMode(mode) {
        if (mode !== "persistent" && mode !== "corner") return
        root.navMode = mode
        login.setNavMode(mode)
    }
    // "Hide room list" now means "tuck the nav into the corner" and vice-versa.
    function toggleSidebar() { root.setNavMode(root.navMode === "persistent" ? "corner" : "persistent") }


    // ---- Voice overlay HUD (OverlayWindow.qml): created lazily and dynamically so a
    // platform without org.kde.layershell (e.g. a future Windows build) just loses the
    // feature instead of failing Main.qml's load. All state flows through bindings on
    // `app`; the window manages its own visibility (it unmaps itself when quiet).
    // GUI-verification hooks (screenshot automation without coordinate clicking):
    //   --tinhat-settings   opens the Settings sheet after login and advances one pane
    //                        every 4s (wraps), so a screenshot loop can tour all panes.
    Timer {
        id: guiSettingsTour
        property int tick: 0
        interval: 4000; repeat: true
        running: Qt.application.arguments.indexOf("--tinhat-settings") >= 0 && root.mLoggedIn
        onTriggered: {
            if (tick === 0) settingsWindow.openAt("profile")
            else if (!settingsWindow.visible) { running = false; return } // user closed it — stop
            else settingsWindow.cyclePane(tick - 1)
            tick++
        }
    }

    //   --tinhat-pane=<key|n>   opens Settings PINNED to that pane (a key — profile, privacy, security, invites, audio,
    //                        calls, appearance, notifications, shortcuts, overlay, about — or a 10.x number) and never
    //                        advances, so a screenshot/interaction test can click and type without racing the tour timer
    //                        above (which cycles every 4s and silently moved the target mid-test).
    readonly property string guiPinnedPane: {
        var args = Qt.application.arguments
        for (var i = 0; i < args.length; i++)
            if (args[i].indexOf("--tinhat-pane=") === 0) return String(args[i].substring("--tinhat-pane=".length))
        return ""
    }
    Timer {
        id: guiPanePin
        interval: 3500; repeat: false
        running: root.guiPinnedPane.length > 0 && root.mLoggedIn
        onTriggered: settingsWindow.openAt(root.guiPinnedPane)
    }




    // Open the zoomable image lightbox (called from ChatBubble.imageClicked, incl. floating
    // chats which reach it via their `app` reference).
    // 10.1 (TH-FLOAT-08, interim): a photo tapped in a floating chat-head opens HERE, so bring
    // this window forward instead of opening the lightbox behind the game.
    function openLightbox(url, w, h, alt) { root.raise(); root.requestActivate(); lightbox.show(url, w, h, alt) }
    function upgradeLightbox(fromUrl, toUrl) { lightbox.upgrade(fromUrl, toUrl) }   // ui-audit ws09
    // ctx = the surface it was opened from (a room, or a space's own id); none = no prestige token (rev 2 §3.3)
    property string profileCtx: ""
    function openProfileFlyout(mxid, ctx) { root.profileMxid = mxid; root.profileCtx = ctx ? String(ctx) : ""; root.raise(); root.requestActivate(); profileFlyout.open() }
    // widgets (step 2): the app menu's "Add widget…" (WidgetHost opens its gallery), Up next's "+ New event" and
    // "Game TBD · Pick" (the Game Reel on that event, its container first).
    signal widgetGalleryRequested()
    function openCalendarNew() { calendarWindow.openOrRaise(); calendarWindow.startNew("") }
    function openGameReelFor(container, id) { gamesCtl.setRoom(container); gamesCtl.setSession(id); gameReelWindow.openOrRaise() }
    // 0.8.33: calendar cards in chat — open the event in the calendar window / answer in place.
    function openCalendarEvent(container, id) {
        calendarWindow.openOrRaise()
        calCtl.openEvent(container, id)
    }
    function calendarRsvp(container, id, status) {
        if (container.length > 0 && container !== root.mCalContainer) { openCalendarEvent(container, id); return }
        var ev = null
        for (var i = 0; i < root.mCalEvents.length; i++) if (root.mCalEvents[i].id === id) { ev = root.mCalEvents[i]; break }
        var cur = (ev && ev.my) ? String(ev.my.status || "") : ""
        var opts = (ev && ev.my && ev.my.options) ? ev.my.options : []
        calCtl.rsvp(id, cur === status ? "" : status, JSON.stringify(opts))
    }
    function openEcOutputs() { callOptions.close(); callctl.refreshOutputs(); ecOutputsPopup.open() }   // 10.1 (TH-POP-18): one panel at a time
    function openAudioSettings() { settingsWindow.openAt("audio") }
    // 0.8.33: the call CHROME — every tile button and the call bar — stays out of the way.
    // It shows only while the window is focused AND the pointer is over the call, fades out after
    // 3 s without pointer movement and comes straight back on movement. A popover / menu opened
    // from the bar, or the pointer resting on the bar, holds it. Layout never moves: the bar keeps
    // its space and fades (a slight rise), so nothing jumps under the pointer.
    property bool callPointerIdle: false
    readonly property bool chromeProbe: Qt.application.arguments.indexOf("--tinhat-chrome") >= 0 // gates: always shown
    // The call page is created by the PageRow in its OWN component scope, so root cannot reach
    // its ids — the page PUBLISHES hover / bar-hover / menu state into these three instead.
    property bool callHoverActive: false   // pointer over the call panel
    property bool callBarHovered: false    // pointer resting on the call bar
    property bool callMenuHold: false      // a menu / popup opened from the bar is up
    readonly property bool callChromeShown: root.chromeProbe
        || (core.mMutedTalkBubble && root.mInCall) // 10.5: the "You're muted" bubble brings the bar (and its pulsing mic) up
        || (root.active && ((root.callHoverActive && !root.callPointerIdle) || root.callBarHovered || root.callMenuHold
                            || callOptions.opened || streamPopover.opened || soundboardPanel.opened || tileVolMenu.opened || ecOutputsPopup.opened))
    // 11.0.2 (2026-09-28): the call BAR also stays while "Keep call buttons visible" is on (its pin, Settings →
    // Calls, call.bar.pin.toggle) — whatever the pointer or the focus; the tile buttons keep following callChromeShown.
    // A pinned bar is static: no timer or animation of its own (the idle timer only feeds the tile chrome then).
    readonly property bool callBarShown: root.callChromeShown || root.callBarPinned
    function callChromeMoved() { root.callPointerIdle = false; callChromeIdle.restart() }
    Timer { id: callChromeIdle; interval: 3000; onTriggered: root.callPointerIdle = true }
    // 0.8.33 gate hook: --tinhat-callopts=mic|speaker|camera|outputs opens that slide-out over
    // the (fake) call bar for screenshots.
    readonly property string callOptsProbe: {
        var a = Qt.application.arguments
        for (var i = 0; i < a.length; i++) if (String(a[i]).indexOf("--tinhat-callopts=") === 0) return String(a[i]).substring("--tinhat-callopts=".length)
        return ""
    }

    // LevelMeter (the house meter) is its own file since the Settings window (LevelMeter.qml).
    // Look up a nav room by id (for the context menu).
    // Tapped a room you can see but have not joined. Confirm first — joining is public
    // (everyone there sees you arrive), so it must never happen on a stray click. Once
    // confirmed it is seamless: no invite round-trip.
    property string joinRoomId: ""
    property string joinRoomName: ""
    function askJoinRoom(roomId, roomName) {
        root.joinRoomId = roomId
        root.joinRoomName = roomName
        joinConfirm.open()
    }

    // 0.8.27: right-click on a space bubble. A space is a room, so the invite dialog, the
    // link helper and leaveRoom all work on it unchanged — the rail just never offered them.
    function openSpaceContext(id, label) {
        root.ctxRoomId = id
        root.ctxRoomName = label
        root.ctxRoomAlias = ""; root.ctxRoomPublic = false
        // 10.1 (TH-GAP-05): the main room list knows a space's alias + join rule too.
        var rooms = root.mRooms || []
        for (var i = 0; i < rooms.length; i++)
            if (rooms[i].id === id) { root.ctxRoomAlias = String(rooms[i].alias || ""); root.ctxRoomPublic = rooms[i].publicJoin === true; break }
        root.ctxRoomFav = false
        root.ctxSpaceInvited = false
        root.ctxSpaceUnread = 0
        var sps = root.mNavSpaces || []
        for (var s = 0; s < sps.length; s++)
            if (sps[s].key === id) { root.ctxSpaceInvited = sps[s].membership === "invite"; root.ctxSpaceUnread = Number(sps[s].unread) || 0; break }
        spaceMenu.popup()
    }
    // A11.3: right-click on Home / Favourites / People / Rooms (NavIsland) — their only menu item, Mark all as read
    property string ctxMetaKey: ""
    property string ctxMetaLabel: ""
    function openMetaContext(key, label) {
        root.ctxMetaKey = key
        root.ctxMetaLabel = label
        metaMenu.popup()
    }
    KeyMenu {
        id: metaMenu
        Controls.MenuItem {
            text: qsTr("Mark all as read")
            icon.name: "checkmark-symbolic"
            onTriggered: { nav.markSpaceRead(root.ctxMetaKey, root.ctxMetaLabel); root.showPassiveNotification(LinkGate.plain("Marking everything in " + root.ctxMetaLabel + " as read…"), "short") }
        }
    }
    property bool ctxSpaceInvited: false   // RBAC §7.3: the menu's space is a pending invite
    property int ctxSpaceUnread: 0         // A11.2: Mark all as read only when there is something to read
    KeyMenu {
        id: spaceMenu
        // RBAC §7.1: first, when a member.
        Controls.MenuItem {
            text: qsTr("Space settings…")
            icon.name: "configure-symbolic"
            visible: !root.ctxSpaceInvited
            height: visible ? implicitHeight : 0
            onTriggered: root.openSpaceSettings(root.ctxRoomId, "overview")
        }
        // 10.1 (TH-NAV-03): every unread room in this space, read.
        Controls.MenuItem {
            text: "Mark all as read"
            icon.name: "checkmark-symbolic"
            // A11.2: only when the space has something unread; the outcome arrives as nav's markedRead note
            visible: !root.ctxSpaceInvited && root.ctxSpaceUnread > 0
            height: visible ? implicitHeight : 0
            onTriggered: { nav.markSpaceRead(root.ctxRoomId, root.ctxRoomName); root.showPassiveNotification(LinkGate.plain("Marking everything in " + root.ctxRoomName + " as read…"), "short") }
        }
        Controls.MenuItem {
            text: "Invite people…"
            icon.name: "list-add-user"
            onTriggered: inviteDialog.open()
        }
        Controls.MenuItem {
            text: qsTr("Copy space link")
            icon.name: "link-symbolic"
            onTriggered: {
                root.copyToClipboard(root.roomInviteLink(root.ctxRoomId, root.ctxRoomAlias))
                showPassiveNotification(root.ctxRoomPublic ? qsTr("Space link copied — anyone with it can join") : qsTr("Space link copied — they will still need an invite"), 2500)
            }
        }
        Controls.MenuItem {
            text: qsTr("Open the space calendar")
            icon.name: "view-calendar-symbolic"
            onTriggered: { calCtl.openContainer(root.ctxRoomId); calendarWindow.openOrRaise() }
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: qsTr("Leave space")
            icon.name: "go-previous-symbolic"
            onTriggered: leaveSpaceConfirm.open()
        }
    }
    ConfirmDialog {
        id: leaveSpaceConfirm
        app: root
        dialogTitle: qsTr("Leave space?")
        confirmText: qsTr("Leave")
        destructive: true
        message: "Leave \"" + root.ctxRoomName + "\"? Its rooms stay joined; you'll need a new invite to get the space (and its calendar) back."
        onConfirmed: login.leaveRoom(root.ctxRoomId)
    }
    function openRoomContext(id) {
        for (var i = 0; i < root.mNavRooms.length; i++) {
            if (root.mNavRooms[i].id === id) {
                root.ctxRoomId = id
                root.ctxRoomName = root.mNavRooms[i].name
                root.ctxRoomFav = root.mNavRooms[i].favourite === true
                root.ctxRoomUnread = Number(root.mNavRooms[i].unread || 0)
                root.ctxRoomNotify = String(root.mNavRooms[i].notifyMode || "all")
                root.ctxRoomAlias = String(root.mNavRooms[i].alias || "")
                root.ctxRoomPublic = root.mNavRooms[i].publicJoin === true
                root.ctxRoomMembership = String(root.mNavRooms[i].membership || "join")
                root.ctxRoomCall = root.mNavRooms[i].call === true
                root._syncRoomNotifyMenu()
                roomMenu.popup()
                return
            }
        }
    }

    // Reusable round call-control button (mic / camera / share / leave) with a hover
    // grow + glow. `danger` = red (leave); `active` = accent-filled (toggled-on state);
    // `iconColor` lets a call site tint the glyph (e.g. muted mic = danger red so the
    // bar agrees with the tile pill); `busy` swaps the icon for a spinner (hang-up).
    // Full state set: hover, PRESSED (darker settle), DISABLED (0.5 + tooltip still
    // hoverable, so "Hanging up…" can explain itself), keyboard (tab + Space/Return +
    // visible focus ring — the nine most-used buttons in the app were mouse-only).
    // 10.5 "can they hear me?": a header pill — one measured fact, at most one action. Tones: "info"
    // (neutral — what to try), "warn" (amber — degraded, or someone else is affected), "danger" (red —
    // you can't be heard / can't hear). Hover explains; clicking the pill runs its one fix.
    // Recolor via BOTH channels for full coverage: the QtQuick Controls `palette`
    // (cascades to every Controls child — buttons, toolbars, list views, fields) AND
    // Kirigami.Theme (Kirigami components + our message bubbles, which use
    // Kirigami.Theme.highlightColor). Persistence is added back once theming is proven.
    // themes (C1): the role layer (NAMING.md §2) — every role the palette/Kirigami set before, no new ones (P46).
    palette.window: Th.surfaceWindow
    palette.windowText: Th.textPrimary
    palette.base: Th.surfaceIsland
    palette.alternateBase: Th.surfaceRaised
    palette.text: Th.textPrimary
    palette.button: Th.surfaceIsland
    palette.buttonText: Th.textPrimary
    palette.highlight: Th.accentBase
    palette.highlightedText: Th.textOnAccent
    palette.mid: Th.borderSubtle
    palette.light: Th.surfaceRaised
    palette.dark: Th.surfaceWindow
    palette.placeholderText: Th.textSecondary
    palette.link: Th.textLink

    Kirigami.Theme.inherit: false
    Kirigami.Theme.backgroundColor: Th.surfaceWindow
    Kirigami.Theme.textColor: Th.textPrimary
    Kirigami.Theme.disabledTextColor: Th.textSecondary
    Kirigami.Theme.highlightColor: Th.accentBase
    Kirigami.Theme.highlightedTextColor: Th.textOnAccent
    Kirigami.Theme.alternateBackgroundColor: Th.surfaceIsland
    Kirigami.Theme.activeTextColor: Th.accentBright
    Kirigami.Theme.linkColor: Th.textLink
    Kirigami.Theme.positiveTextColor: Th.stateSuccess
    Kirigami.Theme.negativeTextColor: Th.stateDangerBright
    // PARITY P71: Kirigami's ONE neutral colour (the NeutralText emblems + the Warning InlineMessage), never set
    // before (Kirigami's #f67400) — the token pins exactly that for OLED/Goose; a palette theme gets its warning.
    Kirigami.Theme.neutralTextColor: Th.iconSchemeNeutral
    Kirigami.Theme.hoverColor: Th.accentBase
    Kirigami.Theme.focusColor: Th.accentBase
    color: Th.windowBg
    // ENGINE.md §10 on the desktop (11.0 step 5): a theme's look puts its interface font (type.ui) and the PERSON's text size
    // (P22, 12.1.17: Settings → Appearance, never the theme's type.size) on the window's font — every control inherits it
    // (ApplicationWindow font propagation); the house text components scale their own sizes by Th.textScale and the
    // messages take Th.fontChat / Th.fontMono. Only while the theme has them: without a look nothing is set here.
    Binding { target: root; property: "font.family"; value: Th.fontUi; when: Th.fontUi.length > 0; restoreMode: Binding.RestoreValue }
    Binding {
        target: root; property: "font.pointSize"; restoreMode: Binding.RestoreValue
        when: Th.textSize !== 100 && Kirigami.Theme.defaultFont.pointSize > 0
        value: Kirigami.Theme.defaultFont.pointSize * Th.textScale
    }

    // 0.8.16: a release bundle running from a folder (a zip in Downloads) offers to
    // install itself ONCE — Start-menu shortcut, Apps & features entry, and from then
    // on the in-app updater replaces "re-download the zip for every release".
    Timer {
        id: installPromptTimer
        interval: 2500
        repeat: false
        property bool done: false
        running: root.mLoggedIn && root.mInstallPromptDue && !done
        onTriggered: { done = true; if (root.mInstallPromptDue) installDialog.open() }
    }
    ThPromptDialog {
        id: installDialog
        title: root.mInstalledVersion.length > 0 ? qsTr("Tin Hat is already installed") : qsTr("Install Tin Hat?")
        standardButtons: Kirigami.Dialog.NoButton
        readonly property bool installedIsNewer: root.mInstalledVersion.length > 0 && root.verNewerOrSame(root.mInstalledVersion, root.mAppVersion)
        customFooterActions: [
            Kirigami.Action {
                text: root.mInstalledVersion.length > 0
                      ? (installDialog.installedIsNewer ? qsTr("Open the installed app") : qsTr("Update the installed app to this version"))
                      : qsTr("Install")
                icon.name: "system-software-install"
                enabled: !root.mInstalling
                onTriggered: {
                    if (installDialog.installedIsNewer) updater.openInstalled()
                    else updater.installToApps()
                }
            },
            Kirigami.Action {
                text: qsTr("Not now")
                enabled: !root.mInstalling
                onTriggered: { updater.dismissInstallPrompt(); installDialog.close() }
            }
        ]
        ColumnLayout {
            spacing: Tokens.space4
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 26
                wrapMode: Text.WordWrap
                text: root.mInstalledVersion.length > 0
                    ? ("You're running Tin Hat " + root.mAppVersion + " from a folder, but version " + root.mInstalledVersion
                       + " is already installed on this PC with a Start-menu shortcut."
                       + (installDialog.installedIsNewer ? " The installed one is the one that keeps itself up to date."
                                                         : " This copy is newer — it can replace the installed one."))
                    : "You're running Tin Hat straight from the folder you unzipped it into. Installing takes a few seconds: "
                      + "it goes into your apps with a Start-menu and desktop shortcut, and from then on it updates itself — "
                      + "no more downloading a new zip for every release."
            }
            Controls.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: Th.dialogHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                text: root.mInstalling ? qsTr("Copying… the installed app opens by itself when it's done.")
                    : qsTr("No administrator needed. You can always do this later from Settings → About.")
            }
            ThBusyIndicator { Layout.alignment: Qt.AlignHCenter; size: 36; color: Th.loaderSpinnerFg; visible: root.mInstalling; running: root.mInstalling }   // 11.0: still
        }
    }



    // ---- Room-list search (filters the room list by name) ----
    property string roomFilter: ""

    // "Save as…" from a file card. One dialog reused for every attachment: the pending
    // event id is captured when it opens, the same pattern the room context menu uses.
    property string saveMediaId: ""
    function askSaveMedia(eventId, suggestedName) {
        root.saveMediaId = eventId
        // Pre-fill the sender's filename so people keep the name they were given.
        saveMediaDialog.selectedFile = saveMediaDialog.currentFolder + "/" + suggestedName
        saveMediaDialog.open()
    }
    FileDialog {
        id: roomPhotoDialog
        title: qsTr("Choose a room photo")
        nameFilters: ["Images (*.png *.jpg *.jpeg *.gif *.webp)"]
        onAccepted: room.applyRoomPhoto(String(selectedFile))
    }
    FileDialog {
        id: saveMediaDialog
        title: qsTr("Save attachment")
        fileMode: FileDialog.SaveFile
        onAccepted: if (root.saveMediaId.length > 0) room.saveMediaAs(root.saveMediaId, String(selectedFile))
    }


    // ---- Room-list context menu (right-click / long-press a room) ----
    property string ctxRoomId: ""
    property string ctxRoomName: ""
    property bool ctxRoomFav: false
    property int ctxRoomUnread: 0          // 10.1 (TH-NAV-03): offers "Mark as read"
    property var roomInfoPanel: null       // 10.1 (TH-CONV-08): the room page's docked info column (null until a room is open)
    property string ctxRoomNotify: "all"   // "all" | "mentions" | "mute"
    property string ctxRoomAlias: ""
    property bool ctxRoomPublic: false
    // A04.1 (2026-11-14): the row's membership ("join" | "invite" | "none") — joined-only items hide on an invite or a
    // listed room you are not in (the web's menus.tsx), and Leave reads "Decline invite" / hides
    property string ctxRoomMembership: "join"
    property bool ctxRoomCall: false   // A04.3: a call is live in the room (the row's `call`)
    // A04.3 (2026-11-14): the room menu's call item — the web's roomMenuCall.ts, the same rule (tools/qol-l3-test.mjs)
    // BEGIN room-menu-call
    function roomMenuCall(membership, callLive, inThisCall) {
        if (membership !== "join" || inThisCall) return ""
        return callLive ? "Join the active call" : "Start a call"
    }
    // END room-menu-call
    // A04.1: a submenu has no `visible`: the Notifications submenu is taken out of the room menu for an invite / a listed
    // room you are not in and put back at its place for a joined one (takeMenu keeps the object; offscreen-checked)
    property int _roomNotifyIndex: -1
    function _syncRoomNotifyMenu() {
        var at = -1
        for (var i = 0; i < roomMenu.count; i++) if (roomMenu.menuAt(i) === roomNotifyMenu) { at = i; break }
        if (root._roomNotifyIndex < 0) root._roomNotifyIndex = at
        var want = root.ctxRoomMembership === "join"
        if (want && at < 0 && root._roomNotifyIndex >= 0) roomMenu.insertMenu(root._roomNotifyIndex, roomNotifyMenu)
        else if (!want && at >= 0) roomMenu.takeMenu(at)
    }
    readonly property string ctxRoomCallLabel: root.roomMenuCall(root.ctxRoomMembership, root.ctxRoomCall,
                                                                 root.mInCall === true && root.mCallRoomId === root.ctxRoomId)
    /// The link "Copy link" / Share hand out for a room or space (12.0.6, share_link.rs; the web's roomInviteLink): this
    /// server's own web app at `#/room/<alias or id>` (the alias when published, readable and resolvable anywhere),
    /// matrix.to with a via hint for another server's room.
    function roomInviteLink(roomId, alias) {
        return String(login.shareLink(String(roomId || ""), String(alias || ""), ""))
    }
    /// A message's "Copy link": the same rule, the room id (never the alias) + the event id.
    function messageLink(roomId, eventId) {
        return String(login.shareLink(String(roomId || ""), "", String(eventId || "")))
    }
    // 10.1 (TH-SET-11 / TH-SET-03): a surface opened FROM Settings brings you back to the pane you left — settingsHandOff
    // (by the Settings window below); key backup set-up is its "backup" hand-off.
    // 10.1: "3 days ago" for timestamps in ms (sessions pane).
    function _agoText(ts) {
        if (!ts) return ""
        var m = Math.floor((Date.now() - ts) / 60000)
        if (m < 2) return qsTr("just now")
        if (m < 60) return m + " min ago"
        var h = Math.floor(m / 60)
        if (h < 48) return h + (h === 1 ? " hour ago" : " hours ago")
        var d = Math.floor(h / 24)
        return d + (d === 1 ? " day ago" : " days ago")
    }
    TextEdit { id: clipboardHelper; visible: false }
    function copyText(t) { copyToClipboard(t) }   // alias used by SoundboardPopover (0.8.22)
    // 10.4 invite codes: the one-line state of a code, and the message to paste to the person invited.
    function inviteSummary(inv) {
        var parts = []
        if (inv.usesAllowed === null || inv.usesAllowed === undefined) parts.push("unlimited uses")
        else parts.push((inv.completed || 0) + " of " + inv.usesAllowed + " used")
        if ((inv.pending || 0) > 0) parts.push(inv.pending + " signing up")
        if (inv.expiresAt === null || inv.expiresAt === undefined) parts.push("never expires")
        else parts.push((inv.expiresAt < Date.now() ? "expired " : "expires ") + Qt.formatDate(new Date(inv.expiresAt), "MMM d"))
        if (!inv.active) parts.push("no longer works")
        return parts.join(" · ")
    }
    // The part people type: our codes are TH-XXXX-XXXX and the sign-in field shows the TH- itself.
    function inviteBlip(code) { var c = String(code || ""); return /^TH-/i.test(c) ? c.substring(3) : c }
    function inviteMessage(inv) {
        var server = root.mInviteServer.length > 0 ? root.mInviteServer : root.myServer()
        var until = (inv.expiresAt === null || inv.expiresAt === undefined) ? "" : Qt.formatDate(new Date(inv.expiresAt), "MMMM d")
        // selfhost (the web's inviteMessage without an install URL): Tin Hat Web on this server, the app optional.
        // A14.0: the text (one-tap link first, the manual steps under it) is InviteLink.inviteMessageText, shared
        // with the web through testvectors/invite-message/vectors.json.
        var web = String(login.serverWebUrl() || "")
        if (web.length === 0) web = "https://" + server + "/"
        return InviteLink.inviteMessageText(server, web, inv.code, until, "")
    }
    function copyToClipboard(text) {
        clipboardHelper.text = text
        clipboardHelper.selectAll()
        clipboardHelper.copy()
        clipboardHelper.text = ""
    }

    KeyMenu {
        id: roomMenu
        Controls.MenuItem {
            text: root.ctxRoomFav ? "Unfavourite" : "Favourite"
            visible: root.ctxRoomMembership === "join"   // A04.1
            height: visible ? implicitHeight : 0
            // 10.1 (TH-ICON-03): the pack's two-state star, not the static outline "rating" glyph.
            icon.name: root.ctxRoomFav ? "starred-symbolic" : "non-starred-symbolic"
            onTriggered: {
                login.setFavourite(root.ctxRoomId, !root.ctxRoomFav)
                root.showPassiveNotification(root.ctxRoomFav ? qsTr("Removed from Favourites") : qsTr("Added to Favourites — it moves up the list and into the ★ rail"), "short")
            }
        }
        // 10.1 (TH-NAV-03): clear a room's badge without opening it.
        Controls.MenuItem {
            text: qsTr("Mark as read")
            icon.name: "checkmark-symbolic"
            visible: root.ctxRoomUnread > 0
            height: visible ? implicitHeight : 0
            onTriggered: nav.markRoomRead(root.ctxRoomId)
        }
        Controls.MenuItem {
            text: "Invite people…"
            icon.name: "list-add-user"
            visible: root.ctxRoomMembership === "join"   // A04.1
            height: visible ? implicitHeight : 0
            onTriggered: inviteDialog.open()
        }
        // A04.3: the room's call without the double-click — opens the room and runs call.join on it (the double-click's
        // and the call button's path: its gates, the switch when in another call, the consent sheets)
        Controls.MenuItem {
            text: LinkGate.plain(root.ctxRoomCallLabel)
            icon.name: "call-start-symbolic"
            visible: root.ctxRoomCallLabel.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: {
                var id = root.ctxRoomId
                if (room.roomId !== id || root.roomShown === false) root.openRoomId(id)
                root.actions.run("call.join", { source: "host", target: { room: id } })
            }
        }
        // Per-room notification level. Writes a SERVER push rule, so the choice follows
        // the account everywhere (web included) instead of being a per-install setting.
        ThMenuBase {
            id: roomNotifyMenu
            title: qsTr("Notifications")
            Controls.MenuItem {
                text: qsTr("All messages")
                checkable: true
                checked: root.ctxRoomNotify === "all"
                onTriggered: login.setRoomNotifyMode(root.ctxRoomId, "all")
            }
            Controls.MenuItem {
                text: qsTr("Mentions only")
                checkable: true
                checked: root.ctxRoomNotify === "mentions"
                onTriggered: login.setRoomNotifyMode(root.ctxRoomId, "mentions")
            }
            Controls.MenuItem {
                text: qsTr("Mute")
                checkable: true
                checked: root.ctxRoomNotify === "mute"
                onTriggered: login.setRoomNotifyMode(root.ctxRoomId, "mute")
            }
        }
        Controls.MenuItem {
            text: room.recordOn ? qsTr("Stop recording calls") : qsTr("Record calls here (Memories)…")
            icon.name: room.recordOn ? "media-playback-stop-symbolic" : "media-record-symbolic"
            visible: root.ctxRoomId === room.roomId && root.serverMemories   // selfhost: only where the server records
            height: visible ? implicitHeight : 0
            onTriggered: { recordConfirm.forRoom = ""; room.recordOn ? room.setRecordCall(false) : recordConfirm.open() }
        }
        Controls.MenuItem {
            // chat backgrounds (docs/AMBIENCE.md): everyone can look; moderators (both people in a DM) change it
            text: LinkGate.plain(root.ambience.word("menu"))
            icon.name: "insert-image-symbolic"
            visible: root.ctxRoomId === room.roomId
            height: visible ? implicitHeight : 0
            onTriggered: backgroundSheet.open()
        }
        Controls.MenuItem {
            text: qsTr("Change photo…")
            icon.name: "insert-image-symbolic"
            // Only for the open room: the picker acts on room.roomId, and offering it on
            // a room you are not in would silently target the wrong one.
            visible: root.ctxRoomId === room.roomId && room.canChangePhoto
            height: visible ? implicitHeight : 0
            onTriggered: roomPhotoDialog.open()
        }
        Controls.MenuItem {
            text: qsTr("Remove photo")
            icon.name: "edit-delete-symbolic"
            visible: root.ctxRoomId === room.roomId && room.canChangePhoto
            height: visible ? implicitHeight : 0
            onTriggered: room.applyRoomPhoto("")
        }
        // the Guests room only: its guest link, right before the matrix.to invite link (the web's CopyLink.tsx row;
        // guests_ctl.rs copyOffered = where the bar under the header offers Copy)
        Controls.MenuItem {
            text: LinkGate.plain(String(((root.mGuests || {}).words || {}).copy || "Copy guest link"))
            icon.name: "link-symbolic"
            visible: !!root.mGuests && root.mGuests.copyOffered === true && root.ctxRoomId.length > 0 && root.mGuests.room === root.ctxRoomId
            height: visible ? implicitHeight : 0
            onTriggered: guestsCtl.copyLink()
        }
        Controls.MenuItem {
            text: qsTr("Copy invite link")
            icon.name: "edit-copy-symbolic"
            onTriggered: {
                root.copyToClipboard(root.roomInviteLink(root.ctxRoomId, root.ctxRoomAlias))
                // Say which kind of link it is. A private room's link is not an invite on
                // its own, and finding that out when your friend cannot get in is worse
                // than being told now.
                root.showPassiveNotification(
                    root.ctxRoomPublic
                        ? qsTr("Invite link copied — anyone with it can join")
                        : qsTr("Link copied — they will still need an invite to this private room"),
                    "short")
            }
        }
        Controls.MenuItem {
            text: "Pop out chat"
            icon.name: "window-new"
            visible: root.ctxRoomMembership === "join"   // A04.1
            height: visible ? implicitHeight : 0
            // Open (or focus, if already open) a floating chat bubble for this room.
            onTriggered: {
                if (floatingCtl.isOpen(root.ctxRoomId)) floatingChats.focusBubble(root.ctxRoomId)
                else if (!floatingCtl.openBubble(root.ctxRoomId))   // 10.1 (TH-FLOAT-09): the cap used to no-op silently
                    root.showPassiveNotification(LinkGate.plain("You can have " + floatingCtl.maxBubbles + " popped-out chats at once — close one first"), "short")
            }
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            // A04.1: an invite declines (the web's label); a listed room you are not in has nothing to leave
            text: root.ctxRoomMembership === "invite" ? "Decline invite" : "Leave room"
            icon.name: "go-previous-symbolic"
            visible: root.ctxRoomMembership !== "none"
            height: visible ? implicitHeight : 0
            onTriggered: leaveConfirm.open()
        }
    }
    BackgroundSheet { id: backgroundSheet; app: root; roomCtl: room }
    ConfirmDialog {
        id: recordConfirm
        // 11.0: the room it records ("" = the open room): the call status line's Rec asks for the CALL's room
        property string forRoom: ""
        app: root
        dialogTitle: qsTr("Record calls in this room?")
        confirmText: qsTr("Start recording")
        destructive: false   // A18.2 (2026-11-13): starting a recording destroys nothing — the normal button, not the red one
        message: qsTr("Calls in this room get recorded for the Memories tab — every stream and voice separately, so replays can switch points of view.\n\nNo extra participant appears: everyone in the call sees a 🔴 REC cue in their call header instead (and anyone who turned on \"Never record me\" in Settings → Privacy is left out of the recording entirely — their cue says so). Stop any time with the ⏹ Rec button.")
        onConfirmed: {
            var fr = recordConfirm.forRoom
            recordConfirm.forRoom = ""
            if (fr.length > 0 && fr !== room.roomId) room.setRecordCallIn(fr, true)
            else room.setRecordCall(true)
        }
        onCancelled: recordConfirm.forRoom = ""
    }
    ConfirmDialog {
        id: leaveConfirm
        app: root
        dialogTitle: qsTr("Leave room?")
        confirmText: qsTr("Leave")
        destructive: true
        message: "Leave \"" + root.ctxRoomName + "\"? You'll need a new invite to rejoin if it's private."
        onConfirmed: {
            login.leaveRoom(root.ctxRoomId)
            if (room.roomId === root.ctxRoomId) { room.setTyping(false); root.roomShown = false }
        }
    }

    // Push-to-talk hold key. Works while Tin Hat has focus; capturing it while
    // you are in a game needs the desktop's global-shortcut portal, which is a separate
    // piece of work — so the setting says so rather than implying otherwise.
    Item {
        id: pttBaseItem
        anchors.fill: parent
        focus: true
        z: -1000
    }
    // 11.0: the key is push to talk's (Ctrl unless Settings → Shortcuts moved it: a modifier alone or an F-key). Called by
    // the application key filter (ptt_bridge.cpp), so it sees the key whatever has the keyboard: the message box, a menu.
    // The key rules are ptt_rules.rs (shared vectors with the web): a modifier alone doesn't start a hold in a text field, and any
    // other key during a modifier's hold ends it. A release is only ours if the key started the hold (a button hold stays).
    property string _pttHeldKey: ""
    function _pttKeyName(k) {
        return k === Qt.Key_Control ? "Ctrl" : k === Qt.Key_Alt ? "Alt" : k === Qt.Key_Shift ? "Shift" : k === Qt.Key_Meta ? "Meta" : "other"
    }
    // 4-2 (2026-11-14): a dialog, menu or other popup owns the keyboard (its items live in the window's overlay, e.g.
    // ConfirmDialog's "Send as text?" and the keyboard menus): no push-to-talk start there
    function _pttPopupFocus() {
        var ov = Controls.Overlay.overlay
        for (var it = root.activeFocusItem; it; it = it.parent) if (ov && it === ov) return true
        return false
    }
    // 12.1.16 (4-2, review round): a dialog, menu or popup that takes the keyboard during a key hold ends it (the ordinary
    // release; a mouse-opened menu too) — a held key isn't meant for what has just opened
    Connections {
        target: root
        function onActiveFocusItemChanged() {
            if (root._pttHeldKey !== "" && root._pttPopupFocus()) {
                root._pttHeldKey = ""
                if (callctl && callctl.pttSpeaking) callctl.pttHold(false)
            }
        }
    }
    function _pttTextFocus() {
        var f = root.activeFocusItem
        return !!f && f.cursorPosition !== undefined && f.readOnly !== true
    }
    // 4-1: otherMods = a modifier held besides the key (ptt_bridge.cpp): Shift+F10 is the menu key, never an F10 hold
    function tinhatPttKeyEvent(key, down, otherMods) {
        if (!callctl) return
        if (actionsHost.isPttKey(key)) {
            if (down === true) {
                var name = root._pttKeyName(key)
                if (callctl.pttPressStartsExact(name, otherMods === true, root._pttTextFocus(), root._pttPopupFocus())) { root._pttHeldKey = name; callctl.pttHold(true) }
            } else if (root._pttHeldKey !== "") {
                root._pttHeldKey = ""
                callctl.pttHold(false)
            }
        } else if (down === true && root._pttHeldKey !== "" && callctl.pttSpeaking && callctl.pttChordEnds(root._pttHeldKey)) {
            root._pttHeldKey = ""
            callctl.pttHold(false)
        }
    }

    // A key Qt offered to its shortcuts (ptt_bridge.cpp): a shortcut takes the key before any press event, so this is how a real
    // shortcut during a modifier's hold ends it. Only another key ends a hold; it never starts one.
    function tinhatPttChordKey(key) {
        if (!callctl || actionsHost.isPttKey(key)) return
        if (root._pttHeldKey !== "" && callctl.pttSpeaking && callctl.pttChordEnds(root._pttHeldKey)) {
            root._pttHeldKey = ""
            callctl.pttHold(false)
        }
    }

    // Open whatever createDm/createRoom just produced (or re-found). The controller
    // publishes the id once the room exists; clearing it after use means opening the
    // same room twice in a row still works.
    Connections {
        target: login
        function onCreatedRoomChanged() {
            var id = login.createdRoom
            if (!id || id.length === 0) return
            newDmDialog.close()
            newRoomDialog.close()
            root.openRoomId(id)
            login.createdRoom = ""
        }
    }

    // Kirigami.PromptDialog, NOT Kirigami.Dialog: this stack has a documented history of
    // Kirigami.Dialog collapsing empty (see the share-picker comment), and PromptDialog is
    // the pattern already proven to render here (musicUrlDialog).
    ThPromptDialog {
        id: newDmDialog
        title: qsTr("New DM")
        standardButtons: Kirigami.Dialog.NoButton
        preferredWidth: Kirigami.Units.gridUnit * 26   // the Invite dialog's size, centred (not window-wide)
        // 2026-11-12 (feat/people-search): the add-people picker (PeoplePicker.qml; the web's PeoplePicker.tsx). A plain
        // username still means your server (login.createDm → dm_target.rs, the web's dmTarget.ts, shared vectors).
        readonly property string target: newDmPicker.selectedMxid
        property string prefill: ""   // P6: Ctrl+K's "Find people named …" opens it with the text typed there
        onOpened: { newDmPicker.reset(newDmDialog.prefill); newDmDialog.prefill = "" }   // type right away (the web's autoFocus)
        customFooterActions: [
            Kirigami.Action {
                text: qsTr("Message")
                icon.name: "document-edit-symbolic"
                enabled: newDmDialog.target.length > 0
                onTriggered: newDmPicker.pickSelected()
            }
        ]
        ColumnLayout {
            spacing: Tokens.space4
            Controls.Label {
                text: qsTr("Who do you want to message?")
                Layout.fillWidth: true
            }
            PeoplePicker {
                id: newDmPicker
                app: root
                verb: qsTr("Message")
                keepPicking: false
                placeholder: qsTr("Name or username, e.g. alex")
                implicitWidth: Kirigami.Units.gridUnit * 22
                Layout.fillWidth: true
                onPicked: (mxid) => login.createDm(mxid)
            }
            Controls.Label {
                text: qsTr("Just their username is enough on your server. Someone on another server: their full address, like @name:their.server. If you already have a DM with them, it opens that one instead of starting a second.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 22   // wraps at the picker's width (doesn't widen the dialog)
                color: Th.dialogHintFg
                font.pointSize: newDmPicker.smallSize   // the picker footer's size (Your address), as on the web
            }
        }
    }

    /** Ctrl+K with `text` already typed (the room filter's "Search everywhere", A10.3; the web's searchEverywhere). */
    function searchEverywhere(text) {
        var t = String(text || "").trim()
        quickSwitcher.open()
        Qt.callLater(function () { quickSwitcher.setQuery(t) })   // after onAboutToShow's reset
    }
    /** New DM with `text` already in the people picker's field (Ctrl+K's "Find people named …", P6). */
    function openNewDm(text) { newDmDialog.prefill = String(text || ""); newDmDialog.open() }

    ConfirmDialog {
        id: joinConfirm
        app: root
        dialogTitle: "Join " + root.joinRoomName + "?"
        confirmText: qsTr("Join")
        message: qsTr("You'll show up in the member list, and everyone already in there will see you join.")
        onConfirmed: {
            login.joinRoom(root.joinRoomId)
            root.openRoomId(root.joinRoomId)
        }
    }

    // Invite to whichever room was right-clicked (ctxRoomId), which may be a space. 2026-11-12 (feat/people-search): the
    // add-people picker; invite several people, then Done.
    ThPromptDialog {
        id: inviteDialog
        title: LinkGate.plain("Invite to " + root.ctxRoomName)
        standardButtons: Kirigami.Dialog.NoButton
        preferredWidth: Kirigami.Units.gridUnit * 26
        onOpened: invitePicker.reset("")
        customFooterActions: [
            Kirigami.Action {
                text: qsTr("Invite")
                icon.name: "list-add-user"
                enabled: invitePicker.selectedMxid.length > 0
                onTriggered: invitePicker.pickSelected()
            },
            Kirigami.Action {
                text: qsTr("Done")
                onTriggered: inviteDialog.close()
            }
        ]
        ColumnLayout {
            spacing: Tokens.space4
            PeoplePicker {
                id: invitePicker
                app: root
                verb: qsTr("Invite")
                roomId: root.ctxRoomId
                implicitWidth: Kirigami.Units.gridUnit * 22
                Layout.fillWidth: true
                // the picker sends the invite itself and shows how it went (2026-11-13, A02.0)
            }
            Controls.Label {
                text: qsTr("They'll get an invite they can accept or decline. Remove someone again from the member list on the right.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 22   // wraps at the picker's width (doesn't widen the dialog)
                color: Th.dialogHintFg
                font.pointSize: invitePicker.smallSize   // the picker footer's size (Your address), as on the web
            }
        }
    }

    ThPromptDialog {
        id: newRoomDialog
        title: LinkGate.plain(newRoomIsSpace.checked ? qsTr("New space")
             : (newRoomInSpace.checked && newRoomDialog.spaceName.length > 0
                ? "New room in " + newRoomDialog.spaceName : "New room"))
        // The space selected in the nav when the dialog opened. Captured on open rather
        // than bound live, so switching spaces behind a half-filled dialog cannot move
        // the room somewhere the user did not choose.
        property string spaceId: ""
        property string spaceName: ""
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: qsTr("Create")
                icon.name: "folder-new-symbolic"
                enabled: newRoomName.text.trim().length > 0
                onTriggered: login.createRoom(
                    newRoomName.text.trim(), newRoomTopic.text.trim(),
                    newRoomPrivate.checked, newRoomIsSpace.checked,
                    // A space cannot nest inside another here, and the checkbox is the
                    // opt-out. "" means a top-level room, as before.
                    (!newRoomIsSpace.checked && newRoomInSpace.checked)
                        ? newRoomDialog.spaceId : "")
            }
        ]
        ColumnLayout {
            spacing: Tokens.space4
            ThTextField {
                id: newRoomName
                implicitWidth: Kirigami.Units.gridUnit * 20
                Layout.fillWidth: true
                placeholderText: newRoomIsSpace.checked ? qsTr("Space name") : qsTr("Room name")
            }
            ThTextField {
                id: newRoomTopic
                Layout.fillWidth: true
                placeholderText: qsTr("What's it about? (optional)")
                visible: !newRoomIsSpace.checked
            }
            Controls.CheckBox {
                id: newRoomPrivate
                text: qsTr("Private — people need an invite")
                checked: true
            }
            Controls.CheckBox {
                id: newRoomInSpace
                visible: !newRoomIsSpace.checked && newRoomDialog.spaceId.length > 0
                text: LinkGate.plain("Put it in " + newRoomDialog.spaceName)
                checked: true
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                // only a PUBLIC room in the space is open to its members; a private one still needs an invite
                visible: newRoomInSpace.visible && newRoomInSpace.checked && !newRoomPrivate.checked
                text: "Everyone in " + newRoomDialog.spaceName + " can open this room without waiting for an invite."
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                color: Th.dialogHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                // 2026-10-23: encrypted or not, in the web's words (login.newRoomHint = new_room.rs hint, shared
                // vectors). The parent is exactly what Create hands createRoom.
                id: newRoomEncHint
                text: login.newRoomHint(newRoomPrivate.checked, newRoomIsSpace.checked,
                                        (!newRoomIsSpace.checked && newRoomInSpace.checked) ? newRoomDialog.spaceId : "")
                visible: text.length > 0
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                color: Th.dialogHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
            }
            Controls.CheckBox {
                id: newRoomIsSpace
                text: qsTr("Make this a space (a group of rooms)")
                checked: false
            }
            Controls.Label {
                text: qsTr("Calls, the Media Party and the soundboard are set up for everyone here automatically.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                color: Th.dialogHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
            }
        }
    }

    // The "+" at the foot of the spaces rail. Discord's shape: one button that covers
    // both "someone sent me a link" and "I want to start something", because a new user
    // does not yet know which of those they need.
    ThPromptDialog {
        id: joinOrCreateDialog
        title: qsTr("Join a space")
        standardButtons: Kirigami.Dialog.NoButton
        onOpened: { joinLinkField.text = ""; joinLinkField.forceActiveFocus() }
        customFooterActions: [
            Kirigami.Action {
                text: qsTr("Make a space instead")
                icon.name: "folder-new-symbolic"
                onTriggered: {
                    joinOrCreateDialog.close()
                    newRoomName.text = ""
                    newRoomTopic.text = ""
                    newRoomIsSpace.checked = true      // this button is for SPACES
                    newRoomPrivate.checked = true
                    newRoomDialog.spaceId = ""
                    newRoomDialog.spaceName = ""
                    newRoomDialog.open()
                }
            },
            Kirigami.Action {
                text: qsTr("Join")
                icon.name: "go-next-symbolic"
                enabled: joinLinkField.text.trim().length > 0
                onTriggered: {
                    login.joinByLink(joinLinkField.text.trim())
                    joinOrCreateDialog.close()
                }
            }
        ]
        ColumnLayout {
            spacing: Tokens.space4
            ThTextField {
                id: joinLinkField
                implicitWidth: Kirigami.Units.gridUnit * 22
                Layout.fillWidth: true
                placeholderText: qsTr("Paste an invite link")
                onAccepted: if (text.trim().length > 0) {
                    login.joinByLink(text.trim())
                    joinOrCreateDialog.close()
                }
            }
            Controls.Label {
                text: qsTr("Anything works: an invite link, a matrix.to link, or an address like #general:yourserver.tinhat.me.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                color: Th.dialogHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
            }
            Controls.Label {
                text: qsTr("Haven't got a link? Make your own space and invite people to it.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                color: Th.dialogHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
            }
        }
    }

    // ---- App menu (the ☰ in the account island). 2026-09-29: just Settings, Edit layout, Theme, About and Sign
    // out (contract actions.json menus.app; Tin Hat Web draws the same). Where the rest went: New DM / New room → the
    // room column's + (newMenu below); the Game Reel → the room header; Add widget → Edit layout's toolbar; the corner
    // dock → Settings › Appearance; updates, the tour and shortcuts → Settings › About & help; Verify → the verify
    // banner + Settings › Devices & security; Refresh rooms is gone (sync is live). ----
    KeyMenu {
        id: appMenu
        modal: false   // 10.1 (TH-SHELL-18): every other menu is non-modal; this one dimmed the whole window
        Controls.MenuItem {
            text: qsTr("Settings…")
            icon.name: "settings-configure"
            onTriggered: settingsSheet.open()   // settingsSheet.onOpened refreshes
        }
        Controls.MenuItem {   // 11.0 edit mode (EDITMODE-UI §1): the layout.edit action
            text: qsTr("Edit layout…")
            icon.name: "window-symbolic"
            onTriggered: root.openEditLayout(false)
        }
        // THEMES-UI §12: your 5 most recent themes on this device — the one on screen checked; before any pick: it, OLED
        // and Goose (theme_store.rs recent_rows, tinhat_theme::recent) — each with its swatch, then "More themes…" =
        // Settings → Appearance at the gallery and "Edit current theme…" = the theme editor on the theme on screen
        // (Appearance's Customize…; amendment 2026-09-28). A row applies its theme like a gallery card (core.chooseTheme:
        // the theme store, the account or this device; outside the settings, so a sound offer comes as a toast).
        ThMenuBase {
            id: themeMenu
            title: qsTr("Theme")
            icon.name: "preferences-desktop-color"
            readonly property var rows: {
                var c = core.c_themeCtl
                var _rev = c ? c.stateRev : 0
                if (!c || c.stateJson.length === 0) return []
                try { var s = JSON.parse(c.stateJson); return Array.isArray(s.recent) ? s.recent : [] } catch (e) { return [] }
            }
            // sized to its rows like the web's menus (D2: the content, the style's own minimum) — Basic's fixed 200 px
            // cut theme names short; the Breeze style computes the same width itself
            implicitWidth: {
                var w = 0
                for (var i = 0; i < themeMenu.count; i++) {
                    var it = themeMenu.itemAt(i)
                    if (it) w = Math.max(w, it.implicitWidth)
                }
                return Math.max(implicitBackgroundWidth + leftInset + rightInset, w + leftPadding + rightPadding)
            }
            function pick(id, current) {
                if (current) return   // the checked row: nothing to do (THEMES-UI §3.5)
                // applied once the menu has closed: a pick reorders the recents, so the Instantiator below rebuilds these
                // rows — a row removed while its `triggered` is still being delivered never reaches the Menu's own
                // handler, and the whole ☰ menu stayed open after the switch (the web's menus close on the click; S7
                // gate A, 2026-09-27: live menu switches vs menuref)
                Qt.callLater(function () {
                    var err = core.chooseTheme(id, false)
                    if (err && err.length > 0) root.showPassiveNotification(LinkGate.plain(err), 6000)
                })
            }
            Instantiator {
                model: themeMenu.rows
                delegate: CheckMenuItem {   // 10.1 (TH-SHELL-17): the last "✓  "-prefix idiom (labels shifted on selection)
                    id: themeRow
                    required property var modelData
                    text: themeRow.modelData.name
                    isChecked: () => themeRow.modelData.current === true
                    rightPadding: themeRow.padding + 36   // the swatch (30) and a 6 px gap at the row's right end
                    onTriggered: themeMenu.pick(themeRow.modelData.id, themeRow.modelData.current === true)
                    ThemeSwatch {
                        anchors.right: parent.right
                        anchors.rightMargin: themeRow.padding
                        anchors.verticalCenter: parent.verticalCenter
                        colours: themeRow.modelData.swatch
                    }
                }
                onObjectAdded: (i, o) => themeMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => themeMenu.removeItem(o)
            }
            Controls.MenuSeparator {}
            Controls.MenuItem {
                text: qsTr("More themes…")
                icon.name: "view-grid-symbolic"
                onTriggered: root.openThemeGallery()
            }
            // THEMES-UI §12 amendment 2026-09-28: the theme editor on the theme on screen — Appearance's own
            // Customize… (one of My themes → Edit…, any other → New theme from this, §13.1); the last row, as on the web
            Controls.MenuItem {
                text: qsTr("Edit current theme…")
                icon.name: "document-edit-symbolic"
                onTriggered: root.editCurrentTheme()
            }
        }
        // round 4 (P-A7): Particles ▸ right after Theme (ParticlesMenu.qml; the web's ambience/particlesMenu.ts)
        ParticlesMenu {
            id: particlesMenu
            app: root
            roomCtl: room
            roomOpen: root.roomShown && String(room.roomId).length > 0
            onOpenSheet: backgroundSheet.open()
            // Settings → Appearance at the Performance section (its indexed row; the web's PERFORMANCE_ROW)
            onOpenSettings: { settingsWindow.openAt("appearance"); settingsWindow.jumpTo("appearance.gpu-saver") }
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: "Icon gallery"
            // 10.1 (TH-SHELL-18): a pack-authoring tool — only with --tinhat-dev.
            visible: Qt.application.arguments.indexOf("--tinhat-dev") >= 0
            height: visible ? implicitHeight : 0
            icon.name: "preferences-desktop-color"
            onTriggered: iconGallery.openOrRaise()   // 0.8.26: review an icon pack in the real app
        }
        Controls.MenuItem {
            text: qsTr("About Tin Hat")
            icon.name: "help-about-symbolic"
            onTriggered: actionsHost.run("app.about")   // the app.about action: Settings › About & help
        }
        Controls.MenuItem {
            text: qsTr("Sign out")
            icon.name: "system-log-out-symbolic"
            onTriggered: logoutConfirm.open()
        }
    }
    // ---- The room column's + (contract menus.new): New DM… and New room… everywhere (QA D21, 12.1.12; until then New
    // room only while a space was selected) — NewMenu.qml. In a space the room goes into it; on Home it is a room of its
    // own (spaceId "": no "Put it in", the title says New room). Tin Hat Web: nav/menus.tsx NewMenu. ----
    NewMenu {
        id: newMenu
        onDmRequested: newDmDialog.open()
        activeSpace: root.mNavActiveSpace
        activeLabel: root.mNavActiveLabel
        onRoomRequested: (spaceId, spaceName) => {
            newRoomName.text = ""
            newRoomTopic.text = ""
            newRoomPrivate.checked = true
            newRoomIsSpace.checked = false
            newRoomDialog.spaceId = spaceId
            newRoomDialog.spaceName = spaceName
            newRoomInSpace.checked = true
            newRoomDialog.open()
        }
    }
    // P10 (Sunday QoL): the Guests room bar's Turn off / New link ask first, naming who is affected (guests_ctl.rs
    // view_json `confirm`, guests.rs guest_confirm; the web's GuestConfirm.tsx). Settings → Guests has its own copy.
    // (two dialogs: ConfirmDialog styles its danger button once, so one dialog can't switch between the two)
    ConfirmDialog {
        id: guestConfirmOff
        app: root
        readonly property var words: (root.mGuests && root.mGuests.confirm) ? root.mGuests && root.mGuests.confirm["off"] : null
        dialogTitle: guestConfirmOff.words ? String(guestConfirmOff.words.title) : ""
        message: guestConfirmOff.words ? String(guestConfirmOff.words.body) : ""
        confirmText: guestConfirmOff.words ? String(guestConfirmOff.words.confirm) : qsTr("OK")
        destructive: true
        onConfirmed: root.guestsCtl.turnOff()
    }
    ConfirmDialog {
        id: guestConfirmLink
        app: root
        readonly property var words: (root.mGuests && root.mGuests.confirm) ? root.mGuests && root.mGuests.confirm["link"] : null
        dialogTitle: guestConfirmLink.words ? String(guestConfirmLink.words.title) : ""
        message: guestConfirmLink.words ? String(guestConfirmLink.words.body) : ""
        confirmText: guestConfirmLink.words ? String(guestConfirmLink.words.confirm) : qsTr("OK")
        destructive: false
        onConfirmed: root.guestsCtl.newLink()
    }
    function askGuestConfirm(what) { (what === "off" ? guestConfirmOff : guestConfirmLink).open() }
    ConfirmDialog {
        id: logoutConfirm
        app: root
        dialogTitle: qsTr("Sign out?")
        // 10.1 (TH-FIRST-04): tell the truth. Signing out deletes this device's crypto store, which is
        // only safe when the room keys are in a server-side backup (login.backupReady).
        confirmText: login.backupReady ? qsTr("Sign out") : qsTr("Sign out anyway")
        destructive: true
        message: login.backupReady
            ? "Sign out of " + root.mUserId + "? Your encryption keys are backed up on the server, so your encrypted messages will still be readable when you sign back in."
            : "Sign out of " + root.mUserId + "? This account has no key backup. Signing out deletes this device's encryption keys, so the encrypted messages you can read now will become unreadable — here and on any new device. To keep them, set up recovery first (Settings → Security)."
        onConfirmed: login.logout()
    }
    // 10.1 (TH-SHELL-04): the title-bar ✕ during a call is a hang-up for everyone — ask first.
    property bool _quitConfirmed: false
    ConfirmDialog {
        id: quitConfirm
        app: root
        dialogTitle: qsTr("Leave the call and quit?")
        message: qsTr("You're in a call. Quitting Tin Hat hangs up and stops anything you're sharing.")
        confirmText: qsTr("Quit")
        destructive: true
        onConfirmed: { root._quitConfirmed = true; root._quitNow() }   // ws05: straight to the quit (never a hide)
        // ws05: a Quit from the tray that was called off leaves the ✕ hiding to the tray again
        onClosed: if (!root._quitConfirmed) root._trayQuitting = false
    }
    // (10.1 TH-SET-17: the two destructive Settings buttons' confirms live in SettingsWindow.qml now)

    // First-run log-sharing consent (a tester's request: friends should be TOLD logs
    // are collected, and be able to opt out). Shown once after first sign-in when the
    // consent flag is unset (settings.logshipState() === -1). "Keep on" = accept,
    // "Turn off" = decline; either way the flag is now set so this never re-shows.
    ConfirmDialog {
        id: logshipConsent
        app: root
        dialogTitle: qsTr("Help improve Tin Hat?")
        confirmText: qsTr("Keep it on")
        cancelText: qsTr("Turn it off")
        message: "When something breaks, this app can automatically send its debug log to your server's owner so the problem " +
                 "can be fixed. Tokens, encryption keys, and IP addresses are stripped out first, and your messages " +
                 "are never logged. It's on by default — you can turn it off now or any time in Settings → Privacy."
        onConfirmed: { settings.applyLogship(true); root.mLogship = 1 }
        onCancelled: { settings.applyLogship(false); root.mLogship = 0 }
    }

    // ---- About → Settings → About & help (SettingsWindow.qml; `aboutSheet` below the Settings window is its old name) ----

    // ---- First-run onboarding tour (Feature #9) ----
    // Auto-shows ONCE after login (never over the login screen, never during a call,
    // never again after Done/Skip — gated by login.savedTourSeen, persisted exactly
    // like the theme/nav-mode prefs). Re-openable from ☰ → "Help & tour".
    Tour {
        id: welcomeTour
        app: root
        // Done / Skip / ESC -> persist "seen" so it doesn't auto-show again.
        onFinished: login.setTourSeen(true)
    }
    // Has the auto-show been considered this session? Prevents re-triggering on every
    // mLoggedIn flap and lets a sign-out -> sign-in re-evaluate cleanly.
    property bool _tourAutoConsidered: false
    function _maybeAutoShowTour() {
        if (root._tourAutoConsidered) return
        if (!root.mLoggedIn) return            // never over the login screen
        if (login.savedTourSeen) { root._tourAutoConsidered = true; return } // already seen
        if (root.callShown) return             // never pop during / over a live call
        // A pending device-verification prompt takes precedence — defer the tour until
        // it's resolved (verified, or the user closed the verify dialog).
        if (!root.mVerified && verifySheet.visible) return
        // F1/F2: a new account's first device — its Security Key dialog comes first
        if (login.firstDevicePending || (login.firstDevice && verifySheet.visible)) return
        if (logshipConsent.visible) return   // 10.1 (TH-FIRST-24): one popup at a time
        root._tourAutoConsidered = true
        welcomeTour.start()
    }

    // ---- Release-notes sheet (from the update banner's "What's new") ----
    Kirigami.OverlaySheet {
        id: updateNotesSheet
        parent: Controls.Overlay.overlay
        header: ThHeading { textFormat: Text.PlainText; text: "What's new in Tin Hat " + (root.mLatestVersion.length > 0 ? root.mLatestVersion : root.mAppVersion) }
        Controls.Label {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            Layout.preferredWidth: Kirigami.Units.gridUnit * 22
            wrapMode: Text.Wrap
            color: Th.sheetFg
            text: root.mReleaseNotes.length > 0 ? root.mReleaseNotes : qsTr("No release notes provided.")
        }
    }

    // ---- Attachment upload: file picker + drag-and-drop ----
    FileDialog {
        id: attachDialog
        title: qsTr("Send a file or image")
        onAccepted: if (room.roomId.length > 0) room.sendAttachment(selectedFile)
    }
    // In-app bug report (room-list 🐞): note + LIVE session-log tail ship immediately —
    // no restart. The click is the consent (works with the passive log toggle off).
    // Component file for readability. (The old claim that an inline Controls.Dialog here
    // deadlocks QML load was a misdiagnosis of the 0.3.5 no-boot — see ThNav.qml.)
    // 10.1 (TH-SHELL-20): every binding in one place.
    ThPromptDialog {
        id: shortcutsDialog
        title: qsTr("Keyboard shortcuts")
        standardButtons: Kirigami.Dialog.Close
        GridLayout {
            columns: 2
            columnSpacing: Kirigami.Units.largeSpacing
            rowSpacing: Kirigami.Units.smallSpacing
            // 11.0 (ACTIONS.md §8): a row whose action got keys of its own on this device shows them (actionsHost.helpKey);
            // everything else reads exactly as before (the web's dialogs.tsx shortcutRows does the same)
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("nav.quickSwitcher.open", "Ctrl+K"); font.bold: true }            Controls.Label { text: qsTr("Jump to any room") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("app.settings.open", "Ctrl+,"); font.bold: true }            Controls.Label { text: qsTr("Settings") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("nav.roomList.filter", "Ctrl+F"); font.bold: true }         Controls.Label { text: "Filter rooms" }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("room.search", "Ctrl+Shift+F"); font.bold: true }   Controls.Label { text: qsTr("Search messages in this room") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("app.shortcuts.open", "Ctrl+/"); font.bold: true }          Controls.Label { text: "Keyboard shortcuts" }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                text: (actionsHost.changedActions.indexOf("nav.room.previous") >= 0 || actionsHost.changedActions.indexOf("nav.room.next") >= 0)
                      ? actionsHost.helpKey("nav.room.previous", "Alt+Up") + " / " + actionsHost.helpKey("nav.room.next", "Alt+Down") : "Alt+↑ / Alt+↓"
                font.bold: true
            }
            Controls.Label { text: qsTr("Previous / next room  (+Shift: unread only)") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("call.mic.toggle", "Ctrl+Shift+M"); font.bold: true }      Controls.Label { text: qsTr("Mute / unmute your mic") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("call.deafen.toggle", "Ctrl+Shift+D"); font.bold: true }      Controls.Label { text: qsTr("Deafen / undeafen") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("call.pushToTalk.hold", "Ctrl") + " (hold)"; font.bold: true }       Controls.Label { text: qsTr("Push to talk, when enabled") }
            Controls.Label { textFormat: Text.PlainText; text: "Esc / " + actionsHost.helpKey("call.fill.toggle", "F11"); font.bold: true }         Controls.Label { text: qsTr("Leave / toggle \"fill the app\" in a call") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("soundboard.open", "Ctrl+Shift+S"); font.bold: true }      Controls.Label { text: qsTr("Soundboard") }
            Controls.Label { textFormat: Text.PlainText; text: actionsHost.helpKey("calendar.open", "Ctrl+Shift+E"); font.bold: true }      Controls.Label { text: qsTr("Calendar") }
            Controls.Label { text: qsTr("PgUp / PgDn / Home / End"); font.bold: true }  Controls.Label { text: qsTr("Scroll the conversation") }
            Controls.Label { text: qsTr("Esc"); font.bold: true }               Controls.Label { text: qsTr("Cancel a reply or edit; jump to the newest message") }
            Controls.Label { text: qsTr("Ctrl+V"); font.bold: true }            Controls.Label { text: qsTr("Paste an image or file into the composer") }
            Controls.Label { text: qsTr("↑ (empty composer)"); font.bold: true } Controls.Label { text: qsTr("Edit your last message") }
        }
    }
    // account safety (safety.rs; the web's features/safety): Ignore… / Report… from every person menu and the message
    // menu — root.safety.openIgnore(mxid, name) / openReport(user, room, event, name) / isIgnored(mxid)
    SafetyHost { id: safetyHost; app: root }
    readonly property var safety: safetyHost
    BugReportDialog {
        id: bugReportDialog
        app: root
        onSubmitted: (text) => settings.submitBugReport(text)
    }
    Connections {
        target: settings
        function onBugReportStatusChanged() {
            // L1 A34.0: the note stays in the box until a report is SENT (Cancel / Esc / a click outside keep it)
            if (settings.bugReportStatus.indexOf("Report sent") === 0) bugReportDialog.sendDone(true)
            else if (settings.bugReportStatus.indexOf("Report failed") === 0) bugReportDialog.sendDone(false)
        }
    }
    // #7 Music: pick a local audio file to stream into the active call (selectedFile is a
    // file:// URL — gst's uridecodebin decodes it). Opened from the device menu's Music ▸.
    FileDialog {
        id: musicFileDialog
        title: qsTr("Play music in call")
        nameFilters: ["Audio files (*.mp3 *.flac *.ogg *.opus *.wav *.m4a *.aac)", "All files (*)"]
        onAccepted: callctl.startMusic(selectedFile)
    }
    // #7 Music: paste an http(s) stream/track URL to play into the active call.
    ThPromptDialog {
        id: musicUrlDialog
        title: qsTr("Play music from URL")
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: qsTr("Play")
                icon.name: "media-playback-start-symbolic"
                enabled: musicUrlField.text.trim().length > 0
                onTriggered: { callctl.startMusic(musicUrlField.text.trim()); musicUrlDialog.close() }
            }
        ]
        ThTextField {
            id: musicUrlField
            implicitWidth: Kirigami.Units.gridUnit * 20
            placeholderText: "https://…  (stream or audio file URL)"
            onAccepted: if (text.trim().length > 0) { callctl.startMusic(text.trim()); musicUrlDialog.close() }
        }
    }
    // Windows screen-share source picker: monitors + windows from callctl.shareSources().
    // Never opens on Linux (sources are [] there — the KDE portal shows its own picker).
    // A Controls.Menu with a Repeater — the exact pattern the Share-audio-output menu
    // uses (proven to render on this stack; a Kirigami.Dialog+Repeater collapsed empty).
    KeyMenu {
        id: sharePicker
        property var sources: []
        MenuSectionLabel { app: root; text: qsTr("Share your screen") }
        Repeater {
            model: sharePicker.sources
            delegate: Controls.MenuItem {
                required property var modelData
                text: LinkGate.plain(modelData.label)
                icon.name: modelData.kind === "monitor"
                    ? "video-display-brightness-symbolic" : "window-duplicate-symbolic"
                onTriggered: callctl.shareScreenSource(modelData.kind, modelData.handle)
            }
        }
    }
    // Drop files anywhere on an open conversation to upload them. 0.8.21: ONE
    // DropArea for the whole window — it sits above the page stack, so the timeline's
    // own DropArea never saw a drag and its "Drop to send" feedback never showed. The
    // feedback lives here now (naming the room) and every step logs as [dnd].
    DropArea {
        id: fileDrop
        anchors.fill: parent
        enabled: root.roomShown && room.roomId.length > 0 && root.conversationView !== null
        // 10.0.1: files only. Qt 6 hands a drag to EVERY DropArea under the pointer, so the
        // Spaces rail's reorder drag (an internal Drag with no mime data) lit this "Drop to
        // send" overlay too. `keys` filters on the drag's mime types before onEntered runs.
        keys: ["text/uri-list"]
        onEntered: (drag) => {
            console.log("[dnd] entered hasUrls=" + drag.hasUrls + " formats=" + drag.formats)
            if (drag.hasUrls) drag.accept(); else drag.accepted = false
        }
        onDropped: (drop) => {
            console.log("[dnd] dropped hasUrls=" + drop.hasUrls + " n=" + (drop.hasUrls ? drop.urls.length : 0))
            if (drop.hasUrls) {
                // 10.1 (TH-CONV-01): a drop STAGES. The 9.3 attachment strip (thumbnail, ✕ per
                // file, a message before it goes) is the one place files leave from — nothing is
                // uploaded on release any more. Same behaviour as a floating bubble.
                if (root.conversationView) {
                    for (var i = 0; i < drop.urls.length; i++) {
                        console.log("[dnd] stage " + drop.urls[i])
                        root.conversationView.stageFile(String(drop.urls[i]))
                    }
                    root.conversationView.focusComposer()
                }
                drop.accept()
            }
        }
        Rectangle {
            anchors.fill: parent
            visible: fileDrop.containsDrag
            color: Th.dropOverlayBg
            Rectangle {
                anchors.centerIn: parent
                width: Math.min(parent.width - 80, 520)
                height: 150
                radius: Tokens.radiusXl
                color: Th.dropCardBg
                border.width: 2
                border.color: Th.dropCardBorder
                ColumnLayout {
                    anchors.centerIn: parent
                    spacing: Tokens.space3
                    Kirigami.Icon {
                        Layout.alignment: Qt.AlignHCenter
                        source: "document-send-symbolic"
                        isMask: true   // tools/icon-mask-sweep.py: tint outside KDE's platform theme too
                        color: Th.dropCardIcon
                        implicitWidth: 40
                        implicitHeight: 40
                    }
                    Controls.Label {
                        textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                        Layout.alignment: Qt.AlignHCenter
                        text: "Drop to attach in " + (root.mRoomName.length > 0 ? root.mRoomName : "this room")
                        font.bold: true
                        font.pointSize: 14 * Th.textScale
                        color: Th.dropCardFg
                    }
                    Controls.Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: qsTr("You can add a message before it goes.")
                        color: Th.dropCardHintFg
                    }
                }
            }
        }
    }
    // 10.1 (TH-SET-18): Settings has a shortcut, like every app this replaces.
    // 11.0 (ACTIONS.md §8): every default key below is `actionsHost.keysFor(<its action>)` — Ctrl+, … while this device
    // keeps it for that action (Settings → Shortcuts may move it or give it to another action)
    Shortcut { sequences: actionsHost.keysFor("app.settings.open"); context: Qt.ApplicationShortcut; enabled: root.mLoggedIn; onActivated: settingsWindow.open() }
    // 2026-10-31 App size (ACTIONS.md example 15, docs/UI-ZOOM.md): from every Tin Hat window, signed in or not, also
    // while typing (none of these keys types); a held key repeats
    Shortcut { sequences: actionsHost.keysFor("app.zoom.in"); context: Qt.ApplicationShortcut; onActivated: root.zoomStep(1) }
    Shortcut { sequences: actionsHost.keysFor("app.zoom.out"); context: Qt.ApplicationShortcut; onActivated: root.zoomStep(-1) }
    Shortcut { sequences: actionsHost.keysFor("app.zoom.reset"); context: Qt.ApplicationShortcut; onActivated: root.zoomStep(0) }
    // 10.1 (TH-CALL-16): Escape leaves "fill the app"; F11 toggles it.
    Shortcut {
        sequence: "Escape"
        enabled: root.keysHere && root.callMaximized && root.callShown && !callOptions.opened && !streamPopover.opened && !soundboardPanel.opened && !settingsWindow.visible
        onActivated: root.callMaximized = false
    }
    Shortcut { sequences: actionsHost.keysFor("call.fill.toggle"); enabled: root.keysHere && root.callShown && root.mLoggedIn; onActivated: root.callMaximized = !root.callMaximized }
    // Ctrl+K: the palette over rooms, people and actions (ACTIONS.md §10; QuickSwitcher.qml).
    QuickSwitcher {
        id: quickSwitcher
        app: root
        rooms: root.mRooms
        onChosen: (roomId) => root.openRoomId(roomId)
        onInviteChosen: (roomId) => root.showInvite(roomId)   // a pending invite: where it waits (ACTIONS.md §14.3)
        onFindPeople: (text) => root.openNewDm(text)          // P6: "Find people named …" → New DM, the text in its field
    }
    // 11.0 step 3 (buttons): what every action button, the palette and (later) a key run through. `ui` = the surfaces
    // the id → command map opens (ActionsHost.exec); an island that moves one of them re-points it here.
    ActionsHost {
        id: actionsHost
        app: root
        ui: ({
            aboutSheet: aboutSheet, appMenu: appMenu, bugReportDialog: bugReportDialog, calendarWindow: calendarWindow,
            callIsland: callIsland, callOptions: callOptions, chooseTheme: function (id) { return core.chooseTheme(id) },
            conversation: conversation, devicesMenu: devicesMenu, floatingChats: floatingChats, gameReelWindow: gameReelWindow,
            iconGallery: iconGallery, installDialog: installDialog, inviteDialog: inviteDialog,
            joinOrCreateDialog: joinOrCreateDialog, memoriesWindow: memoriesWindow, musicFileDialog: musicFileDialog,
            musicUrlDialog: musicUrlDialog, musicUrlField: musicUrlField, navState: navState, newDmDialog: newDmDialog,
            newRoomDialog: newRoomDialog, newRoomInSpace: newRoomInSpace, newRoomIsSpace: newRoomIsSpace,
            newRoomName: newRoomName, newRoomPrivate: newRoomPrivate, newRoomTopic: newRoomTopic, noiseTestSheet: noiseTestSheet,
            quickSwitcher: quickSwitcher, rightPanel: rightPanel, roomPhotoDialog: roomPhotoDialog, roomsIsl: roomsIsl,
            settingsSheet: settingsWindow, shortcutsDialog: shortcutsDialog, soundboardPanel: soundboardPanel,
            streamPopover: streamPopover, themeCtl: core.c_themeCtl, verifySheet: verifySheet, watchPartyWindow: watchPartyWindow,
            welcomeTour: welcomeTour
        })
    }

    // ---- 11.0 step 5: the theme editor (THEMES-UI.md §13: non-modal, docked right, over the islands and under menus,
    // popovers and dialogs; its Pick overlay under it) and a share card's Try bar (§14.4)
    ThemeEditorPanel {
        id: themeEditor
        z: 900
        app: root
        ctl: core.c_editorCtl
        host: QtObject {
            readonly property Item pickRoot: root.contentItem
            function notify(text, timeout) { root.showPassiveNotification(LinkGate.plain(text), timeout) }
            function shareDoc(docJson, name) { root.shareThemeToRoom(docJson, name) }
            function realColours() { return core._thColours }
        }
    }
    ZoomToast { id: zoomToast; parent: Controls.Overlay.overlay; z: 902 }   // window-wide, above popups too
    ThemeTryBar {
        z: 901
        app: root
        trial: core.themeTrial
        onKeep: if (core.themeTrial) core.keepTheme(core.themeTrial.docJson)
        onUndo: core.endTrial(true)
    }
    Shortcut {
        sequences: actionsHost.keysFor("nav.quickSwitcher.open")
        context: Qt.ApplicationShortcut   // 10.1 (TH-A11Y-10): from any Tin Hat window, like mute/deafen
        onActivated: if (root.mLoggedIn) quickSwitcher.open()
    }
    // In-call keyboard mute/deafen (same invokables as the call-bar buttons). The
    // mInCall guard is load-bearing: toggling the mic mirror outside a call would
    // leave a stale mute state with no call to apply it to.
    Shortcut {
        sequences: actionsHost.keysFor("call.mic.toggle")
        context: Qt.ApplicationShortcut
        onActivated: {
            if (!root.mInCall) return
            if (root.mServerMuted) root.showPassiveNotification(LinkGate.plain(root.serverMutedText()), 3000)   // RBAC §7.4: locked
            else callctl.toggleMic()
        }
    }
    // RBAC §7.4: the one sentence every locked-mic surface repeats.
    function serverMutedText() { return (root.mServerMutedBy.length > 0 ? root.mServerMutedBy : "A moderator") + " muted your mic for everyone" }
    Shortcut {
        sequences: actionsHost.keysFor("call.deafen.toggle")
        context: Qt.ApplicationShortcut
        onActivated: if (root.mInCall) callctl.applyDeafen(!root.mDeafened)
    }

    // Soundboard (room + personal sounds, web search). Opened from the ☰ app menu for
    // the currently-open room. Tapping a sound plays it LOCALLY (self-audible, always) via the
    // panel's own QtMultimedia MediaPlayer, and ALSO publishes a 2nd audio track into the active
    // call (playSound) when in one so peers hear it. Tapping the playing tile stops both (stopSound
    // unpublishes the call track; the panel stops its local player).
    // 0.8.22: the stream popover (share source · quality · per-app audio · recording-only ·
    // live preview) — one surface for everything "share my screen".
    StreamPopover { id: streamPopover; app: root; ctl: callctl }
    // 0.8.33: the call bar chevrons' slide-out settings + the echo canceller's speaker-output picker.
    CallOptionsPopover { id: callOptions; app: root; ctl: callctl }
    EcOutputsPopup { id: ecOutputsPopup; app: root; ctl: callctl }
    Shortcut { sequences: actionsHost.keysFor("soundboard.open"); context: Qt.ApplicationShortcut; enabled: root.serverSoundboard; onActivated: { root.soundboardRefresh(); soundboardPanel.openOrRaise() } }
    Shortcut { sequences: actionsHost.keysFor("calendar.open"); context: Qt.ApplicationShortcut; onActivated: calendarWindow.openOrRaise() }   // 0.8.26 calendar (E for events)
    // A23.1 / A23.5 (2026-11-14): Ctrl+/ = Keyboard shortcuts, Ctrl+F = Filter rooms (the main window's; the web's keys)
    Shortcut { sequences: actionsHost.keysFor("app.shortcuts.open"); context: Qt.ApplicationShortcut; onActivated: shortcutsDialog.open() }
    Shortcut { sequences: actionsHost.keysFor("nav.roomList.filter"); enabled: root.keysHere && root.mLoggedIn === true; onActivated: actionsHost.run("nav.roomList.filter", { source: "key" }) }
    // message search (docs/SEARCH.md): Ctrl+Shift+F = the right panel's Search tab for the open room (ActionsHost room.search)
    Shortcut { sequences: actionsHost.keysFor("room.search"); enabled: root.keysHere && root.mLoggedIn === true && room.roomId.length > 0; onActivated: actionsHost.run("room.search", { source: "key" }) }
    function openCallSettings() { settingsWindow.openAt("calls") }
    function openStreamPopover() { streamPopover.open() }
    function audioLabelFor(id) { return streamPopover.audioLabelFor(id) }   // 12.3.1: the sound's name (AppCore's notice)
    // The URL a sound is played/published from (the server's clip cache for myinstants).
    function soundboardClipUrl(u) { return soundboardCtl.clipUrl(u) }
    function soundboardRefresh() { if (room.roomId.length > 0) soundboardCtl.refresh(room.roomId) }
    // Recents: the last 8 distinct sounds played, persisted.
    function sbPushRecent(name, url, emoji) {
        if (!url || url.length === 0) return
        var next = [{ name: name, url: url, emoji: emoji || "" }]
        for (var i = 0; i < root.mSbRecent.length && next.length < 8; i++)
            if (root.mSbRecent[i].url !== url) next.push(root.mSbRecent[i])
        root.mSbRecent = next
        settings.applyPref("soundboard-recent", JSON.stringify(next))
    }
    // Pad (docs/PAD.md): the receiver's executor + snapshot, and the Pad window (this device driving another of mine).
    PadHost { id: padHost; app: root; watchPartyWindowRef: watchPartyWindow }
    PadWindow { id: padWindow; app: root }
    SoundboardPopover {
        id: soundboardPanel
        app: root
        roomId: room.roomId
        callPlaying: root.mSoundCallPlaying
        uploading: root.mSoundUploading
        onUploadRequested: (fileUrl, name) => soundboardCtl.uploadFile(fileUrl, name)
        roomSounds: root.mRoomSounds
        personalSounds: root.mPersonalSounds
        searchResults: root.mSoundSearch
        searching: root.mSoundSearching
        errorText: root.mSoundError
        onPlaySound: (url) => soundboardCtl.playSound(room.roomId, url)
        onStopSound: () => soundboardCtl.stopSound()
        onAddRoomSound: (name, url, emoji, dur) => soundboardCtl.addRoomSound(room.roomId, name, url, emoji, dur)
        onRemoveRoomSound: (sk) => soundboardCtl.removeRoomSound(room.roomId, sk)
        onAddPersonalSound: (name, url, emoji, dur) => soundboardCtl.addPersonalSound(name, url, emoji, dur)
        onRemovePersonalSound: (idx) => soundboardCtl.removePersonalSound(idx)
        onSearchSounds: (q) => soundboardCtl.search(q)
    }

    // Watch-party player shell (Feature #8a) — queue + transport + STUBBED video surface +
    // YouTube search. watchCtl owns the 1s drift sync clock; desiredSeek drives the (future)
    // player surface, reportPosition feeds the player's local position back to the clock.
    // Memories (0.8.8) — the DVR player: session list + POV player + clip markers +
    // optional call-synced replay riding the watch-party clock (tinhat-memory:// urls).
    MemoriesWindow {
        id: memoriesWindow
        app: root
        vodctl: room
        // 10.1 (TH-MEM-09): roomId / roomName are SET when the window is opened (below), not bound
        // to the main window's room — clicking another chat no longer tears the replay down.
        memories: root.mMemories
        memoriesError: root.mMemoriesError
        clips: root.mClips
        inCall: root.mInCall
        watchPlayback: root.mWatchPlayback
        watchInParty: root.mWatchInParty
        onRefreshRequested: if (root.serverMemories) { room.fetchMemoriesFor(memoriesWindow.roomId); room.fetchClipsFor(memoriesWindow.roomId) }   // 10.1 (TH-MEM-09); recordings only where the server records
        // Y1 (0.8.15): ONE Rust-side call. It joins the party and reads the CURRENT
        // playback state from the store — following a live replay of the same memory
        // (updatedAt < 60s) instead of resetting everyone to 0, else starting fresh.
        // The old QML comparison against root.mWatchPlayback was definitionally
        // against an EMPTY mirror at join time (joinParty clears it synchronously).
        onSyncStart: function(memUrl) { watchCtl.syncStartMemory(room.roomId, memUrl) }
        onSyncStop: watchCtl.leaveParty()
        onSyncPlay: watchCtl.play()
        onSyncPause: watchCtl.pause()
        onSyncSeek: function(posSecs) { watchCtl.seek(posSecs) }
        onSyncReport: function(posSecs) { watchCtl.reportPosition(posSecs) }
    }

    WatchPartyWindow {
        id: watchPartyWindow
        app: root
        roomId: room.roomId
        inParty: root.mWatchInParty
        amAdvancer: root.mWatchAdvancer
        party: root.mWatchParty
        playback: root.mWatchPlayback
        viewers: root.mWatchViewers
        searchResults: root.mWatchSearch
        searching: root.mWatchSearching
        errorText: root.mWatchError
        linkInfo: root.mWatchLink
        adding: root.mWatchAdding
        browseInfo: root.mWatchBrowse
        browsing: root.mWatchBrowsing
        suggestions: root.mWatchSuggest
        history: root.mWatchHistory
        onJoinParty: watchCtl.joinParty(room.roomId)
        onLeaveParty: watchCtl.leaveParty()
        onAssignHost: (u) => watchCtl.assignHost(u)   // 10.1 (TH-WP-05)
        onEnqueue: (url, title) => watchCtl.enqueue(url, title)
        onEnqueueItem: (json) => watchCtl.enqueueItem(json)     // 11.4
        onRemoveAt: (i) => watchCtl.removeAt(i)                 // 11.4
        onMoveItem: (from, to) => watchCtl.moveItem(from, to)   // 11.4
        onClearQueue: watchCtl.clearQueue()                     // 11.4
        onRestoreQueue: (rid, json) => watchCtl.restoreQueue(rid, json)   // QOL A16.2 (P11): Undo after Clear
        // 11.3 QOL (QOL.md §5): one write each through the controller's queue edit path (vectors queueops.json)
        onMoveToNext: (from) => watchCtl.moveToNext(from, watchPartyWindow.nowUrl)
        onClearPlayed: watchCtl.clearPlayed(watchPartyWindow.nowUrl)
        onShuffleUpcoming: watchCtl.shuffleUpcoming(watchPartyWindow.nowUrl)
        // 11.3 QOL (§7): the window was closed (not Leave) while watching → a toast here with Rejoin (re-joins + re-opens)
        onLeftByClosing: (partyRoomId) => root.showPassiveNotification(qsTr("You left the Media Party"), 6000, "Rejoin", function () {
            if (!watchCtl.inParty) watchCtl.joinParty(partyRoomId)
            watchPartyWindow.openOrRaise()
        })
        onAddLink: (text, playNow) => watchCtl.addLink(text, playNow)   // 11.4
        onEnqueueItems: (json) => watchCtl.enqueueItems(json)           // 11.4
        onBrowse: (kind, params) => watchCtl.browse(kind, params)       // 11.4
        onSuggest: (q) => watchCtl.suggest(q)                           // 11.4
        onPlayUrl: (url) => watchCtl.playUrl(url)
        onPlayPressed: watchCtl.play()
        onPausePressed: watchCtl.pause()
        onSeekTo: (posSecs) => watchCtl.seek(posSecs)
        onSearchVideos: (q) => watchCtl.search(q)
        // The mpv surface feeds its local clock back so the sync loop can measure drift
        // (STRING across the boundary — never a raw double).
        onReportPosition: (posSecs) => watchCtl.reportPosition(posSecs)
        // mpv hit EOF (edge-latched in the sheet → fires once): if I'm the advancer, roll to
        // the item AFTER the one that just ended (mirrors the skip-forward button). The queue
        // is append-only, so we ADVANCE BY INDEX via nextQueueUrl() rather than re-playing
        // queue[0] (which would loop the first item forever). Empty ("" — last item / not
        // found) means stop advancing. Followers wait for the advancer's playback write.
        onMediaEnded: {
            if (!root.mWatchAdvancer)
                return
            var next = watchPartyWindow.nextQueueUrl()
            if (next.length > 0)
                watchCtl.playUrl(next)
        }
    }

    // Squad calendar (0.8.26): one per space — game nights, boss runs, free play, proposals,
    // RSVPs, standing rules. Opens from the room header (button + next-up chip) / Ctrl+Shift+E.
    // 9.0 Game Reel (shared panel)
    GameReelWindow {
        id: gameReelWindow
        app: root
        ctl: gamesCtl
    }

    CalendarWindow {
        id: calendarWindow
        app: root
        roomId: room.roomId
        roomName: root.mRoomName
        containerId: root.mCalContainer
        containerLabel: root.mCalContainerLabel
        events: root.mCalEvents
        games: root.mCalGames
        containers: root.mCalContainers
        canEdit: root.mCalCanEdit
        isMod: root.mCalIsMod
        myId: root.mCalMyId
        busy: root.mCalBusy
        reminders: root.mCalReminders
        errorText: root.mCalError
        missing: root.mCalMissing
        canInvite: root.mCalCanInvite
        unjoinedParent: root.mCalUnjoinedParent
        sourceLabel: root.mCalSourceLabel
        onInviteMissing: calCtl.inviteMissing()
        onRefreshRequested: calCtl.refresh()
        onPickGame: (id) => { gamesCtl.setSession(id); gameReelWindow.openOrRaise() }
        onOpenContainer: (id) => calCtl.openContainer(id)
        onSaveEvent: (json) => calCtl.saveEvent(json)
        onDeleteEvent: (id, when) => calCtl.deleteEvent(id, when)
        onRsvp: (id, status, optionsJson) => calCtl.rsvp(id, status, optionsJson)
        onLockOption: (id, index, when) => calCtl.lockOption(id, index, when)
        onLinkLegacyCards: (json, hint) => calCtl.linkLegacyCards(json, hint)
        onSaveGame: (json) => calCtl.saveGame(json)
        onDeleteGame: (slug) => calCtl.deleteGame(slug)
        onSetReminders: (on) => calCtl.applyReminders(on)
    }
    // RBAC (docs/RBAC.md §7.2): a space's settings — Overview / Members / Roles / Rooms. Props in
    // from the mSpace* mirrors, every signal out to spaceCtl; the window never reads a controller.
    SpaceSettingsWindow {
        id: spaceSettingsWindow
        app: root
        spaceId: root.mSpaceId
        busy: root.mSpaceBusy
        summary: root.mSpaceSummary
        members: root.mSpaceMembers
        roles: root.mSpaceRoles
        perms: root.mSpacePerms
        rooms: root.mSpaceRooms
        userSearch: root.mSpaceUserSearch
        rolesActive: root.mSpaceRolesActive
        myRank: root.mSpaceMyRank
        permissionCatalog: root.mPermissionCatalog
        myMxid: root.mUserId
        statusText: root.mSpaceStatus
        statusRev: root.mSpaceStatusRev
        errorText: root.mSpaceError
        errorRev: root.mSpaceErrorRev
        onOpenRequested: (id) => spaceCtl.open(id)
        onCloseRequested: spaceCtl.close()
        onRefreshRequested: spaceCtl.refresh()
        onApplyName: (name) => spaceCtl.applyName(name)
        onApplyTopic: (topic) => spaceCtl.applyTopic(topic)
        onApplyPhoto: (fileUrl) => spaceCtl.applyPhoto(fileUrl)
        onApplyJoinRule: (rule) => spaceCtl.applyJoinRule(rule)
        onInvite: (mxid) => spaceCtl.invite(mxid)
        onSearchUsers: (query) => spaceCtl.searchUsers(query)
        onKick: (mxid, reason) => spaceCtl.kick(mxid, reason)
        onBan: (mxid, reason) => spaceCtl.ban(mxid, reason)
        onUnban: (mxid) => spaceCtl.unban(mxid)
        onSetMemberRoles: (mxid, rolesJson) => spaceCtl.setMemberRoles(mxid, rolesJson)
        onSaveRole: (roleJson) => spaceCtl.saveRole(roleJson)
        onDeleteRole: (roleId) => spaceCtl.deleteRole(roleId)
        onSetupRoles: spaceCtl.setupRoles()
        onSyncRooms: spaceCtl.syncRooms()
        onSyncRoom: (roomId) => spaceCtl.syncRooms()   // v1: the controller reconciles the whole space
        onLeave: spaceCtl.leave()
        onViewProfile: (mxid) => root.openProfileFlyout(mxid, spaceSettingsWindow.spaceId)   // a space's own surface
        onMessageUser: (mxid) => login.createDm(mxid)
        onCopyLink: (link) => { root.copyToClipboard(link); root.showPassiveNotification(qsTr("Space link copied"), 2500) }
    }
    // §7.1: every entry point lands here. tab ∈ overview | members | roles | rooms.
    function openSpaceSettings(spaceId, tab) {
        var id = String(spaceId || "")
        if (id.indexOf("!") !== 0) { root.showPassiveNotification(qsTr("Pick a space first — this room isn't in one"), 3000); return }
        spaceCtl.open(id)
        spaceSettingsWindow.openOrRaise(tab || "overview")
    }
    Shortcut {
        sequences: actionsHost.keysFor("space.settings.open")
        context: Qt.ApplicationShortcut
        enabled: root.mLoggedIn && root.mNavActiveSpace.indexOf("!") === 0
        onActivated: root.openSpaceSettings(root.mNavActiveSpace, "overview")
    }
    // Icon gallery (0.8.26): every icon name through ThIcon — review an icon pack in the real app.
    IconGalleryWindow {
        id: iconGallery
        app: root
        onReloadRequested: iconPack.reload()
    }

    // The watch-party sync clock's seek signal → the live mpv player surface. A HARD drift
    // correction: seek the LOCAL surface only (the playback-state write already happened on
    // the writer side, so we don't echo it back).
    Connections {
        target: watchCtl
        function onDesiredSeek(posSecs) {
            var wpUrl = String((root.mWatchPlayback && root.mWatchPlayback.url) || "")
            if (memoriesWindow.synced)
                memoriesWindow.applyRemoteSeek(posSecs)
            else if (wpUrl.indexOf("tinhat-memory://") !== 0)
                watchPartyWindow.applyRemoteSeek(posSecs)
            // else: a memory clock we are NOT synced to — drop it. A stale party
            // (finished group replay still in room state) must never move a local
            // player, and tinhat-memory urls must never reach the YouTube surface
            // (the stale clock once pinned an unsynced Memories player).
        }
    }

    // #6 Floating chat bubbles — manager renders open bubbles as top-level Windows, each
    // with its OWN RoomController feeding a receipt-free ConversationView. Mounted once at
    // the root; only does anything once there are open bubbles (registry empty by default).
    FloatingChats {
        id: floatingChats
        app: root
        floating: floatingCtl
        gif: gifCtl   // shared Giphy picker for each bubble's composer GIF button
    }


    // User-profile flyout (avatar click in the timeline, or a member-row tap).
    ThPopup {
        id: profileFlyout
        parent: Controls.Overlay.overlay
        modal: true
        focus: true
        closePolicy: Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnPressOutside
        width: 320
        // 10.6: + the presence line (REACH §2.6 item 4) when they share
        height: 300 + (profileFlyout.pres ? 26 : 0) + (profileFlyout.other ? 40 : 0)   // + account safety's row (the web: 340)
        readonly property bool other: root.profileMxid.length > 0 && root.profileMxid !== String(root.mUserId || "")
        x: (parent.width - width) / 2
        y: (parent.height - height) / 2
        padding: Kirigami.Units.largeSpacing
        readonly property var pres: root.presenceOf(root.profileMxid)

        // Resolve the clicked mxid against the loaded member list (name/avatar/role).
        readonly property var profile: {
            var list = root.mMembers || []
            for (var i = 0; i < list.length; i++)
                if (list[i].mxid === root.profileMxid) return list[i]
            return ({})
        }

        background: Kirigami.ShadowedRectangle {
            radius: root.radius
            color: Th.profileBg
            border.width: 1
            border.color: Th.profileBorder
            shadow.size: 16; shadow.color: Th.profileShadow; shadow.yOffset: 4
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: Kirigami.Units.smallSpacing
            Avatar {
                Layout.alignment: Qt.AlignHCenter
                app: root
                size: 72
                name: profileFlyout.profile.name || root.profileMxid
                seed: root.profileMxid
                imageSource: profileFlyout.profile.avatar || ""
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                text: profileFlyout.profile.name || root.localpart(root.profileMxid)
                // 10.4 (space tags): the custom role's colour, else the hashed hue.
                color: (profileFlyout.profile.tagColor && String(profileFlyout.profile.tagColor).length > 0)
                       ? String(profileFlyout.profile.tagColor) : root.senderColor(root.profileMxid)
                font.bold: true
                font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.2 * Th.textScale
                wrapMode: Text.WordWrap
                // mini games v1: the prestige token left of the centred name (first line); the label keeps its geometry.
                // The context is where the flyout was opened (root.profileCtx: a room, a space's own surface, or none =
                // no token: search, Who's around, … — rev 2 §3.3).
                PrestigeToken {
                    id: flyTok
                    mxid: root.profileMxid
                    roomId: root.profileCtx
                    x: Math.round((parent.width - parent.contentWidth) / 2) - width
                    y: Math.round((parent.lineCount > 0 ? parent.contentHeight / parent.lineCount : parent.height) / 2 - height / 2)
                }
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                text: root.profileMxid
                color: Th.profileMxidFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                wrapMode: Text.WrapAnywhere
            }
            // 10.6 (REACH §2.6 item 4 + A4.5): "● Online" / "● In a call · <room>" / the status chip.
            PresenceLine {
                Layout.alignment: Qt.AlignHCenter
                Layout.maximumWidth: parent.width
                app: root
                pres: profileFlyout.pres
                roomName: (profileFlyout.pres && profileFlyout.pres.state === "call" && profileFlyout.pres.room) ? root.roomNameOf(String(profileFlyout.pres.room)) : ""
            }
            // 10.4 (space tags): the role tag — the custom role (name + colour) when they have one,
            // else the legacy Admin / Mod word from the power level; the baseline role wears nothing.
            RoleBadge {
                Layout.alignment: Qt.AlignHCenter
                app: root
                readonly property bool hasTag: !!(profileFlyout.profile.tagName && String(profileFlyout.profile.tagName).length > 0)
                readonly property string rn: hasTag ? String(profileFlyout.profile.tagName) : String(profileFlyout.profile.role || "")
                readonly property string rc: hasTag ? String(profileFlyout.profile.tagColor || "") : ""
                name: (rn === "Member" || rn === "Everyone") ? "" : rn
                roleColor: rc.length > 0 ? rc : (rn === "Admin" ? String(Th.rolesBadgeAdminFg) : String(Th.rolesBadgeModFg))
            }
            GlowButton {
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.smallSpacing
                app: root
                text: qsTr("Direct message")
                // 10.1 (TH-SHELL-03): createDm has worked for months — the card said "coming soon".
                onClicked: { login.createDm(root.profileMxid); profileFlyout.close() }
            }
            // account safety (safety.rs): Ignore… / Stop ignoring · Report… — the web's PersonButtons, same order
            RowLayout {
                visible: profileFlyout.other
                Layout.alignment: Qt.AlignHCenter
                spacing: Kirigami.Units.smallSpacing
                readonly property string who: profileFlyout.profile.name || root.localpart(root.profileMxid)
                ThButton {
                    icon.name: "dialog-cancel-symbolic"
                    text: LinkGate.plain(root.safety.isIgnored(root.profileMxid) ? String(root.safety.w.unignore) : String(root.safety.w.ignore))
                    onClicked: { var m = root.profileMxid, n = parent.who; profileFlyout.close(); root.safety.openIgnore(m, n) }
                }
                ThButton {
                    icon.name: "dialog-warning"
                    text: LinkGate.plain(String(root.safety.w.report))
                    onClicked: { var m = root.profileMxid, n = parent.who; profileFlyout.close(); root.safety.openReport(m, (room && room.roomId) ? String(room.roomId) : "", "", n) }
                }
            }
        }
    }

    // THEMES-UI §12: the ☰ Theme menu's "More themes…" — Settings → Appearance with the theme gallery open (§4), a fresh
    // one (no search, All, at the top), like the web's openThemeGallery
    function openThemeGallery() {
        settingsWindow.appearance.openGalleryFresh()
        settingsWindow.openAt("appearance")
    }
    // THEMES-UI §12 (amendment 2026-09-28): the ☰ Theme menu's "Edit current theme…" — the theme editor on the theme on
    // screen, through the editor's own entry point Customize… (AppearancePane.customize → AppCore.openThemeEditor: one of
    // My themes → Edit…, any other → New theme from this, §13.1), like the web's editCurrentTheme. The editor docks over
    // the live app (§13.6), so no Settings window opens; an editor with changes stays, with its toast (§13.1).
    function editCurrentTheme() {
        settingsWindow.appearance.customize()
    }

    // ======================= Settings window (contract SETTINGS-WINDOW.md, docs/SETTINGS-WINDOW.md) ==============
    // A real top-level window since 2026-09-29 (was the OverlaySheet `settingsSheet`): SettingsWindow.qml. `settingsSheet`
    // stays as its other name (the ☰ menu, the gap menu, ActionsHost's ui) — open() / openAt(key) / close() / visible.
    // Keys: profile privacy security (sessions) invites audio calls appearance notifications shortcuts overlay about;
    // the 10.x ints still work (openAt(3) = calls).
    SettingsWindow {
        id: settingsWindow
        app: root
        core: core
    }
    // P22 (12.1.17) text size gate (lab builds only, scripts/textsize-gate.sh): ClipProbe.qml lists the text
    // the main window and the Settings window clip, menus included; nothing loads in normal use
    Loader {
        active: login.autoClipProbe
        sourceComponent: Component {
            ClipProbe {
                windows: [root, settingsWindow, padWindow, memoriesWindow, watchPartyWindow, gameReelWindow, calendarWindow, spaceSettingsWindow]
                names: ["main", "settings", "pad", "memories", "watchparty", "gamereel", "calendar", "spacesettings"]
                // round 3: the look as drawn (the person's size; the density after the layout's own, e.g. Handheld = touch)
                lookSize: Th.textSize
                lookDensity: Th.shapeDensity
            }
        }
    }
    property alias settingsSheet: settingsWindow
    // the old About sheet's name: the ☰ menu's "About Tin Hat" and app.about open Settings → About & help
    QtObject {
        id: aboutSheet
        function open() { settingsWindow.openAt("about") }
    }
    // A toast where the person is looking: the Settings window's strip while it is the active window, else the main
    // window's passive notification (Appearance's Undo, layout outcomes, pack errors …)
    function settingsToast(message, timeout, actionText, callBack) {
        if (settingsWindow.visible && settingsWindow.active) settingsWindow.toast(message, timeout, actionText, callBack)
        else if (actionText !== undefined) root.showPassiveNotification(LinkGate.plain(message), timeout, actionText, callBack)
        else if (timeout !== undefined) root.showPassiveNotification(LinkGate.plain(message), timeout)
        else root.showPassiveNotification(LinkGate.plain(message))
    }
    // 10.1 (TH-SET-11), now between windows: a surface of THIS window opened from Settings — Settings steps aside, this
    // window comes forward, and closing that surface brings Settings back on the pane you left (`pane` "" = no return).
    // A28.3: a locked message's "Verify this device…" (ChatBubble.qml)
    function openVerifySheet() { verifySheet.open() }
    property string _returnToSettingsPane: ""
    property var _handOffPopup: null
    function settingsHandOff(pane, what, arg) {
        var pop = null
        switch (what) {
        case "verify": pop = verifySheet; break
        case "backup": pop = verifySheet; break          // 10.1 (TH-SET-03): the verify sheet shows progress + the key
        case "noiseTest": pop = noiseTestSheet; break
        case "shortcuts": pop = shortcutsDialog; break
        case "bugReport": pop = bugReportDialog; break
        case "whatsNew": pop = updateNotesSheet; break
        case "signOut": pop = logoutConfirm; break
        case "rowEditor": pop = actionsHost.rowEditorDialog; break
        case "roomPicker": pop = quickSwitcher; break    // the caller opens it (shareThemeToRoom)
        case "tour": pane = ""; break
        default: return
        }
        root._returnToSettingsPane = pop ? String(pane || "") : ""
        root._handOffPopup = pop
        settingsWindow.close()
        root.raise(); root.requestActivate()
        if (what === "tour") welcomeTour.start()   // re-openable any time, ignores the seen flag
        else if (what === "backup") { verifySheet.open(); login.setUpRecovery(arg) }
        else if (what === "rowEditor") actionsHost.openRowEditor(JSON.parse(arg))
        else if (what !== "roomPicker") pop.open()
    }
    Connections {
        target: root._handOffPopup
        ignoreUnknownSignals: true
        function onClosed() {
            var p = root._returnToSettingsPane
            root._handOffPopup = null; root._returnToSettingsPane = ""
            if (p.length > 0 && root.mLoggedIn) settingsWindow.openAt(p)
        }
    }
    Connections {   // signing out from About & help: no way back to Settings
        target: logoutConfirm
        function onConfirmed() { root._returnToSettingsPane = "" }
    }
    Connections {   // signed out (or the session died): the window of the account goes too
        target: root
        function onMLoggedInChanged() { if (!root.mLoggedIn) settingsWindow.close() }
    }

    // Noise-cancellation before/after meter. ROOT-scoped (not inside the room page) so
    // both openers work: the gear menu's "Test noise cancellation…" and the Settings →
    // Audio pane's button. Opening starts a standalone mic monitor (works outside a
    // call) feeding micLevelPre (raw, left) + micLevel (post-RNNoise, right); toggling
    // noise cancellation should visibly shrink the right meter on background noise.
    Kirigami.OverlaySheet {
        id: noiseTestSheet
        parent: Controls.Overlay.overlay
        property bool isOpen: false
        onOpened: { isOpen = true; callctl.startMicMonitor() }
        // Always request teardown: stopMicMonitor is idempotent + clears the
        // "wanted" flag (so an in-flight async start tears itself down), and it only
        // zeroes the shared mic level when a monitor was actually running — so it
        // can't leak the monitor on a fast open→close, nor stomp a live call's level.
        onClosed: { isOpen = false; callctl.stopMicMonitor() }
        title: qsTr("Noise cancellation")
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            Controls.Label {
                Layout.fillWidth: true
                Layout.maximumWidth: Kirigami.Units.gridUnit * 26
                wrapMode: Text.WordWrap
                color: Th.dialogHintFg
                text: "Talk into your mic. Left is your raw input; right is after RNNoise. "
                    + "Toggle it below — steady background noise should shrink on the right."
            }
            ThSwitch {
                enabled: root.mNcAvailable
                opacity: root.mNcAvailable ? 1.0 : 0.5
                text: root.mNcAvailable ? qsTr("Strong suppression (RNNoise) enabled")
                                        : qsTr("Strong suppression (RNNoise) — not installed on this machine")   // 10.1 (TH-COPY-08): same words as the Audio pane
                checked: root.mMicDenoise && root.mNcAvailable
                onToggled: { callctl.applyMicDenoise(checked); checked = Qt.binding(() => root.mMicDenoise) }
            }
            // The actionable half of the error. The old hint named gst-plugins-bad, which does
            // not contain audiornnoise at all — users installed it, nothing changed, and the
            // toggle went on looking available.
            Controls.Label {
                visible: !root.mNcAvailable
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: Th.dialogErrorFg
                text: "The RNNoise plugin isn't installed, so noise cancellation can't run. "
                    + "Install gst-plugin-rsaudiofx (part of gst-plugins-rs) and restart Tin Hat. "
                    + "It is not part of gst-plugins-bad."
            }
            // Shown when the live monitor couldn't start (e.g. the audiornnoise plugin
            // from gst-plugins-bad is missing) so the user isn't left staring at flat bars.
            Controls.Label {
                Layout.fillWidth: true
                Layout.maximumWidth: Kirigami.Units.gridUnit * 26
                visible: noiseTestSheet.isOpen && !callctl.micMonitoring
                wrapMode: Text.WordWrap
                color: Th.dialogHintFg
                text: "Live meter unavailable — the noise-cancellation plugin (gst-plugin-rsaudiofx, from gst-plugins-rs) isn't installed, "
                    + "or the mic couldn't be opened."
            }
            RowLayout {
                visible: callctl.micMonitoring
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing * 2
                ColumnLayout {
                    spacing: Kirigami.Units.smallSpacing
                    Controls.Label { text: qsTr("Before (raw)"); color: Th.dialogFg; font.bold: true }
                    LevelMeter { level: root.mMicLevelPre; barColor: Th.settingsMeterRawFill }
                }
                ColumnLayout {
                    spacing: Kirigami.Units.smallSpacing
                    Controls.Label {
                        text: root.mMicDenoise ? qsTr("After (cancelled)") : qsTr("After (off — same as raw)")
                        color: Th.dialogFg; font.bold: true
                    }
                    LevelMeter { level: root.mMicLevel; barColor: Th.settingsMeterFill }
                }
            }
        }
    }

    // Self-test only (env TINHAT_GUI_AUTOJOIN): once logged in, open the target room
    // and join its call automatically, so the live render path can be verified
    // without a manual click. No-op when the property is empty.
    Timer {
        id: autoJoinTimer
        interval: 1500
        repeat: true
        running: login.autoJoinRoom.length > 0
        property bool done: false
        property int waited: 0
        onTriggered: {
            if (done) { running = false; return }
            if (login.loggedIn && login.autoJoinRoom.length > 0) {
                // 12.1.9 (BACKLOG 12.1.4 note, assembly-044 AV1 run 1): right after a fresh sign-in the first sync may not
                // have the room yet ("[call] join failed: Room not found") — wait for it in the room list (up to ~30 s)
                if (String(login.roomsJson || "").indexOf("\"" + login.autoJoinRoom + "\"") < 0 && waited < 20) {
                    waited++
                    if (waited === 1) console.log("[autojoin] waiting for the first sync to list " + login.autoJoinRoom)
                    return
                }
                done = true
                root.openRoomId(login.autoJoinRoom)
                callctl.joinCallPressed(login.autoJoinRoom)
                // Test hook: also publish the camera a moment after the call connects.
                if (login.autoCam) autoCamTimer.start()
                if (login.autoMute) autoMuteTimer.start()
                root.raise(); root.requestActivate() // bring to front for the self-test screenshot
                running = false
            }
        }
    }
    // Self-test only (env TINHAT_GUI_SECKEY_FILE: a lab gate's file with the account's Security Key): once signed in
    // and the first-device check is over, verify THIS device with it — login.verify(), what the verify sheet's
    // "Verify with Security Key" button calls — so a gate's desktop device is a verified device of its account.
    Timer {
        id: autoKeyTimer
        interval: 1500
        repeat: true
        running: !autoKeyTimer.done && login.autoSecKey.length > 0
        property bool done: false
        onTriggered: {
            if (!login.loggedIn || login.firstDevicePending || root.mBusy) return
            done = true
            var key = login.autoSecKey
            login.autoSecKey = ""   // used once: the key isn't kept in the property (Astra 2026-10-26)
            if (login.verified) { console.log("[autokey] this device is verified already"); return }
            console.log("[autokey] verifying this device with the Security Key (TINHAT_GUI_SECKEY_FILE)")
            login.verify(key)
        }
    }
    // Test hook (TINHAT_GUI_AUTOMUTE): mute the mic ~6s after auto-join (call connected),
    // so a peer can confirm the muted indicator now shows in their pill.
    Timer {
        id: autoMuteTimer
        interval: 6000; repeat: false
        onTriggered: { console.log("[automute] muting mic for pill test"); callctl.toggleMic() }
    }
    // Test hook (TINHAT_GUI_AUTOCAM): enable the camera ~4s after auto-join (call connected).
    Timer {
        id: autoCamTimer
        interval: 4000; repeat: false
        onTriggered: if (!callctl.cameraOn) callctl.toggleCamera()
    }


    // Screenshot hook (env TINHAT_GUI_OPENROOM): once logged in, OPEN the target room
    // (timeline only — does NOT join the call), so the conversation UI can be captured
    // without disturbing audio/mic. No-op when the property is empty.
    Timer {
        id: autoOpenTimer
        interval: 1200
        repeat: true
        running: login.autoOpenRoom.length > 0
        property bool done: false
        onTriggered: {
            if (done) { running = false; return }
            if (login.loggedIn && root.mRooms.length > 0) {
                done = true
                // RBAC screenshot hooks: "space:<id>:<tab>" selects that space in the rail and
                // opens its Space settings on <tab>; "selectspace:<id>" only selects it (the
                // invited-space rail + card capture). Neither opens a room.
                if (login.autoOpenRoom.indexOf("space:") === 0 || login.autoOpenRoom.indexOf("selectspace:") === 0) {
                    var sel = login.autoOpenRoom.indexOf("selectspace:") === 0
                    var rest = login.autoOpenRoom.substring(sel ? 12 : 6)
                    var tabName = "overview", sid = rest
                    var lc = rest.lastIndexOf(":")
                    var tail = lc >= 0 ? rest.substring(lc + 1) : ""
                    if (!sel && ["overview", "members", "roles", "rooms"].indexOf(tail) >= 0) { tabName = tail; sid = rest.substring(0, lc) }
                    if (nav && nav.selectSpace) nav.selectSpace(sid)
                    if (!sel) Qt.callLater(function() { root.openSpaceSettings(sid, tabName) })
                    running = false
                    return
                }
                // TINHAT_GUI_OPENROOM="0".."N" picks that room index; "!room:id" (9.3) picks that
                // room; anything else = first.
                // threads (docs/THREADS.md): "<room>#threads" also opens the Threads list, "<room>#thread:<root>" a thread
                var spec = login.autoOpenRoom, hashAt = spec.indexOf("#")
                var roomSpec = hashAt > 0 ? spec.substring(0, hashAt) : spec
                var threadSpec = hashAt > 0 ? spec.substring(hashAt + 1) : ""
                var idx = parseInt(roomSpec)
                if (isNaN(idx) || idx < 0 || idx >= root.mRooms.length) idx = 0
                if (roomSpec.charAt(0) === "!")
                    for (var ri = 0; ri < root.mRooms.length; ri++) if (root.mRooms[ri].id === roomSpec) { idx = ri; break }
                root.openRoomId(root.mRooms[idx].id)
                if (threadSpec === "threads" || threadSpec.indexOf("thread:") === 0) {
                    var openRid = root.mRooms[idx].id, openRoot = threadSpec === "threads" ? "" : threadSpec.substring(7)
                    Qt.callLater(function () { root.openThread(openRid, openRoot) })
                }
                // Verification aid: tuck the nav away for a full-width fake-call capture.
                // Set the mode in-memory only (NOT setNavMode) so the screenshot hook never
                // persists "corner" over the user's saved preference.
                if (root.fakeCall) root.navMode = "corner"
                // Screenshot/debug aid: TINHAT_GUI_OPENROOM="panel"|"info" also opens the
                // right panel (members / info tab) so it can be captured headless.
                if ((login.autoOpenRoom === "panel" || login.autoOpenRoom === "info") && root.roomInfoPanel) {
                    if (login.autoOpenRoom === "info") root.roomInfoPanel.tab = 0
                    Qt.callLater(root.roomInfoPanel.open)
                }
                running = false
            }
        }
    }






    // On sign-out, drop any open conversation page.
    onMLoggedInChanged: {
        if (!mLoggedIn) {
            root._tourAutoConsidered = false // re-evaluate the tour on the next sign-in
            loginPage.clearCredentials()     // 10.1 (TH-FIRST-12)
            // the session's end left the call already (bridge end_session: the media, the membership); its controls
            // go too, and the verify dialog closes (clearing what was typed into it)
            if (callctl.inCall || callctl.connecting) callctl.leaveCall()
            verifySheet.close()
            room.setTyping(false)
            root.roomShown = false   // 11.0: the room's islands leave the layout
            editModeObj.cancel()     // 11.0 edit mode: signing out = Cancel without asking (EDITMODE-UI §1)
        } else {
            // F1: while a new account's first device sets itself up, the prompt waits (onFirstDevicePendingChanged)
            if (!mVerified && !root.noVerifyPrompt && !login.firstDevicePending && !guestsCtl.isGuestAccount(login.userId))
                verifySheet.open() // prompt to verify on sign-in (auto-closes once verified); never a guest account
            // First-run log-sharing consent: load the persisted flag, and if it's
            // never been set (-1), inform the user + let them opt out. Deferred a beat
            // so it doesn't collide with the verify dialog on a brand-new device.
            root.mLogship = settings.logshipState()
            if (root.mLogship === -1 && root.serverOn("reports"))   // selfhost: only where the server takes logs
                logshipConsentTimer.restart()
            // 10.1 (TH-SHELL-06 / TH-CONV-22): back to the room you were in, with your drafts.
            core.restoreChatMemory()
            // 10.1: Appearance prefs that live in the ui-pref store.
            core.mReduceMotionPref = root.lowgpu.followIndex(settings.uiPref("reduce-motion"))   // 12.3: Follow the system · On · Off
            core.mHighContrastPref = root.lowgpu.followIndex(settings.uiPref("high-contrast"))
            root.mSpellCheck = settings.uiPref("spell-check") !== "0"   // ws10b: default on
            root.mSpellLang = String(settings.uiPref("spell-lang") || "")
            try { var sw = JSON.parse(String(settings.uiBlob("spell-words") || "[]")); root.mSpellWords = Array.isArray(sw) ? sw.filter(function (x) { return typeof x === "string" }) : [] } catch (e) { root.mSpellWords = [] }
            root.layoutStyle = settings.uiPref("layout-style") === "flat" ? "flat" : "islands"   // 10.8
            Motion.gifAutoplay = settings.uiPref("gif-autoplay") !== "0"   // 11.0 (GPU.md §2.6): default on
            core.mCallUnfocusedSaver = root.lowgpu.unfocusedSaverOn(settings.uiPref("call-unfocused-saver"))   // 10.8.1: default OFF
            core.mChatBackgrounds = root.ambience.prefOn(settings.uiPref(root.ambience.prefKey("backgrounds")), true)   // docs/AMBIENCE.md
            core.mChatEffects = root.ambience.prefOn(settings.uiPref(root.ambience.prefKey("effects")), true)
            core.mChatEffectsPause = root.ambience.prefOn(settings.uiPref(root.ambience.prefKey("pause")), true)
            core.mChatGameArt = ["0", "false"].indexOf(String(settings.uiPref("chat-game-art"))) < 0   // default ON
            var cm = settings.uiPref("clock"); root.clockMode = (cm === "12" || cm === "24") ? cm : "system"
            lastRoomTimer.tries = 0
            lastRoomTimer.restart()
        }
    }
    // 10.1 (TH-CONV-03): the sidebar next to a blank column was the first thing a new sign-in saw.
    function _showWelcome() {
        // 11.0 (islands C6/C7): nothing to push — with no room open the timeline island shows "Pick a room to start"
    }
    // Waits for the room list (it lands a beat after mLoggedIn), then opens the remembered room —
    // unless a gate hook owns the first screen, or the user has already picked a room.
    Timer {
        id: lastRoomTimer
        property int tries: 0
        interval: 700
        onTriggered: {
            if (!root.mLoggedIn || root.roomShown) return
            if (login.autoOpenRoom.length > 0 || login.autoJoinRoom.length > 0 || login.autoFakeCall.length > 0) return
            var last = settings.uiPref("last-room")
            if (!last || last.length === 0) { root._showWelcome(); return }
            var rooms = root.mRooms || []
            for (var i = 0; i < rooms.length; i++)
                if (rooms[i].id === last && rooms[i].membership !== "invite" && rooms[i].space !== true) { root.openRoomId(last); return }
            if (++tries < 8) lastRoomTimer.restart()   // the list is still loading
            else root._showWelcome()
        }
    }
    Timer {
        id: logshipConsentTimer
        interval: 1200
        onTriggered: {
            if (root.mLogship !== -1) return
            // F1/F2: not over a new account's first-device setup or its one-time Security Key
            if (login.firstDevicePending || (login.firstDevice && verifySheet.visible)) logshipConsentTimer.restart()
            else logshipConsent.open()
        }
    }

    // Auto-close the verify sheet once the device becomes verified.
    property bool _verifyToastArmed: false
    onMVerifiedChanged: {
        if (!mVerified) return
        // not while the one-time Security Key is on screen (set up recovery / F2 first device) — Tin Hat Web keeps it too
        if (login.sasState === "recovery-done" || login.sasState === "recovery-working") return
        verifySheet.close()
        if (root._verifyToastArmed) { root._verifyToastArmed = false; root.showPassiveNotification(qsTr("This device is verified."), 4000) }
    }

    // ======================= Verify-this-device sheet ========================
    // Component file, NOT inline — see VerifyDeviceDialog.qml / the 0.3.5 no-boot.
    VerifyDeviceDialog {
        id: verifySheet
        app: root
        busy: root.mBusy
        status: root.mStatus
        sasState: login.sasState
        sasEmoji: login.sasEmoji
        sasNote: login.sasNote
        sasPeer: login.sasPeer
        sasIncoming: login.sasIncoming
        sasCanStart: login.sasCanStart
        clockNote: login.clockNote
        onClockCheckRequested: login.checkClock()
        onVerifyRequested: (key) => login.verify(key)
        onUseAnotherDeviceRequested: login.startDeviceVerification()
        onSasAccepted: login.acceptDeviceVerification()
        onSasConfirmed: login.confirmSasMatch()
        onSasMismatched: login.mismatchDeviceVerification()
        onSasCancelled: login.cancelDeviceVerification()
        onStartComparisonRequested: login.startEmojiComparison()
        recoveryKey: login.recoveryKey
        firstDevice: login.firstDevice
        canBootstrap: login.sasCanBootstrap
        keyFirst: login.keyFirst
        onSetUpRecoveryRequested: (pw) => login.setUpRecovery(pw)
        startOverNote: login.startOverNote
        onStartOverRequested: (pw) => login.startOver(pw)
        offersStartOver: login.offersStartOver(login.sasState, login.sasIncoming, login.verified)
        onSasResetRequested: login.resetDeviceVerification()
        // L1 A28.1: "Save as file…" — the file is written in Rust (key_file_text, the web's Download); a saved file ticks
        // "I've saved this key" (the web's keySaved)
        onSaveKeyRequested: (url) => {
            var err = login.saveRecoveryKey(url, Qt.formatDate(new Date(), "yyyy-MM-dd"))
            if (err.length === 0) { verifySheet.keySavedToFile(); root.settingsToast("Security Key saved to the file.", 4000) }
            else root.settingsToast(err, 6000)
        }
    }

    // A device we're already signed in to can be asked to verify a NEW one, so the
    // request has to surface even when the user isn't sitting in the verify dialog.
    Connections {
        target: login
        function onSasStateChanged() {
            if (login.sasState === "waiting" && login.sasIncoming && !verifySheet.opened)
                verifySheet.open()
            // F2: the first device's new Security Key (--tinhat-noverify too: it is shown once, never skipped)
            // (12.0.1: and any other new key — Start over's, Set up recovery's — if the sheet was closed meanwhile)
            if (login.sasState === "recovery-done" && (login.firstDevice || login.recoveryKey.length > 0) && !verifySheet.opened)
                verifySheet.open()
            // 10.1 (TH-FIRST-19): the emoji matched — the keys arrive a moment later; say "verified" only then.
            // Braces (2026-09-25): without them the toast fired on EVERY sasState change
            // (waiting, emoji, cancelled …), not just on done.
            if (login.sasState === "done") {
                root._verifyToastArmed = true
                // D3: verifying another device ends here — its sheet closes itself, the note goes to the toast (read a
                // beat later: the bridge sets the state before the note)
                // (only while that flow is still the one on screen: a reset or a new request in between says nothing)
                if (login.sasIncoming) Qt.callLater(function () {
                    if (login.sasState === "done" && login.sasNote.length > 0)
                        root.showPassiveNotification(LinkGate.plain(login.sasNote), 4000)
                })
                else root.showPassiveNotification(qsTr("Emoji matched — finishing up…"), 3000)
            }
        }
        // F1: the first-device check ended. Take the verified flag now (the 120 ms poll would leave the banner up for a
        // tick), then the sign-in prompt it held back — only if this device still is not verified.
        function onFirstDevicePendingChanged() {
            if (login.firstDevicePending) return
            root.mVerified = login.verified
            if (root.mLoggedIn && !login.verified && !root.noVerifyPrompt && !verifySheet.opened && !guestsCtl.isGuestAccount(login.userId))
                verifySheet.open()
        }
    }

    // ======================= The room's menu + gate hooks ====================================
    // 11.0 (islands C6/C7): these lived in the room page (a Kirigami.Page created on the first open); the room's
    // islands are always there now, so they sit at the window (hooks keyed to "signed in" also wait for a room).
    // Consolidated device + call menu opened by the header's gear ▾ (and the
    // in-call bar's gear). Grouped with section headers so the ~20 rows read as
    // five short lists, not one grab-bag; selection marks are NATIVE check
    // indicators (CheckMenuItem — labels no longer shift when picked).
    KeyMenu {
        id: devicesMenu
        modal: true
        MenuSectionLabel { app: root; text: qsTr("Devices") }
        ThMenuBase {
            title: qsTr("Microphone")
            icon.name: "audio-input-microphone-symbolic"
            CheckMenuItem {
                text: qsTr("System default")
                isChecked: () => root.mInputName.length === 0
                onTriggered: callctl.setInput("")
            }
            Repeater {
                model: root.mInputs
                delegate: CheckMenuItem {
                    required property var modelData
                    text: modelData.label
                    isChecked: () => root.mInputName === modelData.node
                    onTriggered: callctl.setInput(modelData.node)
                }
            }
        }
        ThMenuBase {
            title: qsTr("Speaker")
            icon.name: "audio-volume-high-symbolic"
            CheckMenuItem {
                text: qsTr("System default")
                isChecked: () => root.mOutputName.length === 0
                onTriggered: callctl.setOutput("")
            }
            Repeater {
                model: root.mOutputs
                delegate: CheckMenuItem {
                    required property var modelData
                    text: modelData.label
                    isChecked: () => root.mOutputName === modelData.node
                    onTriggered: callctl.setOutput(modelData.node)
                }
            }
        }
        ThMenuBase {
            title: qsTr("Camera")
            icon.name: "camera-video-symbolic"
            CheckMenuItem {
                text: qsTr("Default (first camera)")
                isChecked: () => root.mCameraName.length === 0
                onTriggered: callctl.setCamera("")
            }
            Repeater {
                model: root.mCameras
                delegate: CheckMenuItem {
                    required property var modelData
                    text: modelData.label
                    isChecked: () => root.mCameraName === modelData.node
                    onTriggered: callctl.setCamera(modelData.node)
                }
            }
        }
        // (Microphone-processing toggles moved to Settings → Audio — the gear
        // menu was "too confusing" per live friends feedback; it now holds only
        // quick device switches, share actions, and the share-quality submenu.)
        Controls.MenuSeparator {}
        MenuSectionLabel { app: root; text: qsTr("Share audio") }
        // #1 Music — SHARE A PICKED AUDIO OUTPUT (the primary UX): capture a
        // PipeWire source (a speaker/app .monitor, or an input) you select. The
        // choice is remembered across sessions (check mark), and "Start sharing
        // saved source" reuses it. File/URL stay below for ad-hoc playback.
        ThMenuBase {
            title: qsTr("Share audio output")
            icon.name: "folder-music-symbolic"
            Controls.MenuItem {
                text: qsTr("Start sharing saved source")
                enabled: root.mInCall && root.mMusicSourceName.length > 0
                onTriggered: callctl.startMusicSource("")
            }
            Controls.MenuSeparator {}
            Repeater {
                model: root.mAudioSources
                delegate: CheckMenuItem {
                    required property var modelData
                    text: modelData.label
                    isChecked: () => root.mMusicSourceName === modelData.node
                    // Selecting persists the choice; the share itself starts only
                    // when in a call (startMusicSource no-ops otherwise), so a
                    // source can be picked ahead of time — same as Settings.
                    onTriggered: callctl.startMusicSource(modelData.node)
                }
            }
        }
        Controls.MenuItem {
            text: qsTr("Play music from file…")
            enabled: root.mInCall
            onTriggered: musicFileDialog.open()
        }
        Controls.MenuItem {
            text: qsTr("Play music from URL…")
            icon.name: "link-symbolic"
            enabled: root.mInCall
            onTriggered: { musicUrlField.text = ""; musicUrlDialog.open() }
        }
        Controls.MenuItem {
            // One verb for both forms (source share AND file/URL playback are the
            // same second audio track to peers).
            text: qsTr("Stop sharing audio")
            icon.name: "media-playback-stop-symbolic"
            enabled: root.mMusicPlaying
            onTriggered: callctl.stopMusic()
        }
        Controls.MenuSeparator {}
        MenuSectionLabel { app: root; text: qsTr("Quality") }
        ThMenuBase {
            id: sqMenu
            // Redesigned per live friends feedback ("the options are messy"):
            // three orthogonal choices — Resolution × Frame rate × Bandwidth —
            // instead of opaque named presets. kbps is DERIVED: a per-resolution
            // base scaled by the bandwidth tier, so every combination stays
            // sane without users thinking in megabits. Encoder stays advanced.
            title: qsTr("Screen-share quality")
            icon.name: "monitor-symbolic"
            // Base kbps per resolution box (upper bound; congestion control
            // still adapts downward), and the Good/Great/Best multipliers.
            // Data + helpers hoisted to root (shareResList/shareBwList — see
            // the comment there); these aliases keep the menu internals terse.
            readonly property var resList: root.shareResList
            readonly property var bwList: root.shareBwList
            // 12.2.3: the encoder words from this PC's real hardware encoder (probed on the first open)
            readonly property ShareEncoderText enc: ShareEncoderText { hw: callctl.shareHwEncoder }
            onAboutToShow: callctl.probeShareHwEncoder()
            function _curRes() { return root.shareCurRes() }
            function _curTier() { return root.shareCurTier() }
            MenuSectionLabel { app: root; text: qsTr("Resolution") }
            Repeater {
                model: sqMenu.resList
                delegate: CheckMenuItem {
                    required property var modelData
                    text: modelData.label
                    isChecked: () => root._sqW() === modelData.w && root._sqH() === modelData.h
                    onTriggered: callctl.applyShareQuality(
                        modelData.w, modelData.h, root._sqFps(),
                        Math.round(modelData.base * sqMenu.bwList[sqMenu._curTier()].f))
                }
            }
            Controls.MenuSeparator {}
            MenuSectionLabel { app: root; text: qsTr("Frame rate") }
            Repeater {
                model: [5, 15, 30, 60]
                delegate: CheckMenuItem {
                    required property var modelData
                    text: modelData + " fps"
                    isChecked: () => root._sqFps() === modelData
                    onTriggered: callctl.applyShareQuality(root._sqW(), root._sqH(), modelData, root._sqKbps())
                }
            }
            Controls.MenuSeparator {}
            MenuSectionLabel { app: root; text: qsTr("Bandwidth") }
            Repeater {
                model: sqMenu.bwList
                delegate: CheckMenuItem {
                    required property var modelData
                    required property int index
                    text: modelData.label + "  (~" + (Math.round(sqMenu._curRes().base * modelData.f / 100) / 10) + " Mbps)"
                    isChecked: () => sqMenu._curTier() === index
                    onTriggered: callctl.applyShareQuality(
                        root._sqW(), root._sqH(), root._sqFps(),
                        Math.round(sqMenu._curRes().base * modelData.f))
                }
            }
            Controls.MenuSeparator {}
            MenuSectionLabel { app: root; text: qsTr("Encoder (advanced)") }
            // 12.2.3 (honest encoder text): the rows name the encoder this PC really has (ShareEncoderText.qml); without
            // a hardware encoder a note says so and the rows are the two VP9 ways
            Item {
                // a Label's implicit size is read-only: the wrapper's zero implicitWidth lets the note wrap to the
                // menu's width instead of widening the menu to one long line
                objectName: "shareEncoderNote"
                visible: sqMenu.enc.menuNote.length > 0
                implicitWidth: 0
                implicitHeight: visible ? encNote.implicitHeight : 0
                width: sqMenu.availableWidth
                height: implicitHeight
                Controls.Label {
                    id: encNote
                    width: parent.width
                    textFormat: Text.PlainText
                    text: sqMenu.enc.menuNote
                    wrapMode: Text.WordWrap
                    leftPadding: Kirigami.Units.largeSpacing
                    rightPadding: Kirigami.Units.largeSpacing
                    bottomPadding: Kirigami.Units.smallSpacing
                    color: Th.menuSectionFg
                    font: sqMenu.font   // the rows' own size, not a heading's
                }
            }
            Repeater {
                // fixed slots (ShareEncoderText.menuSlots): a changing model would put the rows at the menu's top
                model: sqMenu.enc.menuSlots
                delegate: CheckMenuItem {
                    required property var modelData
                    readonly property var row: sqMenu.enc.menuRow(modelData)
                    visible: row !== null
                    height: visible ? implicitHeight : 0
                    text: row ? row.label : ""
                    isChecked: () => row !== null && sqMenu.enc.rowTag(root._sqEnc()) === modelData
                    onTriggered: if (row) callctl.applyShareEncoder(row.code)
                }
            }
            Controls.MenuSeparator { visible: sqMenu.enc.effortApplies; height: visible ? implicitHeight : 0 }
            // 12.2.2: how hard the GPU encoder works (NVENC; VP9 on the CPU ignores it); 12.2.3: shown only with NVENC
            MenuSectionLabel { app: root; text: "GPU encoder effort"; visible: sqMenu.enc.effortApplies; height: visible ? implicitHeight : 0 }
            Repeater {
                model: [
                    { label: qsTr("Quality · two passes (default)"), tag: "quality" },
                    { label: qsTr("Light on games · one pass"),      tag: "light" }
                ]
                delegate: CheckMenuItem {
                    required property var modelData
                    visible: sqMenu.enc.effortApplies
                    height: visible ? implicitHeight : 0
                    text: modelData.label
                    isChecked: () => callctl.shareEffort === modelData.tag
                    onTriggered: callctl.applyShareEffort(modelData.tag)
                }
            }
            Controls.MenuItem {
                // 12.1.11 (flatpak-nvidia): the GPU choice above can't reach NVENC in this Flatpak; the why + fix
                // are in Settings -> Calls (callctl.gpuSetupHint)
                readonly property string hint: callctl.gpuSetupHint()
                visible: hint.length > 0
                height: visible ? implicitHeight : 0
                text: "Fix NVIDIA GPU access…"
                icon.name: "dialog-warning-symbolic"
                onTriggered: { settingsWindow.openAt("calls") }
            }
        }
        Controls.MenuItem {
            // Camera quality / simulcast / incoming-video moved to the
            // settings pane (friends feedback: dropdown too confusing).
            text: qsTr("All call && quality settings…")
            icon.name: "settings-configure-symbolic"
            onTriggered: { settingsWindow.openAt("calls") }
        }
        Controls.MenuSeparator {}
        // 10.1 (TH-CONV-19): Soundboard (composer button) and Memories (header button) no
        // longer repeat here — the menu is what its tooltip says, plus Watch party.
        MenuSectionLabel { app: root; text: qsTr("Call features") }
        Controls.MenuItem {
            text: qsTr("Media Party")
            icon.name: "video-television-symbolic"
            enabled: room.roomId.length > 0
            // Auto-join on open so queue/play work immediately (queuing needs an active
            // party — room_id is only set by joinParty); the window's button becomes "Leave".
            // Guard on mWatchInParty: joinParty is DESTRUCTIVE (resets the sync state), so
            // re-opening while already watching must NOT re-join (would blank the player).
            onTriggered: {
                if (!watchCtl.inParty) watchCtl.joinParty(room.roomId)
                if (watchPartyWindow.openOrRaise) watchPartyWindow.openOrRaise(); else watchPartyWindow.show()
            }
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: qsTr("Refresh this room")
            icon.name: "view-refresh-symbolic"
            onTriggered: room.refresh()
        }
    }

    // --tinhat-bubble (+ TINHAT_GUI_OPENROOM): pop out a floating chat for the open room
    // once it is up, so the shared ConversationView can be screenshotted and checked for
    // QML errors in its host.
    Timer {
        interval: 6000
        running: Qt.application.arguments.indexOf("--tinhat-bubble") >= 0 && room.roomId.length > 0
        onTriggered: {
            if (floatingCtl.isOpen(room.roomId)) floatingChats.focusBubble(room.roomId)
            else if (!floatingCtl.openBubble(room.roomId))
                root.showPassiveNotification(LinkGate.plain("You can have " + floatingCtl.maxBubbles + " popped-out chats at once — close one first"), "short")
        }
    }

    // --tinhat-maximize: flip "fill the app with the call" once the call panel
    // is up (works with TINHAT_GUI_FAKECALL too) — the portrait-layout gate needs
    // the maximized grid, and the toggle button has no stable position to click.
    Timer {
        interval: 1500
        running: Qt.application.arguments.indexOf("--tinhat-maximize") >= 0 && root.callShown
        onTriggered: root.callMaximized = true
    }
    // --tinhat-hidechip: 0.8.7 gate — hide the 3rd fake tile the USER way
    // (exercises the memory write), then pop the chip's menu for the shot.
    Timer {
        interval: 2200
        running: Qt.application.arguments.indexOf("--tinhat-hidechip") >= 0 && root.callShown
        onTriggered: if (root.callTiles.length > 2) root.hideTileRemember(root.callTiles[2])
    }
    Timer {
        interval: 3400
        running: Qt.application.arguments.indexOf("--tinhat-hidechip") >= 0 && root.callShown
        onTriggered: callIsland.hiddenMenu.popup(callIsland.hiddenChip, 0, callIsland.hiddenChip.height + 4)
    }
    // --tinhat-automusic=<node> (+ TINHAT_GUI_AUTOJOIN): start the audio share from
    // that PipeWire node 6 s into the call. 0.8.21 gate: the peer's log
    // must file the track as "screenshare" (it used to land under "music").
    Timer {
        interval: 6000
        // Qt.application.arguments is a QML list, not a JS Array (no .some) — scan it.
        readonly property string node: {
            var args = Qt.application.arguments
            for (var i = 0; i < args.length; i++)
                if (String(args[i]).indexOf("--tinhat-automusic=") === 0) return String(args[i]).substring("--tinhat-automusic=".length)
            return ""
        }
        running: root.mInCall && node.length > 0
        onTriggered: {
            console.log("[automusic] starting audio share from", node)
            callctl.startMusicSource(node)
        }
    }
    // --tinhat-tilesync (+ TINHAT_GUI_FAKECALL): drive the grid model through join /
    // mute / reorder / leave and assert that delegates survive (0.8.28).
    Timer {
        id: tileSyncProbeTimer
        property int step: 0
        property var s: ({})
        property var fails: []
        property var work: ({})
        interval: 400; repeat: true
        running: root.tileSyncProbe && root.callShown
        function snap() { return { c: root._tileCreated, d: root._tileDestroyed } }
        function ids() { var o = []; for (var i = 0; i < callIsland.tileRepeater.count; i++) { var it = callIsland.tileRepeater.itemAt(i); o.push(it ? it.objectName : "?") } return o.join(",") }
        function check(label, ok, detail) {
            console.log("[tilesync] " + (ok ? "PASS" : "FAIL") + " " + label + (detail ? " (" + detail + ")" : ""))
            if (!ok) fails.push(label)
        }
        onTriggered: {
            var w = work, st = s
            switch (step) {
            case 0:
                if (root._tileCreated < 2) return // wait for the fake grid
                w.base = root.fakeTiles.slice()
                st.s0 = snap()
                check("baseline delegates", callIsland.tileRepeater.count === w.base.length, callIsland.tileRepeater.count + " vs " + w.base.length)
                w.joined = w.base.concat([{ id: "avatar_@newcomer:example.com:ABC", participant: "@newcomer:example.com:ABC", kind: "avatar", name: "Newcomer" }])
                root.fakeTiles = w.joined
                break
            case 1:
                st.s1 = snap()
                check("join creates 1, destroys 0", st.s1.c - st.s0.c === 1 && st.s1.d === st.s0.d, (st.s1.c - st.s0.c) + " created, " + (st.s1.d - st.s0.d) + " destroyed")
                w.muted = w.joined.map(function(t, i) { var c = JSON.parse(JSON.stringify(t)); if (i === 1) c.muted = true; return c })
                root.fakeTiles = w.muted
                break
            case 2:
                st.s2 = snap()
                var it1 = callIsland.tileRepeater.itemAt(1)
                check("mute updates in place", st.s2.c === st.s1.c && st.s2.d === st.s1.d && !!it1 && it1.modelData.muted === true,
                      (st.s2.c - st.s1.c) + " created, " + (st.s2.d - st.s1.d) + " destroyed, muted=" + (it1 ? it1.modelData.muted : "?"))
                w.re = w.muted.slice(); w.last = w.re.pop(); w.re.unshift(w.last)
                root.fakeTiles = w.re
                break
            case 3:
                st.s3 = snap()
                var it0 = callIsland.tileRepeater.itemAt(0)
                check("reorder moves, no rebuild", st.s3.c === st.s2.c && st.s3.d === st.s2.d && !!it0 && it0.objectName === w.last.id, ids())
                w.left = w.re.slice(); w.left.splice(2, 1)
                root.fakeTiles = w.left
                break
            case 4:
                st.s4 = snap()
                check("leave destroys exactly 1", st.s4.c === st.s3.c && st.s4.d - st.s3.d === 1 && callIsland.tileRepeater.count === w.left.length,
                      (st.s4.d - st.s3.d) + " destroyed, count " + callIsland.tileRepeater.count)
                // self-view rebuild: the row must be re-created (one destroy + one create)
                w.hadSelf = false
                for (var i = 0; i < w.left.length; i++) if (w.left[i].id === "vid_selfview") w.hadSelf = true
                root._rebuildSelfviewRow()
                break
            case 5:
                st.s5 = snap()
                check("self-view rebuild re-creates one tile", !w.hadSelf || (st.s5.c - st.s4.c === 1 && st.s5.d - st.s4.d === 1 && callIsland.tileRepeater.count === w.left.length),
                      (st.s5.c - st.s4.c) + " created, " + (st.s5.d - st.s4.d) + " destroyed, count " + callIsland.tileRepeater.count)
                console.log("[tilesync] VERDICT: " + (fails.length === 0 ? "PASS" : "FAIL " + fails.join("; ")))
                running = false
                Qt.quit()
                return
            }
            step++
        }
    }
    // --tinhat-pipshot (+ TINHAT_GUI_FAKECALL): pop out the first fake tile so the
    // pop-out's control strip can be screenshotted (no track behind it — black video).
    Timer {
        interval: 3500
        running: Qt.application.arguments.indexOf("--tinhat-pipshot") >= 0 && root.callShown
        onTriggered: {
            for (var i = 0; i < root.callTiles.length; ++i) {
                var t = root.callTiles[i]
                if (t.id !== "vid_selfview") {
                    root.openPip(t.id, t.participant, t.name || "", t.screenshare === true)
                    // --tinhat-pipmenu: also pop the quality menu for the screenshot
                    if (Qt.application.arguments.indexOf("--tinhat-pipmenu") >= 0 && root._pips[t.id])
                        pipMenuTimer.target = root._pips[t.id]
                    break
                }
            }
        }
    }
    Timer {
        id: pipMenuTimer
        property var target: null
        interval: 1500
        running: target !== null
        onTriggered: { if (target) target.openQualityMenu(); target = null }
    }
    // --tinhat-streampop (+ TINHAT_GUI_FAKECALL or a real call): open the stream
    // popover 4 s after the call panel is up (screenshot).
    Timer {
        interval: 4000
        running: Qt.application.arguments.indexOf("--tinhat-streampop") >= 0 && root.callShown
        onTriggered: streamPopover.open()
    }
    // Lab builds only (with --tinhat-streampop): the measurement rigs' screen-share autostart presses "Start sharing"
    // once the popover is up. The switch is read in Rust under the lab cfg (ambience_ctl.rs lab_autoshare; a release
    // build always says no), never here: QML can't be compiled out.
    Timer {
        interval: 8000
        running: root.callShown && core.c_ambience.labAutoshare()
        onTriggered: streamPopover.startShare()
    }
    // --tinhat-tunein (+ TINHAT_GUI_AUTOJOIN): tune in to the first recording-only
    // share that appears (the recording-only receiver gate: hidden+muted -> tuned in).
    Timer {
        interval: 1500
        repeat: true
        running: Qt.application.arguments.indexOf("--tinhat-tunein") >= 0 && root.mInCall
        onTriggered: {
            if (root.recOnlyHiddenIds.length > 0) {
                console.log("[tunein] tuning in to", root.recOnlyHiddenIds[0])
                callctl.setTileTunedIn(root.recOnlyHiddenIds[0], true)
                running = false
            }
        }
    }
    // --tinhat-gamechat=<secs>: 6 s after joining, switch game chat ON; <secs> later
    // switch it OFF (the game-chat two-client gate reads the mute/unmute log lines).
    Timer {
        id: gcHookOn
        interval: 6000
        running: root.mInCall && root._hookArg("--tinhat-gamechat") !== null
        onTriggered: { console.log("[gamechat-hook] ON"); callctl.applyGameChat(true); gcHookOff.start() }
    }
    Timer {
        id: gcHookOff
        interval: Math.max(3000, parseInt(root._hookArg("--tinhat-gamechat") || "20") * 1000)
        onTriggered: { console.log("[gamechat-hook] OFF"); callctl.applyGameChat(false) }
    }
    // 9.4 --tinhat-pullaside=<secs>: 8 s after joining, pull the first other participant
    // aside; <secs> later leave the corner (the three-client corner gate reads the logs).
    Timer {
        id: pullHookOn
        interval: 2000
        repeat: true
        property int tries: 0
        running: root.mInCall && root._hookArg("--tinhat-pullaside") !== null
        onTriggered: {
            // From 8 s on, as soon as another participant is actually here (a peer's
            // client can take a dozen seconds to join); give up after 60 s.
            tries++
            if (tries < 4) return
            var t = root._firstOtherParticipant()
            if (t.length === 0) { if (tries > 30) { console.log("[corner-hook] PULL: nobody to pull"); stop() } return }
            console.log("[corner-hook] PULL " + t)
            console.log("[corner-hook] pull result='" + callctl.pullAside(t) + "'")
            stop()
            pullHookOff.start()
        }
    }
    Timer {
        id: pullHookOff
        interval: Math.max(3000, parseInt(root._hookArg("--tinhat-pullaside") || "20") * 1000)
        onTriggered: { console.log("[corner-hook] LEAVE"); callctl.leaveCorner() }
    }
    // 9.4 --tinhat-joincorner=<secs>: <secs> after joining, join the corner of the first
    // participant who is aside (a third client proving Join + the outsider policy).
    Timer {
        id: joinHook
        interval: 2000
        repeat: true
        property int tries: 0
        readonly property int after: Math.max(2, parseInt(root._hookArg("--tinhat-joincorner") || "14"))
        running: root.mInCall && root._hookArg("--tinhat-joincorner") !== null
        onTriggered: {
            // From <secs> on, as soon as a corner exists; give up after 60 s.
            tries++
            if (tries * 2 < after) return
            var cs = root.mCorner.corners, t = ""
            for (var id in cs) { for (var i = 0; i < cs[id].length; i++) if (root.tileMxid(cs[id][i]) !== login.userId) { t = cs[id][i]; break } if (t.length > 0) break }
            if (t.length === 0) { if (tries > 30) { console.log("[corner-hook] JOIN: no corner to join"); stop() } return }
            console.log("[corner-hook] JOIN " + t)
            console.log("[corner-hook] join result='" + callctl.joinCorner(t) + "'")
            stop()
        }
    }
    // --tinhat-listen: 25 s after joining, explicitly Listen to the first visible share;
    // 15 s later stop (the listen gate reads the streamer's watched/mute log lines).
    Timer {
        id: listenHookOn
        interval: 25000
        running: root.mInCall && root._hookArg("--tinhat-listen") !== null
        onTriggered: {
            var vis = root.visibleShareIds
            console.log("[listen-hook] visible shares:", JSON.stringify(vis), "watched:", JSON.stringify(root.watchedShareIds))
            if (vis.length > 0) { root.setListening(vis[0], true); listenHookOff.start() }
        }
    }
    Timer {
        id: listenHookOff
        interval: 15000
        onTriggered: { console.log("[listen-hook] stop listening; watched:", JSON.stringify(root.watchedShareIds)); root.listenTiles = [] }
    }
    // --tinhat-stripdump: log the side panel's call strips every second (the call-strip gate).
    Timer {
        interval: 1000; repeat: true
        running: root.mLoggedIn && root.roomShown && root._hookArg("--tinhat-stripdump") !== null
        property int _n: 0
        onTriggered: {
            _n += 1
            if (_n % 5 === 1) {
                var navCall = [], loginCall = []
                for (var a = 0; a < root.mNavRooms.length; a++) if (root.mNavRooms[a] && root.mNavRooms[a].call === true) navCall.push(root.mNavRooms[a].id)
                for (var b = 0; b < root.mRooms.length; b++) if (root.mRooms[b] && root.mRooms[b].call === true) loginCall.push(root.mRooms[b].id)
                console.log("[strip-diag] navRooms=" + root.mNavRooms.length + " navCall=" + JSON.stringify(navCall) + " loginRooms=" + root.mRooms.length + " loginCall=" + JSON.stringify(loginCall) + " navMode=" + root.navMode)
            }
            for (var i = 0; i < root.mNavRooms.length; i++) {
                var r = root.mNavRooms[i]
                if (!r || r.call !== true) continue
                var live = (root.mInCall && r.id === root.mCallRoomId) ? root.liveCallParts : (r.participants || [])
                console.log("[strip]", r.id, "parts=" + live.map(function(p) { return p.mxid }).join(","))
            }
        }
    }
    // --tinhat-gamechatdemo (+ TINHAT_GUI_FAKECALL): show the game-chat state for a screenshot.
    Timer {
        interval: 2500
        running: root.fakeCall && root._hookArg("--tinhat-gamechatdemo") !== null
        onTriggered: {
            root.mGameChat = true
            root.mGameChatPeers = { me: true, peers: ["@morgan:example.com"], muted: ["@morgan:example.com"] }
        }
    }
    // 9.4 --tinhat-cornerdemo (+ TINHAT_GUI_FAKECALL): show the aside state for a screenshot.
    Timer {
        interval: 2500
        running: root.fakeCall && root._hookArg("--tinhat-cornerdemo") !== null
        onTriggered: {
            root.mCorner = { mine: "demo", active: true, members: ["@morgan:example.com"],
                             corners: { demo: ["@morgan:example.com", login.userId + ":ME"] } }
        }
    }
    // --tinhat-paddrive=FILE (+ QML_XHR_ALLOW_FILE_READ=1; lab gates only — the Pad phase-3 gate): a gate drives the
    // REAL Pad window. FILE gets one JSON step per line: {"do": "open"[, room, device]} = the room-list bar's / banner's
    // Pad button, anything else = PadWindow.drive() (what that control's click runs). Each step and every answer is
    // logged "[paddrive] …" with this process's clock (t=ms), so the gate can time tap → ack and tap → heard.
    Timer {
        id: padDrive
        interval: 120
        repeat: true
        running: root.mLoggedIn && root._hookArg("--tinhat-paddrive") !== null
        property int done: 0
        property bool reading: false
        onTriggered: {
            if (padDrive.reading) return
            padDrive.reading = true
            var x = new XMLHttpRequest()
            x.onreadystatechange = function () {
                if (x.readyState !== XMLHttpRequest.DONE) return
                padDrive.reading = false
                var lines = String(x.responseText || "").split("\n")
                // only whole lines (the last piece may still be being written)
                for (var i = padDrive.done; i < lines.length - 1; i++) {
                    padDrive.done = i + 1
                    if (lines[i].trim().length === 0) continue
                    var step = null
                    try { step = JSON.parse(lines[i]) } catch (e) { console.log("[paddrive] #" + i + " not JSON") }
                    if (step) root._padDriveStep(i, step)
                }
            }
            x.open("GET", "file://" + String(root._hookArg("--tinhat-paddrive")))
            x.send()
        }
    }
    // lab gates: the message box takes the keyboard / the call bar's More button's rect (paddrive focus-composer, find-more)
    function _labWalk(pred) {
        var hit = null
        var walk = function (it, depth) {
            if (!it || hit || depth > 80) return
            if (it.visible && it.width > 0 && pred(it)) { hit = it; return }
            var kids = it.children || []
            for (var i = 0; i < kids.length && !hit; i++) walk(kids[i], depth + 1)
        }
        walk(root.contentItem, 0)
        return hit
    }
    function _labFocusComposer() {
        var t = root._labWalk(function (it) { return it.cursorPosition !== undefined && it.placeholderText !== undefined && String(it.Accessible.name).indexOf("essage") >= 0 })
        if (!t) return "not found"
        t.forceActiveFocus()
        return String(root.activeFocusItem).slice(0, 80)
    }
    function _labFindMore() {
        var b = root._labWalk(function (it) { return it.objectName === "callBarMore" })
        if (!b) return "not found"
        var p = b.mapToItem(null, 0, 0)
        return { x: Math.round(p.x), y: Math.round(p.y), w: Math.round(b.width), h: Math.round(b.height), winX: root.x, winY: root.y }
    }
    // 12.1.17 room-link gate (paddrive room-state / find-text, lab builds only): the room page as shown
    function _labRoomState() {
        var titles = [], pane = null
        var walk = function (it, depth) {
            if (!it || depth > 80 || !it.visible) return
            if (it.shownTitle !== undefined && it.shownExplanation !== undefined && it.width > 0)
                titles.push({ title: String(it.shownTitle), explanation: String(it.shownExplanation), loading: it.loading === true })
            if (!pane && it.openRoot !== undefined && typeof it.openThread === "function") pane = it
            var kids = it.children || []
            for (var i = 0; i < kids.length; i++) walk(kids[i], depth + 1)
        }
        walk(root.contentItem, 0)
        return { shown: root.roomShown === true, room: String(room.roomId || ""), busy: room.busy === true, status: String(room.status || ""),
                 empty: titles, lastRoom: String(settings.uiPref("last-room") || ""), listed: String(login.roomsJson || "").indexOf("\"" + String(room.roomId || "") + "\"") >= 0,
                 threads: !!(root.roomInfoPanel && root.roomInfoPanel.threadsShown), threadRoot: pane ? String(pane.openRoot || "") : "",
                 winX: root.x, winY: root.y }
    }
    // where `text` (a link's words) sits inside a message's text on screen: the middle of it, window coordinates
    function _labFindLink(text) {
        var hit = root._labWalk(function (it) {
            return typeof it.positionToRectangle === "function" && typeof it.getText === "function" && it.height > 0
                && String(it.getText(0, it.length)).indexOf(text) >= 0
        })
        if (!hit) return "not found"
        var at = String(hit.getText(0, hit.length)).indexOf(text) + Math.floor(text.length / 2)
        var rc = hit.positionToRectangle(at)
        var p = hit.mapToItem(null, rc.x, rc.y + rc.height / 2)
        return { x: Math.round(p.x), y: Math.round(p.y), w: 0, h: 0, winX: root.x, winY: root.y }
    }
    // the popups' layer first (a dialog sits there, on top of the window's content), then the content
    function _labWalkAll(pred) {
        var hit = null
        var walk = function (it, depth) {
            if (!it || hit || depth > 80) return
            if (it.visible && it.width > 0 && pred(it)) { hit = it; return }
            var kids = it.children || []
            for (var i = 0; i < kids.length && !hit; i++) walk(kids[i], depth + 1)
        }
        walk(root.overlay, 0)
        return hit || root._labWalk(pred)
    }
    function _labFindText(text) {
        var b = root._labWalkAll(function (it) { return it.text !== undefined && String(it.text) === text && typeof it.clicked === "function" && it.height > 0 })
        if (!b) return qsTr("not found")
        var p = b.mapToItem(null, 0, 0)
        return { x: Math.round(p.x), y: Math.round(p.y), w: Math.round(b.width), h: Math.round(b.height), winX: root.x, winY: root.y, enabled: b.enabled === true }
    }
    // the first visible ActionButton (it has the hold signal) drawing `action`: its rect in window coordinates (paddrive find-action)
    function _findActionButton(action) {
        var hit = null
        var walk = function (it, depth) {
            if (!it || hit || depth > 80) return
            if (typeof it.hold === "function" && it.item && it.item.a === action && it.visible && it.width > 0) {
                var p = it.mapToItem(null, 0, 0)
                hit = { x: Math.round(p.x), y: Math.round(p.y), w: Math.round(it.width), h: Math.round(it.height), winX: root.x, winY: root.y,
                        dimmed: it.dimmed === true, holdable: it.holdable === true }
                return
            }
            var kids = it.children || []
            for (var i = 0; i < kids.length && !hit; i++) walk(kids[i], depth + 1)
        }
        walk(root.contentItem, 0)
        return hit || "not found"
    }
    function _padDriveStep(n, s) {
        var r
        if (s.do === "open") {
            var order = (root.mPadTargets && root.mPadTargets.order) ? root.mPadTargets.order : []
            var room = s.room ? String(s.room) : (order.length > 0 ? String(order[0]) : "")
            var l = root.padTargetsIn(room), t = null
            for (var i = 0; i < l.length; i++) if (!s.device || l[i].device === String(s.device)) { t = l[i]; break }
            if (!t) r = "no target"
            else { root.openPad(room, t); r = t.ready ? "opened " + t.device : "greyed (" + t.why + "): " + t.device + " not opened — its line shown" }
        } else if (s.do === "targets") r = root.mPadTargets
        // the receiver's side: the Settings switches and the chip's ×, by the same calls as their handlers
        else if (s.do === "pad-allow") { padCtl.applyPadOn(s.on === true); r = "pad " + (s.on === true ? "on" : "off") }
        else if (s.do === "ptt") { callctl.applyPushToTalk(s.on === true); r = "ptt " + (s.on === true ? "on" : "off") }
        else if (s.do === "chip-x") { padCtl.refuseDevice(String(s.device || "")); r = "refused " + String(s.device || "") }
        else if (s.do === "rx") {
            var v = {}
            if (s.user) for (var k = 0, cs = ["mic", "screenshare", "music"]; k < cs.length; k++)
                v[cs[k]] = { level: parseFloat(audioPrefsCtl.volumeFor(String(s.user), cs[k])), muted: audioPrefsCtl.mutedFor(String(s.user), cs[k]) }
            r = { verified: login.verified, inCall: root.mInCall, room: root.mCallRoomId, micMuted: callctl.micMuted, ptt: callctl.pushToTalk,
                  serverMuted: callctl.serverMuted, deaf: callctl.deafened, brb: !!afkCtl && afkCtl.localAfk === true,
                  playing: soundboardPanel ? String(soundboardPanel.playingUrl || "") : "", chips: root.mPadChips, padOn: padCtl.padOn, vol: v,
                  watching: callctl.watching === true, noCapture: callctl.noCapture === true, recent: (root.mSbRecent || []).map(function (x) { return String(x.url || "") }),
                  levels: String(callctl.audioLevels || "[]"), // round 11: the decoded per-track playback levels (lab gate: the watcher hears)
                  tiles: String(callctl.videoTiles || "[]") } // PAD-PHONE Step A: the call tiles as drawn (lab gate: one tile per person)
        }
        // Pad QOL (2026-10-31): the Media Party and Watch by the same calls as their buttons (lab gates only)
        else if (s.do === "party-join") { watchCtl.joinParty(String(s.room || root.mCallRoomId)); r = "joined" }
        else if (s.do === "party-enqueue") { watchCtl.enqueue(String(s.url), String(s.title || "")); r = "queued" }
        else if (s.do === "party-play-url") { watchCtl.playUrl(String(s.url)); r = "playing" }
        else if (s.do === "party-leave") { watchCtl.leaveParty(); r = "left" }
        else if (s.do === "party") {
            var pq = {}, pp = {}
            try { pq = JSON.parse(String(watchCtl.partyJson || "{}")) } catch (e1) {}
            try { pp = JSON.parse(String(watchCtl.playbackJson || "{}")) } catch (e2) {}
            r = { inParty: watchCtl.inParty === true, room: String(watchCtl.roomId), queue: (pq.queue || []).length, url: String(pp.url || ""), playing: pp.playing === true || pp.playing === "true", pos: Number(pp.positionSecs || 0) }
        }
        else if (s.do === "watch") { callctl.watchCall(String(s.room || "")); r = "watching " + String(s.room || "") }
        else if (s.do === "watch-talk") { callctl.watchTalk(s.on === true); r = "talk " + (s.on === true) }
        else if (s.do === "watch-hear") { callctl.watchHear(s.on === true); r = "hear " + (s.on === true) }
        else if (s.do === "leave-call") { callctl.leaveCall(); r = "left" }
        // assembly-042 (the watch bar resets on every way out; lab gates only): the presses a normal call makes
        else if (s.do === "join-pressed") { callctl.joinCallPressed(String(s.room || "")); r = "join " + String(s.room || "") }
        else if (s.do === "switch") { callctl.switchCall(String(s.room || "")); r = "switch " + String(s.room || "") }
        else if (s.do === "share") { callctl.shareScreen(); r = "share" }
        else if (s.do === "share-stop") { callctl.stopScreen(); r = "share-stop" }
        else if (s.do === "camera") { callctl.toggleCamera(); r = "camera" }
        else if (s.do === "sound") { soundboardCtl.playSound(String(s.room || root.mCallRoomId), String(s.url || "")); r = "sound" }
        else if (s.do === "status") { r = { status: String(callctl.status), error: String(callctl.lastError || ""), sharing: callctl.sharing === true, camera: callctl.cameraOn === true, watching: callctl.watching === true, noCapture: callctl.noCapture === true, inCall: root.mInCall, room: root.mCallRoomId, hangingUp: callctl.hangingUp === true, reconnecting: callctl.reconnecting === true, connecting: callctl.connecting === true, callFailed: callctl.callFailed === true } }
        // review round 4 UI-1 (the assembly's real-input PTT gate; lab gates only): a stored button row (null = the
        // default), where an action's button is on screen (window coordinates + the window's), push to talk's state
        else if ((s.do === "row" || s.do === "find-action" || s.do === "ptt-state" || s.do === "focus-base" || s.do === "focus-composer" || s.do === "find-more" || s.do === "ptt-key-override" || s.do === "focus-now"
                  || s.do === "brb" || s.do === "ptt-hold" || s.do === "cards" || s.do === "decline" || s.do === "pin" || s.do === "pin-state"
                  || s.do === "open-room" || s.do === "open-thread" || s.do === "jump-event" || s.do === "room-state" || s.do === "find-text" || s.do === "find-link"
                  || s.do === "force-drop") && !login.labDriveHooks()) { r = "refused" }
        else if ((s.do === "mic-late-hold" || s.do === "mic-agc") && !login.labDriveHooks()) { r = "refused" }   // R2 (12.1.17): lab builds only
        // fix1216 round 2 (lab builds only): pin a participant's tile (as its pin button does), the pin's state, and a
        // recoverable terminal drop through the call's own drop path (callctl.labForceDrop: its own env fence too)
        else if (s.do === "pin") {
            var pt = null, pts = []
            try { pts = JSON.parse(String(callctl.videoTiles || "[]")) } catch (e3) {}
            for (var pi = 0; pi < pts.length; pi++) if (core.isParticipantOf(String(pts[pi].participant || ""), String(s.participant || "")) && String(pts[pi].kind || "video") === String(s.kind || "video")) { pt = pts[pi]; break }
            if (pt) { root.pinnedTile = String(pt.id); r = { pinned: String(pt.id) } } else r = "no tile"
        }
        else if (s.do === "pin-state") {
            var ps = [], pin = String(root.pinnedTile || ""), who = ""
            try { ps = JSON.parse(String(callctl.videoTiles || "[]")) } catch (e4) {}
            for (var pj = 0; pj < ps.length; pj++) if (String(ps[pj].id) === pin) who = String(ps[pj].participant || "") + "|" + String(ps[pj].kind || "video")
            r = { pinned: pin, tile: who, inCall: root.mInCall, reconnecting: callctl.reconnecting === true, failed: callctl.callFailed === true, status: String(callctl.status) }
        }
        else if (s.do === "force-drop") { r = callctl.labForceDrop() ? "dropping" : "refused (no drop hook)" }
        // R2 (12.1.17, lab builds only): the next late mic task (a moderator's-unmute restore, an AGC rebuild) waits s.ms
        else if (s.do === "mic-late-hold") { r = callctl.labMicLateHold(Number(s.ms || 0)) ? "held " + Number(s.ms || 0) : "refused (no hold hook)" }
        else if (s.do === "mic-agc") { callctl.applyMicAgc(s.on === true); r = "agc " + (s.on === true) }   // the Settings toggle's call
        // 12.1.17 room-link gate (scripts/roomlink-gate.sh; lab builds only, refused above in a release): a room / a thread /
        // a message opened the way a clicked notification or a widget's message opens it ("open:<room>" / "thread:<room>\t<root>" in onToastAction), what
        // the room page shows, and where a visible control with exactly this text is (the gate clicks it with real input)
        else if (s.do === "open-room") { root.bringToFront(); root.openRoomId(String(s.room || "")); r = "open " + String(s.room || "") }
        else if (s.do === "open-thread") { root.bringToFront(); root.openThread(String(s.room || ""), String(s.root || "")); r = "thread " + String(s.room || "") + " " + String(s.root || "") }
        // (a message's link from the Mentions / Pinned / Polls widgets or the Memories viewer: jumpToEvent)
        else if (s.do === "jump-event") { root.bringToFront(); root.jumpToEvent(String(s.room || ""), String(s.event || "")); r = "jump " + String(s.room || "") + " " + String(s.event || "") }
        else if (s.do === "room-state") { r = root._labRoomState() }
        else if (s.do === "find-text") { r = root._labFindText(String(s.text || "")) }
        else if (s.do === "find-link") { r = root._labFindLink(String(s.text || "")) }
        // sun-l5 lab gates (lab builds only, refused above in a release): BRB, a push-to-talk hold (the key handler's call),
        // the incoming cards and their Decline, by the same calls as their buttons
        else if (s.do === "brb") { afkCtl.setAfk(s.on === true); r = "brb " + (s.on === true) }
        else if (s.do === "ptt-hold") { callctl.pttHold(s.down === true); r = "hold " + (s.down === true) }
        else if (s.do === "cards") { r = incomingToast.calls.map(function (c) { return { roomId: c.roomId, who: c.who, declinable: incomingToast.declinable(c.roomId), settled: incomingToast.settled } }) }
        else if (s.do === "decline") { incomingToast.decline(String(s.room || "")); r = "declined " + String(s.room || "") }
        else if (s.do === "row") { r = root.layoutStore.setRow(String(s.island || ""), String(s.row || ""), s.value === undefined ? null : s.value) || "ok" }
        else if (s.do === "find-action") { r = root._findActionButton(String(s.action || "")) }
        else if (s.do === "ptt-key-override") { actionsHost.labPttKeys = s.keys || []; r = "ptt keys " + JSON.stringify(s.keys || []) }
        else if (s.do === "focus-base") { pttBaseItem.forceActiveFocus(); r = String(root.activeFocusItem).slice(0, 80) }
        else if (s.do === "focus-composer") { r = root._labFocusComposer() }
        else if (s.do === "find-more") { r = root._labFindMore() }
        // 12.1.16 fix round (the real-key gate scripts/ptt-keys-gate.sh): what has the keyboard, its name, and whether a popup holds it
        else if (s.do === "focus-now") { var fi = root.activeFocusItem; r = { item: String(fi).slice(0, 60), name: fi ? String((fi.Accessible && fi.Accessible.name) || fi.text || "") : "", popup: root._pttPopupFocus() } }
        else if (s.do === "ptt-state") { r = { ptt: callctl.pushToTalk === true, speaking: callctl.pttSpeaking === true, micMuted: callctl.micMuted === true, inCall: root.mInCall, winX: root.x, winY: root.y, active: root.active === true, keysHere: root.keysHere === true, focus: String(root.activeFocusItem).slice(0, 80) } }
        else r = padWindow.drive(s)
        console.log("[paddrive] #" + n + " " + s.do + " -> " + (typeof r === "object" ? JSON.stringify(r) : String(r)) + " t=" + Date.now())
    }
    Connections {   // fix1216 round 2: the lab gate counts the call chimes (D02.3: a blip plays none)
        target: root._hookArg("--tinhat-paddrive") !== null ? callctl : null
        ignoreUnknownSignals: true
        function onPersonChime(kind) { console.log("[paddrive] chime " + kind + " t=" + Date.now()) }
    }
    Connections {
        target: root._hookArg("--tinhat-paddrive") !== null ? padCtl : null
        ignoreUnknownSignals: true
        function onAcked(seq, ok, why, op) { console.log("[paddrive] acked seq=" + seq + " ok=" + ok + " why=" + why + " op=" + op + " t=" + Date.now()) }
        function onFailed(seq, op) { console.log("[paddrive] failed seq=" + seq + " op=" + op + " t=" + Date.now()) }
        function onEnded(why) { console.log("[paddrive] ended why=" + why + " t=" + Date.now()) }
    }
    // --tinhat-paddemo=window|pending|notice|unreachable|replaced|connecting|volume|ptt|server|chooser|chip|entry (docs/PAD.md): Pad's states for the review
    // screenshots — sample data in the Pad mirrors (AppCore.padDemo holds the real mirror back); nothing is sent.
    Timer {
        interval: 4500
        running: root.mLoggedIn && root._hookArg("--tinhat-paddemo") !== null
        onTriggered: root._padDemo(String(root._hookArg("--tinhat-paddemo") || "window"))
    }
    function _padDemo(kind) {
        var room = root.room.roomId.length > 0 ? root.room.roomId : (root.mRooms.length > 0 ? root.mRooms[0].id : "!demo:lab.test")
        var pc = "DEMOPC", phone = "DEMOPHONE"
        var mi = function (f) { return "https://sounds.example.org/" + f }
        var names = {}; names[pc] = "Desktop PC"; names[phone] = "Phone"
        var rooms = {}; rooms[room] = [{ device: pc, name: "Desktop PC", ready: true, why: "", createdTs: Date.now() }]
        if (kind === "chooser") rooms[room].push({ device: "DEMOLAPTOP", name: "Work laptop", ready: true, why: "", createdTs: Date.now() - 60000 })
        core.padDemo = true
        core.mPadTargets = { rooms: rooms, order: Object.keys(rooms), names: names }
        if (kind === "chip") {
            core.mPadChips = [{ device: phone, name: "Phone" }]
            core.notifyAction("Phone is now a Pad for this call", 8000, "Settings", function () { root.openCallSettings() })
            return
        }
        if (kind === "entry") return
        var favs = [{ name: "Bruh", sourceUrl: mi("bruh.mp3"), emoji: "😐" }, { name: "MLG Airhorn", sourceUrl: mi("airhorn.mp3"), emoji: "📯" },
                    { name: "Sad trombone", sourceUrl: mi("sadtrombone.mp3"), emoji: "🎺" }, { name: "Vine boom", sourceUrl: mi("vine-boom.mp3"), emoji: "💥" },
                    { name: "Emotional damage", sourceUrl: mi("emotional-damage.mp3"), emoji: "😭" }, { name: "Drum roll", sourceUrl: mi("drumroll.mp3"), emoji: "🥁" }]
        core.mPersonalSounds = favs
        var ptt = kind === "ptt"
        var state = { v: 1, sid: "RGVtb1NpZDAwMDAw", rseq: 42, rt: Date.now(), re: 0, ok: true, why: "",
            ops: ["sound.play", "sound.stop", "mic", "deafen", "brb", "vol", "vol.reset", "leave"],
            call: { room: room, gen: "demo1", since: Date.now() - 1800000,
                me: { mic: ptt ? "ptt" : (kind === "server" ? "server" : "on"), deaf: false, brb: false, talk: false, sound: ptt ? null : { url: mi("airhorn.mp3") },
                      gate: ptt ? { allowed: false, hint: qsTr("The soundboard is off for your role in this call.") } : { allowed: true, hint: "" } },
                people: [{ u: "@morgan:lab.test", talk: true, micOff: false, away: false },
                         { u: "@riley:lab.test", talk: false, micOff: true, away: false, mute: ["music"] },
                         { u: "@sam:lab.test", talk: false, micOff: false, away: true, vol: { mic: 0.6 } }],
                more: 0,
                recent: [{ name: "Vine boom", url: mi("vine-boom.mp3"), emoji: "💥" }, { name: "Oof", url: mi("oof.mp3"), emoji: "🔊" }, { name: "Bruh", url: mi("bruh.mp3"), emoji: "😐" }] } }
        core.mPadSounds = { room: room, roomSounds: [{ name: "Victory fanfare", url: mi("fanfare.mp3"), emoji: "🏆" }, { name: "GG", url: mi("gg.mp3"), emoji: "🎮" }, { name: "Crickets", url: mi("crickets.mp3"), emoji: "🦗" }],
            people: [{ mxid: "@morgan:lab.test", name: "Morgan", avatar: "" }, { mxid: "@riley:lab.test", name: "Riley", avatar: "" }, { mxid: "@sam:lab.test", name: "Sam", avatar: "" }] }
        core.mPadRemote = { room: room, device: pc, name: "Desktop PC", sid: state.sid, reach: kind === "unreachable" ? "unreachable" : "ok", opened: true,
            ended: null, gen: "demo1", state: state, ops: state.ops, pending: [] }
        if (kind === "replaced") { core.mPadRemote.ended = "replaced"; core.mPadRemote = JSON.parse(JSON.stringify(core.mPadRemote)) }
        if (kind === "connecting") core.mPadRemote = { room: room, device: pc, sid: state.sid, reach: "connecting", opened: false, ended: null, gen: "", state: null, ops: [], pending: [] }
        var opt = kind === "pending" ? { mic: { v: true, seq: 43, at: Date.now() + 1e9 }, sound: { v: mi("vine-boom.mp3"), seq: 44, at: Date.now() + 1e9 } } : ({})
        padWindow.demo(room, pc, opt)
        if (kind === "volume") Qt.callLater(function () { padWindow.demoVolume(2) })
        if (kind === "notice") padWindow.demoNotice("unknown-sound", "sound.play")
    }
    // --tinhat-soundboard: open the soundboard window 3 s after login (screenshot).
    Timer {
        interval: 3000
        running: Qt.application.arguments.indexOf("--tinhat-soundboard") >= 0 && root.mLoggedIn && root.roomShown
        onTriggered: {
            soundboardCtl.refresh(room.roomId); soundboardPanel.openOrRaise()
            if (root.fakeCall) { // screenshot data (a fake call has no real sounds)
                soundboardPanel.personalSounds = [
                    { name: "Bruh", sourceUrl: "https://www.myinstants.com/media/sounds/bruh.mp3", emoji: "😐" },
                    { name: "MLG Airhorn", sourceUrl: "https://www.myinstants.com/media/sounds/airhorn.mp3", emoji: "📯" },
                    { name: "Sad trombone", sourceUrl: "https://www.myinstants.com/media/sounds/sadtrombone.mp3", emoji: "🎺" },
                    { name: "Vine boom", sourceUrl: "https://www.myinstants.com/media/sounds/vine-boom.mp3", emoji: "💥" } ]
                soundboardPanel.roomSounds = [
                    { name: "Emotional damage", sourceUrl: "https://www.myinstants.com/media/sounds/emotional-damage.mp3", emoji: "😭", setBy: "@x:y" },
                    { name: "Discord call", sourceUrl: "https://www.myinstants.com/media/sounds/discord-call.mp3", emoji: "📞", setBy: "@x:y" } ]
                soundboardPanel.playingUrl = "https://www.myinstants.com/media/sounds/airhorn.mp3"
                soundboardPanel.playingName = "MLG Airhorn"
                soundboardPanel.playStartedAt = Date.now() + 1e9
            }
        }
    }
    // --tinhat-sbpill (+ TINHAT_GUI_FAKECALL): pretend a clip is playing so the call
    // bar's now-playing pill renders for a screenshot.
    Timer {
        interval: 3000
        running: Qt.application.arguments.indexOf("--tinhat-sbpill") >= 0 && root.callShown
        onTriggered: { soundboardPanel.playingName = "Bruh sound effect #2"; soundboardPanel.playingUrl = "gate://pill"; soundboardPanel.playStartedAt = Date.now() + 1e9 }
    }
    // 11.3 (Media Party QOL) --tinhat-mpstrip (+ TINHAT_GUI_FAKECALL): a fake call has no call room — watch the OPEN
    // room's party so the call bar's Media Party strip (▶/⏸ · next · the "title — artist" tooltip) renders for a shot.
    Timer {
        interval: 3000
        running: Qt.application.arguments.indexOf("--tinhat-mpstrip") >= 0 && root.callShown && root.mLoggedIn && root.roomShown
        onTriggered: watchCtl.watchRoom(room.roomId)
    }
    // --tinhat-memories: fetch + open the Memories window for the open room
    // (0.8.8 gate hook — the room menu has no stable coordinates to click).
    Timer {
        interval: 2500
        running: Qt.application.arguments.indexOf("--tinhat-memories") >= 0 && root.mLoggedIn && root.roomShown
        onTriggered: {
            memoriesWindow.roomId = room.roomId; memoriesWindow.roomName = room.roomName
            room.fetchMemories(); room.fetchClips()
            memoriesWindow.show(); memoriesWindow.raise()
        }
    }
    // --tinhat-gearmenu (+ TINHAT_GUI_AUTOJOIN): pops the call & device menu once
    // in-call, for screenshot verification.
    Timer {
        interval: 6000
        running: Qt.application.arguments.indexOf("--tinhat-gearmenu") >= 0 && root.mInCall
        onTriggered: { root.refreshDeviceMenus(); devicesMenu.popup() }
    }
    // --tinhat-healthpopup (+ TINHAT_GUI_AUTOJOIN): opens the Stream health popup
    // once in-call, for screenshot verification. 12s so the first 3s stats tick
    // (and usually the SFU's first receiver report) has landed and the cards show
    // real numbers rather than the empty state.
    Timer {
        interval: 12000
        running: Qt.application.arguments.indexOf("--tinhat-healthpopup") >= 0 && root.mInCall
        onTriggered: callIsland.statsPopup.open()
    }
    // --tinhat-popout (+ TINHAT_GUI_AUTOJOIN + a TINHAT_VIDPUB helper): pops out the
    // first REMOTE video tile into the PiP window, then closes it 25s later —
    // screenshot verification of the PiP CPU viewer ("[pip] first frame PAINTED"
    // in the log) AND that the grid tile keeps playing throughout (it is never
    // detached — the PiP is an independent viewer). Retries until a tile exists.
    Timer {
        id: pipTestOpen
        interval: 2000
        repeat: true
        running: Qt.application.arguments.indexOf("--tinhat-popout") >= 0 && root.mInCall
        onTriggered: {
            for (var i = 0; i < root.mVideoTiles.length; ++i) {
                var t = root.mVideoTiles[i]
                if (t.id !== "vid_selfview" && !root._pips[t.id]) {
                    console.log("[pip-test] popping out", t.id, t.participant)
                    root.openPip(t.id, t.participant, t.name || "", t.screenshare === true)
                    running = false
                    pipTestClose.tileId = t.id
                    pipTestClose.start()
                    return
                }
            }
        }
    }
    Timer {
        id: pipTestClose
        property string tileId: ""
        interval: 25000
        onTriggered: {
            if (root._pips[tileId]) {
                console.log("[pip-test] closing pop-out", tileId)
                root._pips[tileId].close()
            }
        }
    }

    // ======================= The shell page: sign-in, then the dock host =====================
    // 11.0 (ISLANDS-ARCH §2.3, islands C5): the page row keeps this ONE page and never pushes. Signed out it shows the
    // sign-in card; signed in, the dock host places the islands — until C6 the two compat islands of `classic-flush`
    // (stage 1: `_nav` = the nav column, `_room` = the room page; the pre-islands geometry, gated at 0 px against B2,
    // deleted with every flush-only path in C7).
    pageStack.initialPage: Kirigami.Page {
        id: shellPage
        objectName: "shellPage"
        title: root.mLoggedIn ? "" : qsTr("Sign in")
        padding: 0
        // Hide the empty global toolbar header (it would reserve a blank strip above everything).
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None
        Kirigami.ColumnView.fillWidth: true
        // The page row's leftovers, switched off (§2.3): a one-page row stays touch-draggable (a handheld) and keeps an
        // empty global toolbar unless told otherwise; its Back/Forward Shortcuts are pre-empted by the window event
        // filter (thBack / thForward below).
        Component.onCompleted: {
            root.pageStack.interactive = false
            root.pageStack.columnView.columnResizeMode = Kirigami.ColumnView.SingleColumn
            root.pageStack.globalToolBar.style = Kirigami.ApplicationHeaderStyle.None
        }

        StackLayout {
            id: mainStack
            anchors.fill: parent
            currentIndex: root.mLoggedIn ? 1 : 0

            // ----------------------- index 0: LOGIN VIEW -----------------------
            // The polished auth card (LoginView): soft-shadowed card, warm-focus
            // fields, a glowing primary button; Furry layers on the aurora splash,
            // a floof-corner mascot and a pride-strip footer. All controller state
            // is pushed in via plain props; intent comes back as signals.
            LoginView {
                id: loginPage
                appIconSource: root.appIconUrl   // 0.8.26: bundled app icon on the sign-in card
                app: root
                autoLogin: login.autoLogin
                baseFontFamily: root.baseFontFamily
                busy: root.mBusy
                status: root.mStatus
                homeserver: login.homeserver
                movedNote: login.movedNote
                movedTo: login.movedTo
                serverHint: login.serverNameHint(login.homeserver)
                restoreProblem: login.restoreProblem   // 12.1.1 (restore_err.rs): a kept session that didn't open
                onRetryRestore: login.restore()
                onStartFresh: login.startFresh()
                onQuitApp: root.quitTinHat()   // ws05: Quit quits (the ✕ may only hide to the tray)
                resetStage: root.mResetStage
                resetStatus: root.mResetStatus
                resetMode: root.mResetMode
                resetNote: root.mResetNote
                onHomeserverEdited: (value) => { login.homeserver = value; movedCheck.restart() }
                // the moved server's new address, on the person's click (bridge.rs check_moved no longer switches it)
                onUseMovedServer: () => { if (String(login.movedTo).length > 0) { login.homeserver = login.movedTo; movedCheck.restart() } }
                // moved.rs: does the server say it moved to its own domain? At start, each time the card shows (a move
                // ends every session; logout() puts the server you were on in the field) and once typing stops, as
                // Tin Hat Web's LoginView (on mount and on each edit). Signed in, the note goes (the web view unmounts).
                Timer { id: movedCheck; interval: 600; onTriggered: login.checkMoved(login.homeserver) }
                Component.onCompleted: login.checkMoved(login.homeserver)
                onVisibleChanged: {
                    if (visible) {
                        login.checkMoved(login.homeserver)
                    } else {
                        login.movedNote = ""
                        login.movedTo = ""
                    }
                }
                // 12.1.1 (replace_confirm.rs): a sign-in / new account that would replace a saved session asks first
                hasSavedSession: function () { return login.hasSavedSession() }
                replaceText: login.replaceSessionText()
                onSubmit: (username, password) => { login.login(username, password) }
                onResetRequested: (email) => { login.requestPasswordReset(email) }
                onResetCompleted: (newPassword) => { login.completePasswordReset(newPassword) }
                onResetCancelled: () => { login.cancelPasswordReset() }
                // selfhost (password.rs): does the typed server mail a link, or does its owner set new passwords?
                onResetCheck: (server) => { login.checkPasswordReset(server) }
                // 10.4: create an account with an invite code (docs/INVITES.md)
                registerStage: root.mRegisterStage
                registerStatus: root.mRegisterStatus
                onCreateAccount: (code, username, password, displayName) => { login.createAccount(username, password, code, displayName) }
                onCreateCancelled: () => { login.cancelCreateAccount() }
            }

            // ----------------------- index 1: THE DOCK HOST ---------------------
            // 11.0 (ISLANDS-ARCH §3.2, islands C6/C7): the Classic preset — every part of the window its own island (the
            // theme's shape: radius, gap, margin, frame), placed by the layout engine (crates/layout; the web runs the
            // same solver, byte for byte). The nav column's islands read their state from navState (ThNav, zero-size,
            // at the window root); the room's islands are always there and leave the layout while no room is open.
            // 11.0 edit mode (EDITMODE-UI.md §3): while editing, the toolbar takes a 52 px strip above the dock host
            Item {
            id: shellBody
            Loader {
                id: editToolbarLoader
                active: editModeObj.open
                z: 100
                width: parent.width
                height: 52
                sourceComponent: Component {
                    EditToolbar {
                        em: editModeObj
                        host: dockHost
                        overlay: shellBody
                        radius: dockHost.islandRadius
                        editLayer: editLayerLoader.item
                    }
                }
            }
            DockHost {
                id: dockHost
                anchors.fill: parent
                anchors.topMargin: editModeObj.open ? 52 : 0
                layoutCtl: layoutCtl
                // 11.0: what this device renders (LayoutStore: the synced layout, the reset override, the pref form, Classic) — edit
                // mode's working copy while editing; an open drawer's float over it (feat/editmode-buttons-drawers)
                formJson: root.dockFormJson
                catchOutside: root.drawerRef.length > 0 && !editModeObj.open
                catchZ: 9.5 + root.drawerFloatIndex   // above every other float, under the drawer's (z 10 + its index)
                onOutsidePressed: root.closeDrawer()
                view: root.dockView
                shape: root.dockShape
                unitPm: Math.round(Kirigami.Units.gridUnit * 1000 / 18)   // layout lengths scale with gridUnit (18 = 1000)
                editing: editModeObj.open
                tabLabel: function (ref) { return editModeObj.islandName(ref) }
                absentRefs: root.editAbsent
                placeholderTextOf: function (ref) { return editModeObj.textOf(ref) }
                onTabPicked: (stackId, ref) => root.setLayoutTab(stackId, ref)
                onBackgroundMenu: (x, y) => { if (root.mLoggedIn) gapMenu.popup(dockHost, x, y) }
                // edit mode shows the drawer of a collapsed column open and pinned (EDITMODE-UI §2)
                drawerOpacity: editModeObj.open ? 1 : cornerNav.panelItem.opacity
                drawerShift: editModeObj.open ? 0 : cornerNav.panelShift
                drawerHandle: cornerNav.handleItem   // 10.8: a drawer that closes around the focus hands it back here
                // Escape after everything inside the islands had its turn (§2.8 steps 6-7: an overlaid panel, an open
                // unpinned drawer). Popups, the composer and "fill the app" keep their own Escape (steps 2-5).
                Keys.onEscapePressed: (event) => { event.accepted = root.thEscapeLayout() }

                // ---- the nav column: the rail's three islands, the rooms, the widgets, you ----
                Island {
                    id: navIsl
                    ref: "nav"
                    fill: Th.islandBgNav
                    // 11.0 (the Side monitor preset): in a row it reports its natural width (the orientH pref is auto)
                    extra: root.railH("nav") ? ({ w: navContent.implicitWidth + 2 * navIsl.inset }) : ({})
                    NavIsland { id: navContent; anchors.fill: parent; app: root; railRef: navState.railState; horizontal: root.railH("nav") }
                }
                Island {
                    id: dmsIsl
                    ref: "dms"
                    fill: Th.islandBgDms
                    empty: navState.railState.dmCount === 0
                    extra: root.railH("dms") ? ({ w: dmsContent.implicitWidth + 2 * dmsIsl.inset }) : ({})
                    DmsIsland { id: dmsContent; anchors.fill: parent; app: root; dmMenuRef: navState.railState.dmMenuObj; dmModelRef: navState.railState.dmModelObj; railRef: navState.railState; horizontal: root.railH("dms") }
                }
                Island {
                    ref: "spaces"
                    fill: Th.islandBgSpaces
                    reports: false
                    SpacesIsland { anchors.fill: parent; app: root; dmModelRef: navState.railState.dmModelObj; railRef: navState.railState; realModelRef: navState.railState.realModelObj; horizontal: root.railH("spaces") }
                }
                Island {
                    ref: "rooms"
                    fill: Th.islandBgRooms
                    reports: false
                    ColumnLayout {
                        anchors.fill: parent
                        spacing: 0
                        // 11.0 (GPU.md §2.5): a still busy mark that steps on each sign-in stage (the status line); the
                        // caption changes once after 10 s without one ("Still loading your rooms…").
                        ThBusyIndicator {
                            id: bootMark
                            Layout.alignment: Qt.AlignHCenter
                            Layout.topMargin: Kirigami.Units.largeSpacing
                            size: 32
                            visible: root.mBusy
                            running: root.mBusy
                            progress: root.mStatus
                            label: root.mLoggedIn ? qsTr("Loading your rooms…") : qsTr("Signing in…")
                        }
                        Controls.Label { textFormat: Text.PlainText;   // 10.1 (TH-MOTION-14): a spinner with a caption
                            Layout.alignment: Qt.AlignHCenter
                            visible: root.mBusy
                            text: bootMark.shownLabel
                            color: Th.roomsLoadingFg
                            font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                        }
                        RoomsIsland {
                            id: roomsIsl
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            app: root
                            panelRef: navState.listState
                            roomModelRef: navState.listState.roomModelObj
                            sharedVolMenuRef: navState.listState.sharedVolMenuObj
                        }
                    }
                }
                Island {
                    id: widgetsIsl
                    ref: "widgets"
                    flush: true   // every widget draws its own card
                    empty: !widgetStack.shown
                    extra: ({ minH: widgetStack.foldedTotal })
                    WidgetHost {
                        id: widgetStack
                        anchors.fill: parent
                        app: root
                        islandMode: true
                        maxHeight: widgetsIsl.height > 0 ? widgetsIsl.height : 100000
                    }
                }
                Island {
                    ref: "account"
                    fill: root.flatLayout ? Th.islandBgRooms : Th.islandBgAccount
                    Item {
                        anchors.fill: parent
                        // Flat: the account card sits in the room column as it did before islands (6 px in, 9 px up)
                        implicitHeight: accountIsl.implicitHeight + (root.flatLayout ? 6 + 9 : 0)
                        implicitWidth: accountIsl.implicitWidth
                        AccountIsland {
                            id: accountIsl
                            anchors.fill: parent
                            anchors.leftMargin: root.flatLayout ? 6 : 0
                            anchors.rightMargin: root.flatLayout ? 6 : 0
                            anchors.topMargin: root.flatLayout ? 6 : 0
                            anchors.bottomMargin: root.flatLayout ? 9 : 0
                            app: root
                            framed: root.flatLayout
                            panelRef: navState.listState
                            statusPopRef: navState.listState.statusPopObj
                        }
                    }
                }

                // ---- the room: header · call · timeline · composer · panel ----
                Island {
                    ref: "header"
                    fill: Th.islandBgHeader
                    contentInset: 0   // the header's gradient rounds itself (bgRadius)
                    HeaderIsland { anchors.fill: parent; bgRadius: dockHost.islandRadius; app: root; calendarWindowRef: calendarWindow; devicesMenuRef: devicesMenu; gameReelWindowRef: gameReelWindow; memoriesWindowRef: memoriesWindow; rightPanelRef: rightPanel; watchPartyWindowRef: watchPartyWindow }
                }
                Island {
                    id: callFrame
                    ref: "call"
                    fill: Th.islandBgCall
                    // 10.8: the island measures what the call WANTS (naturalH); the call fills what it gets
                    Item {
                        anchors.fill: parent
                        implicitHeight: callIsland.naturalH
                        CallIsland { id: callIsland; anchors.fill: parent; app: root; callOptionsRef: callOptions; coreRef: core; devicesMenuRef: devicesMenu; echoCheckTimerRef: echoCheckTimer; recordConfirmRef: recordConfirm; pageH: root.callPageH; streamPopoverRef: streamPopover
                            leftInset: Math.max(0, root.callInset - callFrame.inset) }   // 10.8: clear of the emergency drawer's handle
                    }
                }
                Island {
                    ref: "timeline"
                    fill: Th.islandBgTimeline
                    reports: false
                    Item {
                        anchors.fill: parent
                    // 9.3: THE conversation — the same component the floating chat
                    // bubbles mount. Legacy carried its own ~900-line copy of the timeline + composer
                    // here; a fix landing in one copy and not the other was how two earlier fixes shipped
                    // half-fixed. `primary: true` = this is the room's one read-marking view.
                    ConversationView {
                        id: conversation
                        anchors.fill: parent
                        visible: root.roomShown
                        // 11.0 (islands C6/C7): the composer section lives in the composer island (Flat: the box draws its own card)
                        composerHost: composerHost
                        boxCard: root.flatLayout
                        app: root
                        room: root.room
                        gif: root.gifCtl
                        primary: true
                        showSoundboard: true
                        displayName: root.mRoomName
                        // "Fill the app" hides the conversation so the call owns the whole content area.
                        hidden: root.callMaximized && root.callShown
                        onAvatarActivated: (mxid) => { root.profileMxid = mxid; root.profileCtx = (room && room.roomId) ? String(room.roomId) : ""; profileFlyout.open() }
                        // threads (docs/THREADS.md): a summary / "Reply in thread" opens the thread in the Threads tab
                        onThreadOpenRequested: (threadRoot, opener) => rightPanel.openThread(threadRoot, opener)
                        onThreadJumpRequested: (threadRoot, target) => rightPanel.openThread(threadRoot, null, target)
                        Component.onCompleted: root.conversationView = conversation
                        Component.onDestruction: if (root.conversationView === conversation) root.conversationView = null
                    }
                        // 10.1 (TH-CONV-03): before any room is open the timeline island says where to start; with the nav
                        // in the drawer (corner mode, a narrow window) it points at the handle instead.
                        EmptyState {
                            id: startEmpty
                            anchors.centerIn: parent
                            width: Math.min(parent.width - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 28)
                            visible: root.mLoggedIn && !root.roomShown && !root.mBusy
                            app: root
                            // A01.0 / P4 (Sunday QoL): no rooms at all (spaces don't count) once the room list has
                            // arrived → "No rooms yet" + New DM / New room (first_run.rs no_rooms_plan; the web's Shell.tsx)
                            readonly property var noRooms: {
                                if (core._roomsRaw.length === 0) return null
                                var rs = root.mRooms || [], joined = 0, invited = 0
                                for (var i = 0; i < rs.length; i++) {
                                    if (rs[i].space) continue
                                    if (rs[i].membership === "invite") invited++; else joined++
                                }
                                return JSON.parse(String(nav.noRoomsPlan(joined, invited)))
                            }
                            iconName: root.navInDrawer ? "documentinfo-symbolic" : "dialog-messages-symbolic"
                            title: root.navInDrawer ? qsTr("Your rooms are tucked away") : (noRooms ? noRooms.title : qsTr("Pick a room to start"))
                            explanation: root.navInDrawer ? qsTr("Hover the handle in the top-left corner to open Spaces and rooms.")
                                                          : (noRooms ? noRooms.explanation
                                                                     : qsTr("Your rooms are on the left. Ctrl+K jumps to any of them, Alt+↑/↓ steps through the list."))
                            Repeater {
                                model: (!root.navInDrawer && startEmpty.noRooms) ? startEmpty.noRooms.buttons : []
                                delegate: ThButton {
                                    required property string modelData
                                    text: modelData === "newDm" ? qsTr("New DM…") : qsTr("New room…")
                                    highlighted: modelData === "newDm"
                                    onClicked: modelData === "newDm" ? newMenu.dmRequested() : newMenu.roomRequested("", "")
                                }
                            }
                        }
                    }
                }
                Island {
                    ref: "composer"
                    minIsNatural: true   // 10.8: a reply bar + several lines keep their height under a call (the call gives way)
                    fill: root.flatLayout ? Th.islandBgTimeline : Th.islandBgComposer
                    borderColor: conversation.composerFocused ? Th.composerBorderFocus : Th.islandBorder
                    Item { id: composerHost; anchors.fill: parent; implicitHeight: conversation.composerImplicitHeight }
                }
                Island {
                    ref: "panel"
                    fill: Th.islandBgPanel
                    reports: false
                    // 10.1 (TH-CONV-08): room info / members — a docked column (was a modal OverlayDrawer
                    // that dimmed the room and blocked typing). Opened from the header's info button.
                    RightPanel {
                        id: rightPanel
                        anchors.fill: parent
                        framed: root.flatLayout   // Flat: the panel draws its own fill and left edge, as before islands
                        // docked beside the conversation, or overlaying it in a narrow window: the solver decides (the collapse
                        // chain's panel → overlay step puts it at z 2)
                        readonly property bool docked: !(dockHost.lastOut && dockHost.lastOut.islands.panel && (dockHost.lastOut.islands.panel.z || 0) > 0)
                        Component.onCompleted: root.roomInfoPanel = rightPanel
                        Component.onDestruction: if (root.roomInfoPanel === rightPanel) root.roomInfoPanel = null
                        app: root
                        members: root.mMembers
                        summary: root.mRoomSummary
                        roomId: room.roomId
                        roomCtl: room            // threads: the list's threadsJson
                        gif: root.gifCtl         // threads: a thread's composer
                        activity: root.mActivity
                        statuses: root.mStatuses
                        myStatus: root.mMyStatus
                        statusIsDm: root.mStatusIsDm
                        // Moderation/settings permissions (gate the edit/kick/ban affordances).
                        myPower: root.mMyPower
                        canChangeName: root.mCanChangeName
                        canChangeTopic: root.mCanChangeTopic
                        canInvite: root.mCanInvite
                        canKick: root.mCanKick
                        canBan: root.mCanBan
                        canChangePower: root.mCanChangePower
                        onAvatarClicked: (mxid) => { root.profileMxid = mxid; root.profileCtx = (room && room.roomId) ? String(room.roomId) : ""; profileFlyout.open() }
                        onSetActivity: (game) => activityCtl.setActivity(game, "", (root.mActivity && root.mActivity.game === game) ? String(root.mActivity.code || "") : "")
                        onPostStatus: (text, ttlMin) => statusCtl.postStatus(text, ttlMin)
                        // Room-settings edits + moderation -> RoomController invokables.
                        onRenameRoom: (name) => room.applyRoomName(name)
                        onEditTopic: (topic) => room.applyRoomTopic(topic)
                        onInviteUser: (mxid) => room.inviteUser(mxid)
                        onKickUser: (mxid, reason) => room.kickUser(mxid, reason)
                        onBanUser: (mxid, reason) => room.banUser(mxid, reason)
                        onUnbanUser: (mxid) => room.unbanUser(mxid, "")   // 10.1 (TH-RP-03)
                        onSetMemberPower: (mxid, power) => room.setMemberPower(mxid, power)
                        cardJson: settings.cardJson
                        onRequestProfileCard: (mxid) => settings.fetchProfileCard(mxid)
                        onPlayJoinSound: (url) => soundboardCtl.playSound(room.roomId, url)
                        // RBAC §7.5: the room's space → gear on the Members tab + "Manage roles…" in member menus.
                        inSpace: root.mRoomSpaceId.length > 0
                        onOpenSpaceSettings: root.openSpaceSettings(root.mRoomSpaceId, "overview")
                        onManageRoles: (mxid) => root.openSpaceSettings(root.mRoomSpaceId, "members")
                    }
                }

                // ---- 11.0 buttons: your own button islands (`buttons:<n>` leaves of this device's form — LayoutStore;
                // the web's ButtonsIsland). Children of the host like every island (the Repeater parents its delegates
                // here): the host finds them by objectName. They report their natural width (the buttons on one line —
                // a floating island is as wide as they are) through `extra.w`, the height through the content.
                Repeater {
                    model: layoutStoreObj.buttonIslands
                    delegate: buttonIslandDelegate
                }
                // assembly-042: a button island tucked into a drawer is hidden, so it isn't in buttonIslands (placed
                // islands only); while its drawer is open it gets its own delegate here (the web's Shell renders the drawer
                // form's islands alike). A separate Repeater: opening a drawer never rebuilds the placed button islands.
                Repeater {
                    model: (root.drawerRef.indexOf("buttons:") === 0 && layoutStoreObj.buttonIslands.indexOf(root.drawerRef) < 0)
                        ? [root.drawerRef] : []
                    delegate: buttonIslandDelegate
                }
                Component {
                    id: buttonIslandDelegate
                    Island {
                        id: bIsland
                        required property string modelData
                        ref: modelData
                        fill: Th.islandBgButtons
                        extra: ({ w: bContent.oneLineWidth + 2 * bIsland.inset })
                        ButtonsIsland {
                            id: bContent
                            anchors.fill: parent
                            app: root
                            islandRef: bIsland.modelData
                        }
                    }
                }

                // ---- the nav drawer's chrome (corner mode, or a window narrower than 720): ThDock's handle, panel frame
                // and hover intent (110 ms open / 280 ms close, the near-top reveal zone, pin, badge) at the solver's
                // rects, under the drawer's islands (z 20) — for OLED users who don't want a static sidebar (burn-in).
                ThDock {
                    id: cornerNav
                    z: 19
                    app: root
                    side: "left"
                    handleIcon: "application-menu-symbolic"
                    ariaLabel: qsTr("Spaces & rooms")
                    visible: root.mLoggedIn && root.navInDrawer && !(root.callMaximized && root.callShown)
                    panelWidth: 340
                    panelHeight: Math.min(680, root.height * 0.82)
                    handleRect: root._drawerRect("handle")
                    panelRect: root._drawerRect("panel")
                    islandHovered: dockHost.drawerIslandHovered
                    badgeText: root.mNavBadge
                    onOpenedChanged: if (opened) nav.refresh()
                    // 10.1 (TH-NAV-17): refresh as the pointer approaches the corner, so the panel that
                    // slides in 110 ms later already shows the current list (not the one from last time).
                    onNearTopChanged: if (nearTop && !opened) nav.refresh()
                    onHandleHoverChanged: if (handleHover && !opened) nav.refresh()
                }

                // ---- 11.0 edit mode's chrome (EditLayer.qml): only while editing, above every island ----
                Loader {
                    id: editLayerLoader
                    active: editModeObj.open
                    z: 40
                    anchors.fill: parent
                    sourceComponent: Component {
                        EditLayer {
                            em: editModeObj
                            host: dockHost
                            toolbar: editToolbarLoader.item
                        }
                    }
                }
            }
            }
        }
    }

    // 11.0 (islands C6/C7): the nav column's STATE — the rail's models and menus, the room list's model, filters and the
    // status popover. Its islands live in the dock host; this draws nothing (zero size) and keeps the nav's handlers.
    ThNav {
        id: navState
        width: 0
        height: 0
        roomsIslandItem: roomsIsl
        footerCardItem: accountIsl
        app: root
        navController: nav
        audioPrefs: audioPrefsCtl
        currentRoomId: room.roomId
        openRoomId: room.roomId
        sidebarCollapsed: root.sidebarCollapsed
        onRoomActivated: (roomId) => { root.openRoomId(roomId); if (root.navInDrawer) cornerNav.close() }
        onRoomContext: (roomId) => root.openRoomContext(roomId)
        onMessageUser: (mxid) => login.createDm(mxid)
        onJoinRequested: (roomId, roomName) => root.askJoinRoom(roomId, roomName)
        // 12.1.5 (2026-10-30): a double-clicked room joins its call — the call.join action, the call button's own
        // path (its gates; leave-then-join when in another call; every consent sheet inside CallController.joinCall).
        // The click before it already opened the room; this only makes sure it is the one on screen.
        onRoomCallRequested: (roomId) => {
            if (room.roomId !== roomId || root.roomShown === false) { root.openRoomId(roomId); if (root.navInDrawer) cornerNav.close() }
            console.log("[nav] double-click call.join " + roomId + " -> " + root.actions.run("call.join", { source: "host", target: { room: roomId } }))
        }
        myMxid: login.userId
        onAcceptInvite: (roomId) => login.acceptInvite(roomId)
        onDeclineInvite: login.rejectInvite(roomId)
        onMenuRequested: (anchorItem) => appMenu.popup(anchorItem, 0, anchorItem.height)
        onNewMenuRequested: (anchorItem) => newMenu.popup(anchorItem, 0, anchorItem.height)   // 2026-09-29
        onAddSpaceRequested: joinOrCreateDialog.open()
        onSpaceMenuRequested: (key, label) => root.openSpaceContext(key, label)   // 0.8.27
        onSpaceInviteRequested: (key, join) => { if (join) login.acceptInvite(key); else login.rejectInvite(key) }   // RBAC §7.3
        onSpaceSettingsRequested: (key) => root.openSpaceSettings(key, "overview")   // RBAC §7.1
        onSetActivity: (game) => activityCtl.setActivity(game, "", (root.mActivity && root.mActivity.game === game) ? String(root.mActivity.code || "") : "")
        onPostStatus: (text, ttlMin) => statusCtl.postStatus(text, ttlMin)
        onToggleNavRequested: root.toggleSidebar()
        onBugReportRequested: { bugReportDialog.open(); if (root.navInDrawer) cornerNav.close() }
        onDmOpenRequested: (roomId) => { root.openDmFromRail(roomId); if (root.navInDrawer) cornerNav.close() }                        // 10.6 (REACH §1.3)
        onDmInviteRequested: (roomId, accept) => { if (accept) login.acceptInvite(roomId); else login.rejectInvite(roomId) }
        onPrivacySettingsRequested: { if (root.navInDrawer) cornerNav.close(); settingsWindow.openAt("privacy") }       // 10.6 (REACH §2.7)
        onProfileSettingsRequested: { if (root.navInDrawer) cornerNav.close(); settingsWindow.openAt("profile") }       // 2026-09-29: the status popover's "Profile settings…"
    }

    // 10.6 (REACH §1.3): a DM bubble on the rail — the DM opens with PEOPLE selected, so the room
    // list shows your DMs with this one current. openRoomId() may first follow the room to its
    // owning space (Home, for a DM that is not in the list on screen); People is selected after.
    function openDmFromRail(id) {
        if (!id || id.length === 0) return
        root.openRoomId(id)
        if (nav.activeSpace !== "people") nav.selectSpace("people")
    }

    // Ctrl+K on a pending invite (ACTIONS.md §14.3; the web's QuickSwitcher.tsx showInvite takes the same steps): the
    // invite shows where it waits with Accept / Decline — its room-list row; nothing is accepted or declined here. The
    // rail goes to People (a DM invite) or Home (a room invite), as a clicked invite notification does, unless the list
    // on screen already holds the row (openRoomId's TH-NAV-02 rule); a tucked nav's drawer opens; the row scrolls into
    // view once the list holds it.
    function showInvite(id) {
        if (!id || id.length === 0 || !root.mLoggedIn) return
        var here = (root.mNavRooms || []).some(function (r) { return !!r && r.id === id })
        if (!here) {
            var all = root.mRooms || [], dm = false
            for (var i = 0; i < all.length; i++) if (all[i] && all[i].id === id) { dm = all[i].dm === true; break }
            var key = dm ? "people" : "home"
            if (nav.activeSpace !== key) nav.selectSpace(key)
        }
        if (cornerNav.visible && !cornerNav.opened) { nav.refresh(); cornerNav.opened = true }
        roomsIsl.revealRoom(id)
    }

    // ---- 11.0 islands (ISLANDS-ARCH §2.3, §3.2, C6/C7): the dock host's inputs ----
    LayoutController {
        id: layoutCtl
        Component.onCompleted: layoutCtl.startSync()   // 11.0: storeRev follows the synced layouts (layout_store.rs)
        // a save of this device that another device's newer save replaced (EDITMODE-UI §13 / §16)
        onStoreRevChanged: {
            var lost = []
            try { lost = JSON.parse(String(layoutCtl.storeTakeLost())) } catch (e) { lost = [] }
            if (lost.indexOf(layoutStoreObj.activeId) >= 0)
                root.showPassiveNotification(qsTr("Your layout change was replaced by a newer one from another device."), 8000)
        }
    }
    // 11.0 edit mode (EditMode.qml — the session, a move in progress, the actions; EditLayer / EditToolbar draw it)
    EditMode {
        id: editModeObj
        app: root
        layoutCtl: layoutCtl
        store: layoutStoreObj
        host: dockHost
        // leaving edit mode hands the keyboard back to where people type (the chrome that had it is gone)
        onClosed: Qt.callLater(function () { if (root.roomShown && root.conversationView) root.conversationView.focusComposer() })
    }
    readonly property alias editMode: editModeObj
    /** Edit layout (Ctrl+E, the ☰ menu, a gap's menu, Settings → Appearance → Layout): open — or, open, Done. */
    // feat/editmode-buttons-drawers (EDITMODE-UI §7.3): an open drawer = layout.drawer.toggle's island rendered in a float
    // beside its button: the dock host draws drawerForm(the store's form) — the layout session's rule, the web's too —
    // never saved. Edit mode, Escape, a press outside it and its button again close it.
    property string drawerRef: ""
    property var drawerBtn: null          // the button's rect in layout units, dock-host coordinates
    readonly property string dockFormJson: {
        var f = layoutStoreObj.formJson
        if (root.drawerRef.length === 0 || editModeObj.open || !root.drawerBtn) return f
        var k = 1000 / Math.max(1, dockHost.unitPm)
        try {
            var r = JSON.parse(String(layoutCtl.drawerForm(f, root.drawerRef, JSON.stringify(root.drawerBtn),
                                                           Math.round(dockHost.width * k), Math.round(dockHost.height * k))))
            if (r.ok) return JSON.stringify(r.form)
            console.log("[drawer] " + root.drawerRef + " can't open: " + r.error)
        } catch (e) {}
        Qt.callLater(root.closeDrawer)
        return f
    }
    // the drawer's float comes after the layout's own floats: z 10 + this (LAYOUT.md §7.10)
    readonly property int drawerFloatIndex: {
        try { var f = JSON.parse(layoutStoreObj.formJson); return (f.floats || []).length } catch (e) { return 0 }
    }
    // an open drawer closes when what it was opened from changes: the layout (a sync, an edit, a restore), the room
    // (picked in a Rooms drawer), the window size (its button moved)
    Connections { target: layoutStoreObj; function onFormJsonChanged() { root.closeDrawer() } }
    Connections { target: room; function onRoomIdChanged() { root.closeDrawer() } }
    Connections { target: dockHost; function onWidthChanged() { root.closeDrawer() } function onHeightChanged() { root.closeDrawer() } }
    function closeDrawer() { if (root.drawerRef.length > 0) console.log("[drawer] close " + root.drawerRef); root.drawerRef = ""; root.drawerBtn = null }
    function toggleDrawer(ref, anchor) {
        if (editModeObj.open) return      // edit mode shows every island where it is; no drawers there
        if (!ref || root.drawerRef === ref) { root.closeDrawer(); return }
        var k = 1000 / Math.max(1, dockHost.unitPm)
        var b = { x: 0, y: 0, w: 0, h: 0 }
        if (anchor) {
            var p = anchor.mapToItem(dockHost, 0, 0)
            b = { x: Math.round(p.x * k), y: Math.round(p.y * k), w: Math.round(anchor.width * k), h: Math.round(anchor.height * k) }
        }
        root.drawerBtn = b
        root.drawerRef = ref
        console.log("[drawer] open " + ref + " at " + JSON.stringify(b))
    }
    Connections { target: editModeObj; function onOpenChanged() { if (editModeObj.open) root.closeDrawer() } }
    function openEditLayout(fromSettings) {
        if (fromSettings) settingsWindow.close()
        if (!root.mLoggedIn) return
        if (editModeObj.open) { editModeObj.done(); return }
        cornerNav.close()
        editModeObj.openEdit()
    }
    /** Reset layout on this device (EDITMODE-UI §9): the device-local override, at once. */
    // L1 A17.1: with unsaved layout changes open, Reset asks first (they used to go without a word; the reset itself has
    // its Restore). Tin Hat Web: editmode/store.ts resetOnThisDevice + RESET_ASK (the same words).
    function resetLayoutHere() {
        if (editModeObj.open && editModeObj.dirty) { resetAsk.open(); return }
        root.resetLayoutNow()
    }
    function resetLayoutNow() {
        if (editModeObj.open) editModeObj.cancel()
        layoutStoreObj.setOverride()
        root.settingsToast("Layout reset on this device.", 3000)
    }
    ConfirmDialog {
        id: resetAsk
        app: root
        dialogTitle: "Reset the layout on this device?"
        message: "Your unsaved layout changes will be lost too."
        confirmText: "Reset"
        cancelText: "Keep editing"
        destructive: true
        onConfirmed: root.resetLayoutNow()
    }
    Shortcut {   // EDITMODE-UI §1: layout.edit (Ctrl+E) opens edit mode (works while typing, with every button hidden); editing = Done
        sequences: actionsHost.keysFor("layout.edit")
        enabled: root.keysHere && root.mLoggedIn
        onActivated: root.openEditLayout(false)
    }
    // the way in that always works (EDITMODE-UI §10): right-click (a long press) on a gap / the margin / the host
    KeyMenu {
        id: gapMenu
        objectName: "gapMenu"
        modal: false
        Controls.MenuItem { text: qsTr("Edit layout"); icon.name: "window-symbolic"; onTriggered: root.openEditLayout(false) }
        Controls.MenuItem { text: qsTr("Settings"); icon.name: "settings-configure"; onTriggered: settingsSheet.open() }
        Controls.MenuSeparator {}
        Controls.MenuItem { text: qsTr("Reset layout on this device"); icon.name: "view-refresh-symbolic"; onTriggered: root.resetLayoutHere() }
    }
    // gate hooks: --reset-layout (the reset path that needs no keyboard at start-up, ISLANDS-ARCH §7), --tinhat-editmode
    // (captures: edit mode opens after the first layout), --tinhat-editpreset=<name> (then that preset is picked)
    Timer {
        id: editHook
        interval: 2500
        running: root.mLoggedIn && Qt.application.arguments.indexOf("--tinhat-editmode") >= 0
        onTriggered: {
            editModeObj.openEdit()
            var args = Qt.application.arguments
            for (var i = 0; i < args.length; i++) {
                var a = String(args[i])
                if (a.indexOf("--tinhat-editpreset=") === 0) editModeObj.preset(a.substring("--tinhat-editpreset=".length))
                if (a.indexOf("--tinhat-editop=") === 0) editModeObj.apply(JSON.parse(a.substring("--tinhat-editop=".length)), true)
                if (a.indexOf("--tinhat-editpanel=") === 0) editHook2.panel = a.substring("--tinhat-editpanel=".length)
                if (a.indexOf("--tinhat-editmenu=") === 0) editHook2.menu = a.substring("--tinhat-editmenu=".length)
                if (a.indexOf("--tinhat-editmove=") === 0) editHook2.move = a.substring("--tinhat-editmove=".length)
            }
            if (editHook2.panel.length + editHook2.menu.length + editHook2.move.length > 0) editHook2.start()
            if (args.indexOf("--tinhat-editdone") >= 0) editModeObj.done()   // the sync check: the ops above, saved
        }
    }
    Timer {   // the second step of the capture hooks, once the chrome exists: a toolbar panel, an island menu, a keyboard move
        id: editHook2
        interval: 800
        property string panel: ""   // presets | add | confirm
        property string menu: ""    // an island ref: its ⋯ menu
        property string move: ""    // "<ref>:<zone index>": a keyboard move hovering that zone (the zone + landing preview)
        onTriggered: {
            if (editHook2.panel.length > 0 && editToolbarLoader.item) editToolbarLoader.item.panel = editHook2.panel
            var L = editLayerLoader.item
            if (editHook2.menu.length > 0 && L && L._chips[editHook2.menu]) L.openMenu(editHook2.menu, L._chips[editHook2.menu], 0, 28)
            if (editHook2.move.length > 0) {
                var k = editHook2.move.lastIndexOf(":")
                var ref = editHook2.move.substring(0, k)
                if (L && L._chips[ref]) L._chips[ref].forceActiveFocus()
                if (editModeObj.beginDrag(ref, "keys", 0, 0)) editModeObj.setHover(parseInt(editHook2.move.substring(k + 1)))
            }
        }
    }
    QtObject {
        Component.onCompleted: {
            if (Qt.application.arguments.indexOf("--reset-layout") >= 0) {
                layoutStoreObj.setOverride()
                console.log("[editmode] --reset-layout: this device renders Classic until you keep it or restore")
            }
        }
    }
    // the Classic preset (x-tinhat.presets.classic); named layouts and edit mode come with step 4
    readonly property string _classicFormJson: JSON.stringify(JSON.parse(layoutCtl.preset("classic")).form)
    // 11.0 buttons: this device's desktop form (the pref layout-desktop, repaired; the Classic preset when none) — the
    // button rows (opts.<island>.rows.<row>) and your own button islands; edit mode (step 4) moves it into the synced
    // layout document. RowModel.qml reads the rows through `layoutStore`.
    LayoutStore { id: layoutStoreObj; app: root; layoutCtl: layoutCtl; editMode: editModeObj }
    // P22 round 2: the layout form's own density (LAYOUT.md; the Handheld preset = touch) is drawn while it is on
    Binding {
        target: core; property: "layoutDensity"
        value: layoutStoreObj.form && typeof layoutStoreObj.form.density === "string" ? layoutStoreObj.form.density : ""
    }
    readonly property alias layoutStore: layoutStoreObj
    readonly property var layoutController: layoutCtl   // the engine for other components (ActionsHost: drawer subjects)
    property bool roomShown: false   // a room is open: openRoomId shows it; sign-out / leaving the open room close it
    // the view state (device-local, §6.8): corner mode = the `nav_mode` pref (read through here until C9 stores it in the
    // view state), the drawer open while its panel is on screen (open, or fading out), "fill the app" = the call maximised
    // 11.0 edit mode (EDITMODE-UI §2): every placed island is present — a room, the call and the panel as if open
    // (placeholders where the real content is absent), the collapsed column's drawer open — and nothing is maximised;
    // a stack's shown tab = the device-local pref `layout-tabs` (§4.4)
    // ---- the two-pane band (docs/TWO-PANE.md; Tin Hat Web: app/dock/shellView.ts twoPaneSizes + features/callui/barfit.ts,
    // same numbers, same vectors testvectors/two-pane/vectors.json, replayed on this block by tools/two-pane-test.mjs) ----
    // Tablets-sized windows: a dock host narrower than sc(1024) is two panes, the list (rail + rooms) and the room; the
    // room info panel already overlays there (Classic's collapse step). The list gives the room more width: the rooms
    // column is drawn 248 wide instead of its stored width, as a device-local view override (LAYOUT.md §6.2 — never
    // saved, never synced). Only a docked fixed column wider than that; never in edit mode. barFit: the call bar first
    // scales to fit (down to 0.7), then its last buttons before Leave move into a More menu.
    // BEGIN two-pane pure
    function twoPaneSizes(form, hostW, editing, unitPm) {
        var pm = (typeof unitPm === "number" && unitPm > 0) ? unitPm : 1000
        if (editing || !(hostW > 0) || hostW >= Math.floor(1024 * pm / 1000)) return null
        var find = function (n, depth) {
            if (!n || typeof n !== "object" || depth > 32) return null
            if (n.id === "roomscol" && (n.t === "col" || n.t === "row")) return n
            if (Array.isArray(n.c)) for (var k = 0; k < n.c.length; k++) { var hit = find(n.c[k], depth + 1); if (hit) return hit }
            return null
        }
        var col = find(form && typeof form === "object" ? form.root : null, 0)
        var fixed = col && col.size && typeof col.size.fixed === "number" ? col.size.fixed : null
        if (fixed === null || fixed <= 248) return null
        return { roomscol: { fixed: 248 } }
    }
    // foldKeeps: a call-bar item that never moves into More — the host's `keep` list (Mute, Leave) and every hold
    // item (push to talk): a menu row is one click, a hold action needs its press AND its release (security review
    // round 4, UI-1: a folded "Push to talk (hold)" ran as a press with no release and left the mic open)
    function foldKeeps(it, keep) {
        if (!it || typeof it !== "object") return true
        if (it.hold === true) return true
        return Array.isArray(keep) && keep.indexOf(it.a) >= 0
    }
    function barFit(i) {
        var num = function (v) { return (typeof v === "number" && isFinite(v)) ? v : 0 }
        var full = Math.max(0, num(i.fullW)), avail = Math.max(0, num(i.availW))
        var minScale = Math.min(1, Math.max(0.1, num(i.minScale) || 0.7))
        var cell = Math.max(1, num(i.cell) || 54)
        var widths = []
        if (Array.isArray(i.widths)) { for (var a = 0; a < i.widths.length; a++) widths.push(Math.max(0, num(i.widths[a]))) }
        else { for (var b = 0; b < Math.max(0, Math.floor(num(i.foldable))); b++) widths.push(cell) }
        var more = Math.max(0, (i.more === undefined || i.more === null) ? cell : num(i.more))
        var fold0 = Math.max(0, Math.floor(num(i.fold0)))
        var limit = avail / minScale
        // the width drawn with the last k moved (+ More); the fewest from the right that fit (all when none do);
        // moving buttons back out needs half a More cell to spare (measured widths, no fold / unfold loop)
        var drawnWith = function (w, k) {
            if (k <= 0) return w
            var cut = 0
            for (var j = widths.length - k; j < widths.length; j++) cut += widths[j]
            return w - cut + more
        }
        var need = function (w) {
            if (w <= limit + 1e-9) return 0
            for (var k = 1; k <= widths.length; k++) if (drawnWith(w, k) <= limit + 1e-9) return k
            return widths.length
        }
        var fold = need(full)
        if (fold0 > 0 && fold < fold0) fold = Math.min(fold0, widths.length, need(full + more / 2))
        var drawn = drawnWith(full, fold)
        return { fold: fold, scale: drawn <= 0 ? 1 : Math.max(minScale, Math.min(1, avail / drawn)) }
    }
    // END two-pane pure
    // the band's view override, as text (the view re-solves only when it changes, not on every pixel of a resize)
    readonly property string twoPaneKey: {
        var f = null
        try { f = JSON.parse(root.dockFormJson) } catch (e) { f = null }
        var r = root.twoPaneSizes(f, dockHost.width, editModeObj.open, dockHost.unitPm)
        return r ? JSON.stringify(r) : ""
    }
    readonly property var dockView: {
        var v = editModeObj.open ? ({
            roomOpen: true,
            callShown: true,
            panelOpen: true,
            maximized: null,
            forceCollapse: root.navMode === "corner" ? ["navcol"] : [],
            drawer: { open: root.navDrawerId }
        }) : ({
            roomOpen: root.roomShown,
            callShown: root.roomShown && root.callShown,
            panelOpen: root.roomShown && rightPanel.shown,
            maximized: (root.roomShown && root.callShown && root.callMaximized) ? "call" : null,
            forceCollapse: root.navMode === "corner" ? ["navcol"] : [],
            drawer: { open: cornerNav.panelShown ? root.navDrawerId : null }
        })
        if (!editModeObj.open && root.twoPaneKey.length > 0) v.sizes = JSON.parse(root.twoPaneKey)
        if (Object.keys(root.layoutTabs).length > 0) v.active = root.layoutTabs
        return v
    }
    // 11.0 (EDITMODE-UI §8): nav · dms · spaces laid out in a row when the form says `opts.<ref>.orient = "h"` (Side monitor)
    function railH(ref) {
        var o = layoutStoreObj.form && layoutStoreObj.form.opts ? layoutStoreObj.form.opts[ref] : null
        return !!o && o.orient === "h"
    }
    // the tab each stack shows (device-local, not synced, not an undo step — EDITMODE-UI §4.4)
    property var layoutTabs: {
        var t = String(settings.pref("layout-tabs") || "")
        try { var o = t.length > 0 ? JSON.parse(t) : ({}); return (o && typeof o === "object" && !Array.isArray(o)) ? o : ({}) } catch (e) { return ({}) }
    }
    function setLayoutTab(stackId, ref) {
        var n = ({})
        for (var k in root.layoutTabs) n[k] = root.layoutTabs[k]
        n[stackId] = ref
        root.layoutTabs = n
        settings.applyPref("layout-tabs", JSON.stringify(n))
    }
    // edit mode's placeholders: the islands whose real content is absent right now (EDITMODE-UI §2)
    readonly property var editAbsent: {
        if (!editModeObj.open) return []
        var a = root.roomShown ? [] : ["header", "call", "timeline", "composer", "panel"]
        if (root.roomShown && !root.callShown) a.push("call")
        if (root.roomShown && !rightPanel.shown) a.push("panel")
        if (navState.railState.dmCount === 0) a.push("dms")
        if (!widgetStack.shown) a.push("widgets")   // an empty widget list: "Add a widget to fill it"
        return a
    }
    // 10.8: in the emergency arrangement (LAYOUT.md §7.12 — a very short window, e.g. under 560 px with a call) the nav
    // column's islands sit in the `emergency` drawer instead of `navcol`: the same chrome (ThDock) shows it, so the
    // rooms stay reachable (the handle used to vanish with the navcol drawer). A string: it changes only when the
    // arrangement does, so the view (and a solve) follows only then.
    readonly property string navDrawerId: (dockHost.lastOut && dockHost.lastOut.emergency === true
        && (dockHost.lastOut.drawers || []).some(function (d) { return d.id === "emergency" })) ? "emergency" : "navcol"

    // 10.8: the layout style, per device (the pref `layout-style`): "islands" = the theme's shape block (Th.shape*:
    // ENGINE.md §4 step 1b); "flat" = edge to edge without frames, the look before islands (Settings → Appearance)
    property string layoutStyle: settings.uiPref("layout-style") === "flat" ? "flat" : "islands"
    readonly property bool flatLayout: root.layoutStyle === "flat"
    readonly property int bannerMargin: root.flatLayout ? Kirigami.Units.smallSpacing : root.dockShape.margin
    function setLayoutStyle(s) {
        if (s !== "islands" && s !== "flat") return
        root.layoutStyle = s
        settings.applyUiPref("layout-style", s)
    }
    readonly property var dockShape: root.flatLayout ? ({ gap: 0, margin: 0, radius: 0, border: 0 })
        : ({ gap: Th.shapeGap, margin: Th.shapeMargin, radius: Th.shapeRadius, border: Th.shapeBorder })
    readonly property bool navInDrawer: dockHost.lastOut !== null && ((dockHost.lastOut.collapsed || []).indexOf("navcol:drawer") >= 0
        || root.navDrawerId === "emergency")
    // the room header clears the drawer handle by the solver's inset (10.1 TH-SHELL-21 used a fixed 46 in corner mode)
    readonly property int headerInset: (dockHost.lastOut && dockHost.lastOut.islands.header && dockHost.lastOut.islands.header.inset)
        ? (dockHost.lastOut.islands.header.inset.l || 0) : 0
    // 10.8: the emergency arrangement hides the header; the call (then the column's first island) carries the handle inset
    readonly property int callInset: (dockHost.lastOut && dockHost.lastOut.islands.call && dockHost.lastOut.islands.call.inset)
        ? (dockHost.lastOut.islands.call.inset.l || 0) : 0
    // the call's page height (its seam share and its caps): the main column = the host minus its margins
    readonly property real callPageH: Math.max(0, dockHost.height - 2 * root.dockShape.margin)
    function _drawerRect(k) {
        var o = dockHost.lastOut
        var ds = (o && o.drawers) ? o.drawers : []
        for (var i = 0; i < ds.length; i++)
            if (ds[i].id === root.navDrawerId && ds[i][k]) return Qt.rect(ds[i][k].x, ds[i][k].y, ds[i][k].w, ds[i][k].h)
        return Qt.rect(0, 0, 0, 0)
    }

    // §2.8 — Back (Alt+Left, the platform Back key, the mouse Back button): the window event filter (video_bridge.cpp)
    // calls this before Qt's shortcut map, after closing an open popup (that alone is a Back). An overlaid panel closes,
    // then an open unpinned drawer; else the collapsed nav's drawer opens. true = handled.
    function thBack() {
        if (root.roomInfoPanel && root.roomInfoPanel.opened && !root.roomInfoPanel.docked) { root.roomInfoPanel.close(); return true }
        if (cornerNav.visible && cornerNav.opened && !cornerNav.pinned) { cornerNav.close(); return true }
        if (cornerNav.visible && !cornerNav.opened) { nav.refresh(); cornerNav.opened = true; return true }
        return false
    }
    function thForward() { return false }
    // Escape's layout steps (§2.8 6-7), after popups, the composer and "fill the app" had theirs.
    function thEscapeLayout() {
        if (root.drawerRef.length > 0) { root.closeDrawer(); return true }
        if (root.roomInfoPanel && root.roomInfoPanel.opened && !root.roomInfoPanel.docked) { root.roomInfoPanel.close(); return true }
        if (cornerNav.visible && cornerNav.opened && !cornerNav.pinned) { cornerNav.close(); return true }
        return false
    }

    // Navigate the main view to a room (shared by the room-list pillar, the quick
    // switcher, and the corner nav dock).
    // 9.3: ONE room page, re-targeted. It used to be popped and pushed again on
    // every room switch — the whole page (call panel, menus, timeline) was destroyed and
    // rebuilt, the fresh timeline seeded itself from the previous room's mirror, and the
    // reader saw the old room's messages flash inside the new one, then a blank, then the
    // real thing. Now the page stays put and only the controller moves.
    // selfhost/firstrun §6 (one colour per person): a DM's other person and picture by room id, from the room list
    // (rooms_json: dm, peer, avatar — a DM without its own picture carries the person's). "" when it isn't a DM.
    function _roomListEntry(id) {
        var rs = root.mRooms || []
        for (var i = 0; i < rs.length; i++) if (rs[i].id === id) return rs[i]
        return null
    }
    function dmPeerOf(id) { var e = root._roomListEntry(id); return e && e.dm ? String(e.peer || "") : "" }
    // P8: a live call's room with exactly two joined people (bridge.rs rooms twoPerson = the Decline's own rule)
    function twoPersonCall(id) { var e = root._roomListEntry(id); return !!e && e.twoPerson === true }
    function dmPictureOf(id) { var e = root._roomListEntry(id); return e && e.dm ? String(e.avatar || "") : "" }
    /// threads (docs/THREADS.md): open a room (when it isn't the one shown) and its Threads panel on the thread whose
    /// root is rootEventId (a notification, the Memories photo viewer's "Comments"). The web's bus openThread.
    function openThread(roomId, rootEventId) {
        if (!roomId) return
        if (!root.room || root.room.roomId !== roomId) root.openRoomId(roomId)
        // review #13: only while that room is still the one shown (another navigation may have run meanwhile)
        Qt.callLater(function () {
            if (root.roomInfoPanel && root.room && root.room.roomId === roomId) root.roomInfoPanel.openThread(String(rootEventId || ""), null)
        })
    }
    function openRoomId(id) {
        if (!id || id.length === 0) return
        settings.applyUiPref("last-room", id)   // 10.1 (TH-SHELL-06): restored on the next launch
        // 10.1 (TH-NAV-02): the rail + list follow the room you opened (Ctrl+K, a toast, a new DM) —
        // the conversation used to open with a different space showing and nothing highlighted.
        if (root.mNavRooms && !root.mNavRooms.some(function (r) { return r.id === id })) {
            var key = nav.spaceOf(id)
            if (key.length > 0 && key !== nav.activeSpace) nav.selectSpace(key)
        }
        // 11.0 (islands C5): the room page is the `_room` island's content — created by the first open, then kept.
        room.open(id)
        root.roomShown = true
    }
    // widgets W2 (the Memories widget): the Memories window on one memory — its room's list is fetched through the
    // window's own refresh path and the window opens that session once the list holds it (MemoriesWindow.pendingOpen →
    // its tryOpen: a live or processing memory shows the window's notice, like a click on its card)
    // 12.1.17: the Memories window on one photo (a jump in the chat to a photo the chat hides because it is in Memories)
    function openMemoryPhoto(roomId, eventId, roomName) {
        if (!roomId || !eventId) return
        if (memoriesWindow.roomId !== roomId) memoriesWindow.roomName = roomName || ""
        memoriesWindow.roomId = roomId
        room.fetchMemoriesFor(roomId); room.fetchClipsFor(roomId)
        memoriesWindow.pendingPhoto = String(eventId)
        memoriesWindow.openOrRaise()
        memoriesWindow.fetchPhotos()
    }
    function openMemory(roomId, sessionId, roomName) {
        if (!roomId || !sessionId) return
        memoriesWindow.roomId = roomId
        memoriesWindow.roomName = roomName || ""
        room.fetchMemoriesFor(roomId); room.fetchClipsFor(roomId)
        memoriesWindow.pendingOpen = String(sessionId)
        memoriesWindow.openOrRaise()
    }
    // widgets W1 (Pinned, Mentions): jump to a message — the conversation's own jumpTo when it shows the room (the
    // pinned popover's path); another room opens first and the jump follows once its timeline holds the event (a
    // bounded wait: up to 15 s, checked every 250 ms only while a jump is pending; then jumpTo's own "isn't loaded").
    property var _pendingJump: null
    // Memories photos: the chat menu's Add / Remove answers here (the Memories window shows its own while it is open)
    Connections {
        target: room
        function onMemoryPhotosNoticeChanged() {
            if (memoriesWindow.visible) return
            var t = String(room.memoryPhotosNotice || ""), i = t.indexOf("|")
            if (t.length > 0) root.showPassiveNotification(LinkGate.plain(i >= 0 ? t.slice(i + 1) : t), 3000)
        }
    }
    function jumpToEvent(roomId, eventId) {
        if (!roomId || !eventId) return
        if (room.roomId === roomId && root.roomShown && root.conversationView) { root._pendingJump = null; root.conversationView.jumpTo(eventId); return }
        root._pendingJump = { room: roomId, id: eventId, at: Date.now() }
        root.openRoomId(roomId)
        pendingJumpTimer.restart()
    }
    Timer {
        id: pendingJumpTimer
        interval: 250
        repeat: true
        onTriggered: {
            var p = root._pendingJump
            if (!p) { stop(); return }
            var cv = root.conversationView
            var here = room.roomId === p.room && !!cv
            // A05.1: once the room's first load has landed, jumpTo pages back for an older message itself
            if (here && (cv.hasEvent(p.id) || cv._markerFrozen)) { root._pendingJump = null; stop(); cv.jumpTo(p.id); return }
            // 12.1.17 (review #3; room-link gate R14): the 15 s start once the room has loaded. A room still loading (not in
            // the store before a slow first sync: room.rs waits for it) keeps the target, or a thread reply's link lost its
            // thread when the sync took longer than that.
            if (here && room.busy) { p.at = Date.now(); return }
            if (Date.now() - p.at > 15000) { root._pendingJump = null; stop(); if (here) cv.jumpTo(p.id) }
        }
    }
    // 9.3: Alt+Up / Alt+Down step through the room list as the sidebar shows it (Discord);
    // with Shift, only rooms that have unread messages. The order is snapshotted for a few
    // seconds of stepping: the sidebar re-sorts when a room is marked read, and without the
    // snapshot Down-then-Up landed somewhere else instead of back where you were.
    property var _stepOrder: []
    property double _stepAt: 0
    function stepRoom(dir, unreadOnly) {
        if (!root.mLoggedIn) return
        var now = Date.now()
        if (now - root._stepAt > 4000 || root._stepOrder.length === 0) {
            var src = (root.mNavRooms && root.mNavRooms.length > 0) ? root.mNavRooms : (root.mRooms || [])
            var ids = []
            for (var i = 0; i < src.length; i++) {
                var r = src[i]
                if (!r || !r.id || r.space === true || r.invite === true || r.isInvite === true || r.membership === "invite") continue
                ids.push(r.id)
            }
            root._stepOrder = ids
        }
        root._stepAt = now
        var order = root._stepOrder
        if (order.length === 0) return
        var cur = order.indexOf(room.roomId)
        for (var step = 1; step <= order.length; step++) {
            var j = ((cur + dir * step) % order.length + order.length) % order.length
            var id = order[j]
            if (id === room.roomId) return
            if (unreadOnly && !(root._unreadOf(id) > 0)) continue
            root.openRoomId(id)
            return
        }
    }
    function _unreadOf(id) {
        var lists = [root.mNavRooms || [], root.mRooms || []]
        for (var l = 0; l < lists.length; l++)
            for (var k = 0; k < lists[l].length; k++)
                if (lists[l][k] && lists[l][k].id === id) return lists[l][k].unread || 0
        return 0
    }
    Shortcut { sequences: actionsHost.keysFor("nav.room.previous"); enabled: root.keysHere; onActivated: root.stepRoom(-1, false) }
    Shortcut { sequences: actionsHost.keysFor("nav.room.next"); enabled: root.keysHere; onActivated: root.stepRoom(1, false) }
    Shortcut { sequences: actionsHost.keysFor("nav.unread.previous"); enabled: root.keysHere; onActivated: root.stepRoom(-1, true) }
    Shortcut { sequences: actionsHost.keysFor("nav.unread.next"); enabled: root.keysHere; onActivated: root.stepRoom(1, true) }

    // Screenshot hook (env TINHAT_GUI_DOCK="corner"): pin the corner nav open a moment
    // after login so the hover panel can be captured without simulating hover.
    Timer {
        interval: 1500
        repeat: false
        running: root.mLoggedIn && login.autoDock === "corner"
        onTriggered: { nav.refresh(); cornerNav.pinned = true; cornerNav.opened = true }
    }

    // 0.8.31: the per-person volume menu for call tiles — one hoisted instance of
    // the component the left bar uses, parameterized by openTileVolumeMenu().
    ParticipantVolumeMenu {
        id: tileVolMenu
        app: root
        audioPrefs: audioPrefsCtl
        myMxid: login.userId
        onMessageUser: (m) => login.createDm(m)
    }

    // Full-window zoomable image viewer (timeline images → click to open). Topmost overlay.
    Lightbox {
        id: lightbox
    }
}
