// SoundboardPopover.qml — the soundboard as a product (0.8.22).
//
// USAGE it is built for: mid-call, "I need that clip in under two seconds", ten times an
// evening. So: it lives INSIDE the main window as a popover above the call bar (never lost
// behind the app), opens from the call-bar button / the composer button / Ctrl+Shift+S,
// Esc closes it, one search box on top filters your sounds instantly and searches the web
// from two letters, favourites carry 1-9 hotkeys, the playing card shows a progress ring,
// and you can upload your own clips (button or drop a file on it). Playback and publish
// both come from the server's clip cache (0.8.21), so the board no longer depends on
// myinstants being reachable for what you already saved.
//
// Public surface kept from SoundboardPanel (Main.qml callers unchanged): roomId,
// roomSounds, personalSounds, searchResults, searching, errorText, callPlaying,
// playingUrl, playingName, playStartedAt, localNote, openOrRaise(), stopCurrent(),
// startSound(url, name), the playSound/stopSound/add*/remove*/searchSounds signals.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import QtQuick.Shapes
import QtQuick.Dialogs
import QtMultimedia
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the soundboard.* tokens

ThPopup {
    id: sheet
    required property var app
    property string roomId: ""
    property var roomSounds: []      // [{stateKey,name,sourceUrl,emoji,duration,setBy}]
    property var personalSounds: []  // [{name,sourceUrl,emoji,duration}] — the FAVOURITES
    property var searchResults: []   // [{name,url,duration}]
    property bool searching: false
    property string errorText: ""
    property bool callPlaying: false // mirrored: the call's "sound" track is live
    property bool uploading: false
    readonly property string myId: app.mMyId || ""

    signal playSound(string url)
    signal stopSound()
    signal addRoomSound(string name, string url, string emoji, int duration)
    signal removeRoomSound(string stateKey)
    signal addPersonalSound(string name, string url, string emoji, int duration)
    signal removePersonalSound(int index)
    signal searchSounds(string query)
    signal uploadRequested(string fileUrl, string name)

    parent: Controls.Overlay.overlay
    modal: false
    dim: false
    focus: true
    closePolicy: Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnPressOutside
    width: Math.min(680, (parent ? parent.width : 680) - 40)
    // As tall as its content, capped — an empty board is a compact card, a full one scrolls.
    height: Math.min((parent ? parent.height : 700) - 140, Math.max(220, implicitHeight))
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.max(16, parent.height - height - 120) : 0
    padding: 0

    function openOrRaise() {
        if (!visible) open()
        Qt.callLater(function() { searchField.forceActiveFocus() })
    }
    onOpened: { searchField.forceActiveFocus(); if (app.mRoomId && app.mRoomId.length > 0) app.soundboardRefresh() }

    // ---- playback state (identical model to 0.8.21) ----
    property string playingUrl: ""
    property string playingName: ""
    property double playStartedAt: 0
    property string localNote: ""
    property string query: ""
    function matches(d) {
        var q = sheet.query.trim().toLowerCase()
        return q.length === 0 || String((d && d.name) || "").toLowerCase().indexOf(q) >= 0
    }
    readonly property var favShown: sheet.personalSounds.filter(sheet.matches)
    readonly property var roomShown: sheet.roomSounds.filter(sheet.matches)
    readonly property var recentShown: (app.mSbRecent || []).filter(sheet.matches)
    readonly property bool webSearchable: sheet.query.trim().length >= 2
    // 11.0 (GPU.md §2.5 determinate progress, §2.8 — the web's 4f6d741): the card's ring moves at most 4× a second and
    // only while the motion switch is on (it followed every position update of the player); its timer runs at 1 s while
    // the window is not focused, and nothing moves then
    property real progress: 0
    onPlayingUrlChanged: if (sheet.playingUrl.length === 0) sheet.progress = 0
    Timer {
        interval: Motion.focused ? 250 : 1000; repeat: true
        running: sheet.playingUrl.length > 0
        triggeredOnStart: true
        onTriggered: {
            if (!Motion.animate) return
            var p = localPlayer.duration > 0 ? Math.min(1, localPlayer.position / localPlayer.duration) : 0
            if (Math.abs(p - sheet.progress) > 0.002) sheet.progress = p
        }
    }

    function _localFailed() {
        var inCall = !!(sheet.app && sheet.app.mInCall)
        sheet.localNote = inCall ? qsTr("Couldn't play that on your speakers — the call still hears it.")
                                 : qsTr("Couldn't play that sound.")
        if (!inCall) { sheet.playingUrl = ""; sheet.playingName = "" }
    }
    Timer {
        interval: Motion.focused ? 300 : 1000; repeat: true   // 11.0 (GPU.md §2.8): the watchdog ≥ 1 s while not focused
        running: sheet.playingUrl.length > 0
        onTriggered: {
            if (Date.now() - sheet.playStartedAt < 1500) return
            var localBusy = localPlayer.playbackState === MediaPlayer.PlayingState
            if (!localBusy && !sheet.callPlaying) { sheet.playingUrl = ""; sheet.playingName = "" }
        }
    }
    MediaPlayer {
        id: localPlayer
        audioOutput: AudioOutput { id: localOut; volume: 1.0 }
        onMediaStatusChanged: {
            if (mediaStatus === MediaPlayer.EndOfMedia) { sheet.playingUrl = ""; sheet.playingName = "" }
            else if (mediaStatus === MediaPlayer.InvalidMedia) { console.warn("[soundboard] local playback: invalid media", source); sheet._localFailed() }
        }
        onErrorOccurred: function(err, msg) { console.warn("[soundboard] local playback error:", err, msg); sheet._localFailed() }
    }
    // widgets W2 (the Soundboard pad, WIDGETS.md §22): the advisory `use_soundboard` permission — in a call whose roles
    // turned it off for you nothing plays (not even the local copy); the panel and the pad show the same line (red)
    property bool noteIsError: false
    function gate() {
        var c = sheet.app ? sheet.app.soundboardCtl : null
        if (!c) return { allowed: true, hint: "" }
        try { return JSON.parse(String(c.padGate(!!sheet.app.mInCall, JSON.stringify(sheet.app.mCallPerms || {})))) } catch (e) { return { allowed: true, hint: "" } }
    }
    function startSound(url, name, emoji) {
        if (!url || url.length === 0) return
        var g = sheet.gate()
        if (!g.allowed) { sheet.localNote = g.hint; sheet.noteIsError = true; return }
        sheet.noteIsError = false
        stopCurrent()
        var playUrl = sheet.app ? String(sheet.app.soundboardClipUrl(url)) : ""
        // M9: a sound that isn't on the server or myinstants never plays (soundboard.rs clip_url_for)
        if (playUrl.length === 0) {
            sheet.localNote = qsTr("This sound isn't on your server or myinstants, so Tin Hat won't play it.")
            sheet.noteIsError = true
            return
        }
        console.log("[soundboard] play", name || "", "->", playUrl)
        // server 0.3.4: QtMultimedia can't send the bearer — the clip URL to play (a signed link for a myinstants
        // sound) comes back through soundboardCtl.clipResolved; until then nothing plays (usually a few ms)
        sheet.pendingClip = url
        localPlayer.source = ""
        if (sheet.app && sheet.app.soundboardCtl) sheet.app.soundboardCtl.resolveClip(url)
        else sheet._playLocal(playUrl)
        sheet.playingUrl = url
        sheet.playingName = name || ""
        sheet.playStartedAt = Date.now()
        sheet.localNote = ""
        sheet.playSound(url)
        if (sheet.app.sbPushRecent) sheet.app.sbPushRecent(name || "", url, emoji || "")
    }
    // the source being resolved for the local copy (resolveClip → onClipResolved); "" = none
    property string pendingClip: ""
    function _playLocal(playUrl) {
        localPlayer.source = ""
        localPlayer.source = playUrl
        localPlayer.play()
    }
    Connections {
        target: (sheet.app && sheet.app.soundboardCtl) ? sheet.app.soundboardCtl : null
        function onClipResolved(sourceUrl, playUrl) {
            if (String(sourceUrl) !== sheet.pendingClip || sheet.pendingClip.length === 0) return   // stopped / replaced meanwhile
            sheet.pendingClip = ""
            if (String(playUrl).length > 0) sheet._playLocal(String(playUrl))
        }
    }
    function stopCurrent() {
        sheet.pendingClip = ""
        if (sheet.playingUrl.length === 0) return
        localPlayer.stop()
        sheet.stopSound()
        sheet.playingUrl = ""
        sheet.playingName = ""
    }
    function toggleSound(url, name, emoji) {
        if (url.length > 0 && url === sheet.playingUrl) stopCurrent()
        else startSound(url, name, emoji)
    }
    function isFavourite(url) {
        for (var i = 0; i < sheet.personalSounds.length; i++) if (sheet.personalSounds[i].sourceUrl === url) return true
        return false
    }
    function favouriteIndex(url) {
        for (var i = 0; i < sheet.personalSounds.length; i++) if (sheet.personalSounds[i].sourceUrl === url) return i
        return -1
    }
    function roomEntry(url) {
        for (var i = 0; i < sheet.roomSounds.length; i++) if (sheet.roomSounds[i].sourceUrl === url) return sheet.roomSounds[i]
        return null
    }
    // QOL A16.0 (product call P12 (a)) + A16.1: one key rule for the board and the search box. Digits 1-9 play the shown
    // favourites whenever the box doesn't have focus OR is empty (it is focused on open, so the hotkeys used to be
    // swallowed); a digit with no favourite behind it types into an empty box. Enter in the box plays the first match in
    // screen order: favourites, room sounds, recent, then the web (it used to look at favourites only).
    // SHARED LOGIC: sbKeyAction is Tin Hat Web's soundboard/keys.ts, rule for rule; tools/soundboard-keys-test.mjs runs
    // it on the shared vectors (crates/app/src/testvectors/soundboard-keys.json).
    // BEGIN soundboard-keys pure (tools/soundboard-keys-test.mjs)
    /// "fav:N" / "room:0" / "recent:0" / "web:0" = play that one; "none" = the key is taken, nothing plays; "type" = not
    /// the soundboard's key (it types / goes to the focused control). c = {fav, room, recent, web} shown counts.
    function sbKeyAction(key, mods, inSearch, query, c) {
        if (key.length === 1 && key >= "1" && key <= "9") {
            if (mods) return "type"
            if (inSearch && query.length > 0) return "type"
            var n = Number(key)
            if (n <= c.fav) return "fav:" + (n - 1)
            return inSearch ? "type" : "none"
        }
        if (key === "Enter" && inSearch && !mods) {
            var order = ["fav", "room", "recent", "web"]
            for (var i = 0; i < order.length; i++) if (c[order[i]] > 0) return order[i] + ":0"
            return "none"
        }
        return "type"
    }
    // END soundboard-keys pure
    /// a Qt key event → sbKeyAction's key ("1".."9", "Enter", else "other") and mods
    function _sbKey(ev) {
        if (ev.key >= Qt.Key_1 && ev.key <= Qt.Key_9) return String(ev.key - Qt.Key_0)
        if (ev.key === Qt.Key_Return || ev.key === Qt.Key_Enter) return "Enter"
        return "other"
    }
    function _sbMods(ev) { return (ev.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) !== 0 }
    /// run a key through sbKeyAction; true = taken (accept the event)
    function runKey(ev, inSearch) {
        var a = sheet.sbKeyAction(sheet._sbKey(ev), sheet._sbMods(ev), inSearch, searchField.text,
                                  { fav: sheet.favShown.length, room: sheet.roomShown.length, recent: sheet.recentShown.length, web: sheet.searchResults.length })
        if (a === "type") return false
        var parts = a.split(":")
        var from = parts[0] === "fav" ? sheet.favShown : parts[0] === "room" ? sheet.roomShown
                 : parts[0] === "recent" ? sheet.recentShown : parts[0] === "web" ? sheet.searchResults : []
        var d = from[Number(parts[1])]
        if (d) sheet.toggleSound(d.sourceUrl || d.url || "", d.name || "", d.emoji || "")
        return true
    }

    // ---- upload ----
    FileDialog {
        id: uploadDialog
        title: qsTr("Add a sound")
        nameFilters: ["Audio (*.mp3 *.ogg *.opus *.wav *.m4a *.webm)", "All files (*)"]
        onAccepted: sheet._uploadUrl(selectedFile)
    }
    function _uploadUrl(fileUrl) {
        var s = String(fileUrl)
        var base = s.substring(s.lastIndexOf("/") + 1).replace(/\.[a-z0-9]+$/i, "")
        try { base = decodeURIComponent(base) } catch (e) {}
        sheet.uploadRequested(s, base.replace(/[_-]+/g, " "))
    }

    background: Rectangle {
        color: Th.soundboardBg
        radius: Tokens.radiusXl
        border.width: 1
        border.color: Th.soundboardBorder
        // Drop an audio file anywhere on the board to add it.
        DropArea {
            anchors.fill: parent
            onEntered: (drag) => { if (drag.hasUrls) drag.accept() }
            onDropped: (drop) => { if (drop.hasUrls && drop.urls.length > 0) { sheet._uploadUrl(drop.urls[0]); drop.accept() } }
            Rectangle {
                anchors.fill: parent
                visible: parent.containsDrag
                radius: Tokens.radiusXl
                color: Th.soundboardDropBg
                border.width: 2; border.color: Th.soundboardDropBorder
                Controls.Label { anchors.centerIn: parent; text: qsTr("Drop to add this sound"); color: Th.soundboardDropFg; font.bold: true; font.pointSize: 14 * Th.textScale }
            }
        }
    }

    // ---- a sound card ----
    component SoundCard: Rectangle {
        id: card
        property string soundName: ""
        property string soundUrl: ""
        property string soundEmoji: ""
        property int hotkey: 0            // 1..9 shows a badge
        property bool removable: false
        property string kind: "fav"       // fav | room | recent | web
        signal remove()
        readonly property bool isPlaying: soundUrl.length > 0 && soundUrl === sheet.playingUrl
        implicitWidth: 108
        implicitHeight: 92
        radius: Tokens.radiusLg
        color: isPlaying ? Th.soundboardCardBgActive
             : (cardHover.hovered ? Th.soundboardCardBgHover : Th.soundboardCardBg)
        border.width: isPlaying ? 2 : 1
        border.color: isPlaying ? Th.soundboardCardBorderActive : Th.soundboardCardBorder
        Behavior on color { ColorAnimation { duration: Motion.dur } }
        scale: cardTap.pressed ? 0.96 : 1.0
        Behavior on scale { NumberAnimation { duration: Motion.durShort } }
        HoverHandler { id: cardHover }
        TapHandler {
            id: cardTap
            acceptedButtons: Qt.LeftButton
            onTapped: sheet.toggleSound(card.soundUrl, card.soundName, card.soundEmoji)
        }
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: cardMenu.popup()
        }
        // Emoji + progress ring.
        Item {
            anchors.top: parent.top
            anchors.topMargin: Tokens.space4
            anchors.horizontalCenter: parent.horizontalCenter
            width: 40; height: 40
            Shape {
                anchors.fill: parent
                visible: card.isPlaying
                antialiasing: true
                ShapePath {
                    strokeColor: Th.soundboardProgressTrack; strokeWidth: 3; fillColor: "transparent"; capStyle: ShapePath.RoundCap
                    PathAngleArc { centerX: 20; centerY: 20; radiusX: 18; radiusY: 18; startAngle: -90; sweepAngle: 360 }
                }
                ShapePath {
                    strokeColor: Th.soundboardProgressFill; strokeWidth: 3; fillColor: "transparent"; capStyle: ShapePath.RoundCap
                    PathAngleArc { centerX: 20; centerY: 20; radiusX: 18; radiusY: 18; startAngle: -90; sweepAngle: 360 * sheet.progress }
                }
            }
            Controls.Label {
                anchors.centerIn: parent
                visible: !card.isPlaying
                textFormat: Text.PlainText
                text: card.soundEmoji.length > 0 ? card.soundEmoji : "🔊"
                font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.6 * Th.textScale
            }
            Kirigami.Icon {
                anchors.centerIn: parent
                visible: card.isPlaying
                source: "media-playback-stop"
                color: Th.soundboardCardIconActive
                implicitWidth: 18; implicitHeight: 18
            }
        }
        Controls.Label {
            anchors { left: parent.left; right: parent.right; bottom: parent.bottom; margins: Tokens.space3 }
            textFormat: Text.PlainText
            text: card.soundName
            color: Th.soundboardCardFg
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            maximumLineCount: 2
            wrapMode: Text.WordWrap
            font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
        }
        // Hotkey badge.
        Rectangle {
            visible: card.hotkey > 0
            anchors { top: parent.top; left: parent.left; margins: 5 }
            width: 18; height: 18; radius: Tokens.radiusSm
            color: Th.soundboardHotkeyBg
            border.width: 1; border.color: Th.soundboardHotkeyBorder
            Controls.Label { anchors.centerIn: parent; textFormat: Text.PlainText; text: card.hotkey; color: Th.soundboardHotkeyFg; font.bold: true; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale }
        }
        // Remove ✕ on hover (own sounds only).
        ThToolButton {
            z: 1
            visible: card.removable && cardHover.hovered
            anchors { top: parent.top; right: parent.right; margins: Tokens.space1 }
            icon.name: "edit-delete-remove"
            implicitWidth: 22; implicitHeight: 22
            Controls.ToolTip.text: qsTr("Remove")
            Controls.ToolTip.delay: Tokens.tipDelay
            Controls.ToolTip.visible: hovered
            onClicked: card.remove()
        }
        KeyMenu {
            id: cardMenu
            margins: Tokens.space3
            Controls.MenuItem {
                text: card.isPlaying ? qsTr("Stop") : qsTr("Play")
                icon.name: card.isPlaying ? "media-playback-stop" : "media-playback-start"
                onTriggered: sheet.toggleSound(card.soundUrl, card.soundName, card.soundEmoji)
            }
            Controls.MenuSeparator {}
            Controls.MenuItem {
                text: sheet.isFavourite(card.soundUrl) ? qsTr("Remove from favourites") : qsTr("Add to favourites")
                icon.name: sheet.isFavourite(card.soundUrl) ? "starred-symbolic" : "non-starred-symbolic"
                onTriggered: {
                    var i = sheet.favouriteIndex(card.soundUrl)
                    if (i >= 0) sheet.removePersonalSound(i)
                    else sheet.addPersonalSound(card.soundName || "Sound", card.soundUrl, card.soundEmoji, 0)
                }
            }
            Controls.MenuItem {
                readonly property var re: sheet.roomEntry(card.soundUrl)
                enabled: sheet.roomId.length > 0 && (!re || (sheet.myId.length > 0 && re.setBy === sheet.myId))
                text: re ? qsTr("Remove from room sounds") : qsTr("Add to room sounds")
                icon.name: re ? "list-remove-symbolic" : "list-add-symbolic"
                onTriggered: { if (re) sheet.removeRoomSound(re.stateKey || ""); else sheet.addRoomSound(card.soundName || "Sound", card.soundUrl, card.soundEmoji, 0) }
            }
            Controls.MenuSeparator {}
            Controls.MenuItem {
                text: qsTr("Copy link")
                icon.name: "edit-copy-symbolic"
                onTriggered: sheet.app.copyText(card.soundUrl)
            }
        }
    }

    component CardGrid: Flow {
        id: grid
        property var sounds: []
        property bool hotkeys: false
        property bool removableAll: false
        property string kind: "fav"
        signal removeItem(var d, int i)
        Layout.fillWidth: true
        spacing: Tokens.space4
        Repeater {
            model: grid.sounds
            delegate: SoundCard {
                required property var modelData
                required property int index
                soundName: modelData.name || ""
                soundUrl: modelData.sourceUrl || modelData.url || ""
                soundEmoji: modelData.emoji || ""
                hotkey: grid.hotkeys && index < 9 ? index + 1 : 0
                removable: grid.removableAll || (grid.kind === "room" && sheet.myId.length > 0 && modelData.setBy === sheet.myId)
                kind: grid.kind
                onRemove: grid.removeItem(modelData, index)
            }
        }
    }
    component SectionHead: RowLayout {
        property string title: ""
        property string hint: ""
        Layout.fillWidth: true
        Layout.topMargin: Tokens.space3
        Controls.Label { textFormat: Text.PlainText; text: title; color: Th.soundboardSectionFg; font.bold: true }
        Controls.Label { textFormat: Text.PlainText; text: hint; color: Th.soundboardSectionHintFg; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale; Layout.fillWidth: true; elide: Text.ElideRight }
    }

    contentItem: ColumnLayout {
        spacing: 0
        focus: true
        Keys.onPressed: (ev) => {
            if (ev.key === Qt.Key_Escape) { sheet.close(); ev.accepted = true }
            else if (!searchField.activeFocus && sheet.runKey(ev, false)) ev.accepted = true   // the box runs its own
        }
        // ---- header ----
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Tokens.space7
            Layout.bottomMargin: Tokens.space4
            spacing: Tokens.space5
            Kirigami.Icon { source: "emblem-music-symbolic"; color: Th.soundboardTitleIcon; implicitWidth: 22; implicitHeight: 22 }
            Controls.Label {
                text: qsTr("Soundboard")
                color: Th.soundboardTitleFg; font.bold: true
                font.pointSize: (Kirigami.Theme.defaultFont.pointSize + 2) * Th.textScale
            }
            Kirigami.SearchField {
                id: searchField
                Layout.fillWidth: true
                placeholderText: qsTr("Search your sounds and the web…")
                onTextChanged: { sheet.query = text; sheet.searchSounds(text.trim().length >= 2 ? text.trim() : "") }
                Keys.onPressed: (ev) => {
                    // QOL A16.0 / A16.1: digits are hotkeys while the box is empty; Enter plays the first match
                    if (sheet.runKey(ev, true)) ev.accepted = true
                }
            }
            ThToolButton {
                icon.name: "list-add-symbolic"
                text: sheet.uploading ? qsTr("Uploading…") : "Add"
                enabled: !sheet.uploading
                Controls.ToolTip.text: qsTr("Upload your own clip (mp3/ogg/wav, 3 MB) — or drop a file on the board")
                Controls.ToolTip.delay: Tokens.tipDelay
                Controls.ToolTip.visible: hovered
                onClicked: uploadDialog.open()
            }
            ThToolButton { icon.name: "window-close-symbolic"; onClicked: sheet.close(); Controls.ToolTip.text: qsTr("Close"); Controls.ToolTip.delay: Tokens.tipDelay; Controls.ToolTip.visible: hovered; Accessible.name: "Close" }
        }
        Controls.Label {
            visible: sheet.errorText.length > 0 || sheet.localNote.length > 0
            Layout.fillWidth: true
            Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7; Layout.bottomMargin: Tokens.space3
            textFormat: Text.PlainText
            text: sheet.errorText.length > 0 ? sheet.errorText : sheet.localNote
            color: (sheet.errorText.length > 0 || sheet.noteIsError) ? Th.soundboardStatusFgError : Th.soundboardStatusFg
            wrapMode: Text.WordWrap
        }
        // ---- body ----
        Controls.ScrollView {
            Controls.ScrollBar.vertical: FoxScrollBar {}
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            Controls.ScrollBar.horizontal.policy: Controls.ScrollBar.AlwaysOff
            ColumnLayout {
                width: parent.width
                spacing: Tokens.space3
                Item { Layout.preferredHeight: 2 }
                // Favourites (personal) — hotkeys 1-9
                SectionHead {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    title: "Favourites" + (sheet.favShown.length > 0 ? " · " + sheet.favShown.length : "")
                    hint: sheet.favShown.length > 0 ? qsTr("press 1-9 to play") : ""
                }
                CardGrid {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    visible: sheet.favShown.length > 0
                    sounds: sheet.favShown
                    hotkeys: true
                    removableAll: true
                    kind: "fav"
                    onRemoveItem: (d, i) => sheet.removePersonalSound(sheet.favouriteIndex(d.sourceUrl || d.url || ""))
                }
                Controls.Label {
                    visible: sheet.favShown.length === 0
                    Layout.fillWidth: true; Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    textFormat: Text.PlainText
                    text: sheet.personalSounds.length === 0
                        ? qsTr("Nothing here yet — add a clip with + Add, or search below. Right-click any sound to favourite it.")
                        : "No favourites match “" + sheet.query.trim() + "”."
                    color: Th.soundboardEmptyFg; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale; wrapMode: Text.WordWrap
                }
                // Room sounds
                SectionHead {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    title: "Room sounds" + (sheet.roomShown.length > 0 ? " · " + sheet.roomShown.length : "")
                    hint: qsTr("shared with everyone in this room")
                }
                CardGrid {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    visible: sheet.roomShown.length > 0
                    sounds: sheet.roomShown
                    kind: "room"
                    onRemoveItem: (d, i) => sheet.removeRoomSound(d.stateKey || "")
                }
                Controls.Label {
                    visible: sheet.roomShown.length === 0
                    Layout.fillWidth: true; Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    textFormat: Text.PlainText
                    text: sheet.roomSounds.length === 0 ? qsTr("Nothing shared yet — right-click a sound → Add to room sounds.")
                                                        : "No room sounds match “" + sheet.query.trim() + "”."
                    color: Th.soundboardEmptyFg; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale; wrapMode: Text.WordWrap
                }
                // Recent
                SectionHead {
                    visible: sheet.recentShown.length > 0
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    title: qsTr("Recent")
                }
                CardGrid {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    visible: sheet.recentShown.length > 0
                    sounds: sheet.recentShown
                    kind: "recent"
                }
                // From the web
                SectionHead {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    title: "From the web" + (sheet.searchResults.length > 0 ? " · " + sheet.searchResults.length : "")
                    hint: sheet.searching ? qsTr("searching…") : (sheet.webSearchable ? "" : qsTr("type two letters to search myinstants"))
                }
                CardGrid {
                    Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    visible: sheet.searchResults.length > 0
                    sounds: sheet.searchResults
                    kind: "web"
                }
                Controls.Label {
                    visible: sheet.webSearchable && !sheet.searching && sheet.searchResults.length === 0
                    Layout.fillWidth: true; Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7
                    textFormat: Text.PlainText
                    text: "No results on the web for “" + sheet.query.trim() + "”."
                    color: Th.soundboardEmptyFg; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                }
                Controls.Label {
                    Layout.fillWidth: true; Layout.leftMargin: Tokens.space7; Layout.rightMargin: Tokens.space7; Layout.bottomMargin: Tokens.space6
                    horizontalAlignment: Text.AlignRight
                    text: qsTr("Right-click a sound for more · web results by myinstants")
                    color: Th.soundboardFooterFg; opacity: 0.7
                    font.pointSize: Kirigami.Theme.smallFont.pointSize * 0.9 * Th.textScale
                }
            }
            FoxWheel {}
        }
    }
}
