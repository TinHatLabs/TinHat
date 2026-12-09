// SettingsWindow.qml — Settings as its own window (contract SETTINGS-WINDOW.md;
// docs/SETTINGS-WINDOW.md; the web's in-app `settings` window). The 2026-09-29 request: "the actual settings window, can we
// just put some elbow grease to make it as user friendly as possible and its own window instead of a floating one".
//
// A real top-level Window (like SpaceSettingsWindow): the rail on the left (search, four groups of panes), one pane at
// a time on the right as cards of rows (SettingsPage / SettingsSection / SettingsCard / SettingsRow), the status strip
// and the Profile save bar at the bottom. Every setting, pref key and controller call is the old Settings sheet's
// (Main.qml, 11.1): this is a re-layout and a re-home, not a feature cut.
//
// Main.qml owns the instance (id settingsWindow; the old name `settingsSheet` is an alias of it) and the surfaces that
// live in the main window: `app.settingsHandOff(pane, what, arg)` steps this window aside, opens one of them (verify,
// key backup, noise test, keyboard shortcuts, report a problem, what's new, sign out, the tour, the row editor) and
// brings Settings back on `pane` when it closes.
//
// Keys: Ctrl+F or / focuses the search; ↑/↓ in the rail cycles panes (↑/↓ + Return in the search field walk the
// results); Esc clears a search, else closes the window (open popups take it first).
import QtQuick
import QtQuick.Window
import QtQuick.Layouts
import QtQuick.Dialogs
import QtQuick.Controls as Controls
import QtQuick.Templates as T
import QtMultimedia
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the settings.* tokens; Motion

