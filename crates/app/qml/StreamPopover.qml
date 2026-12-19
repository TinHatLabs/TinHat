// StreamPopover.qml — the stream popover (0.8.22).
//
// ONE surface for "share my screen": what to share (source), how it looks (three
// quality presets + "Custom…": resolution, frame rate and bandwidth right here since 12.1.15,
// the rest behind "More settings…"), what people hear (an APP's audio — per-application capture —
// or everything, or nothing), and whether the stream is "for the recording only" (peers
// hide + mute it until they tune in; the Memories recorder still captures it). While
// live it shows a small real-time preview of exactly what is being sent, so you can tell
// the share works without asking anyone.
//
// Everything here drives the same CallController entry points the old ⚙ menus used —
// this is a front, not a new pipeline. Opened from the share button in the call bar.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import dev.tinhat.app // PipVideoItem (the preview surface, CPU-painted, NVIDIA-safe)

ThPopup {
    id: pop
    required property var app   // Main.qml root (mirrors: mCallSharing, mMusicPlaying, mAudioApps, …)
    required property var ctl   // callctl

    parent: Controls.Overlay.overlay
    modal: false
    dim: false
    focus: true
    closePolicy: Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnPressOutside
    width: Math.min(560, (parent ? parent.width : 560) - 40)
    x: parent ? Math.round((parent.width - width) / 2) : 0
    // Above the call bar (which sits ~110 px up from the bottom of the window).
    y: parent ? Math.max(16, parent.height - height - 120) : 0
    // A06.1 (12.1.16): never taller than the room above the call bar (in a very short window: the window less 16 px
    // top and bottom); the middle scrolls (shareScroll)
    readonly property real maxHeight: !parent ? implicitHeight
        : (parent.height - 136 >= 280 ? parent.height - 136 : Math.max(120, parent.height - 32))
    height: Math.min(implicitHeight, maxHeight)
    padding: 18

    readonly property bool live: app.mCallSharing
    // 10.1 (TH-POP-01): audio-only sharing is just as live — the chip + Stop follow both.
    readonly property bool anyLive: app.mCallSharing || app.mMusicPlaying
    // An audio pick that has not started yet (it starts with "Start sharing" / "Share audio").
    readonly property bool audioPending: audioChoice.length > 0 && !(app.mMusicPlaying && app.mMusicSourceName === audioChoice)
    // Windows (TH-CALL-01): the primary button must never silently share the primary monitor —
    // it stays disabled until a row is selected (one is pre-selected on open, visibly).
    readonly property bool needsPick: sources.length > 0 && chosenHandle.length === 0
    function sourceLabel(handle) {
        for (var i = 0; i < sources.length; i++) if (String(sources[i].handle) === handle) return sources[i].label
        return ""
    }
    readonly property bool inCall: app.mInCall || app.fakeCall === true
    // The first output's monitor = "everything I hear" (the pre-0.8.22 behaviour).
    readonly property string everythingId: {
        for (var i = 0; i < app.mAudioSources.length; i++)
            if (/\.monitor$/.test(app.mAudioSources[i].node)) return app.mAudioSources[i].node
        return ""
    }
    // Audio selection: "" = none · "app:<serial>" / "pid:<n>" · a device node (e.g. "<sink>.monitor")
    property string audioChoice: ""
    property bool moreSources: false
    // Windows: monitors + windows from ctl.shareSources(); [] on Linux (the portal picks).
    property var sources: []
    property string chosenKind: ""
    property string chosenHandle: ""
    readonly property var presets: [
        { label: qsTr("Smooth"), sub: qsTr("1080p · 60 fps"), w: 1920, h: 1080, fps: 60, kbps: 8000 },
        { label: qsTr("Sharp"),  sub: qsTr("1440p · 30 fps"), w: 2560, h: 1440, fps: 30, kbps: 12000 },
        { label: qsTr("Max"),    sub: qsTr("4K · 60 fps"),    w: 3840, h: 2160, fps: 60, kbps: 24000 }
    ]
    // Which preset the CURRENT quality ("maxW maxH fps kbps") matches; -1 = custom/auto.
    readonly property int presetIndex: {
        var q = String(app.mShareQuality || "").split(" ")
        for (var i = 0; i < presets.length; i++)
            if (parseInt(q[0]) === presets[i].w && parseInt(q[1]) === presets[i].h && parseInt(q[2]) === presets[i].fps)
                return i
        return -1
    }
    // 12.1.15: "Custom…" opens a small panel right here instead of the whole Settings window (ShareQuick.qml holds
    // the rules; Tin Hat Web has the same panel)
    property bool customOpen: false
    readonly property var quality4: [app._sqW(), app._sqH(), app._sqFps(), app._sqKbps()]
    readonly property ShareQuick quick: ShareQuick { resList: app.shareResList; bwList: app.shareBwList }
    function applyQuick(what, i) {
        var o = quick.pick(quality4, what, i)
        ctl.applyShareQuality(o[0], o[1], o[2], o[3])
    }
    readonly property string qualitySummary: {
        var q = String(app.mShareQuality || "").split(" ")
        if (q.length < 4) return ""
        if (parseInt(q[0]) === 0) return "Auto · " + q[2] + " fps"
        return q[1] + "p · " + q[2] + " fps · " + Math.round(parseInt(q[3]) / 1000) + " Mbps"
    }
    function audioLabelFor(id) {
        if (!id || id.length === 0) return qsTr("No audio")
        var i
        for (i = 0; i < app.mAudioApps.length; i++) if (app.mAudioApps[i].id === id) return app.mAudioApps[i].label
        for (i = 0; i < app.mAudioSources.length; i++) if (app.mAudioSources[i].node === id) return app.mAudioSources[i].label
        return id.replace(/\.monitor$/, "")
    }
    readonly property string audioSummary: app.mMusicPlaying ? audioLabelFor(app.mMusicSourceName) : "no audio"

    function syncFromApp() {
        audioChoice = app.mMusicPlaying ? app.mMusicSourceName : ""
        try { sources = JSON.parse(ctl.shareSources()) } catch (e) { sources = [] }
        chosenKind = ""; chosenHandle = ""
        // Pre-select the first monitor so the highlighted button always has a visible, NAMED
        // target (the row highlights + "Sharing: Screen 1" reads under the list).
        if (!live)
            for (var i = 0; i < sources.length; i++)
                if (sources[i].kind === "monitor") { chosenKind = "monitor"; chosenHandle = String(sources[i].handle); break }
    }
    // 12.3.1: the popover belongs to the call it was opened in: it closes when that call ends or changes, so no pick
    // or chosen window of one call is ever carried into the next (opening it again starts from the app's state)
    property string openedInCall: ""
    onInCallChanged: if (visible && openedInCall.length > 0 && !inCall) close()
    Connections {
        target: pop.app
        function onMCallRoomIdChanged() { if (pop.visible && pop.openedInCall.length > 0 && String(pop.app.mCallRoomId || "") !== pop.openedInCall) pop.close() }
    }
    onOpened: {
        customOpen = false
        openedInCall = app.mInCall ? String(app.mCallRoomId || "") : ""
        syncFromApp()
        ctl.refreshAudioSources()
        if (live && !previewPaused) ctl.pipStart("vid_selfshare")
    }
    // 11.0 (GPU.md §2.11): the preview pauses on its last frame while the window is hidden, or unfocused with "Save GPU
    // while Tin Hat isn't focused" on (10.8.1: off by default — Motion.winState is the render state), and picks up again on focus
    readonly property bool previewPaused: app.lowgpu.previewPaused(Motion.winState, app.mCallUnfocusedSaver)
    onPreviewPausedChanged: if (visible && live) { if (previewPaused) ctl.pipStop("vid_selfshare"); else ctl.pipStart("vid_selfshare") }
    onClosed: ctl.pipStop("vid_selfshare")
    // 10.1 (TH-POP-02): the lists refresh while open — the empty state promises "start the game
    // and this list fills in", which was only true after a close + reopen.
    Timer {
        interval: 2000; repeat: true; running: pop.visible && pop.inCall
        onTriggered: {
            ctl.refreshAudioSources()
            if (pop.sources.length > 0 || !pop.live) {
                try { var s = JSON.parse(ctl.shareSources()); if (JSON.stringify(s) !== JSON.stringify(pop.sources)) pop.sources = s } catch (e) {}
            }
        }
    }
    // The preview starts once the share is live, even if the popover was open before.
    onLiveChanged: if (visible) { if (live && !previewPaused) ctl.pipStart("vid_selfshare"); else ctl.pipStop("vid_selfshare") }

    // 10.1 (TH-POP-01): picking an app is a CHOICE, not a broadcast. It only goes live at once
    // when audio is ALREADY being shared (the user is switching what people hear); otherwise
    // "Start sharing" / "Share audio" starts it. Nothing leaves the machine on a tap.
    function chooseAudio(id) {
        audioChoice = id
        if (!inCall) return
        // 12.3.1 (testvectors/share-sound, release review #6a): the popover only records the choice; the controller
        // decides what the pick does from the real state (a share on its way, its sound starting, a sound going out and
        // who owns it), never from this window's copy of it, which follows a moment later
        ctl.chooseShareSound(id)
    }
    // A06.1: bring an item inside the scrolling middle into view (keyboard focus walking past the fold)
    function ensureVisible(item) {
        if (!scroll || !item) return
        var p = item.mapToItem(scroll.contentItem, 0, 0)
        if (p.y < scroll.contentY) scroll.contentY = Math.max(0, p.y - 6)
        else if (p.y + item.height > scroll.contentY + scroll.height)
            scroll.contentY = Math.min(Math.max(0, scroll.contentHeight - scroll.height), p.y + item.height - scroll.height + 6)
    }
    // 12.3.1 (testvectors/share-sound): the picked sound goes with the screen share. It starts only once the share's
    // video is out (the controller does both in one step: a share that fails or is cancelled sends no sound) and ends
    // with it, whatever ends it. Sound already going out keeps going as it is.
    function startShare() {
        if (!inCall) return
        var sound = audioPending ? audioChoice : ""
        if (!live) {
            if (sources.length > 0 && chosenHandle.length > 0) ctl.shareScreenSourceWithSound(chosenKind, chosenHandle, sound)
            else if (sources.length > 0) return   // Windows with nothing picked: never share the primary monitor blind
            else ctl.shareScreenWithSound(sound)
        } else if (sound.length > 0) ctl.startShareSound(sound)
        // The portal picker (Linux) is a system dialog: get out of its way.
        if (!live && sources.length === 0) close()
    }

    background: Rectangle {
        color: Th.callbarPopoverBg
        radius: 14
        border.width: 1
        border.color: Th.callbarPopoverBorder
    }

    component SectionTitle: Controls.Label {
        Layout.fillWidth: true
        Layout.topMargin: Tokens.space2
        color: Th.callbarPopoverSectionFg
        font.bold: true
        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
    }
    // A selectable pill (presets, audio choices).
    component Pill: Rectangle {
        id: pill
        property string text: ""
        property string sub: ""
        property bool checked: false
        property bool enabledPill: true
        signal clicked()
        implicitHeight: sub.length > 0 ? 44 : 32
        implicitWidth: Math.max(72, pillCol.implicitWidth + 24)
        radius: Tokens.radiusMd
        opacity: enabledPill ? 1 : Tokens.disabledOpacity
        color: checked ? Th.callbarPillBgSelected
             : (pillHover.hovered ? Th.callbarPillBgHover : Th.callbarPillBg)
        border.width: 1
        border.color: checked ? Th.callbarPillBorderSelected : Th.callbarPillBorder
        HoverHandler { id: pillHover }
        TapHandler { enabled: pill.enabledPill; onTapped: pill.clicked() }
        // A06.5 (12.1.16): the pills work from the keyboard too — in the Tab order, Space / Enter pick, a focus ring,
        // a button with a checked state for screen readers; a pill that gets focus scrolls into view (A06.1)
        activeFocusOnTab: enabledPill
        Accessible.role: Accessible.Button
        Accessible.name: sub.length > 0 ? text + ", " + sub : text
        Accessible.checkable: true
        Accessible.checked: checked
        Accessible.onPressAction: if (pill.enabledPill) pill.clicked()
        Keys.onSpacePressed: (event) => { if (pill.enabledPill) pill.clicked(); event.accepted = true }
        Keys.onReturnPressed: (event) => { if (pill.enabledPill) pill.clicked(); event.accepted = true }
        Keys.onEnterPressed: (event) => { if (pill.enabledPill) pill.clicked(); event.accepted = true }
        onActiveFocusChanged: if (activeFocus) pop.ensureVisible(pill)
        Rectangle {
            visible: pill.activeFocus
            anchors.fill: parent
            anchors.margins: -3
            radius: pill.radius + 3
            color: "transparent"
            border.width: 2
            border.color: Th.borderFocus
        }
        Column {
            id: pillCol
            anchors.centerIn: parent
            spacing: 1
            Controls.Label { textFormat: Text.PlainText; text: pill.text; color: Th.callbarPillFg; font.bold: true; anchors.horizontalCenter: parent.horizontalCenter }
            Controls.Label { textFormat: Text.PlainText; visible: pill.sub.length > 0; text: pill.sub; color: Th.callbarPillSubFg; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale; anchors.horizontalCenter: parent.horizontalCenter }
        }
    }

    contentItem: ColumnLayout {
        spacing: Tokens.space5

        // ---- header ----
        RowLayout {
            Layout.fillWidth: true
            spacing: Tokens.space4
            Kirigami.Icon {
                source: "video-display-brightness-symbolic"
                isMask: true   // tools/icon-mask-sweep.py: tint outside KDE's platform theme too
                color: pop.live ? Th.callbarPopoverIconActive : Th.callbarPopoverIcon
                implicitWidth: 22; implicitHeight: 22
            }
            Controls.Label {
                text: pop.live ? qsTr("Sharing your screen") : (app.mMusicPlaying ? qsTr("Sharing audio") : qsTr("Share your screen"))
                color: Th.callbarPopoverTitleFg
                font.bold: true
                font.pointSize: (Kirigami.Theme.defaultFont.pointSize + 2) * Th.textScale
            }
            Item { Layout.fillWidth: true }
            Rectangle {
                visible: pop.anyLive
                implicitHeight: 22
                implicitWidth: liveLbl.implicitWidth + 16
                radius: 11
                color: Th.callbarLiveChipBg   // 10.1 (TH-POP-21): palette reds
                border.width: 1; border.color: Th.callbarLiveChipBorder
                Controls.Label {
                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                    id: liveLbl
                    anchors.centerIn: parent
                    text: "● LIVE" + (app.mCallSharing ? " · screen" : "") + (app.mMusicPlaying ? " · audio" : "") + (app.mShareRecOnly ? " · recording only" : "")
                    color: Th.callbarLiveChipFg; font.bold: true
                    font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                }
            }
            ThToolButton {
                icon.name: "window-close-symbolic"
                Controls.ToolTip.text: qsTr("Close"); Controls.ToolTip.delay: Tokens.tipDelay; Controls.ToolTip.visible: hovered; Accessible.name: "Close"
                onClicked: pop.close()
            }
        }
        Controls.Label {
            visible: !pop.inCall
            Layout.fillWidth: true
            text: qsTr("Join a call first — then pick what to share here.")
            color: Th.callbarPopoverHintFg
            wrapMode: Text.WordWrap
        }

        // A06.1 (12.1.16): everything between the header and the action row scrolls, so the popover fits any window
        // (the Custom… panel, a long app list and "More…" made it taller than a laptop screen) and Stop sharing /
        // Start sharing / Done are always on screen.
        Flickable {
            id: scroll
            objectName: "shareScroll"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredHeight: body.implicitHeight
            Layout.minimumHeight: Math.min(body.implicitHeight, 60)
            contentWidth: width
            contentHeight: body.implicitHeight
            clip: true
            interactive: contentHeight > height + 1
            boundsBehavior: Flickable.StopAtBounds
            Controls.ScrollBar.vertical: FoxScrollBar { app: pop.app }
            ColumnLayout {
                id: body
                width: scroll.width
                spacing: Tokens.space5

            // ---- live preview ----
            Rectangle {
                visible: pop.live
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(220, Math.round(width * 9 / 16))
                radius: Tokens.radiusMd
                color: Th.callbarPreviewBg
                clip: true
                // 0.8.30: rounded corners over the preview surface (see CornerMask.qml).
                CornerMask { radius: Tokens.radiusMd; color: Th.callbarPopoverBg; z: 15 }
                PipVideoItem {
                    anchors.fill: parent
                    tileId: "vid_selfshare"
                    Component.onCompleted: attachViewer()
                    Component.onDestruction: detachViewer()
                }
                Rectangle {
                    anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
                    height: 24
                    gradient: Gradient {
                        GradientStop { position: 0.0; color: "transparent" }
                        GradientStop { position: 1.0; color: Th.callbarPreviewCaptionBg }
                    }
                    Controls.Label {
                        textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                        anchors { left: parent.left; bottom: parent.bottom; margins: Tokens.space3 }
                        text: "What you're sending · " + pop.qualitySummary + " · " + pop.audioSummary
                        color: Th.callbarPreviewCaptionFg
                        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                        elide: Text.ElideRight
                        width: parent.width - 12
                    }
                }
            }

            // ---- source ----
            SectionTitle { text: qsTr("What to share") }
            // Linux: the desktop portal owns the picker (screens, windows, permissions).
            ThButton {
                visible: pop.sources.length === 0
                Layout.fillWidth: true
                enabled: pop.inCall
                icon.name: "monitor-symbolic"
                text: pop.live ? qsTr("Change what you're sharing…") : qsTr("Choose a screen or window…")
                // A06.0 (12.1.16): the audio picked first starts with the share, as "Start sharing" does (the system picker
                // is where the screen is chosen; the audio pick is ours)
                onClicked: {
                    var wasLive = pop.live
                    // 12.3.1: a new share starts its sound after its video; on a live share the pick is the share's own
                    if (wasLive) { ctl.shareScreen(); if (pop.audioPending) ctl.startShareSound(pop.audioChoice) }
                    else ctl.shareScreenWithSound(pop.audioPending ? pop.audioChoice : "")
                    if (!wasLive) pop.close()
                }
            }
            // Windows: our own list (monitors first, then windows).
            Rectangle {
                visible: pop.sources.length > 0
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(170, srcList.contentHeight + 4)
                radius: Tokens.radius
                color: Th.callbarSourceListBg
                border.width: 1; border.color: Th.callbarSourceListBorder
                ListView {
                    id: srcList
                    anchors.fill: parent
                    anchors.margins: Tokens.space1
                    clip: true
                    model: pop.sources
                    spacing: 1
                    interactive: contentHeight > height
                    Controls.ScrollBar.vertical: FoxScrollBar { app: pop.app }   // 10.1 (TH-DS-05): the house scrollbar everywhere
                    delegate: Rectangle {
                        required property var modelData
                        readonly property bool chosen: pop.chosenHandle === String(modelData.handle)
                        width: ListView.view.width
                        height: 30
                        radius: Tokens.radiusSm
                        color: chosen ? Th.callbarSourceListItemBgSelected
                             : (srcHover.hovered ? Th.callbarSourceListItemBgHover : "transparent")
                        HoverHandler { id: srcHover }
                        TapHandler {
                            onTapped: {
                                pop.chosenKind = modelData.kind; pop.chosenHandle = String(modelData.handle)
                                if (pop.live) ctl.shareScreenSource(modelData.kind, String(modelData.handle))
                            }
                        }
                        RowLayout {
                            anchors.fill: parent; anchors.leftMargin: Tokens.space4; anchors.rightMargin: Tokens.space4
                            spacing: Tokens.space4
                            Kirigami.Icon {
                                source: modelData.kind === "monitor" ? "monitor-symbolic" : "window-symbolic"
                                color: Th.callbarSourceListItemIcon; implicitWidth: 16; implicitHeight: 16
                            }
                            Controls.Label { textFormat: Text.PlainText; Layout.fillWidth: true; text: modelData.label; color: Th.callbarSourceListItemFg; elide: Text.ElideRight }
                            Kirigami.Icon { visible: chosen; source: "checkmark-symbolic"; color: Th.callbarSourceListItemIconSelected; implicitWidth: 16; implicitHeight: 16 }
                        }
                    }
                    FoxWheel {}
                }
            }
            // 10.1 (TH-CALL-01): say what the button will share, by name.
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                visible: pop.sources.length > 0
                Layout.fillWidth: true
                text: pop.chosenHandle.length > 0 ? "Sharing: " + pop.sourceLabel(pop.chosenHandle) : "Pick a screen or window above."
                color: pop.chosenHandle.length > 0 ? Th.callbarPopoverFg : Th.callbarPopoverHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                elide: Text.ElideRight
            }

            // ---- quality ----
            RowLayout {
                Layout.fillWidth: true
                SectionTitle { text: qsTr("Quality"); Layout.fillWidth: true }
                Controls.Label {
                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                    text: pop.presetIndex < 0 ? "Custom: " + pop.qualitySummary : pop.qualitySummary
                    color: Th.callbarPopoverHintFg
                    font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                }
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: Tokens.space4
                Repeater {
                    model: pop.presets
                    delegate: Pill {
                        required property var modelData
                        required property int index
                        Layout.fillWidth: true
                        text: modelData.label
                        sub: modelData.sub
                        checked: pop.presetIndex === index
                        onClicked: ctl.applyShareQuality(modelData.w, modelData.h, modelData.fps, modelData.kbps)
                    }
                }
                Pill {
                    objectName: "shareCustomPill"
                    text: "Custom…"
                    sub: "res · fps · bandwidth"
                    checked: pop.presetIndex < 0 || pop.customOpen
                    onClicked: pop.customOpen = !pop.customOpen
                }
            }
            // ---- custom quality, right here: the three things people change; everything else is one click further
            GridLayout {
                objectName: "shareCustomQuick"
                visible: pop.customOpen
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Tokens.space6
                rowSpacing: Tokens.space3
                Controls.Label { textFormat: Text.PlainText; text: "Resolution"; color: Th.callbarPopoverFg }
                ThComboBox {
                    objectName: "shareQuickResolution"
                    Layout.fillWidth: true
                    textRole: "label"
                    Accessible.name: "Resolution"
                    model: pop.quick.resList
                    currentIndex: pop.quick.resIndex(pop.quality4)
                    onActivated: (i) => pop.applyQuick("res", i)
                }
                Controls.Label { textFormat: Text.PlainText; text: "Frame rate"; color: Th.callbarPopoverFg }
                ThComboBox {
                    objectName: "shareQuickFrameRate"
                    Layout.fillWidth: true
                    Accessible.name: "Frame rate"
                    model: pop.quick.rateLabels
                    currentIndex: pop.quick.fpsIndex(pop.quality4)
                    onActivated: (i) => pop.applyQuick("fps", i)
                }
                Controls.Label { textFormat: Text.PlainText; text: "Bandwidth"; color: Th.callbarPopoverFg }
                ThComboBox {
                    objectName: "shareQuickBandwidth"
                    Layout.fillWidth: true
                    textRole: "label"
                    Accessible.name: "Bandwidth"
                    model: pop.quick.bwList
                    currentIndex: pop.quick.bwIndex(pop.quality4)
                    onActivated: (i) => pop.applyQuick("bw", i)
                }
                Item { implicitWidth: 1; implicitHeight: 1 }
                ThButton {
                    objectName: "shareQuickMore"
                    Layout.alignment: Qt.AlignRight
                    flat: true
                    text: "More settings…"
                    // qualified: a bare `app` inside a ThButton is the button's own (null) icon-pack property
                    // (docs/HOUSE-CONTROLS-SCOPE.md)
                    onClicked: { pop.close(); pop.app.openCallSettings() }
                }
            }

            // ---- audio ----
            SectionTitle { text: qsTr("Audio") }
            Flow {
                Layout.fillWidth: true
                spacing: Tokens.space3
                Pill {
                    text: qsTr("No audio")
                    checked: pop.audioChoice.length === 0
                    onClicked: pop.chooseAudio("")
                }
                Repeater {
                    model: app.mAudioApps
                    delegate: Pill {
                        required property var modelData
                        text: modelData.label
                        sub: modelData.detail || ""
                        checked: pop.audioChoice === modelData.id
                        onClicked: pop.chooseAudio(modelData.id)
                    }
                }
                Pill {
                    text: qsTr("Everything")
                    sub: qsTr("all sound on my output")
                    checked: pop.audioChoice.length > 0 && /\.monitor$/.test(pop.audioChoice)
                    enabledPill: pop.everythingId.length > 0
                    onClicked: pop.chooseAudio(pop.everythingId)
                }
                Pill {
                    text: pop.moreSources ? qsTr("Fewer…") : qsTr("More…")
                    sub: qsTr("inputs & devices")
                    onClicked: pop.moreSources = !pop.moreSources
                }
            }
            Controls.Label {
                visible: app.mAudioApps.length === 0
                Layout.fillWidth: true
                text: qsTr("No app is playing sound right now — start the game or player and this list fills in.")
                color: Th.callbarPopoverHintFg
                font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                wrapMode: Text.WordWrap
            }
            Flow {
                visible: pop.moreSources
                Layout.fillWidth: true
                spacing: Tokens.space3
                Repeater {
                    model: app.mAudioSources
                    delegate: Pill {
                        required property var modelData
                        text: modelData.label
                        checked: pop.audioChoice === modelData.node
                        onClicked: pop.chooseAudio(modelData.node)
                    }
                }
            }

            // ---- recording only ----
            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: Tokens.space2
                spacing: Tokens.space5
                // selfhost: a server without Memories has no "recording only" (hidden; a kept-on choice is undone)
                visible: app.serverMemories
                Component.onCompleted: if (!app.serverMemories && app.mShareRecOnly) ctl.applyShareRecordingOnly(false)
                ThSwitch {
                    id: recSwitch
                    checked: app.mShareRecOnly
                    onToggled: ctl.applyShareRecordingOnly(checked)
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Controls.Label { text: qsTr("For the recording only"); color: Th.callbarPopoverFg; font.bold: true }
                    Controls.Label {
                        Layout.fillWidth: true
                        text: qsTr("Streams straight into Memories. Everyone else sees it hidden and muted unless they tune in.")
                        color: Th.callbarPopoverHintFg
                        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                        wrapMode: Text.WordWrap
                    }
                }
            }
            }
            FoxWheel {}
        }

        // ---- actions ----
        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Tokens.space3
            Item { Layout.fillWidth: true }
            ThButton {
                visible: pop.anyLive
                text: qsTr("Stop sharing")
                icon.name: "media-playback-stop-symbolic"
                // 12.3.1 (testvectors/share-sound): ends the screen share and its own sound; sound started on its own keeps
                // going (the app says so at once). With no screen share live it ends the sound. Names are qualified:
                // a bare `app` here is the button's own (null) property.
                onClicked: { if (pop.live) pop.ctl.stopScreen(); else if (pop.app.mMusicPlaying) pop.ctl.stopMusic(); pop.close() }
            }
            ThButton {
                highlighted: true
                enabled: pop.inCall && !pop.needsPick
                text: pop.needsPick ? qsTr("Pick what to share")
                    : (!pop.live ? qsTr("Start sharing") : (pop.audioPending ? qsTr("Share audio") : qsTr("Done")))
                icon.name: (pop.live && !pop.audioPending) ? "dialog-ok-symbolic" : "media-record-symbolic"
                onClicked: { if (pop.live && !pop.audioPending) pop.close(); else pop.startShare() }
            }
        }
    }
}