ThWindow {   // P22: the person's text size reaches this window's controls (ThWindow.qml)
    id: win
    // A13.3 (2026-11-13): a saved device that isn't plugged in stays visible as itself ("Your saved device (not connected)") instead of the
    // list showing "System default" as if that were the choice (the web's withSaved, callbridge.ts)
    // A22.5: a setting's "Change key…" opens Shortcuts with its search filled in (ShortcutsPane takes it once)
    property string shortcutsPreset: ""
    function withSaved(model, saved) {
        var s = String(saved || "")
        if (s.length === 0 || model.some(function (d) { return d.node === s })) return model
        return model.concat([{ node: s, label: "Your saved device (not connected)" }])
    }
    required property var app            // Main.qml root: the controllers (settings, callctl, …) and the m* mirrors
    property var core: null              // AppCore (Appearance)

    // NEVER exactly "Tin Hat": the boot smoke finds the main window by that exact title.
    title: qsTr("Settings · Tin Hat")
    width: 1000
    height: 720
    minimumWidth: 760
    minimumHeight: 540
    color: Th.settingsWindowBg
    visible: false
    // the main window's palette (Main.qml): the few stock Controls here (Switch, ToolTip) paint from it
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
    WindowMemory { id: memo; target: win; key: "settings"; store: (win.app && win.app.prefStore) ? win.app.prefStore : null }

    // The old sheet's opened / closed (AppearancePane: a theme Undo lasts while Settings is open)
    signal opened()
    signal closed()
    readonly property alias appearance: appearancePane   // Main.qml: the ☰ Theme menu's "More themes…" / "Edit current theme…"

    // ======================================================================================
    // Panes (§3): key · label · icon · description, in rail order
    readonly property var paneInfo: ({
        profile:       { t: "Profile",            i: "user-symbolic",              d: "Your name, photo, colour and join sound" },
        privacy:       { t: "Privacy",            i: "view-private-symbolic",      d: "Your status, time zone, recordings and logs" },
        security:      { t: "Devices & security", i: "security-high-symbolic",     d: "Where you're signed in, verification and key backup" },
        invites:       { t: "Invites",            i: "contact-new-symbolic",       d: "Invite codes for new accounts" },
        guests:        { t: "Guests",             i: "system-users-symbolic",      d: "Let people in for a while without an account" },
        audio:         { t: "Audio",              i: "audio-volume-high-symbolic", d: "Microphone, speaker, echo and noise" },
        calls:         { t: "Calls & video",      i: "call-start-symbolic",        d: "Push to talk, camera, screen share and connection" },
        appearance:    { t: "Appearance",         i: "contrast-symbolic",          d: "Theme, sounds, navigation and motion" },
        notifications: { t: "Notifications",      i: "notifications",              d: "Desktop alerts and sounds" },
        shortcuts:     { t: "Shortcuts",          i: "input-keyboard-symbolic",    d: "Give any action a key" },
        overlay:       { t: "Overlay",            i: "window-pin-symbolic",        d: "See who's talking over fullscreen games" },
        games:         { t: "Games",              i: "applications-games-symbolic", d: "Play chips, prestige, and deleting your chips" },
        about:         { t: "About & help",       i: "help-about-symbolic",        d: "Version, updates, help and sign out" }
    })
    readonly property var groups: [
        { g: "Account",       keys: ["profile", "privacy", "security", "invites", "guests"] },
        { g: "Voice & video", keys: ["audio", "calls"] },
        { g: "App",           keys: ["appearance", "notifications", "shortcuts", "overlay"] },
        { g: "Tin Hat",       keys: ["games", "about"] }
    ]
    readonly property bool isOperator: !!(win.app && win.app.mInviteOperator)
    // selfhost (docs/GUESTS.md): Settings → Guests while the server offers the guest room (PANE_GATES), never for a
    // temporary guest account
    readonly property bool guestsOffered: !!win.app && win.app.paneOffered("guests") && !win.app.mGuestAccount
    readonly property var paneKeys: {
        var out = []
        for (var g = 0; g < win.groups.length; g++)
            for (var i = 0; i < win.groups[g].keys.length; i++) {
                var k = win.groups[g].keys[i]
                if ((k !== "invites" || win.isOperator) && (k !== "guests" || win.guestsOffered)) out.push(k)
            }
        return out
    }
    // the 10.x int panes (--tinhat-pane=<n>, old deep links) → keys
    readonly property var legacyPanes: ["profile", "appearance", "audio", "calls", "notifications", "security", "security", "privacy", "overlay", "shortcuts", "invites"]
    function normKey(k) {
        var s = String(k === undefined || k === null ? "" : k)
        if (/^\d+$/.test(s)) s = win.legacyPanes[parseInt(s)] || ""
        if (s === "sessions") s = "security"
        if (!win.paneInfo[s]) return ""
        if (s === "invites" && !win.isOperator) return "profile"
        if (s === "guests" && !win.guestsOffered) return "profile"
        return s
    }
    property string currentKey: "profile"
    readonly property bool searching: win.query.trim().length > 0
    // the pane on screen (none while the window is hidden or search results show) — drives the per-pane work
    readonly property string activePane: (win.visible && !win.searching) ? win.currentKey : ""
    // content < 560 px wide: every row stacks (§3)
    readonly property real innerWidth: Math.min(720, contentArea.width - 56)
    readonly property bool settingsNarrow: win.innerWidth < 560

    function openAt(key) {
        var k = win.normKey(key)
        if (k.length > 0) win.currentKey = k
        win.query = ""
        if (!win.visible) {
            if (!memo.remembered || !win._placedOnce) win._center()
            win.visible = true
        }
        win.raise(); win.requestActivate()
        rail.forceActiveFocus()
    }
    function open() { win.openAt("") }          // the last pane of this session (Profile the first time)
    function cyclePane(n) { var ks = win.paneKeys; win.currentKey = ks[((n % ks.length) + ks.length) % ks.length] }
    property bool _placedOnce: false
    function _center() {
        win._placedOnce = true
        if (!win.app || memo.canPlace === false) return
        var hasMemo = win.app.prefStore && String(win.app.prefStore.uiPref("settings-x")).length > 0
        if (hasMemo) return
        win.x = Math.round(win.app.x + (win.app.width - win.width) / 2)
        win.y = Math.round(win.app.y + (win.app.height - win.height) / 2)
    }
    function handOff(pane, what, arg) { if (win.app) win.app.settingsHandOff(pane, what, arg === undefined ? "" : arg) }

    // ======================================================================================
    // Mirrors of the controller getters while the window shows (cxx-qt NOTIFY does not reliably drive bindings here;
    // the old sheet's scoped poll, 150 ms focused / 1 s unfocused — 11.0 R14)
    property string sName: ""
    property string sAvatar: ""
    property var sDevices: []
    property string _devRaw: ""
    property string sStatus: ""
    property bool sStatusError: false
    property bool sBusy: false
    property bool sBackup: false
    property bool sNotify: true
    property bool sXsign: false
    property string sUserId: ""
    property string sBio: ""
    property string sAccent: ""
    property string sJoinSound: ""
    property bool uChecking: false
    property string _statusSeen: ""
    // 10.1 (TH-SET-12): 2.5 s after the Audio pane opens, a meter that never started means the device could not be
    // opened — say so instead of quietly hiding the row
    property bool audioSettled: false
    Timer { id: audioSettleT; interval: 2500; onTriggered: win.audioSettled = true }

    Timer {
        interval: Motion.focused ? 150 : 1000; repeat: true; running: win.visible
        triggeredOnStart: true
        onTriggered: {
            var s = win.app.settings
            win.sName = s.displayName
            win.sAvatar = s.avatarHttp
            if (s.status !== win._statusSeen) { win._statusSeen = s.status; if (s.status.length > 0 && s.status !== "Saving…") win.toast(s.status, 4000) }
            win.sBusy = s.busy
            win.sBackup = s.backupEnabled
            win.sNotify = s.desktopNotifications
            win.sXsign = s.crossSigningReady
            win.sUserId = s.userId
            win.sBio = s.profileBio
            win.sAccent = s.profileAccent
            win.sJoinSound = s.joinSound
            win.uChecking = win.app.updater.checking
            if (s.devicesJson !== win._devRaw) {
                win._devRaw = s.devicesJson
                var list = s.devicesJson.length > 0 ? JSON.parse(s.devicesJson) : []
                list.sort(function (a, b) { return (b.isCurrent ? 1 : 0) - (a.isCurrent ? 1 : 0) || (b.lastSeenTs || 0) - (a.lastSeenTs || 0) })
                win.sDevices = list
            }
        }
    }

    onVisibleChanged: {
        if (visible) {
            var s = win.app.settings
            s.refresh()
            win.app.login.checkClock()   // fix/verify-request: Security → This device → Clock
            s.refreshEmails()
            s.refreshDesktopNotifications()
            s.refreshOverlay()
            // the persisted mic-DSP toggles live on the Audio pane — load them so the switches show real state even
            // before any call refreshed them
            win.app.callctl.refreshMicDenoise(); win.app.callctl.refreshMicApm(); win.app.callctl.refreshMicAec()
            win.sNotify = s.desktopNotifications
            win.opened()
        } else {
            win.query = ""
            joinPreview.stop(); joinPreview.playingUrl = ""
            changePasswordDialog.close()   // its fields empty themselves (no password stays behind a closed window)
            win.closed()
        }
    }
    // (G) the Audio pane refreshes the device + share-source lists and runs BOTH live meters (speaker + mic); both stop
    // on leaving the pane or hiding the window, so no device is held open in the background
    onActivePaneChanged: {
        var c = win.app.callctl
        if (win.activePane === "overlay") win.app.ensureOverlay()   // 10.1 (TH-SET-20): "unavailable" before a tick
        if (win.activePane === "guests") win.app.guestsCtl.refresh()   // selfhost: the guest room's doc, read when the pane shows
        if (win.activePane === "calls") { c.refreshCameras(); c.refreshShareQuality(); c.probeShareHwEncoder(); c.refreshCamQuality(); c.refreshRecvQuality() }
        win.audioSettled = false
        if (win.activePane === "audio") {
            c.refreshInputs(); c.refreshOutputs(); c.refreshAudioSources()
            c.startOutputMonitor(); c.startMicMonitor()
            audioSettleT.restart()
        } else {
            c.stopOutputMonitor(); c.stopMicMonitor()
        }
    }
    onCurrentKeyChanged: { var p = win.pageFor(win.currentKey); if (p) p.scrollToTop() }
    onPaneKeysChanged: if (win.paneKeys.indexOf(win.currentKey) < 0) win.currentKey = "profile"

    // ======================================================================================
    // Status strip (the old 4 s "Saved" / error line) — also this window's toasts (a theme's Undo …)
    property string stripText: ""
    property bool stripError: false
    property string stripAction: ""
    property var _stripCb: null
    Timer { id: stripTimer; interval: 4000; onTriggered: { win.stripText = ""; win.stripAction = ""; win._stripCb = null } }
    function toast(text, timeout, actionText, cb) {
        var t = String(text || "")
        if (t.length === 0) return
        win.stripText = t
        win.stripError = /fail|couldn|error|denied|isn't|can't/i.test(t)
        win.stripAction = actionText ? String(actionText) : ""
        win._stripCb = cb || null
        stripTimer.interval = timeout === "long" ? 8000 : (timeout === "short" || timeout === undefined || timeout === null ? 4000 : Math.max(1500, Number(timeout) || 4000))
        stripTimer.restart()
    }

    // ======================================================================================
    // Profile drafts (§5): name / about / colour change nothing until "Save changes"; the poll keeps an untouched field
    // in step with the server and never overwrites what you typed
    property string _seedName: ""
    property string _seedBio: ""
    property string _seedAccent: ""
    property string dAccent: ""
    onSNameChanged: { if (nameField.text === win._seedName) nameField.text = win.sName; win._seedName = win.sName }
    onSBioChanged: { if (bioField.text === win._seedBio) bioField.text = win.sBio; win._seedBio = win.sBio }
    onSAccentChanged: { if (win.dAccent === win._seedAccent) win.dAccent = win.sAccent; win._seedAccent = win.sAccent }
    readonly property bool nameDirty: nameField.text !== win.sName
    readonly property bool bioDirty: bioField.text !== win.sBio
    readonly property bool accentDirty: win.dAccent !== win.sAccent
    readonly property bool profileDirty: win.nameDirty || win.bioDirty || win.accentDirty
    readonly property bool nameEmpty: nameField.text.trim().length === 0
    function saveProfile() {
        if (!win.profileDirty || win.sBusy || win.nameEmpty) return
        if (win.nameDirty) win.app.settings.saveDisplayName(nameField.text.trim())
        if (win.bioDirty) win.app.settings.saveProfileBio(bioField.text)
        if (win.accentDirty) win.app.settings.saveProfileAccent(win.dAccent)
    }
    function resetProfile() { nameField.text = win.sName; bioField.text = win.sBio; win.dAccent = win.sAccent }
    readonly property bool saveBarShown: win.profileDirty && win.currentKey === "profile" && !win.searching
    readonly property var emailList: { try { return JSON.parse(win.app.settings.emailsJson || "[]") } catch (e) { return [] } }

    // ======================================================================================
    // Search (§4)
    property string query: ""
    onQueryChanged: { if (searchField.text !== win.query) searchField.text = win.query; win.selIndex = 0 }
    readonly property var results: {
        if (!win.searching || !win.app) return []
        var all = []
        try { all = JSON.parse(String(win.app.settings.searchSettings(win.query, win.isOperator))) } catch (e) { return [] }
        // only rows of the panes this window shows (Settings → Guests: where the server offers it, never for a guest);
        // "Change size instantly" only where Appearance → Size shows that switch (AppearancePane liveOffered)
        var liveOffered = win.app.settings.uiScaleLiveOptInOffered()
        // 12.2.3 (item G): Screen capture on Linux + Windows, Capture method on Windows only (ShareCaptureText.qml)
        var os = Qt.platform.os
        return all.filter(function (r) {
            var id = String(r.id)
            return win.paneKeys.indexOf(String(r.pane)) >= 0 && (id !== "appearance.app-size-live" || liveOffered)
                && (id !== "calls.share-capture" || os === "linux" || os === "windows")
                && (id !== "calls.share-capture-api" || os === "windows")
        })
    }
    property int selIndex: 0
    function openResult(i) { if (i >= 0 && i < win.results.length) win.jumpTo(String(win.results[i].id)) }
    property string _jumpId: ""
    function jumpTo(id) {
        var pane = String(win.app.settings.settingsPaneOf(id))
        if (pane.length === 0) return
        win.query = ""
        win.currentKey = win.normKey(pane)
        win._jumpId = id
        jumpT.restart()
    }
    Timer { id: jumpT; interval: 90; onTriggered: win._doJump() }
    function pageFor(key) {
        switch (key) {
        case "profile": return profilePage
        case "privacy": return privacyPage
        case "security": return securityPage
        case "invites": return invitesPage
        case "guests": return guestsPage
        case "audio": return audioPage
        case "calls": return callsPage
        case "appearance": return appearancePane.page
        case "notifications": return notifyPage
        case "shortcuts": return shortcutsPage
        case "overlay": return overlayPage
        case "games": return gamesPage
        case "about": return aboutPage
        }
        return null
    }
    // every item under `root` that carries a search anchor, in reading order
    function _anchors(root, out) {
        var kids = root.children
        for (var i = 0; i < kids.length; i++) {
            var k = kids[i]
            if ((k.anchorId !== undefined && String(k.anchorId).length > 0) || (k.anchorIds !== undefined && k.anchorIds.length > 0)) out.push(k)
            win._anchors(k, out)
        }
        return out
    }
    function _hasId(item, id) { return item.anchorId === id || (item.anchorIds !== undefined && item.anchorIds.indexOf(id) >= 0) }
    function _doJump() {
        var page = win.pageFor(win.currentKey)
        if (!page) return
        if (win.currentKey === "appearance") appearancePane.galleryOpen = false
        var list = win._anchors(page, [])
        var at = -1
        for (var i = 0; i < list.length; i++) if (win._hasId(list[i], win._jumpId)) { at = i; break }
        if (at < 0) return
        // a row shown only in some states (Speaker outputs to cancel while echo cancellation is off …): the nearest
        // visible row before it, which is the switch that shows it
        while (at >= 0 && !list[at].visible) at--
        if (at < 0) return
        var target = list[at]
        page.scrollToItem(target)
        if (typeof target.flash === "function") target.flash()
        console.log("[settings] jump " + win._jumpId + " → " + (target.anchorId || win._jumpId))
    }

    // ======================================================================================
    // Dialogs and popups of this window
    FileDialog {
        id: avatarDialog
        title: qsTr("Choose a photo")
        nameFilters: ["Images (*.png *.jpg *.jpeg *.gif *.webp)"]
        onAccepted: win.app.settings.setAvatar(selectedFile)
    }
    // 10.1 (TH-SET-17): the two destructive buttons go through the house confirm
    ConfirmDialog {
        id: removeAvatarConfirm
        app: win.app
        dialogTitle: qsTr("Remove your photo?")
        message: qsTr("Your picture comes off your profile for everyone.")
        confirmText: qsTr("Remove")
        destructive: true
        onConfirmed: win.app.settings.clearAvatar()
    }
    // P10 (Sunday QoL): Settings → Guests' Turn off / New link confirm (guests_ctl.rs view_json `confirm`)
    ConfirmDialog {
        id: guestsConfirmOff
        app: win.app
        readonly property var words: (win.app.mGuests && win.app.mGuests.confirm) ? win.app.mGuests && win.app.mGuests.confirm["off"] : null
        dialogTitle: guestsConfirmOff.words ? String(guestsConfirmOff.words.title) : ""
        message: guestsConfirmOff.words ? String(guestsConfirmOff.words.body) : ""
        confirmText: guestsConfirmOff.words ? String(guestsConfirmOff.words.confirm) : qsTr("OK")
        destructive: true
        onConfirmed: win.app.guestsCtl.turnOff()
    }
    ConfirmDialog {
        id: guestsConfirmLink
        app: win.app
        readonly property var words: (win.app.mGuests && win.app.mGuests.confirm) ? win.app.mGuests && win.app.mGuests.confirm["link"] : null
        dialogTitle: guestsConfirmLink.words ? String(guestsConfirmLink.words.title) : ""
        message: guestsConfirmLink.words ? String(guestsConfirmLink.words.body) : ""
        confirmText: guestsConfirmLink.words ? String(guestsConfirmLink.words.confirm) : qsTr("OK")
        destructive: false
        onConfirmed: win.app.guestsCtl.newLink()
    }
    ConfirmDialog {
        id: removeEmailConfirm
        property string address: ""
        app: win.app
        dialogTitle: qsTr("Remove this email address?")
        message: "Remove " + removeEmailConfirm.address + "? It's what lets you reset your password if you ever forget it."
        confirmText: qsTr("Remove")
        destructive: true
        onConfirmed: win.app.settings.removeEmail(removeEmailConfirm.address)
    }
    // Devices & security → the phone's "Trust…" (trust_device.rs; the web's TrustSheet)
    TrustDeviceDialog {
        id: trustDialog
        app: win.app
        onDone: (text) => { win.toast(text, "short"); win.app.settings.refresh() }
        onVerifyRequested: win.handOff("security", "verify")
    }
    // selfhost: Devices & security → Your account → Password → "Change…" (password.rs; the web's twin)
    ChangePasswordDialog {
        id: changePasswordDialog
        app: win.app
        onChanged: (text) => win.toast(text, "long")
    }
    // account safety: Devices & security → Your account → Delete my account → "Delete…"; deleted = sign out here
    DeleteAccountDialog {
        id: deleteAccountDialog
        app: win.app
        onDeleted: { win.close(); win.app.login.signOutDeleted() }
    }
    // 0.8.33: which outputs the echo canceller listens to (the call bar's popup, here in this window)
    EcOutputsPopup { id: ecPop; app: win.app; ctl: win.app.callctl }
    // the join sound's self-audible preview (the soundboard's publish path is silent outside a call)
    MediaPlayer {
        id: joinPreview
        audioOutput: AudioOutput { volume: 1.0 }
        property string playingUrl: ""
        onMediaStatusChanged: if (mediaStatus === MediaPlayer.EndOfMedia || mediaStatus === MediaPlayer.InvalidMedia) playingUrl = ""
        onErrorOccurred: function (err, msg) { console.warn("[joinsound] preview error:", err, msg); playingUrl = "" }
        function toggle(url) {
            if (!url || url.length === 0) return
            if (playingUrl === url) { stop(); playingUrl = ""; return }
            var clip = String(win.app.soundboardClipUrl(url))   // via the clip cache; "" = not ours (M9): nothing plays
            stop(); if (clip.length === 0) { playingUrl = ""; return }
            // server 0.3.4: QtMultimedia can't send the bearer — play what resolveClip answers (a signed link for a
            // myinstants sound)
            playingUrl = url
            win.app.soundboardCtl.resolveClip(url)
        }
    }
    Connections {
        target: (win.app && win.app.soundboardCtl) ? win.app.soundboardCtl : null
        function onClipResolved(sourceUrl, playUrl) {
            if (String(sourceUrl) !== joinPreview.playingUrl || joinPreview.playingUrl.length === 0) return
            if (String(playUrl).length === 0) { joinPreview.playingUrl = ""; return }
            joinPreview.source = String(playUrl); joinPreview.play()
        }
    }

    // GUI-verification hooks (screenshot automation, like Main.qml's --tinhat-pane):
    //   --tinhat-settings-search=<q>   types <q> into the search once the window shows
    //   --tinhat-settings-jump=<id>    jumps to a row (the flash) once the window shows
    //   --tinhat-settings-draft[=<name>]  puts an unsaved display name (and about line) in the Profile draft (the save bar)
    readonly property var _hooks: {
        var a = Qt.application.arguments, o = ({})
        for (var i = 0; i < a.length; i++) {
            var s = String(a[i])
            if (s.indexOf("--tinhat-settings-search=") === 0) o.search = s.substring("--tinhat-settings-search=".length)
            else if (s.indexOf("--tinhat-settings-jump=") === 0) o.jump = s.substring("--tinhat-settings-jump=".length)
            else if (s === "--tinhat-settings-draft") o.draft = true
            else if (s.indexOf("--tinhat-settings-draft=") === 0) { o.draft = true; o.draftName = s.substring("--tinhat-settings-draft=".length) }
        }
        return o
    }
    property bool _hooksDone: false
    Timer {
        id: hookT
        interval: 1500
        running: win.visible && !win._hooksDone && (win._hooks.search !== undefined || win._hooks.jump !== undefined || win._hooks.draft === true)
        onTriggered: {
            win._hooksDone = true
            if (win._hooks.draft === true) {
                if (win._hooks.draftName !== undefined) { nameField.text = win._hooks.draftName; bioField.text = "" }
                else { nameField.text = (win.sName.length > 0 ? win.sName : "Me") + " (new)"; bioField.text = qsTr("Trying out the new Settings window") }
            }
            if (win._hooks.search !== undefined) { searchField.forceActiveFocus(); win.query = win._hooks.search }
            if (win._hooks.jump !== undefined) win.jumpTo(win._hooks.jump)
        }
    }

    // ---- small house pieces ----
    // a destructive action as an outlined button (settings.danger.*): Sign out, Revoke, Remove
    component DangerButton: ThButton {
        id: db
        flat: true
        background: Rectangle {
            radius: Tokens.radius
            color: db.pressed ? Th.buttonGhostBgPressed : (db.hovered ? Th.buttonGhostBgHover : "transparent")
            border.width: db.visualFocus ? Tokens.focusRingWidth : 1
            border.color: db.visualFocus ? Th.buttonBorderFocus : Th.settingsDangerBorder
        }
        contentItem: Text {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            text: db.text
            font: db.font
            color: Th.settingsDangerFg
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
    }
    // a live level meter at a fixed height (the rows do not jump while it moves)
    component MeterBox: Item {
        id: mb
        property real level: 0
        property bool live: false
        implicitWidth: 16 * 7
        implicitHeight: 38
        Layout.preferredHeight: 38
        LevelMeter { anchors.verticalCenter: parent.verticalCenter; level: mb.level; barColor: Th.settingsMeterFill; opacity: mb.live ? 1 : 0.35 }
    }

    // ======================================================================================
    FocusScope {
        id: rootScope
        anchors.fill: parent
        focus: true
        // Ctrl+F is this window's: claim it before any Find shortcut of the app (a Kirigami search field's) takes it
        Keys.onShortcutOverride: (event) => {
            if (event.key === Qt.Key_F && (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) === Qt.ControlModifier)
                event.accepted = true
        }
        Keys.onPressed: (event) => {
            var mods = event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)
            if (event.key === Qt.Key_Escape) {
                event.accepted = true
                if (win.searching) { win.query = ""; searchField.forceActiveFocus() }
                else win.close()
            } else if ((event.key === Qt.Key_F && mods === Qt.ControlModifier) || (event.text === "/" && mods === 0)) {
                event.accepted = true
                searchField.forceActiveFocus(); searchField.selectAll()
            }
        }

        RowLayout {
            anchors.fill: parent
            spacing: 0

            // ---- rail -------------------------------------------------------------------------------------------
            Rectangle {
                Layout.preferredWidth: 240
                Layout.fillHeight: true
                color: Th.settingsWindowRailBg
                Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Th.settingsWindowRailDivider }

                // search field (§3): 34 tall, radius 8, magnifier, clear ✕ while non-empty
                Rectangle {
                    id: searchBox
                    x: 12; y: 12
                    width: parent.width - 24 - 1
                    height: 34
                    radius: Tokens.radius
                    color: Th.settingsSearchBg
                    border.width: 1
                    border.color: searchField.activeFocus ? Th.settingsSearchBorderFocus : Th.settingsSearchBorder
                    ThIcon {
                        x: 10
                        anchors.verticalCenter: parent.verticalCenter
                        width: 16; height: 16
                        app: win.app
                        name: "edit-find-symbolic"
                        color: Th.settingsSearchIcon
                    }
                    T.TextField {
                        id: searchField
                        x: 32
                        width: parent.width - 32 - (clearBtn.visible ? 30 : 8)
                        height: parent.height
                        verticalAlignment: Text.AlignVCenter
                        color: Th.settingsSearchFg
                        selectionColor: Th.inputSelectionBg
                        selectedTextColor: Th.inputSelectionFg
                        selectByMouse: true
                        font.pixelSize: Math.round(13 * Th.textScale)
                        placeholderText: qsTr("Search settings")
                        Accessible.name: "Search settings"
                        onTextEdited: win.query = text
                        Text {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            anchors.fill: parent
                            verticalAlignment: Text.AlignVCenter
                            visible: searchField.length === 0 && !searchField.preeditText
                            text: searchField.placeholderText
                            color: Th.settingsSearchPlaceholderFg
                            font: searchField.font
                            elide: Text.ElideRight
                        }
                        Keys.onDownPressed: (event) => { if (win.searching) { win.selIndex = Math.min(win.results.length - 1, win.selIndex + 1); resultsList.positionViewAtIndex(win.selIndex, ListView.Contain) } else rail.forceActiveFocus() }
                        Keys.onUpPressed: (event) => { if (win.searching) { win.selIndex = Math.max(0, win.selIndex - 1); resultsList.positionViewAtIndex(win.selIndex, ListView.Contain) } }
                        Keys.onReturnPressed: win.openResult(win.selIndex)
                        Keys.onEnterPressed: win.openResult(win.selIndex)
                    }
                    ThToolButton {
                        id: clearBtn
                        anchors.right: parent.right
                        anchors.rightMargin: 3
                        anchors.verticalCenter: parent.verticalCenter
                        implicitWidth: 26; implicitHeight: 26
                        visible: searchField.text.length > 0
                        app: win.app
                        iconName: "window-close-symbolic"
                        iconSize: 14
                        iconColor: Th.settingsSearchIcon
                        tip: qsTr("Clear the search")
                        onClicked: { win.query = ""; searchField.forceActiveFocus() }
                    }
                }

                Flickable {
                    id: railFlick
                    anchors.top: searchBox.bottom
                    anchors.bottom: parent.bottom
                    width: parent.width - 1
                    clip: true
                    contentHeight: rail.implicitHeight + 12
                    boundsBehavior: Flickable.StopAtBounds
                    Controls.ScrollBar.vertical: FoxScrollBar { app: win.app }
                    ColumnLayout {
                        id: rail
                        x: 12
                        width: railFlick.width - 24
                        spacing: 0
                        focus: true
                        Keys.onUpPressed: { var ks = win.paneKeys, i = ks.indexOf(win.currentKey); win.query = ""; win.currentKey = ks[(i + ks.length - 1) % ks.length] }
                        Keys.onDownPressed: { var ks = win.paneKeys, i = ks.indexOf(win.currentKey); win.query = ""; win.currentKey = ks[(i + 1) % ks.length] }
                        Repeater {
                            model: win.groups
                            delegate: ColumnLayout {
                                id: grp
                                required property var modelData
                                Layout.fillWidth: true
                                spacing: 0
                                visible: grp.modelData.keys.some(function (k) { return win.paneKeys.indexOf(k) >= 0 })
                                Controls.Label {
                                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                    Layout.fillWidth: true
                                    Layout.topMargin: Tokens.space8
                                    Layout.bottomMargin: Tokens.space3
                                    leftPadding: Tokens.space5
                                    text: String(grp.modelData.g).toUpperCase()
                                    color: Th.settingsGroupFg
                                    font.pixelSize: Math.round(11 * Th.textScale)
                                    font.weight: Font.DemiBold
                                    font.letterSpacing: 0.6
                                }
                                Repeater {
                                    model: grp.modelData.keys
                                    delegate: T.ItemDelegate {
                                        id: railItem
                                        required property string modelData
                                        readonly property var info: win.paneInfo[railItem.modelData]
                                        readonly property bool selected: !win.searching && win.currentKey === railItem.modelData
                                        Layout.fillWidth: true
                                        Layout.bottomMargin: Tokens.space1
                                        visible: win.paneKeys.indexOf(railItem.modelData) >= 0
                                        implicitHeight: 36
                                        hoverEnabled: true
                                        focusPolicy: Qt.TabFocus
                                        leftPadding: Tokens.space5
                                        rightPadding: Tokens.space5
                                        Accessible.name: railItem.info.t
                                        Accessible.description: railItem.info.d
                                        onClicked: { win.query = ""; win.currentKey = railItem.modelData; rail.forceActiveFocus() }
                                        contentItem: RowLayout {
                                            spacing: Tokens.space5
                                            ThIcon {
                                                Layout.preferredWidth: 18; Layout.preferredHeight: 18
                                                app: win.app
                                                name: railItem.info.i
                                                color: railItem.selected ? Th.settingsRailItemFgSelected : Th.settingsRailItemFg
                                                hovered: railItem.hovered
                                                active: railItem.selected
                                            }
                                            Controls.Label {
                                                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                                Layout.fillWidth: true
                                                text: railItem.info.t
                                                color: railItem.selected ? Th.settingsRailItemFgSelected : Th.settingsRailItemFg
                                                font.pixelSize: Math.round(13 * Th.textScale)
                                                font.weight: railItem.selected ? Font.DemiBold : Font.Normal
                                            }
                                        }
                                        background: Rectangle {
                                            radius: Tokens.radius
                                            color: railItem.selected ? Th.settingsRailItemBgSelected
                                                 : railItem.hovered ? Th.settingsRailItemBgHover : "transparent"
                                            border.width: railItem.visualFocus ? 1 : 0
                                            border.color: Th.settingsRailItemBorderFocus
                                            Behavior on color { ColorAnimation { duration: Motion.dur } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    FoxWheel {}
                }
            }

            // ---- content ----------------------------------------------------------------------------------------
            Item {
                id: contentArea
                Layout.fillWidth: true
                Layout.fillHeight: true

                // ================================ search results ================================
                ListView {
                    id: resultsList
                    visible: win.searching
                    x: 28
                    width: win.innerWidth
                    height: parent.height
                    topMargin: Tokens.space12
                    bottomMargin: 32
                    clip: true
                    model: win.results
                    spacing: Tokens.space1
                    currentIndex: win.selIndex
                    boundsBehavior: Flickable.StopAtBounds
                    Controls.ScrollBar.vertical: FoxScrollBar { app: win.app }
                    header: ColumnLayout {
                        width: resultsList.width
                        spacing: Tokens.space2
                        Controls.Label {
                            Layout.fillWidth: true
                            text: qsTr("Search results")
                            color: Th.settingsPaneTitleFg
                            font.pixelSize: Math.round(22 * Th.textScale)
                            font.weight: Font.DemiBold
                        }
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            Layout.fillWidth: true
                            Layout.bottomMargin: Tokens.space8
                            text: win.results.length === 0 ? "No settings match “" + win.query.trim() + "”."
                                                           : (win.results.length === 1 ? "1 setting matches" : win.results.length + " settings match")
                                                             + " “" + win.query.trim() + "”."
                            color: win.results.length === 0 ? Th.settingsResultEmptyFg : Th.settingsPaneDescriptionFg
                            font.pixelSize: Math.round(13 * Th.textScale)
                            wrapMode: Text.Wrap
                        }
                    }
                    delegate: Rectangle {
                        id: res
                        required property var modelData
                        required property int index
                        width: resultsList.width
                        height: 44
                        radius: Tokens.radius
                        color: (resMa.containsMouse || win.selIndex === res.index) ? Th.settingsResultBgHover : "transparent"
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: Tokens.space6
                            anchors.rightMargin: Tokens.space6
                            spacing: Tokens.space6
                            ThIcon {
                                Layout.preferredWidth: 18; Layout.preferredHeight: 18
                                app: win.app
                                name: win.paneInfo[res.modelData.pane] ? win.paneInfo[res.modelData.pane].i : ""
                                color: Th.settingsResultPathFg
                                hovered: resMa.containsMouse
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 1
                                Controls.Label {
                                    Layout.fillWidth: true
                                    text: String(res.modelData.labelHtml)
                                    textFormat: Text.StyledText
                                    color: Th.settingsResultFg
                                    font.pixelSize: Math.round(14 * Th.textScale)
                                    elide: Text.ElideRight
                                }
                                Controls.Label {
                                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                    Layout.fillWidth: true
                                    text: res.modelData.paneTitle + " › " + res.modelData.section
                                    color: Th.settingsResultPathFg
                                    font.pixelSize: Math.round(12 * Th.textScale)
                                    elide: Text.ElideRight
                                }
                            }
                        }
                        MouseArea {
                            id: resMa
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: win.openResult(res.index)
                        }
                    }
                    FoxWheel {}
                }

                // ================================ Profile ================================
                SettingsPage {
                    id: profilePage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "profile"
                    app: win.app
                    title: win.paneInfo.profile.t
                    description: win.paneInfo.profile.d
                    bottomSpace: win.saveBarShown ? 72 : 0

                    SettingsSection {
                        SettingsRow {
                            app: win.app
                            anchorId: "profile.photo"
                            label: win.sName.length > 0 ? win.sName : win.app.localpart(win.sUserId)
                            labelMxid: win.sUserId   // mini games v1: your own prestige token (your own server)
                            labelPixelSize: 17
                            labelWeight: Font.DemiBold
                            description: win.sUserId
                            leading: Avatar {
                                Layout.preferredWidth: 72; Layout.preferredHeight: 72
                                app: win.app
                                size: 72
                                name: win.sName.length > 0 ? win.sName : win.app.localpart(win.sUserId)
                                seed: win.sUserId
                                imageSource: win.sAvatar
                            }
                            trailing: [
                                ThButton { app: win.app; text: qsTr("Change photo…"); icon.name: "insert-image-symbolic"; enabled: !win.sBusy; onClicked: avatarDialog.open() },
                                ThButton { app: win.app; flat: true; text: qsTr("Remove"); visible: win.sAvatar.length > 0; enabled: !win.sBusy; onClicked: removeAvatarConfirm.open() },
                                // A02.4 (Sunday QoL): your address, to give a friend — not only inside the people pickers
                                ThButton { app: win.app; flat: true; text: qsTr("Copy my address"); icon.name: "edit-copy-symbolic"; onClicked: { win.app.copyToClipboard(win.sUserId); win.app.settingsToast("Copied your address", 2000) } }
                            ]
                        }
                    }
                    SettingsSection {
                        title: qsTr("Profile")
                        SettingsRow {
                            app: win.app
                            anchorId: "profile.display-name"
                            label: qsTr("Display name")
                            description: qsTr("What people see next to your messages.")
                            ThTextField {
                                id: nameField
                                Layout.fillWidth: true
                                enabled: !win.sBusy
                                placeholderText: qsTr("Your name")
                                maximumLength: 255
                                Accessible.name: "Display name"
                                onAccepted: win.saveProfile()
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "profile.about-me"
                            label: qsTr("About me")
                            description: qsTr("A short line other people can see on your profile.")
                            ThTextField {
                                id: bioField
                                Layout.fillWidth: true
                                enabled: !win.sBusy
                                placeholderText: qsTr("Say something about yourself")
                                Accessible.name: "About me"
                                onAccepted: win.saveProfile()
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "profile.colour"
                            label: qsTr("Your colour")
                            description: qsTr("A personal colour for your profile card.")
                            trailing: [
                                Repeater {
                                    // the colours people pick are wire data (other people's UI paints them)
                                    model: ["#7aa2f7", "#bb9af7", "#9ece6a", "#e0af68", "#f7768e", "#2ac3de"]   // theme-lint: ok content: profile colour choices
                                    delegate: Rectangle {
                                        id: sw
                                        required property string modelData
                                        readonly property bool picked: win.dAccent.toLowerCase() === sw.modelData
                                        implicitWidth: 26; implicitHeight: 26
                                        radius: 13
                                        color: sw.modelData
                                        border.width: sw.picked ? 3 : 1
                                        border.color: sw.picked ? Th.settingsSwatchBorderSelected : Th.settingsSwatchBorder
                                        Accessible.role: Accessible.RadioButton
                                        Accessible.name: "Colour " + sw.modelData
                                        MouseArea {
                                            anchors.fill: parent
                                            enabled: !win.sBusy
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: win.dAccent = sw.modelData
                                        }
                                    }
                                },
                                ThButton { app: win.app; flat: true; text: qsTr("Clear"); visible: win.dAccent.length > 0; enabled: !win.sBusy; onClicked: win.dAccent = "" }
                            ]
                        }
                    }
                    SettingsSection {
                        visible: win.app.serverSoundboard   // selfhost: the soundboard hosts join sounds
                        title: qsTr("Join sound")
                        hint: qsTr("Played for everyone already in a call when you join — trimmed to 3 seconds, at their soundboard volume, so people can turn it down.")
                        SettingsRow {
                            app: win.app
                            anchorId: "profile.join-sound"
                            label: qsTr("Join sound")
                            description: qsTr("Pick one of your sounds, or search for a new one.")
                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Tokens.space4
                                ThComboBox {
                                    id: joinSoundBox
                                    Layout.fillWidth: true
                                    enabled: !win.sBusy
                                    textRole: "name"
                                    Accessible.name: "Join sound"
                                    // your personal sounds + an explicit "none"; a set-but-unlisted sound never reads as "No join sound"
                                    model: {
                                        var out = [{ name: "No join sound", url: "" }], found = false
                                        var ps = win.app.mPersonalSounds || []
                                        for (var i = 0; i < ps.length; i++) {
                                            var u = ps[i].sourceUrl || ps[i].url || ""
                                            out.push({ name: ps[i].name || "Sound " + (i + 1), url: u })
                                            if (u === win.sJoinSound) found = true
                                        }
                                        if (!found && win.sJoinSound.length > 0) out.push({ name: "Current join sound", url: win.sJoinSound })
                                        return out
                                    }
                                    currentIndex: {
                                        for (var i = 0; i < model.length; i++) if (model[i].url === win.sJoinSound) return i
                                        return 0
                                    }
                                    onActivated: (i) => { joinPreview.stop(); joinPreview.playingUrl = ""; win.app.settings.saveJoinSound(model[i].url) }
                                }
                                ThButton {
                                    app: win.app
                                    readonly property bool playing: joinPreview.playingUrl === win.sJoinSound && win.sJoinSound.length > 0
                                    text: playing ? qsTr("Stop") : qsTr("Preview")
                                    icon.name: playing ? "media-playback-stop" : "media-playback-start"
                                    enabled: win.sJoinSound.length > 0
                                    onClicked: joinPreview.toggle(win.sJoinSound)
                                }
                            }
                            // The same search the soundboard has (myinstants via the proxy)
                            ThTextField {
                                id: joinSearchField
                                Layout.fillWidth: true
                                enabled: !win.sBusy
                                placeholderText: qsTr("Search sound effects…")
                                Accessible.name: "Search sound effects"
                                onTextChanged: win.app.joinSoundCtl.search(text)
                            }
                            Controls.Label {
                                Layout.fillWidth: true
                                visible: win.app.mJoinSoundSearching || (joinSearchField.text.length > 0 && win.app.mJoinSoundSearch.length === 0)
                                text: win.app.mJoinSoundSearching ? qsTr("Searching…") : qsTr("No results")
                                color: Th.settingsHintFg
                                font.pixelSize: Math.round(12 * Th.textScale)
                            }
                            ListView {
                                id: joinResults
                                Controls.ScrollBar.vertical: FoxScrollBar {}
                                Layout.fillWidth: true
                                Layout.preferredHeight: Math.min(win.app.mJoinSoundSearch.length, 5) * 38
                                visible: joinSearchField.text.length > 0 && win.app.mJoinSoundSearch.length > 0
                                clip: true
                                interactive: contentHeight > height
                                model: win.app.mJoinSoundSearch
                                spacing: Tokens.space1
                                delegate: Rectangle {
                                    id: jsRow
                                    required property var modelData
                                    readonly property string jsUrl: modelData.url || ""
                                    readonly property bool jsPlaying: jsUrl.length > 0 && jsUrl === joinPreview.playingUrl
                                    readonly property bool jsChosen: jsUrl.length > 0 && jsUrl === win.sJoinSound
                                    width: ListView.view.width
                                    height: 36
                                    radius: Tokens.radius
                                    color: jsPlaying ? Th.settingsSoundRowBgActive : (jsMa.containsMouse ? Th.settingsSoundRowBgHover : "transparent")
                                    MouseArea {
                                        id: jsMa
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: joinPreview.toggle(jsRow.jsUrl)   // a row click auditions it; again stops
                                    }
                                    RowLayout {
                                        anchors.fill: parent
                                        anchors.leftMargin: Tokens.space4
                                        anchors.rightMargin: Tokens.space2
                                        spacing: Tokens.space4
                                        ThIcon {
                                            Layout.preferredWidth: 16; Layout.preferredHeight: 16
                                            app: win.app
                                            name: jsRow.jsPlaying ? "media-playback-stop" : "media-playback-start"
                                            color: jsRow.jsPlaying ? Th.settingsSoundRowIconActive : Th.settingsSoundRowIcon
                                        }
                                        Controls.Label {
                                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                            Layout.fillWidth: true
                                            text: jsRow.modelData.name || jsRow.jsUrl
                                            color: Th.settingsSoundRowFg
                                            font.pixelSize: Math.round(13 * Th.textScale)
                                            elide: Text.ElideRight
                                        }
                                        ThButton {
                                            app: win.app
                                            flat: true
                                            implicitHeight: 28
                                            text: jsRow.jsChosen ? qsTr("Join sound") : qsTr("Use")
                                            icon.name: jsRow.jsChosen ? "checkmark-symbolic" : ""
                                            enabled: !jsRow.jsChosen && jsRow.jsUrl.length > 0
                                            // added to My sounds as well, so it keeps a name in the picker (and the soundboard)
                                            onClicked: {
                                                var known = false, ps = win.app.mPersonalSounds || []
                                                for (var i = 0; i < ps.length; i++) if ((ps[i].sourceUrl || ps[i].url || "") === jsRow.jsUrl) { known = true; break }
                                                if (!known) win.app.soundboardCtl.addPersonalSound(jsRow.modelData.name || "Sound", jsRow.jsUrl, jsRow.modelData.emoji || "",
                                                                                                   Math.floor(Number(jsRow.modelData.duration) || 0))
                                                win.app.settings.saveJoinSound(jsRow.jsUrl)
                                                win.sJoinSound = jsRow.jsUrl
                                            }
                                        }
                                    }
                                }
                                FoxWheel {}
                            }
                            Controls.Label {
                                Layout.fillWidth: true
                                visible: (win.app.mPersonalSounds || []).length === 0 && joinSearchField.text.length === 0
                                text: qsTr("Search above to find a sound, or add some to your soundboard first.")
                                color: Th.settingsHintFg
                                font.pixelSize: Math.round(12 * Th.textScale)
                                wrapMode: Text.Wrap
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Email address")
                        hint: qsTr("Used to reset your password if you ever lose it. Only the server sees it.")
                        Repeater {
                            model: win.emailList
                            delegate: SettingsRow {
                                required property var modelData
                                app: win.app
                                iconName: "mail-message-symbolic"
                                label: modelData.address || ""
                                trailing: DangerButton { app: win.app; text: qsTr("Remove"); enabled: !win.sBusy; onClicked: { removeEmailConfirm.address = modelData.address; removeEmailConfirm.open() } }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "profile.email"
                            label: win.emailList.length > 0 ? qsTr("Add another address") : qsTr("Add an address")
                            description: (win.app.settings.emailStatus || "").length > 0 ? win.app.settings.emailStatus : qsTr("We mail you a link to confirm it.")
                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Tokens.space4
                                ThTextField {
                                    id: emailField
                                    Layout.fillWidth: true
                                    placeholderText: qsTr("you@example.com")
                                    enabled: !win.sBusy
                                    inputMethodHints: Qt.ImhEmailCharactersOnly | Qt.ImhNoAutoUppercase
                                    Accessible.name: "Email address"
                                    onAccepted: if (text.indexOf("@") > 0) win.app.settings.addEmail(text)
                                }
                                GlowButton {
                                    app: win.app
                                    text: "Add"
                                    busy: win.sBusy
                                    enabled: !win.sBusy && emailField.text.indexOf("@") > 0
                                    onClicked: win.app.settings.addEmail(emailField.text)
                                }
                            }
                        }
                        // the homeserver mails a link, then wants the account password before it binds the address
                        SettingsRow {
                            app: win.app
                            visible: win.app.settings.emailPending
                            label: qsTr("Confirm your address")
                            description: qsTr("Click the link we mailed you, then enter your password here.")
                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Tokens.space4
                                ThTextField {
                                    id: emailPwField
                                    Layout.fillWidth: true
                                    placeholderText: qsTr("Your password")
                                    echoMode: TextInput.Password
                                    enabled: !win.sBusy
                                    Accessible.name: "Your password, to confirm"
                                    onAccepted: { win.app.settings.confirmEmail(text); text = "" }
                                }
                                GlowButton {
                                    app: win.app
                                    text: qsTr("Confirm")
                                    busy: win.sBusy
                                    enabled: !win.sBusy && emailPwField.text.length > 0
                                    onClicked: { win.app.settings.confirmEmail(emailPwField.text); emailPwField.text = "" }
                                }
                            }
                        }
                    }
                }

                // ================================ Privacy ================================
                // Everything here is the user's choice and nothing on this pane phones home: the recording opt-out is a
                // flag other clients honour, diagnostics only ever writes a file they can read.
                SettingsPage {
                    id: privacyPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "privacy"
                    app: win.app
                    title: win.paneInfo.privacy.t
                    description: win.paneInfo.privacy.d

                    // 10.6 (docs/REACH.md §2.7 + A2.1 + A3): opt-in presence, off by default; the switch is the only
                    // thing that ever writes the choice (A2.2)
                    SettingsSection {
                        visible: win.app.serverOn("presence")   // selfhost: Reach statuses are the server's
                        title: qsTr("Your status")
                        hint: qsTr("Turning it off stops it at once — it leaves other people's screens within about 20 seconds and nothing is kept. Messages, typing and read receipts are separate; other chat apps may share a status on their own.")
                        SettingsRow {
                            app: win.app
                            anchorId: "privacy.share-status"
                            label: win.app.mPresenceTurningOff ? qsTr("Turning off…") : qsTr("Share my status")
                            description: qsTr("Off by default. On: people who share a room with you see Online, Away or In a call — never a last-seen time or what you're doing.")
                            toggle: shareStatusSw
                            trailing: ThSwitch {
                                id: shareStatusSw
                                Accessible.name: "Share my status"
                                checked: win.app.mPresenceSharing
                                enabled: win.app.mPresenceKnown && !win.app.mPresenceBusy && !win.app.mPresenceTurningOff
                                onToggled: { win.app.presenceCtl.chooseSharing(checked); checked = Qt.binding(() => win.app.mPresenceSharing) }
                            }
                        }
                        // A2.15: what the SERVER shows others (your own entry), never a local guess
                        SettingsRow {
                            app: win.app
                            visible: win.app.mPresenceSharing
                            label: qsTr("Others see you as")
                            trailing: [
                                PresenceLine {
                                    app: win.app
                                    pres: win.app.presenceOf(win.app.mUserId)
                                    roomName: (win.app.mPresenceMine === "call" && win.app.mPresenceMyRoom.length > 0) ? win.app.roomNameOf(win.app.mPresenceMyRoom) : ""
                                    pointSize: Kirigami.Theme.defaultFont.pointSize
                                    textColor: Th.settingsPresenceFg
                                },
                                Controls.Label {
                                    visible: win.app.presenceOf(win.app.mUserId) === null
                                    text: qsTr("checking…")
                                    color: Th.settingsLabelFg
                                    font.italic: true
                                }
                            ]
                        }
                    }
                    // A7 (docs/REACH.md): the time zone People's clocks shows — opt-OUT, on by default (the web's
                    // TimeZoneSection); absent after the first sync = the first-run write is on its way, so it reads on
                    SettingsSection {
                        visible: win.app.serverOn("presence")   // selfhost: People's clocks ride on Reach
                        title: qsTr("Time zone")
                        SettingsRow {
                            app: win.app
                            anchorId: "privacy.share-time-zone"
                            label: qsTr("Share my time zone")
                            description: qsTr("Others see your local time in People's clocks.")
                            toggle: shareTzSw
                            trailing: ThSwitch {
                                id: shareTzSw
                                readonly property var tzv: { try { return JSON.parse(String(win.app.presenceCtl.tzJson || "{}")) } catch (e) { return ({}) } }
                                readonly property bool on: shareTzSw.tzv.share === true || ((shareTzSw.tzv.share === null || shareTzSw.tzv.share === undefined) && shareTzSw.tzv.known === true)
                                Accessible.name: "Share my time zone"
                                checked: shareTzSw.on
                                enabled: shareTzSw.tzv.known === true && shareTzSw.tzv.busy !== true
                                onToggled: { win.app.presenceCtl.tzShare(checked); checked = Qt.binding(() => shareTzSw.on) }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "privacy.time-zone"
                            label: qsTr("Your time zone")
                            description: String(shareTzSw.tzv.error || "")
                            descriptionColor: Th.statusErrorFg
                            trailing: ThComboBox {
                                id: tzCombo
                                Layout.preferredWidth: 240
                                readonly property var tzv: shareTzSw.tzv
                                readonly property string picked: (tzCombo.tzv.share !== null && tzCombo.tzv.share !== undefined && tzCombo.tzv.auto === false) ? String(tzCombo.tzv.tz || "") : ""
                                readonly property var list: { try { return JSON.parse(String(win.app.presenceCtl.tzChoices())) } catch (e) { return [] } }
                                readonly property var choices: {
                                    var out = [""], known = false
                                    for (var i = 0; i < tzCombo.list.length; ++i) { out.push(tzCombo.list[i].tz); if (tzCombo.list[i].tz === tzCombo.picked) known = true }
                                    if (tzCombo.picked.length > 0 && !known) out.push(tzCombo.picked)
                                    return out
                                }
                                model: tzCombo.choices.map(function (z) {
                                    if (z.length > 0) return String(win.app.presenceCtl.tzChoiceText(z))
                                    var dev = String(tzCombo.tzv.device || "")
                                    return dev.length > 0 ? "Automatic (" + String(win.app.presenceCtl.tzChoiceText(dev)) + ")" : "Automatic"
                                })
                                currentIndex: Math.max(0, tzCombo.choices.indexOf(tzCombo.picked))
                                enabled: tzCombo.tzv.known === true && tzCombo.tzv.busy !== true
                                Accessible.name: "Your time zone"
                                onActivated: (i) => win.app.presenceCtl.tzPick(tzCombo.choices[i])
                            }
                        }
                    }
                    SettingsSection {
                        visible: win.app.serverMemories   // selfhost: only where the server records
                        title: qsTr("Call recordings")
                        SettingsRow {
                            app: win.app
                            anchorId: "privacy.never-record"
                            label: qsTr("Never record me")
                            description: qsTr("When a call is recorded (🔴 REC in everyone's call header), your camera, screen shares and voice are left out. Changes apply at once, also during a call.")
                            toggle: recordSw
                            trailing: ThSwitch {
                                id: recordSw
                                Accessible.name: "Never record me"
                                checked: win.app.settings.recordOptout
                                onToggled: win.app.settings.applyRecordOptout(checked)
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Diagnostics")
                        // P18: no on/off switch any more (it gated nothing but this button); nothing is collected in the
                        // background either way — the report is made only when you press the button
                        SettingsRow {
                            app: win.app
                            anchorId: "privacy.diagnostics"
                            label: qsTr("Create a report")
                            description: win.app.diagnostics.status.length > 0 ? win.app.diagnostics.status
                                : qsTr("Writes a text file to your home folder: your app log with tokens and keys stripped, plus your audio and video settings. Read it, then send it to your server's owner if you like. Messages are never logged.")
                            trailing: [
                                ThButton { app: win.app; text: "Create report"; onClicked: win.app.diagnostics.createReport() },
                                ThButton { app: win.app; flat: true; text: qsTr("Open report"); visible: win.app.diagnostics.reportPath.length > 0; onClicked: LinkGate.openLocal("file://" + win.app.diagnostics.reportPath) }
                            ]
                        }
                    }
                    SettingsSection {
                        visible: win.app.serverOn("reports")   // selfhost: only where the server's owner takes logs
                        title: qsTr("Automatic log sharing")
                        SettingsRow {
                            app: win.app
                            anchorId: "privacy.log-sharing"
                            label: qsTr("Send my debug logs automatically")
                            description: qsTr("On startup, uploads the previous session's app log to your server's owner so bugs get fixed. Tokens, keys and IP addresses are stripped first; messages are never logged. Off takes effect at once.")
                            toggle: logshipSw
                            trailing: ThSwitch {
                                id: logshipSw
                                Accessible.name: "Send my debug logs automatically"
                                // 10.1 (TH-PREF-22): only a recorded YES shows as on; -1 (never asked) is off
                                checked: win.app.mLogship === 1
                                onToggled: { win.app.settings.applyLogship(checked); win.app.mLogship = checked ? 1 : 0 }
                            }
                        }
                    }
                    // account safety (safety.rs; the web's IgnoredPeopleSection): the people I ignore, each with Stop
                    // ignoring, or "You aren't ignoring anyone."
                    SettingsSection {
                        id: ignoredSection
                        readonly property var list: { try { return JSON.parse(String(win.app.settings.ignoredJson || "[]")) } catch (e) { return [] } }
                        title: String(win.app.safety.w.ignoredSection || "Ignored people")
                        hint: String(win.app.safety.w.ignoredSectionHint || "")
                        SettingsRow {
                            visible: ignoredSection.list.length === 0
                            app: win.app
                            anchorId: "privacy.ignored"
                            label: String(win.app.safety.w.ignoredEmpty || "")
                        }
                        Repeater {
                            model: ignoredSection.list
                            SettingsRow {
                                required property var modelData
                                required property int index
                                app: win.app
                                anchorId: index === 0 ? "privacy.ignored" : ""
                                iconName: "dialog-cancel-symbolic"
                                label: win.app.localpart(String(modelData))
                                labelMxid: String(modelData)   // mini games v1: their prestige token (your own server)
                                description: String(modelData)
                                trailing: ThButton {
                                    app: win.app
                                    text: String(win.app.safety.w.unignore || "Stop ignoring")
                                    onClicked: win.app.safety.setIgnored(String(modelData), win.app.localpart(String(modelData)), false)
                                }
                            }
                        }
                    }
                }

                // ================================ Devices & security ================================
                SettingsPage {
                    id: securityPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "security"
                    app: win.app
                    title: win.paneInfo.security.t
                    description: win.paneInfo.security.d

                    SettingsSection {
                        title: qsTr("This device")
                        // fix/verify-request: a wrong clock silently breaks verifying with your other devices
                        SettingsRow {
                            app: win.app
                            anchorId: "security.clock"
                            visible: win.app.login.clockNote.length > 0
                            iconName: "dialog-warning"
                            iconColor: Th.stateWarning
                            label: qsTr("Clock")
                            description: win.app.login.clockNote
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "security.verification"
                            iconName: win.sXsign ? "security-high-symbolic" : "security-low-symbolic"
                            iconColor: win.sXsign ? Th.settingsSuccessFg : Th.settingsErrorFg
                            label: qsTr("Verification")
                            chip: win.sXsign ? "Verified" : ""
                            description: win.sXsign ? qsTr("This device is verified — it can read your encrypted messages.")
                                                    : qsTr("Not verified — encrypted messages can't be read here yet.")
                            trailing: ThButton { app: win.app; highlighted: true; text: qsTr("Verify…"); visible: !win.sXsign; onClicked: win.handOff("security", "verify") }   // 10.1 (TH-SET-11)
                        }
                        // 10.1 (TH-SET-03 / TH-GAP-03): login.setUpRecovery asks for the account password and shows the
                        // recovery key once (the verify dialog carries the progress)
                        SettingsRow {
                            id: backupRow
                            property bool setupOpen: false
                            app: win.app
                            anchorId: "security.key-backup"
                            iconName: win.sBackup ? "backup-symbolic" : "dialog-warning"
                            iconColor: win.sBackup ? Th.settingsSuccessFg : Th.stateWarning
                            label: qsTr("Key backup")
                            chip: win.sBackup ? "On" : ""
                            description: win.sBackup ? qsTr("Your encrypted history is saved on the server, so a new device can read it.")
                                : (win.sXsign ? qsTr("Off — signing out or losing this device makes your encrypted history unreadable.")
                                              : qsTr("Verify this device first."))
                            trailing: ThButton {
                                app: win.app
                                text: qsTr("Set up…")
                                visible: win.sXsign && !win.sBackup && !backupRow.setupOpen
                                onClicked: { backupRow.setupOpen = true; backupPwField.forceActiveFocus() }
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                visible: backupRow.setupOpen && win.sXsign && !win.sBackup
                                spacing: Tokens.space4
                                Controls.Label {
                                    Layout.fillWidth: true
                                    text: qsTr("Enter your account password. You get a Security Key to write down.")
                                    color: Th.settingsHintFg
                                    font.pixelSize: Math.round(12 * Th.textScale)
                                    wrapMode: Text.Wrap
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Tokens.space4
                                    ThTextField {
                                        id: backupPwField
                                        Layout.fillWidth: true
                                        placeholderText: qsTr("Account password")
                                        echoMode: TextInput.Password
                                        Accessible.name: "Account password"
                                        onAccepted: if (text.length > 0) { var p = text; text = ""; backupRow.setupOpen = false; win.handOff("security", "backup", p) }
                                    }
                                    GlowButton {
                                        app: win.app
                                        text: qsTr("Set up key backup")
                                        enabled: backupPwField.text.length > 0
                                        onClicked: { var p = backupPwField.text; backupPwField.text = ""; backupRow.setupOpen = false; win.handOff("security", "backup", p) }
                                    }
                                    ThButton { app: win.app; flat: true; text: qsTr("Cancel"); onClicked: { backupPwField.text = ""; backupRow.setupOpen = false } }
                                }
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Where you're signed in")
                        hint: qsTr("Every device and app signed in to your account, this one first.")
                        // 10.1 (TH-STATE-06): never legitimately empty (this device is always in it)
                        SettingsRow {
                            app: win.app
                            anchorId: "security.devices"
                            visible: win.sDevices.length === 0
                            // D10.8 / A36.2: "devices" like the rest of the pane (and the web), and a way out of the failure
                            label: win.sBusy ? "Loading your devices…" : "Couldn't load your devices"
                            description: win.sBusy ? "" : "Check your connection, then try again."
                            trailing: ThButton {
                                app: win.app
                                text: "Try again"
                                visible: !win.sBusy
                                onClicked: win.app.settings.refresh()
                            }
                        }
                        Repeater {
                            model: win.sDevices
                            delegate: SettingsRow {
                                id: devRow
                                required property var modelData
                                required property int index
                                app: win.app
                                anchorId: devRow.index === 0 ? "security.devices" : ""
                                // 10.1 (TH-SET-08): the glyph follows the device NAME; when it was last active; the id in a tooltip
                                iconName: /phone|android|ios|iphone|ipad|element x|mobile/i.test(devRow.modelData.name || "") ? "smartphone-symbolic" : "computer-symbolic"
                                iconColor: devRow.modelData.isCurrent ? Th.settingsSessionFgOwn : Th.settingsRowDescriptionFg
                                label: (devRow.modelData.name && devRow.modelData.name.length > 0) ? devRow.modelData.name : devRow.modelData.id
                                chip: devRow.modelData.isCurrent ? "This device" : ""
                                description: (devRow.modelData.lastSeenTs > 0 ? "Last active " + win.app._agoText(devRow.modelData.lastSeenTs) : "")
                                             + (devRow.modelData.lastSeenIp && devRow.modelData.lastSeenIp.length > 0 ? (devRow.modelData.lastSeenTs > 0 ? "  ·  " : "") + devRow.modelData.lastSeenIp : "")
                                // the phone's own Tin Hat device, not signed by my self-signing key yet (settings.rs "trustable")
                                trailing: ThButton {
                                    app: win.app
                                    visible: devRow.modelData.trustable === true
                                    text: JSON.parse(String(win.app.settings.trustWords(""))).action
                                    onClicked: trustDialog.show(devRow.modelData.id, devRow.modelData.name || devRow.modelData.id)
                                }
                                HoverHandler { id: devHover }
                                Controls.ToolTip.text: "Device " + devRow.modelData.id
                                Controls.ToolTip.visible: devHover.hovered
                                Controls.ToolTip.delay: Tokens.tipDelay
                            }
                        }
                    }
                    // selfhost (2026-10-22): a self-hosted server sends no email — its owner hands out a new password,
                    // you choose your own here (every server: standard Matrix; never for a temporary guest account, whose
                    // password is the server's: server_offer GUEST_HIDDEN_SETTINGS)
                    SettingsSection {
                        visible: !win.app.mGuestAccount
                        title: qsTr("Your account")
                        SettingsRow {
                            app: win.app
                            anchorId: "security.password"   // settings-index.json (the search lands here)
                            iconName: "lock-symbolic"   // as the web's row
                            label: qsTr("Password")
                            description: qsTr("Change the password you sign in with")
                            trailing: ThButton { app: win.app; text: qsTr("Change…"); onClicked: changePasswordDialog.open() }
                        }
                        // account safety (safety.rs; the web's DeleteAccountRow): explained, the password, deactivate
                        // (erase); for the server's owner / system account the row says why it can't instead
                        SettingsRow {
                            id: deleteRow
                            readonly property string refusal: win.visible && win.currentKey === "security" ? String(win.app.settings.deleteRefusal()) : ""
                            app: win.app
                            anchorId: "security.delete"
                            iconName: "delete-symbolic"
                            label: String(win.app.safety.w.deleteRow || "Delete my account")
                            labelColor: deleteRow.refusal.length > 0 ? Th.settingsRowLabelFg : Th.settingsErrorFg
                            description: deleteRow.refusal.length > 0 ? deleteRow.refusal : String(win.app.safety.w.deleteRowHint || "")
                            trailing: ThButton {
                                visible: deleteRow.refusal.length === 0
                                app: win.app
                                danger: true
                                text: qsTr("Delete…")
                                onClicked: deleteAccountDialog.open()
                            }
                        }
                    }
                }

                // ================================ Invites (operators) ================================
                // 10.4 (docs/INVITES.md): codes are Synapse registration tokens minted by the Tin Hat server; "Create an
                // account" on the sign-in screen redeems them
                SettingsPage {
                    id: invitesPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "invites"
                    app: win.app
                    title: win.paneInfo.invites.t
                    description: win.paneInfo.invites.d

                    SettingsSection {
                        title: qsTr("Invite someone")
                        hint: "A code lets someone create an account on " + (win.app.mInviteServer.length > 0 ? win.app.mInviteServer : "this server")
                              + " from Tin Hat's sign-in screen (“Create an account”). They type just the 8 characters — the TH- is already in the box."
                        SettingsRow {
                            app: win.app
                            label: qsTr("Good for")
                            trailing: ThComboBox { id: inviteUses; Layout.preferredWidth: 240; model: ["1 person", "5 people", "10 people", "Unlimited"]; Accessible.name: "Good for" }
                        }
                        SettingsRow {
                            app: win.app
                            label: qsTr("Valid for")
                            trailing: ThComboBox { id: inviteDays; Layout.preferredWidth: 240; model: ["7 days", "30 days", "90 days", "No expiry"]; Accessible.name: "Valid for" }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "invites.create-invite"
                            label: qsTr("Create invite")
                            description: qsTr("Then copy the invite message below and send it to them.")
                            trailing: GlowButton {
                                app: win.app
                                text: qsTr("Create")
                                busy: win.app.mInviteBusy
                                enabled: !win.app.mInviteBusy
                                onClicked: win.app.invitesCtl.create([1, 5, 10, 0][inviteUses.currentIndex], [7, 30, 90, 0][inviteDays.currentIndex])
                            }
                        }
                    }
                    SettingsSection {
                        title: "Codes" + (win.app.mInvites.length > 0 ? " · " + win.app.mInvites.length : "")
                        hint: qsTr("Revoking a code stops anyone still holding it; accounts already made keep working. Used-up and expired codes stay here, dimmed, until you remove them.")
                        headerTrailing: ThToolButton { implicitWidth: 26; implicitHeight: 26; iconSize: 16; app: win.app; iconName: "view-refresh-symbolic"; tip: qsTr("Refresh"); enabled: !win.app.mInviteBusy; onClicked: win.app.invitesCtl.refresh() }
                        SettingsRow {
                            app: win.app
                            anchorId: "invites.codes"
                            visible: win.app.mInvites.length === 0
                            label: qsTr("No invite codes yet")
                        }
                        Repeater {
                            model: win.app.mInvites
                            delegate: SettingsRow {
                                id: invRow
                                required property var modelData
                                required property int index
                                app: win.app
                                anchorId: invRow.index === 0 ? "invites.codes" : ""
                                opacity: invRow.modelData.active ? 1 : 0.55
                                labelFormat: Text.StyledText
                                labelFontFamily: Th.fontMono
                                labelWeight: Font.Bold
                                label: (/^TH-/i.test(String(invRow.modelData.code)) ? "<font color=\"" + Th.settingsInviteCodePrefixFg + "\">TH-</font>" : "")
                                       // (security review 2026-10-26: the code is the server's text — escaped in this markup)
                                       + String(win.app.inviteBlip(invRow.modelData.code)).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
                                labelColor: invRow.modelData.active ? Th.settingsInviteCodeFg : Th.settingsInviteCodeFgOff
                                description: win.app.inviteSummary(invRow.modelData)
                                trailing: [
                                    ThButton { app: win.app; flat: true; visible: invRow.modelData.active; text: qsTr("Copy code")
                                                 onClicked: { win.app.copyToClipboard(win.app.inviteBlip(invRow.modelData.code)); win.toast("Copied " + win.app.inviteBlip(invRow.modelData.code), "short") } },
                                    ThButton { app: win.app; flat: true; visible: invRow.modelData.active; text: qsTr("Copy message")
                                                 onClicked: { win.app.copyToClipboard(win.app.inviteMessage(invRow.modelData)); win.toast(qsTr("Invite message copied — paste it to them"), "short") } },
                                    DangerButton { app: win.app; enabled: !win.app.mInviteBusy; text: invRow.modelData.active ? qsTr("Revoke") : qsTr("Remove"); onClicked: win.app.invitesCtl.revoke(invRow.modelData.code) }
                                ]
                            }
                        }
                    }
                }

                // ================================ Guests (selfhost) ================================
                // docs/GUESTS.md "The apps" 1 (the web's GuestsPane.tsx): what the guest room is (two sentences), its state,
                // and the buttons this user may use — managers Turn on the guest room / Turn off · Copy guest link · New link
                // · Open the Guests room; members Copy guest link · Open the Guests room; everyone else Open the Guests room
                // once it exists. The plan, the words and on/off as sync has it come from guests_ctl.rs (view_json).
                SettingsPage {
                    id: guestsPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "guests"
                    app: win.app
                    title: win.paneInfo.guests.t
                    description: win.paneInfo.guests.d
                    readonly property var g: win.app.mGuests || ({})
                    readonly property var w: guestsPage.g.words || ({})
                    readonly property var plan: guestsPage.g.pane || null
                    readonly property var buttons: guestsPage.plan ? guestsPage.plan.buttons : []
                    // P10 (Sunday QoL): Turn off / New link confirm (guests_ctl.rs view_json `confirm`; Main.qml guestConfirm)
                    function ask(what) { (what === "off" ? guestsConfirmOff : guestsConfirmLink).open() }
                    function run(id) {
                        switch (id) {
                        case "turnOn": win.app.guestsCtl.turnOn(); break
                        case "turnOff": guestsPage.ask("off"); break   // P10: ask first, naming who is affected
                        case "copy": win.app.guestsCtl.copyLink(); break
                        case "newLink": guestsPage.ask("link"); break
                        case "open": win.app.guestsCtl.openRoom(); break   // joins it first when needed; Main.qml closes Settings (onOpenReady)
                        }
                    }

                    SettingsSection {
                        title: String(guestsPage.w.section || "")
                        hint: String(guestsPage.w.explain || "")
                        // no doc yet: "Checking…", or why there is none (the server's words)
                        SettingsRow {
                            app: win.app
                            visible: !guestsPage.plan
                            label: String(guestsPage.g.note || "")
                            labelColor: guestsPage.g.noteError === true ? Th.settingsDangerFg : Th.settingsRowLabelFg
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "guests.state"   // settings-index.json (the search lands here)
                            visible: !!guestsPage.plan
                            label: guestsPage.plan ? String(guestsPage.plan.text) : ""
                            // one or two buttons beside the text; more (a manager's four) under it, wrapping
                            trailing: Repeater {
                                model: guestsPage.buttons.length <= 2 ? guestsPage.buttons : []
                                delegate: ThButton {
                                    required property var modelData
                                    app: win.app
                                    text: String(modelData.label)
                                    highlighted: modelData.highlighted === true
                                    flat: modelData.flat === true
                                    enabled: modelData.enabled === true
                                    onClicked: guestsPage.run(String(modelData.id))
                                }
                            }
                            Flow {
                                Layout.fillWidth: true
                                visible: guestsPage.buttons.length > 2
                                spacing: Tokens.space4
                                Repeater {
                                    model: guestsPage.buttons.length > 2 ? guestsPage.buttons : []
                                    delegate: ThButton {
                                        required property var modelData
                                        app: win.app
                                        text: String(modelData.label)
                                        highlighted: modelData.highlighted === true
                                        flat: modelData.flat === true
                                        enabled: modelData.enabled === true
                                        onClicked: guestsPage.run(String(modelData.id))
                                    }
                                }
                            }
                        }
                        // the link as text too (selectable, to copy by hand)
                        SettingsRow {
                            app: win.app
                            anchorId: "guests.link"
                            visible: !!guestsPage.plan && guestsPage.plan.showLink === true && String(guestsPage.g.link || "").length > 0
                            label: String(guestsPage.w.link || "")
                            TextEdit {
                                Layout.fillWidth: true
                                readOnly: true
                                selectByMouse: true
                                wrapMode: TextEdit.WrapAnywhere
                                text: String(guestsPage.g.link || "")
                                color: Th.settingsRowDescriptionFg
                                selectionColor: Th.inputSelectionBg
                                selectedTextColor: Th.inputSelectionFg
                                font.family: Th.fontMono
                                font.pixelSize: Math.round(12 * Th.textScale)
                                Accessible.name: String(guestsPage.w.link || "")
                            }
                        }
                    }
                }

                // ================================ Games (mini games v1) ================================
                // GAMES-V1-SPEC.md §2.2: my chips on my own server (play money only), my prestige, the opt-in, and
                // "Delete my chips on <server>" (refused while anything of mine is in play; the confirmation says chat cards
                // stay and a return within 30 days starts at 0). Words: testvectors/games/words.json `settings` (both apps).
                SettingsPage {
                    id: gamesPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "games"
                    app: win.app
                    title: win.paneInfo.games.t
                    description: win.paneInfo.games.d
                    readonly property var w: win.app.playWords && win.app.playWords.settings ? win.app.playWords.settings : ({})
                    readonly property var ww: win.app.playWords && win.app.playWords.wallet ? win.app.playWords.wallet : ({})
                    readonly property var st: {
                        var s = win.app.playCtl ? win.app.playCtl.settingsJson : ""
                        try { return s ? JSON.parse(s) : null } catch (e) { return null }
                    }
                    readonly property var spaces: gamesPage.st && gamesPage.st.spaces ? gamesPage.st.spaces : []
                    property string deleting: ""
                    property string deletingName: ""
                    function fill(t, row) {
                        return String(t === undefined ? "" : t).split("{space}").join(row ? String(row.name || row.space) : "")
                            .split("{owner}").join(row ? String(row.owner || "") : "")
                    }
                    onVisibleChanged: if (visible && win.app.playCtl) win.app.playCtl.openSettings()

                    // the web's GamesPane (polish #7): the Games card (one per space I have chips in), then How chips work
                    function spaceName(row) { return row && row.name && row.name !== row.space ? String(row.name) : gamesPage.fill(gamesPage.w.a_space_on, row) }
                    SettingsSection {
                        title: String(win.app.playWords && win.app.playWords.chip ? win.app.playWords.chip.new : "Games")
                        hint: String(gamesPage.w.intro || "")
                        SettingsRow {
                            app: win.app
                            anchorId: "games.chips"
                            visible: gamesPage.spaces.length === 0
                            label: String(gamesPage.w.none || "")
                        }
                    }
                    Repeater {
                        model: gamesPage.spaces
                        delegate: SettingsSection {
                            required property var modelData
                            title: ""
                            SettingsRow {
                                app: win.app
                                visible: !modelData.wallet
                                label: String(gamesPage.w.not_opted || "").split("{space}").join(gamesPage.spaceName(modelData))
                                trailing: ThButton {
                                    app: win.app
                                    highlighted: true
                                    visible: modelData.current === true
                                    text: String(gamesPage.w.start || "")
                                    Accessible.name: text
                                    onClicked: win.app.playCtl.settingsOptIn()
                                }
                            }
                            SettingsRow {
                                app: win.app
                                visible: !!modelData.wallet
                                label: String(gamesPage.w.chips_in_name || "").split("{space}").join(gamesPage.spaceName(modelData))
                                description: modelData.wallet ? String(gamesPage.w.space_line || "").replace("{owner}", modelData.owner).replace("{rank}", modelData.wallet.rank || 0)
                                                                .replace("{cap}", modelData.wallet.cap).replace("{n}", modelData.wallet.earned_today || 0).replace("{max}", modelData.wallet.day_max || 8)
                                                             : String(gamesPage.w.asking || "").replace("{owner}", modelData.owner)
                                chip: modelData.wallet ? String(gamesPage.ww.chips || "").replace("{n}", modelData.wallet.holdings !== undefined ? modelData.wallet.holdings : modelData.wallet.balance) : ""
                            }
                            SettingsRow {
                                app: win.app
                                visible: !!modelData.wallet
                                label: String(gamesPage.w.delete || "").split("{space}").join(gamesPage.spaceName(modelData))
                                labelColor: Th.settingsDangerFg
                                description: String(gamesPage.w.delete_desc || "")
                                trailing: ThButton {
                                    app: win.app
                                    danger: true
                                    text: String(gamesPage.w.delete_button || "")
                                    Accessible.name: String(gamesPage.w.delete || "").split("{space}").join(gamesPage.spaceName(modelData))
                                    onClicked: { gamesPage.deleting = String(modelData.space); gamesPage.deletingName = gamesPage.spaceName(modelData); gamesConfirmDelete.open() }
                                }
                            }
                        }
                    }
                    SettingsSection {
                        title: String(gamesPage.w.how_title || "")
                        SettingsRow { app: win.app; label: String(gamesPage.w.how_earning_label || ""); description: String(gamesPage.w.how_earning || "") }
                        SettingsRow { app: win.app; label: String(gamesPage.w.how_broke_label || ""); description: String(gamesPage.w.how_broke || "") }
                        SettingsRow { app: win.app; label: String(gamesPage.w.how_cap_label || ""); description: String(gamesPage.w.how_cap || "") }
                    }
                    ConfirmDialog {
                        id: gamesConfirmDelete
                        app: win.app
                        dialogTitle: String(gamesPage.w.delete_title || "")
                        message: String(gamesPage.w.delete_body || "").split("{space}").join(gamesPage.deletingName)
                        confirmText: String(gamesPage.w.delete_confirm || "")
                        cancelText: String(gamesPage.w.cancel || "")
                        destructive: true
                        onConfirmed: win.app.playCtl.deleteChips(gamesPage.deleting)
                    }
                }

                // ================================ Audio ================================
                // (G) device + share-source choice lives here; the in-call chevrons keep their quick copies
                SettingsPage {
                    id: audioPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "audio"
                    app: win.app
                    title: win.paneInfo.audio.t
                    description: win.paneInfo.audio.d

                    SettingsSection {
                        title: qsTr("Microphone")
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.input-device"
                            label: qsTr("Input device")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Input device"
                                model: win.withSaved([{ node: "", label: qsTr("System default") }].concat(win.app.mInputs), win.app.mInputName)
                                currentIndex: { for (var i = 0; i < model.length; i++) if (model[i].node === win.app.mInputName) return i; return 0 }
                                onActivated: (i) => win.app.callctl.setInput(model[i].node)
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.input-level"
                            label: qsTr("Input level")
                            // 10.1 (TH-SET-12)
                            // A13.0 (2026-11-13): the reason the meter shows nothing (meter_hint.rs), not always "unplugged"
                            description: (!win.app.callctl.micMonitoring && win.audioSettled)
                                         ? (win.app.callctl.status, win.app.mInCall, win.app.callctl.micMeterHint())   // (review) re-read when the call / watch state changes
                                         : qsTr("Talk and watch the bars move.")
                            MeterBox { level: win.app.mMicLevel; live: win.app.callctl.micMonitoring }
                        }
                        // A lit switch while the canceller is DOWN reassures the one person who cannot hear it
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.echo-cancellation"
                            label: win.app.mEcDegraded ? qsTr("Echo cancellation — not active") : qsTr("Echo cancellation")
                            labelColor: win.app.mEcDegraded ? Th.settingsErrorFg : Th.settingsRowLabelFg
                            description: win.app.mEcDegraded ? qsTr("It's on but not running, so others can hear their own voice come back from you. Tin Hat keeps retrying.")
                                : (win.app.mMicAec && win.app.mEcNote.length > 0 && (win.app.mInCall || win.app.mEcNote.indexOf("not needed") === 0))
                                  ? "Echo cancellation: " + win.app.mEcNote
                                  : "Removes your speakers' sound from your mic. Runs inside Tin Hat (" + (win.app.mAecEngine === "pipewire-module" ? "PipeWire echo-cancel module" : "WebRTC engine") + ")."
                            toggle: aecSw
                            trailing: ThSwitch {
                                id: aecSw
                                Accessible.name: "Echo cancellation"
                                checked: win.app.mMicAec
                                onToggled: { win.app.callctl.applyMicAec(checked); checked = Qt.binding(() => win.app.mMicAec) }
                            }
                        }
                        // 0.8.33: every output that plays through the speakers (a mixer's Game + Chat + Virtual A), summed
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.echo-outputs"
                            visible: win.app.mMicAec
                            label: qsTr("Speaker outputs to cancel")
                            description: win.app.mEcOutputs.length > 0 ? "Cancelling what plays on: " + win.app.ecOutputLabels()
                                                                       : "Pick every output that plays through your speakers — Tin Hat cancels all of them at once."
                            trailing: ThButton {
                                app: win.app
                                icon.name: "audio-speakers-symbolic"
                                text: "Choose…" + (win.app.mEcOutputs.length > 0 ? " (" + win.app.mEcOutputs.length + ")" : "")
                                onClicked: { win.app.callctl.refreshOutputs(); ecPop.open() }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.auto-gain"
                            label: qsTr("Auto gain control")
                            description: qsTr("Keeps your voice at a steady level when you're too quiet or too loud.")
                            toggle: agcSw
                            trailing: ThSwitch {
                                id: agcSw
                                Accessible.name: "Auto gain control"
                                checked: win.app.mMicAgc
                                onToggled: { win.app.callctl.applyMicAgc(checked); checked = Qt.binding(() => win.app.mMicAgc) }
                            }
                        }
                        // ONE noise-suppression control (0.8.25): Standard = WebRTC's suppressor in the same in-app stage
                        // as the canceller; Strong = RNNoise. Exclusive on purpose — never two suppressors in series.
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.noise-suppression"
                            label: qsTr("Noise suppression")
                            description: win.app.mNcAvailable
                                ? qsTr("Standard is light on the CPU; Strong (RNNoise) removes the most. If people say you sound robotic, try Off first.")
                                : qsTr("Strong needs gst-plugin-rsaudiofx (part of gst-plugins-rs, not gst-plugins-bad); install it and restart Tin Hat.")
                            trailing: ThComboBox {
                                id: nsBox
                                Layout.preferredWidth: 240
                                readonly property var modes: ["off", "standard", "strong"]
                                Accessible.name: "Noise suppression"
                                model: ["Off", "Standard", win.app.mNcAvailable ? "Strong (RNNoise)" : "Strong — not installed"]   // 10.1 (TH-COPY-08)
                                currentIndex: Math.max(0, nsBox.modes.indexOf(win.app.mMicNsMode === "strong" && !win.app.mNcAvailable ? "off" : win.app.mMicNsMode))
                                onActivated: (i) => {
                                    if (i === 2 && !win.app.mNcAvailable) win.toast(qsTr("Strong suppression needs gst-plugin-rsaudiofx — install it and restart Tin Hat."), "long")
                                    else win.app.callctl.applyMicNsMode(nsBox.modes[i])
                                    currentIndex = Qt.binding(() => Math.max(0, nsBox.modes.indexOf(win.app.mMicNsMode === "strong" && !win.app.mNcAvailable ? "off" : win.app.mMicNsMode)))
                                }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.noise-test"
                            label: qsTr("Test noise cancellation")
                            description: qsTr("Talk and compare your raw mic with what the call hears.")
                            trailing: ThButton { app: win.app; icon.name: "media-record-symbolic"; text: qsTr("Test…"); onClicked: win.handOff("audio", "noiseTest") }   // 10.1 (TH-SET-11)
                        }
                    }
                    SettingsSection {
                        title: qsTr("Speaker")
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.output-device"
                            label: qsTr("Output device")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Output device"
                                model: win.withSaved([{ node: "", label: qsTr("System default") }].concat(win.app.mOutputs), win.app.mOutputName)
                                currentIndex: { for (var i = 0; i < model.length; i++) if (model[i].node === win.app.mOutputName) return i; return 0 }
                                onActivated: (i) => win.app.callctl.setOutput(model[i].node)
                            }
                        }
                        // the selected output's live meter (taps the sink's .monitor) — only while this pane shows
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.output-level"
                            label: qsTr("Output level")
                            description: (!win.app.callctl.outputMonitoring && win.audioSettled)
                                         ? qsTr("Can't watch this output — it may be gone or exclusive to another app. Pick another one above.")
                                         : qsTr("Moves while something plays.")
                            MeterBox { level: win.app.mOutputLevel; live: win.app.callctl.outputMonitoring }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Share audio")
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.share-audio"
                            label: qsTr("Share audio source")
                            description: "Music or app sound for calls. Remembered." + (win.app.mInCall ? "" : " Sharing starts when you're in a call.")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Share audio source"
                                model: [{ node: "", label: qsTr("None") }].concat(win.app.mAudioSources)
                                currentIndex: { for (var i = 0; i < model.length; i++) if (model[i].node === win.app.mMusicSourceName) return i; return 0 }
                                // picking persists it; it starts only in a call (startMusicSource is a no-op otherwise)
                                onActivated: (i) => win.app.callctl.startMusicSource(model[i].node)
                            }
                        }
                    }
                    // 11.3 same room: link up automatically with remembered people + the list of them.
                    SettingsSection {
                        title: qsTr("Same room")
                        SettingsRow {
                            app: win.app
                            anchorId: "audio.same-room-auto"
                            label: qsTr("Link up automatically")
                            description: qsTr("When someone you've linked with before is in the call, link up again without asking. Linked people in one room send one voice and don't play each other through Tin Hat.")
                            toggle: srAutoSw
                            trailing: ThSwitch {
                                id: srAutoSw
                                Accessible.name: "Link up automatically"
                                checked: win.app.callctl.sameRoomAuto
                                onToggled: { win.app.callctl.applySameRoomAuto(checked); checked = Qt.binding(() => win.app.callctl.sameRoomAuto) }
                            }
                        }
                        SettingsRow {
                            id: srPairsRow
                            app: win.app
                            anchorId: "audio.same-room-pairs"
                            label: qsTr("People you've linked with")
                            description: srPairsRow.pairs.length > 0 ? qsTr("Remove forgets them — you can link up again any time from their tile.")
                                                                     : qsTr("Nobody yet. In a call, right-click someone sitting next to you → \"We're in the same room\".")
                            stacked: true
                            property var pairs: []
                            function reload() {
                                var out = []
                                try {
                                    var o = JSON.parse(win.app.callctl.sameRoomPairsJson())
                                    for (var k in o) out.push(k)
                                } catch (e) { out = [] }
                                out.sort()
                                pairs = out
                            }
                            Component.onCompleted: reload()
                            onVisibleChanged: if (visible) reload()
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing
                                visible: srPairsRow.pairs.length > 0
                                Repeater {
                                    model: srPairsRow.pairs
                                    delegate: RowLayout {
                                        required property string modelData
                                        Layout.fillWidth: true
                                        spacing: Kirigami.Units.largeSpacing
                                        PrestigeToken { mxid: modelData; roomId: ""; gap: false; Layout.rightMargin: 4 - Kirigami.Units.largeSpacing }   // mini games v1: 4 px before the name
                                        Controls.Label {
                                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                            Layout.fillWidth: true
                                            elide: Text.ElideRight
                                            color: Th.settingsRowLabelFg
                                            text: win.app.localpart(modelData)
                                        }
                                        ThButton {
                                            app: win.app
                                            text: qsTr("Remove")
                                            onClicked: { win.app.callctl.sameRoomForget(modelData); srPairsRow.reload() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // ================================ Calls & video ================================
                SettingsPage {
                    id: callsPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "calls"
                    app: win.app
                    title: win.paneInfo.calls.t
                    description: win.paneInfo.calls.d

                    SettingsSection {
                        title: qsTr("Talking")
                        // 10.1 (TH-VIS-22 / TH-SET-04): push-to-talk is a call setting
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.push-to-talk"
                            label: qsTr("Push to talk")
                            description: "Hold " + (win.app.actions && win.app.actions.pttKeys.length > 0 ? win.app.actions.pttKeys[0] : "Ctrl")
                                         + " to speak while Tin Hat is the focused window (not yet while you're tabbed into a game on this platform). Ctrl, Alt or Shift on their own don't work while you're typing a message; pick another key to talk while typing."
                            toggle: pttSw
                            trailing: ThSwitch {
                                id: pttSw
                                Accessible.name: "Push to talk"
                                checked: win.app.callctl.pushToTalk
                                onToggled: win.app.callctl.applyPushToTalk(checked)
                            }
                            // A22.5 (2026-11-13): the key is changed here too, not only in Shortcuts (the web: the same link)
                            ThButton {
                                app: win.app
                                flat: true
                                text: qsTr("Change key…")
                                onClicked: { win.shortcutsPreset = "Push to talk"; win.currentKey = "shortcuts" }
                            }
                        }
                        // 10.5: the "You're muted" reminder can also make a sound (off by default)
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.muted-sound"
                            label: qsTr("Sound when I talk while muted")
                            description: qsTr("Tin Hat always shows “You're muted” when it hears you; this adds a sound for fullscreen games. Nothing leaves your computer while you're muted.")
                            toggle: mutedSw
                            trailing: ThSwitch {
                                id: mutedSw
                                Accessible.name: "Play a sound when I talk while muted"
                                checked: win.app.settings.pref("snd.mutedtalk") === "1"
                                onToggled: win.app.settings.applyPref("snd.mutedtalk", checked ? "1" : "0")
                            }
                        }
                        // 11.0.2: the call bar's pin (AppCore.callBarPinned, device-local, default off)
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.keep-buttons"
                            label: qsTr("Keep call buttons visible")
                            description: qsTr("Otherwise they hide a few seconds after you stop moving the mouse.")
                            toggle: pinSw
                            trailing: ThSwitch {
                                id: pinSw
                                Accessible.name: "Keep call buttons visible"
                                checked: win.app.callBarPinned
                                onToggled: win.app.setCallBarPinned(checked)
                            }
                        }
                    }
                    // Pad (docs/PAD.md): this device's call may be driven from my other verified devices (default on)
                    SettingsSection {
                        title: qsTr("Pad")
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.pad"   // the Settings search lands here (settings_index.json)
                            label: "Let my other verified devices control my calls here"
                            description: "Pad lets you use your phone as a remote, a mic or a camera for the call on your computer. This switch is for the remote: while this device is in a call, your phone (or another device of yours) can play sounds, mute you and set people's volumes here. Only your own verified devices can; the call bar shows a chip while one does."
                            toggle: padSw
                            trailing: ThSwitch {
                                id: padSw
                                Accessible.name: "Let my other verified devices control my calls here"
                                checked: win.app.mPadOn
                                onToggled: win.app.padCtl.applyPadOn(checked)
                            }
                        }
                    }
                    // Calls round M1 (DESIGN §2.4): the call services of other servers the user chose "Always trust" for
                    // (account data dev.tinhat.call_hosts, synced to their other devices; Tin Hat Web lists the same)
                    SettingsSection {
                        title: qsTr("Call hosts")
                        SettingsRow {
                            id: callHostsRow
                            app: win.app
                            anchorId: "calls.call-hosts"   // the Settings search lands here (settings_index.json)
                            label: qsTr("Call hosts you trust")
                            description: callHostsRow.hosts.length > 0
                                         ? qsTr("Calls on these servers join without asking. Remove one and Tin Hat asks again next time.")
                                         : qsTr("None. When a call runs on another server, Tin Hat asks before joining; \"Always trust\" adds that server here.")
                            stacked: true
                            readonly property var hosts: {
                                try { var h = JSON.parse(String(win.app.callctl.callHostsJson || "[]")); return Array.isArray(h) ? h : [] } catch (e) { return [] }
                            }
                            Component.onCompleted: win.app.callctl.refreshCallHosts()
                            onVisibleChanged: if (visible) win.app.callctl.refreshCallHosts()
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing
                                visible: callHostsRow.hosts.length > 0
                                Repeater {
                                    model: callHostsRow.hosts
                                    delegate: RowLayout {
                                        required property string modelData
                                        Layout.fillWidth: true
                                        spacing: Kirigami.Units.largeSpacing
                                        Controls.Label {
                                            textFormat: Text.PlainText   // a host name from account data: never markup
                                            Layout.fillWidth: true
                                            elide: Text.ElideRight
                                            color: Th.settingsRowLabelFg
                                            text: modelData
                                        }
                                        ThButton {
                                            app: win.app
                                            text: qsTr("Remove")
                                            Accessible.name: "Stop trusting " + modelData
                                            onClicked: win.app.callctl.removeCallHost(modelData)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Camera")
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.camera"
                            label: qsTr("Camera")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Camera"
                                model: win.withSaved([{ node: "", label: qsTr("Default (first camera)") }].concat(win.app.mCameras), win.app.mCameraName)
                                currentIndex: { for (var i = 0; i < model.length; i++) if (model[i].node === win.app.mCameraName) return i; return 0 }
                                onActivated: (i) => win.app.callctl.setCamera(model[i].node)
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.camera-quality"
                            label: qsTr("Quality")
                            description: qsTr("1080p needs a camera that does more than 1080p.")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Camera quality"
                                model: [
                                    { label: qsTr("720p · 30 fps (default)"), w: 1280, h: 720,  fps: 30, kbps: 2500 },
                                    { label: qsTr("1080p · 30 fps"),          w: 1920, h: 1080, fps: 30, kbps: 3000 }
                                ]
                                currentIndex: win.app._cqW() === 1920 ? 1 : 0
                                onActivated: (i) => win.app.callctl.applyCamQuality(model[i].w, model[i].h, model[i].fps, model[i].kbps)
                            }
                        }
                        SettingsRow {
                            // 12.2.2 (camera encoder): Automatic = the CPU on a Linux desktop with an NVIDIA GPU, the GPU elsewhere
                            app: win.app
                            anchorId: "calls.camera-encoder"
                            label: qsTr("Camera encoder")
                            description: qsTr("On Linux, Automatic encodes your camera on the CPU on a desktop computer with an NVIDIA graphics card, so games keep the whole card; laptops and Windows use the GPU. Adaptive layers need the GPU encoder on NVIDIA (NVENC); the CPU sends one layer.")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Camera encoder"
                                model: [
                                    { label: qsTr("Automatic"), tag: "auto" },
                                    { label: "GPU",       tag: "gpu" },
                                    { label: "CPU",       tag: "cpu" }
                                ]
                                currentIndex: Math.max(0, ["auto", "gpu", "cpu"].indexOf(win.app.callctl.camEncoder))
                                onActivated: (i) => win.app.callctl.applyCamEncoder(model[i].tag)
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.adaptive-layers"
                            label: qsTr("Adaptive layers")
                            description: qsTr("Sends 3 quality levels so each viewer's connection gets what fits (NVENC only).")
                            toggle: simSw
                            trailing: ThSwitch {
                                id: simSw
                                Accessible.name: "Adaptive layers"
                                checked: win.app._cqSim()
                                onToggled: win.app.callctl.applyCamSimulcast(checked)
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Screen share")
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.share-resolution"
                            label: qsTr("Resolution")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Screen share resolution"
                                model: win.app.shareResList
                                currentIndex: { for (var i = 0; i < model.length; i++) if (model[i].w === win.app._sqW() && model[i].h === win.app._sqH()) return i; return 2 }
                                onActivated: (i) => win.app.callctl.applyShareQuality(model[i].w, model[i].h, win.app._sqFps(),
                                                                                      Math.round(model[i].base * win.app.shareBwList[win.app.shareCurTier()].f))
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.share-fps"
                            label: qsTr("Frame rate")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                readonly property var rates: [5, 15, 30, 60]
                                Accessible.name: "Frame rate"
                                model: ["5 fps", "15 fps", "30 fps", "60 fps"]
                                currentIndex: Math.max(0, rates.indexOf(win.app._sqFps()))
                                onActivated: (i) => win.app.callctl.applyShareQuality(win.app._sqW(), win.app._sqH(), rates[i], win.app._sqKbps())
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.share-bandwidth"
                            label: qsTr("Bandwidth")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Bandwidth"
                                model: win.app.shareBwList
                                currentIndex: win.app.shareCurTier()
                                onActivated: (i) => win.app.callctl.applyShareQuality(win.app._sqW(), win.app._sqH(), win.app._sqFps(),
                                                                                      Math.round(win.app.shareCurRes().base * model[i].f))
                            }
                        }
                        SettingsRow {
                            // 12.2.3 (honest encoder text): the words come from the encoder this PC really has
                            // (ShareEncoderText.qml, callctl.shareHwEncoder); without one, shares are VP9 on the CPU
                            id: encoderRow
                            readonly property ShareEncoderText enc: ShareEncoderText { hw: win.app.callctl.shareHwEncoder }
                            app: win.app
                            anchorId: "calls.share-encoder"
                            label: qsTr("Encoder")
                            description: enc.settingsDescription
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Encoder"
                                model: encoderRow.enc.settingsModel
                                currentIndex: encoderRow.enc.settingsIndex(win.app._sqEnc())
                                onActivated: (i) => win.app.callctl.applyShareEncoder(model[i].code)
                            }
                        }
                        SettingsRow {
                            // 12.2.2 (share-dmabuf): Linux. Automatic = zero-copy (DMA-BUF) first on KDE Plasma with an
                            // NVIDIA GPU, the standard capture elsewhere; a zero-copy start that fails falls back by itself.
                            // 12.2.3 (item G): also Windows, Automatic / Compatible (= the 12.2.2 share path: CUDA scale
                            // first + CUDA NVENC session; streamer share_choice.rs). Words: ShareCaptureText.qml.
                            id: captureRow
                            property string mode: win.app.callctl.shareCaptureMode()
                            readonly property ShareCaptureText cap: ShareCaptureText {
                                os: Qt.platform.os
                                mode: captureRow.mode
                                autoApi: win.app.callctl.shareCaptureApiAuto()
                            }
                            visible: cap.captureShown
                            height: visible ? implicitHeight : 0
                            app: win.app
                            anchorId: "calls.share-capture"
                            label: qsTr("Screen capture")
                            description: cap.captureDescription
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Screen capture"
                                model: captureRow.cap.captureModel
                                currentIndex: captureRow.cap.captureIndex(captureRow.mode)
                                // shows what was really saved (a pick that could not be saved snaps back)
                                onActivated: (i) => { win.app.callctl.applyShareCaptureMode(model[i].tag); captureRow.mode = win.app.callctl.shareCaptureMode(); currentIndex = captureRow.cap.captureIndex(captureRow.mode) }
                            }
                        }
                        SettingsRow {
                            // 12.2.3 (item G): Windows only. How a whole screen is copied: Automatic (the one constant
                            // share_choice::AUTO_MONITOR_CAPTURE_WGC; Desktop Duplication under Compatible) / Windows
                            // Graphics Capture / Desktop Duplication. A window share always uses WGC.
                            id: captureApiRow
                            property string api: win.app.callctl.shareCaptureApi()
                            visible: captureRow.cap.apiShown
                            height: visible ? implicitHeight : 0
                            app: win.app
                            anchorId: "calls.share-capture-api"
                            label: qsTr("Capture method")
                            description: captureRow.cap.apiDescription
                            trailing: ThComboBox {
                                Layout.preferredWidth: 280
                                textRole: "label"
                                Accessible.name: "Capture method"
                                model: captureRow.cap.apiModel
                                currentIndex: captureRow.cap.apiIndex(captureApiRow.api)
                                onActivated: (i) => { win.app.callctl.applyShareCaptureApi(model[i].tag); captureApiRow.api = win.app.callctl.shareCaptureApi(); currentIndex = captureRow.cap.apiIndex(captureApiRow.api) }
                            }
                        }
                        SettingsRow {
                            // 12.2.2 (share encoder effort): NVENC share encoders only (lk_publish ShareEffort); 12.2.3:
                            // so the row shows only where NVENC encodes the share
                            visible: encoderRow.enc.effortApplies
                            height: visible ? implicitHeight : 0
                            app: win.app
                            anchorId: "calls.share-effort"
                            label: qsTr("GPU encoder effort")
                            description: qsTr("Light takes less of the graphics card from a game (about 1.5 points of frame rate next to a GPU-bound game) and gives up a little picture quality at the same bandwidth. Screen shares on the GPU encoder only.")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "GPU encoder effort"
                                model: [
                                    { label: qsTr("Quality (default)"), tag: "quality" },
                                    { label: qsTr("Light on games"),    tag: "light" }
                                ]
                                currentIndex: win.app.callctl.shareEffort === "light" ? 1 : 0
                                onActivated: (i) => win.app.callctl.applyShareEffort(model[i].tag)
                            }
                        }
                        SettingsRow {
                            // 12.1.11 (flatpak-nvidia): NVIDIA machine, Flatpak, CUDA not reachable (GL.nvidia extension
                            // for the running driver missing, or no /dev/nvidia-uvm) -> say why shares aren't on the GPU
                            readonly property string hint: win.app.callctl.gpuSetupHint()
                            visible: hint.length > 0
                            app: win.app
                            label: qsTr("NVIDIA GPU not reachable")
                            description: hint
                        }
                    }
                    SettingsSection {
                        title: qsTr("Incoming video")
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.incoming-quality"
                            label: qsTr("Quality")
                            description: qsTr("Auto matches each tile's size on your screen.")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                textRole: "label"
                                Accessible.name: "Incoming video quality"
                                model: [
                                    { label: qsTr("Auto (recommended)"), tag: "auto" },
                                    { label: qsTr("Always highest"),     tag: "high" },
                                    { label: qsTr("Medium (360p)"),      tag: "medium" },
                                    { label: qsTr("Data saver (180p)"),  tag: "low" }
                                ]
                                currentIndex: { for (var i = 0; i < model.length; i++) if (model[i].tag === win.app.mRecvQuality) return i; return 0 }
                                onActivated: (i) => win.app.callctl.applyRecvQuality(model[i].tag)
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Connection")
                        SettingsRow {
                            app: win.app
                            anchorId: "calls.speed-test"
                            label: qsTr("Test connection speed")
                            description: win.app.callctl.connTest.length > 0 ? win.app.callctl.connTest
                                : qsTr("Checks your upload to the server, then what this machine can encode (about 25 s) — your share quality is capped by the lower one. Run it outside calls.")
                            trailing: ThButton { app: win.app; text: qsTr("Run test"); enabled: !win.app.mInCall; onClicked: win.app.callctl.runConnectionTest() }
                        }
                    }
                }

                // ================================ Appearance ================================
                AppearancePane {
                    id: appearancePane
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "appearance"
                    app: win.app
                    core: win.core
                    sheet: win
                    title: win.paneInfo.appearance.t
                    description: win.paneInfo.appearance.d
                }

                // ================================ Notifications ================================
                // 10.3: desktop toasts + every sound the app makes (they lived under Privacy)
                SettingsPage {
                    id: notifyPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "notifications"
                    app: win.app
                    title: win.paneInfo.notifications.t
                    description: win.paneInfo.notifications.d

                    SettingsSection {
                        title: qsTr("Desktop notifications")
                        // 10.6 (REACH A5.11): what actually notifies
                        hint: qsTr("Change a room: right-click it (long-press on phones) → Notifications.")
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.notify-mentions"
                            label: qsTr("Mentions and DMs")
                            description: qsTr("DMs, @mentions, replies to you, new invites and rooms set to All messages.")
                            toggle: notifySw
                            trailing: ThSwitch {
                                id: notifySw
                                Accessible.name: "Desktop notifications for mentions and DMs"
                                checked: win.sNotify
                                onToggled: { win.app.settings.applyDesktopNotifications(checked); win.sNotify = checked }
                            }
                        }
                        SettingsRow {   // 10.1 (TH-NOTIF-08)
                            app: win.app
                            anchorId: "notifications.notify-calls"
                            label: qsTr("When someone starts a call")
                            description: qsTr("Calls ring in every room you haven't muted.")
                            toggle: callAlertSw
                            trailing: ThSwitch {
                                id: callAlertSw
                                Accessible.name: "Desktop alert when someone starts a call"
                                checked: win.app.settings.pref("notify.calls") !== "0"
                                onToggled: win.app.settings.applyPref("notify.calls", checked ? "1" : "0")
                            }
                        }
                    }
                    // UI audit ws05: the tray (Windows; Linux with a StatusNotifier host — not plain GNOME)
                    SettingsSection {
                        title: qsTr("Tray")
                        visible: win.app.traySupported
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.close-to-tray"
                            label: qsTr("Keep running in the tray when I close the window")
                            description: win.app.trayAvailable
                                ? qsTr("Calls and messages keep coming while the window is closed. Quit Tin Hat from the tray icon's menu.")
                                : win.app.trayWhy === "guard"
                                    ? qsTr("The tray icon stopped Tin Hat from starting last time, so it's off for this version. Closing the window quits Tin Hat.")
                                : win.app.trayWhy.indexOf("error") === 0
                                    ? qsTr("The tray icon couldn't start on this desktop, so closing the window quits Tin Hat.")
                                : qsTr("This desktop has no tray, so closing the window quits Tin Hat.")
                            toggle: trayKeepSw
                            trailing: ThSwitch {
                                id: trayKeepSw
                                Accessible.name: "Keep running in the tray when I close the window"
                                enabled: win.app.trayAvailable
                                checked: win.app.trayKeep && win.app.trayAvailable
                                onToggled: win.app.setTrayKeep(checked)
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Sounds")
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.sound-open-room"
                            label: qsTr("Sound for messages in the open room")
                            toggle: sndRecvSw
                            trailing: ThSwitch {
                                id: sndRecvSw
                                Accessible.name: "Sound when a message arrives in the room you're looking at"
                                checked: win.app.settings.pref("snd.receive") !== "0"
                                onToggled: win.app.settings.applyPref("snd.receive", checked ? "1" : "0")
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.sound-send"
                            label: qsTr("Sound when you send")
                            toggle: sndSendSw
                            trailing: ThSwitch {
                                id: sndSendSw
                                Accessible.name: "Sound when you send a message"
                                checked: win.app.settings.pref("snd.send") !== "0"
                                onToggled: win.app.settings.applyPref("snd.send", checked ? "1" : "0")
                            }
                        }
                        SettingsRow {   // 10.1 (TH-NOTIF-02)
                            app: win.app
                            anchorId: "notifications.sound-join-leave"
                            label: qsTr("Join and leave chime")
                            description: qsTr("When someone joins or leaves your call. The chimes come from the sound pack in Appearance.")
                            toggle: sndChimeSw
                            trailing: ThSwitch {
                                id: sndChimeSw
                                Accessible.name: "Chime when someone joins or leaves the call"
                                checked: win.app.settings.pref("snd.callchime") !== "0"
                                onToggled: win.app.settings.applyPref("snd.callchime", checked ? "1" : "0")
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.notification-sound"
                            label: qsTr("Notification sound")
                            toggle: sndNotifyOn
                            trailing: ThSwitch {
                                id: sndNotifyOn
                                Accessible.name: "Notification sound"
                                checked: win.app.settings.pref("snd.notify") !== "0"
                                onToggled: win.app.settings.applyPref("snd.notify", checked ? "1" : "0")
                            }
                            RowLayout {
                                spacing: Tokens.space4
                                enabled: sndNotifyOn.checked
                                ThComboBox {
                                    id: sndNotifyPick
                                    Layout.preferredWidth: 240
                                    Accessible.name: "Which notification sound"
                                    model: ["Sound 1 (default, 1 s)", "Sound 2 (3 s)", "Sound 3 (1.5 s)", "Sound 4 (1 s)"]   // 10.1 (TH-SET-14)
                                    currentIndex: { var v = win.app.settings.pref("snd.notify.variant"); return v === "2" ? 1 : v === "3" ? 2 : v === "4" ? 3 : 0 }
                                    onActivated: function (i) {
                                        win.app.settings.applyPref("snd.notify.variant", i === 0 ? "" : String(i + 1))
                                        win.app.previewSound("notify" + (i === 0 ? "" : "-" + (i + 1)))
                                    }
                                }
                                ThButton {
                                    app: win.app
                                    flat: true
                                    icon.name: "media-playback-start-symbolic"
                                    text: qsTr("Preview")
                                    onClicked: win.app.previewSound("notify" + (sndNotifyPick.currentIndex === 0 ? "" : "-" + (sndNotifyPick.currentIndex + 1)))
                                }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.ringtone"
                            label: qsTr("Ring for incoming calls")
                            toggle: sndRingOn
                            trailing: ThSwitch {
                                id: sndRingOn
                                Accessible.name: "Ring for incoming calls"
                                checked: win.app.settings.pref("snd.ring") !== "0"
                                onToggled: win.app.settings.applyPref("snd.ring", checked ? "1" : "0")
                            }
                            RowLayout {
                                spacing: Tokens.space4
                                enabled: sndRingOn.checked
                                ThComboBox {
                                    id: sndRingPick
                                    Layout.preferredWidth: 240
                                    Accessible.name: "Which ring"
                                    model: ["Ring 1 (default, 8 s)", "Ring 2 (15 s)"]   // 10.1 (TH-SET-14)
                                    currentIndex: win.app.settings.pref("snd.ring.variant") === "2" ? 1 : 0
                                    onActivated: function (i) {
                                        win.app.settings.applyPref("snd.ring.variant", i === 0 ? "" : "2")
                                        win.app.previewSound("ring" + (i === 0 ? "" : "-2"))
                                    }
                                }
                                ThButton {
                                    app: win.app
                                    flat: true
                                    icon.name: "media-playback-start-symbolic"
                                    text: qsTr("Preview")
                                    onClicked: win.app.previewSound("ring" + (sndRingPick.currentIndex === 0 ? "" : "-2"))
                                }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "notifications.sound-volume"
                            label: qsTr("Sound volume")
                            description: qsTr("Every sound above, and the join and leave chimes.")
                            trailing: RowLayout {
                                spacing: Tokens.space4
                                ThSlider {
                                    id: sndVolume
                                    Layout.preferredWidth: 200
                                    from: 0; to: 100; stepSize: 5
                                    Accessible.name: "Sound volume"
                                    value: { var v = parseInt(win.app.settings.pref("snd.volume")); return isNaN(v) ? 70 : v }
                                    // D07.1: the end of a press (the pointer let go, a key released) or a wheel step (moved without a
                                    // press) plays a sound at the new level; a new press or drag cancels a preview still waiting
                                    onMoved: { win.app.settings.applyPref("snd.volume", String(Math.round(value))); if (pressed) volPreviewTimer.stop(); else volPreviewTimer.restart() }
                                    onPressedChanged: if (pressed) volPreviewTimer.stop(); else volPreviewTimer.restart()
                                    VolumePreview { id: volPreviewRule }
                                    Timer {
                                        id: volPreviewTimer
                                        interval: volPreviewRule.debounceMs
                                        onTriggered: win.app.previewSound(volPreviewRule.file(win.app.settings.pref("snd.notify"), win.app.settings.pref("snd.notify.variant")), true)
                                    }
                                }
                                Controls.Label {
                                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                    Layout.preferredWidth: Th.px(40)   // P22: grows with its scaled text ("100%" at 150 %)
                                    text: Math.round(sndVolume.value) + "%"
                                    color: Th.settingsLabelFg
                                    font.pixelSize: Math.round(13 * Th.textScale)
                                    horizontalAlignment: Text.AlignRight
                                }
                            }
                        }
                    }
                }

                // ================================ Shortcuts ================================
                // 11.0 (ACTIONS.md §8.8; the web's ShortcutsPane.tsx): any action can get a key, clashes flagged
                SettingsPage {
                    id: shortcutsPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "shortcuts"
                    app: win.app
                    title: win.paneInfo.shortcuts.t
                    description: win.paneInfo.shortcuts.d
                    ShortcutsPane { Layout.fillWidth: true; app: win.app; preset: win.shortcutsPreset; onPresetTaken: win.shortcutsPreset = "" }
                }

                // ================================ Overlay ================================
                // the in-game "who's talking" HUD (OverlayWindow.qml): a click-through compositor layer ABOVE fullscreen
                // windows — never injected into a game, never scans what's running
                SettingsPage {
                    id: overlayPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "overlay"
                    app: win.app
                    title: win.paneInfo.overlay.t
                    description: win.paneInfo.overlay.d

                    SettingsSection {
                        title: qsTr("Voice overlay")
                        SettingsRow {   // 10.1 (TH-SET-20)
                            app: win.app
                            visible: win.app.mOverlayUnavailable
                            iconName: "dialog-warning"
                            iconColor: Th.settingsErrorFg
                            label: qsTr("Overlay unavailable")
                            labelColor: Th.settingsErrorFg
                            description: qsTr("The KDE layer-shell QML module didn't load on this system.")
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "overlay.overlay"
                            label: qsTr("Voice overlay")
                            description: qsTr("Click-through pills in a corner showing who's talking — visible over fullscreen games. Nothing is injected or scanned (no anti-cheat risk), and it costs nothing while nobody talks.")
                            toggle: overlaySw
                            trailing: ThSwitch {
                                id: overlaySw
                                Accessible.name: "Voice overlay (who's talking)"
                                enabled: !win.app.mOverlayUnavailable
                                checked: win.app.mOverlayEnabled
                                onToggled: { win.app.settings.applyOverlayEnabled(checked); if (checked) win.app.ensureOverlay(); checked = Qt.binding(() => win.app.mOverlayEnabled) }
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "overlay.overlay-show"
                            enabled: win.app.mOverlayEnabled && !win.app.mOverlayUnavailable
                            label: qsTr("Show")
                            trailing: ThComboBox {
                                Layout.preferredWidth: 240
                                Accessible.name: "Show the overlay"
                                model: ["Only while someone talks", "Always during a call"]
                                currentIndex: win.app.mOverlayMode === "always" ? 1 : 0
                                onActivated: (i) => win.app.settings.applyOverlayMode(i === 1 ? "always" : "speaking")
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "overlay.overlay-corner"
                            enabled: win.app.mOverlayEnabled && !win.app.mOverlayUnavailable
                            label: qsTr("Corner")
                            trailing: ThComboBox {
                                id: overlayCornerBox
                                Layout.preferredWidth: 240
                                readonly property var vals: ["tl", "tr", "bl", "br"]
                                Accessible.name: "Overlay corner"
                                model: ["Top left", "Top right", "Bottom left", "Bottom right"]
                                currentIndex: Math.max(0, vals.indexOf(win.app.mOverlayCorner))
                                onActivated: (i) => win.app.settings.applyOverlayCorner(vals[i])
                            }
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "overlay.overlay-hide-sharing"
                            enabled: win.app.mOverlayEnabled && !win.app.mOverlayUnavailable
                            label: qsTr("Hide while screen sharing")
                            description: qsTr("The overlay shows in your share when it's on the shared screen.")
                            toggle: hideShareSw
                            trailing: ThSwitch {
                                id: hideShareSw
                                Accessible.name: "Hide while screen sharing"
                                checked: win.app.mOverlayHideShare
                                onToggled: win.app.settings.applyOverlayHideShare(checked)
                            }
                        }
                        // Preview works even while the overlay is off (demo pills), so the corner can be judged first
                        SettingsRow {
                            app: win.app
                            enabled: !win.app.mOverlayUnavailable
                            label: qsTr("Preview")
                            description: qsTr("Shows sample pills for 10 seconds.")
                            trailing: ThButton { app: win.app; icon.name: "view-preview-symbolic"; text: qsTr("Preview (10 s)")
                                                   onClicked: { win.app.ensureOverlay(); if (win.app._overlayWin) win.app._overlayWin.startPreview() } }
                        }
                    }
                }

                // ================================ About & help ================================
                // (replaces the About sheet: the ☰ menu's "About Tin Hat" and app.about land here)
                SettingsPage {
                    id: aboutPage
                    anchors.fill: parent
                    visible: !win.searching && win.currentKey === "about"
                    app: win.app
                    title: win.paneInfo.about.t
                    description: win.paneInfo.about.d

                    SettingsSection {
                        SettingsRow {
                            id: tinhatRow
                            app: win.app
                            anchorIds: ["about.updates", "about.whats-new"]
                            readonly property bool selfUpdates: win.app.mCanSelfUpdate || win.app.updater.channel === "flatpak"
                            readonly property string channelText: win.app.updater.channel === "flatpak" ? qsTr("Flatpak")
                                : (win.app.updater.channel === "pacman-final" ? "pacman" : (Qt.platform.os === "windows" ? qsTr("Windows") : ""))
                            readonly property bool statusWorthShowing: win.app.mUpdateStatus.length > 0
                                && win.app.mUpdateStatus !== "You're on the latest version" && win.app.mUpdateStatus !== "Update available"
                                && win.app.mUpdateStatus !== "Checking for updates…"
                            // a failed check says so plainly; the details stay in a tooltip (what a bug report needs)
                            readonly property string statusText: win.app.mUpdateStatus.indexOf("Update check failed") === 0
                                ? qsTr("Couldn't reach the update server — try again later.") : win.app.mUpdateStatus
                            HoverHandler { id: tinhatHover }
                            Controls.ToolTip.text: win.app.mUpdateStatus
                            Controls.ToolTip.visible: tinhatHover.hovered && tinhatRow.statusWorthShowing && tinhatRow.statusText !== win.app.mUpdateStatus
                            Controls.ToolTip.delay: Tokens.tipDelay
                            label: qsTr("Tin Hat")
                            labelPixelSize: 17
                            labelWeight: Font.DemiBold
                            // 10.1 (TH-DOC-12): the build version + channel is what a person (and a bug report) needs
                            description: "Version " + win.app.mAppVersion + " (" + win.app.mBuildHash + ")"
                                         + (tinhatRow.channelText.length > 0 ? " · " + tinhatRow.channelText : "")
                                         + (tinhatRow.statusWorthShowing ? "\n" + tinhatRow.statusText : "")
                            leading: TinHatLoader { Layout.preferredWidth: 56; Layout.preferredHeight: 56; running: false }
                            trailing: [
                                ThButton {
                                    app: win.app
                                    highlighted: win.app.mUpdateReady || win.app.mUpdateAvailable
                                    // the updater's states (10.1 TH-PKG-02: the same condition as the ☰ item and the banner)
                                    text: win.app.mUpdateReady ? qsTr("Restart to update")
                                        : win.app.mUpdateDownloading ? qsTr("Downloading…")
                                        : win.uChecking ? qsTr("Checking…")
                                        : win.app.mUpdateAvailable ? (tinhatRow.selfUpdates ? "Update to " + win.app.mLatestVersion : "How to update")
                                        : win.app.mUpdateStatus === "You're on the latest version" ? qsTr("You're up to date") : qsTr("Check for updates")
                                    icon.name: win.app.mUpdateReady ? "view-refresh-symbolic" : (win.app.mUpdateStatus === "You're on the latest version" && !win.app.mUpdateAvailable ? "checkmark-symbolic" : "")
                                    enabled: !win.app.mUpdateDownloading && !win.uChecking
                                    onClicked: {
                                        if (win.app.mUpdateReady) win.app.updater.restart()
                                        else if (win.app.mUpdateAvailable && tinhatRow.selfUpdates) win.app.updater.downloadAndApply()
                                        else if (win.app.mUpdateAvailable) win.toast("Update: " + win.app.manualUpdateHint, "long")
                                        else win.app.updater.checkForUpdates()
                                    }
                                },
                                ThButton { app: win.app; flat: true; text: qsTr("What's new"); onClicked: win.handOff("about", "whatsNew") }
                            ]
                        }
                        // 0.8.16 (Windows): where this copy lives + the one-click install
                        SettingsRow {
                            app: win.app
                            visible: Qt.platform.os === "windows"
                            label: win.app.mPortableRun ? qsTr("Running from a folder") : qsTr("Installed")
                            description: win.app.mPortableRun
                                ? (win.app.mInstalledVersion.length > 0 ? "Version " + win.app.mInstalledVersion + " is installed separately." : "Install it for a Start-menu shortcut and automatic updates.")
                                : (win.app.mCanSelfUpdate ? qsTr("In your apps — updates apply automatically.") : qsTr("Development build."))
                            trailing: GlowButton {
                                app: win.app
                                visible: win.app.mPortableRun
                                readonly property bool haveNewer: win.app.mInstalledVersion.length > 0 && win.app.verNewerOrSame(win.app.mInstalledVersion, win.app.mAppVersion)
                                text: win.app.mInstalling ? qsTr("Installing…") : (haveNewer ? qsTr("Open installed") : qsTr("Install to your apps"))
                                busy: win.app.mInstalling
                                enabled: !win.app.mInstalling
                                onClicked: { if (haveNewer) win.app.updater.openInstalled(); else win.app.updater.installToApps() }
                            }
                        }
                    }
                    SettingsSection {
                        title: qsTr("Help")
                        SettingsRow {
                            app: win.app
                            anchorId: "about.tour"
                            clickable: true
                            iconName: "help-hint-symbolic"
                            label: qsTr("Take the tour")
                            description: qsTr("A quick walk around Tin Hat.")
                            onClicked: win.handOff("", "tour")
                        }
                        SettingsRow {
                            app: win.app
                            anchorId: "about.shortcut-list"
                            clickable: true
                            iconName: "input-keyboard-symbolic"
                            label: qsTr("Keyboard shortcuts")
                            description: qsTr("Every key at a glance. Change them in Shortcuts.")
                            onClicked: win.handOff("about", "shortcuts")
                        }
                        SettingsRow {
                            visible: win.app.serverOn("reports")   // selfhost: only where the server's owner takes reports
                            app: win.app
                            anchorId: "about.report"
                            clickable: true
                            iconName: "tools-report-bug-symbolic"
                            label: qsTr("Report a problem")
                            description: qsTr("Sends a note and this session's log to your server's owner.")
                            onClicked: win.handOff("about", "bugReport")
                        }
                    }
                    SettingsSection {
                        title: qsTr("Account")
                        SettingsRow {
                            app: win.app
                            anchorId: "about.sign-out"
                            label: qsTr("Signed in as")
                            description: win.app.mUserId
                            trailing: DangerButton { app: win.app; text: qsTr("Sign out"); onClicked: win.handOff("about", "signOut") }
                        }
                    }
                    Controls.Label {
                        Layout.fillWidth: true
                        text: "A ground-up native client for your Tin Hat server — no Electron, no webview (Tin Hat Web is the same app in a browser). "
                            + "First-class Plasma/Wayland feel, with hardware (NVENC) screen sharing in calls."
                        color: Th.settingsHintFg
                        font.pixelSize: Math.round(12 * Th.textScale)
                        wrapMode: Text.Wrap
                    }
                }

                // ================================ the save bar (Profile, §5) ================================
                Rectangle {
                    id: saveBar
                    visible: win.saveBarShown
                    x: 28
                    width: win.innerWidth
                    height: 48
                    y: contentArea.height - 16 - height
                    radius: Tokens.radiusMd
                    color: Th.settingsSaveBarBg
                    border.width: 1
                    border.color: Th.settingsSaveBarBorder
                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Tokens.space8
                        anchors.rightMargin: Tokens.space4
                        spacing: Tokens.space4
                        Controls.Label {
                            Layout.fillWidth: true
                            text: win.nameEmpty ? qsTr("Your display name can't be empty.") : qsTr("You have unsaved changes.")
                            color: win.nameEmpty ? Th.settingsErrorFg : Th.settingsSaveBarFg
                            font.pixelSize: Math.round(13 * Th.textScale)
                            elide: Text.ElideRight
                        }
                        ThButton { app: win.app; flat: true; text: qsTr("Reset"); enabled: !win.sBusy; onClicked: win.resetProfile() }
                        GlowButton { app: win.app; text: qsTr("Save changes"); busy: win.sBusy; enabled: !win.sBusy && !win.nameEmpty; onClicked: win.saveProfile() }
                    }
                }

                // ================================ the status strip ================================
                Rectangle {
                    id: strip
                    visible: win.stripText.length > 0
                    readonly property real maxW: Math.min(win.innerWidth, 560)
                    width: Math.min(stripRow.implicitWidth + 32, strip.maxW)
                    height: Math.max(36, stripRow.implicitHeight + 12)
                    x: 28 + (win.innerWidth - width) / 2
                    y: contentArea.height - 16 - height - (win.saveBarShown ? 48 + 10 : 0)
                    radius: height / 2
                    color: Th.settingsCardBg
                    border.width: 1
                    border.color: win.stripError ? Th.settingsDangerBorder : Th.settingsCardBorder
                    RowLayout {
                        id: stripRow
                        anchors.centerIn: parent
                        width: Math.min(implicitWidth, strip.maxW - 32)
                        spacing: Tokens.space5
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            Layout.fillWidth: true
                            Layout.maximumWidth: strip.maxW - 32 - (stripBtn.visible ? stripBtn.implicitWidth + 10 : 0)
                            text: win.stripText
                            // outcome-coloured: errors must not celebrate in accent
                            color: win.stripError ? Th.settingsStatusFgError : Th.settingsStatusFg
                            font.pixelSize: Math.round(13 * Th.textScale)
                            elide: Text.ElideRight
                        }
                        ThButton {
                            id: stripBtn
                            app: win.app
                            flat: true
                            implicitHeight: 26
                            visible: win.stripAction.length > 0
                            text: win.stripAction
                            onClicked: { var cb = win._stripCb; win.stripText = ""; win.stripAction = ""; win._stripCb = null; if (cb) cb() }
                        }
                    }
                }
            }
        }
    }
}
