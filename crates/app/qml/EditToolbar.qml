// EditToolbar.qml — edit mode's toolbar (EDITMODE-UI.md §3, §7, §8, §9, §11; the web's Toolbar.tsx, the same parts and
// numbers): a 52 px strip above the dock host (the host is that much shorter while editing, so the bar never covers an
// island's handle), the 44 px bar centred in it. Editing: ‹name› · Undo · Redo · Presets ▾ · Add island ▾ · Add widget ·
// Reset · Cancel · Done. Its panels (the presets with their static schematic thumbnails, the hidden-islands drawer,
// the discard confirm) are drawn here too, over the host (in panelLayer, which covers the shell body: see there) — plain items, not popups, so a row of the drawer can be
// dragged into the layout with the same press. The session's keys live here: Ctrl+Z · Ctrl+Shift+Z / Ctrl+Y ·
// Ctrl+Enter (Ctrl+E is Main.qml's). Exists only while editing (a Loader in Main.qml).
// feat/editmode-buttons-drawers (EDITMODE-UI §7.2, §7.3): Add button ▾ (one action of the catalogue in a new button
// island, with its look) and Add drawer ▾ (an island goes into a drawer that a new button opens) — the web's Toolbar.tsx.
import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th

Item {
    id: tb
    required property var em               // EditMode.qml
    required property var host             // the DockHost (its size: the thumbnails, the narrow rules)
    property var editLayer: null           // the EditLayer (Tab order)
    property Item overlay: null            // the item the panels' outside-click catcher covers (the shell body)
    property real radius: Tokens.radiusLg
    objectName: "editToolbar"
    height: 52

    readonly property real hostW: tb.host ? tb.host.width : tb.width
    readonly property bool labels: tb.hostW >= 980
    readonly property bool nameChip: tb.hostW >= 760
    property string panel: ""              // "" | "presets" | "add" | "button" | "drawer" | "confirm"
    property string btnLook: "iconLabel"   // Add button: the new button's look (icon | iconLabel | label)
    property string btnQuery: ""           // Add button: the search
    property string drawerIcon: "drawer"   // Add drawer: the button's icon (the action's icon param)
    function closePanels() { tb.panel = "" }
    onPanelChanged: {
        console.log("[editmode] panel " + (tb.panel.length > 0 ? tb.panel : "closed"))   // the gates read it (Escape closes a panel)
        if (tb.panel === "presets") presetsPanel.refresh()
        // an open panel takes the keyboard (Escape closes it, Tab walks it); closed, the edit layer gets it back — not
        // the composer or whatever had it before (their own Escape would win)
        if (tb.panel.length > 0) panelLayer.forceActiveFocus()
        else if (panelLayer.activeFocus && tb.editLayer) tb.editLayer.forceActiveFocus()
    }

    function focusFirst() { if (tb.em.readOnly) doneBtn.forceActiveFocus(Qt.TabFocusReason); else undoBtn.forceActiveFocus(Qt.TabFocusReason) }
    function focusLast() { doneBtn.forceActiveFocus(Qt.TabFocusReason) }

    // 12.1.8 (docs/KEYS-IN-WINDOWS.md): these Shortcuts only while this item's window has the keyboard (the main window
    // and its transient children count as active together, so an ungated Shortcut collides across windows).
    readonly property bool _keysHere: tb.Window.activeFocusItem !== null
    Shortcut { sequence: "Ctrl+Z"; enabled: tb._keysHere && tb.em.open; onActivated: tb.em.undo() }
    Shortcut { sequences: ["Ctrl+Shift+Z", "Ctrl+Y"]; enabled: tb._keysHere && tb.em.open; onActivated: tb.em.redo() }
    Shortcut { sequences: ["Ctrl+Return", "Ctrl+Enter"]; enabled: tb._keysHere && tb.em.open; onActivated: tb.em.done() }
    // Escape closes an open panel (the web's popovers: closeOnEscape); with none open it is the layer's (Esc never
    // leaves edit mode)
    Shortcut { sequence: "Escape"; enabled: tb._keysHere && tb.panel.length > 0; onActivated: tb.closePanels() }

    component TBtn: Rectangle {
        id: b
        property string iconName: ""
        property string label: ""
        property bool showLabel: true
        property string tip: ""
        property bool accent: false
        property bool danger: false
        property int badge: 0
        property bool isDisabled: false
        signal clicked()
        height: 32
        width: b.showLabel ? Math.max(b.accent ? 72 : 0, row.implicitWidth + 20) : 32
        radius: Tokens.radius
        color: b.accent ? Th.accentBase : (ma.containsMouse && !b.isDisabled ? Th.surfaceHover : "transparent")
        border.width: b.accent && ma.containsMouse ? 1 : 0
        border.color: Th.accentBright
        opacity: b.isDisabled ? Tokens.disabledOpacity : 1
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: b.label
        Keys.onReturnPressed: if (!b.isDisabled) b.clicked()
        Keys.onEnterPressed: if (!b.isDisabled) b.clicked()
        Keys.onSpacePressed: if (!b.isDisabled) b.clicked()
        Rectangle {   // keyboard focus ring
            anchors.fill: parent
            anchors.margins: -3
            radius: Tokens.radiusMd
            color: "transparent"
            border.width: 2
            border.color: Th.borderFocus
            visible: b.activeFocus
        }
        Row {
            id: row
            anchors.centerIn: parent
            spacing: Tokens.space3
            Kirigami.Icon {
                visible: b.iconName.length > 0
                anchors.verticalCenter: parent.verticalCenter
                width: 16; height: 16
                source: b.iconName
                color: b.accent ? Th.textOnAccent : Th.textPrimary
                isMask: true
            }
            Text {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                visible: b.showLabel
                anchors.verticalCenter: parent.verticalCenter
                font.pixelSize: Th.px(13)
                font.weight: (b.accent || b.danger) ? Font.DemiBold : Font.Normal
                color: b.accent ? Th.textOnAccent : b.danger ? Th.stateDangerBright : Th.textPrimary
                text: b.label
            }
            Rectangle {
                visible: b.badge > 0
                anchors.verticalCenter: parent.verticalCenter
                height: 16
                width: Math.max(16, badgeText.implicitWidth + 8)
                radius: 8
                color: Th.badgeBg
                Text {
                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                    id: badgeText
                    anchors.centerIn: parent
                    font.pixelSize: Th.px(11)
                    font.weight: Font.DemiBold
                    color: Th.textOnAccent
                    text: String(b.badge)
                }
            }
        }
        Controls.ToolTip.visible: ma.containsMouse && (b.tip.length > 0 || !b.showLabel)
        Controls.ToolTip.text: b.tip.length > 0 ? b.tip : b.label
        Controls.ToolTip.delay: Tokens.tipDelay
        MouseArea {
            id: ma
            anchors.fill: parent
            hoverEnabled: true
            onClicked: if (!b.isDisabled) b.clicked()
        }
    }
    component Sep: Rectangle { width: 1; height: 20; color: Th.editmodeToolbarSep; anchors.verticalCenter: parent ? parent.verticalCenter : undefined }

    // ---- the outside-click catcher (under the panels, over everything else) ----
    MouseArea {
        visible: tb.panel.length > 0
        enabled: visible
        parent: tb.overlay ? tb.overlay : tb
        anchors.fill: parent
        z: 90
        acceptedButtons: Qt.AllButtons
        onPressed: tb.closePanels()
        onWheel: (wheel) => { wheel.accepted = true }
    }

    // ---- the bar ----
    Rectangle {   // the static shadow (0 4 16): two soft steps, no effect item
        anchors.fill: bar
        anchors.topMargin: Tokens.space2
        anchors.bottomMargin: -4
        radius: bar.radius
        color: Th.editmodeToolbarShadow
        opacity: 0.35
    }
    Rectangle {
        id: bar
        objectName: "editToolbarBar"
        anchors.centerIn: parent
        height: 44
        width: Math.min(items.implicitWidth + 12, tb.width - 16)
        radius: tb.radius
        color: Th.editmodeToolbarBg
        border.width: 1
        border.color: Th.editmodeToolbarBorder
        clip: true
        Accessible.role: Accessible.ToolBar
        Accessible.name: "Edit layout"
        Row {
            id: items
            x: 6
            anchors.verticalCenter: parent.verticalCenter
            spacing: Tokens.space2
            Text {
                visible: tb.nameChip
                anchors.verticalCenter: parent.verticalCenter
                leftPadding: Tokens.space3
                rightPadding: Tokens.space3
                width: Math.min(implicitWidth, 220)
                elide: Text.ElideRight
                textFormat: Text.StyledText
                font.pixelSize: Th.px(13)
                color: Th.textSecondary
                text: (tb.em.readOnly ? qsTr("Viewing") : "Editing") + ": <b><font color=\"" + Th.textPrimary + "\">" + tb.em.name.replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</font></b>"
            }
            Sep { visible: tb.nameChip && !tb.em.readOnly }
            TBtn {
                id: undoBtn
                visible: !tb.em.readOnly
                iconName: "edit-undo-symbolic"; label: qsTr("Undo"); showLabel: false; tip: qsTr("Undo (Ctrl+Z)")
                isDisabled: !tb.em.canUndo
                onClicked: tb.em.undo()
                Keys.onBacktabPressed: { if (tb.editLayer) tb.editLayer.focusLast() }
            }
            TBtn {
                visible: !tb.em.readOnly
                iconName: "edit-redo-symbolic"; label: qsTr("Redo"); showLabel: false; tip: qsTr("Redo (Ctrl+Shift+Z)")
                isDisabled: !tb.em.canRedo
                onClicked: tb.em.redo()
            }
            Sep { visible: !tb.em.readOnly }
            TBtn {
                id: presetsBtn
                objectName: "editTool:presets"
                visible: !tb.em.readOnly
                iconName: "view-grid-symbolic"; label: qsTr("Presets"); showLabel: tb.labels
                onClicked: tb.panel = tb.panel === "presets" ? "" : "presets"
            }
            TBtn {
                id: addBtn
                objectName: "editTool:add-island"
                visible: !tb.em.readOnly
                iconName: "window-new"; label: qsTr("Add island"); showLabel: tb.labels
                badge: tb.em.hidden.length
                onClicked: tb.panel = tb.panel === "add" ? "" : "add"
            }
            TBtn {
                visible: !tb.em.readOnly
                iconName: "list-add-symbolic"; label: qsTr("Add widget"); showLabel: tb.labels
                onClicked: { tb.closePanels(); tb.em.addWidget() }
            }
            TBtn {
                id: buttonBtn
                objectName: "editTool:add-button"
                visible: !tb.em.readOnly
                iconName: "media-playback-start-symbolic"; label: qsTr("Add button"); showLabel: tb.labels
                onClicked: { tb.btnQuery = ""; tb.panel = tb.panel === "button" ? "" : "button" }
            }
            TBtn {
                id: drawerBtn
                objectName: "editTool:add-drawer"
                visible: !tb.em.readOnly
                iconName: "sidebar-expand-left-symbolic"; label: qsTr("Add drawer"); showLabel: tb.labels
                onClicked: tb.panel = tb.panel === "drawer" ? "" : "drawer"
            }
            Sep { visible: !tb.em.readOnly }
            TBtn {
                visible: !tb.em.readOnly
                iconName: "view-refresh-symbolic"; label: qsTr("Reset"); showLabel: tb.labels; tip: qsTr("Reset to Classic")
                onClicked: { tb.closePanels(); tb.em.reset() }
            }
            Sep { visible: !tb.em.readOnly }
            TBtn {
                id: cancelBtn
                visible: !tb.em.readOnly
                label: qsTr("Cancel")
                onClicked: {
                    tb.em.cancelDrag()
                    if (tb.em.dirty) tb.panel = "confirm"
                    else tb.em.cancel()
                }
            }
            TBtn {
                id: doneBtn
                objectName: "editTool:done"
                accent: true
                label: tb.em.readOnly ? qsTr("Close") : qsTr("Done")
                // A17.2: the key layout.edit has now (web editmode/hints.ts doneTip: the same words)
                readonly property var editKeys: (tb.em.app && tb.em.app.actions) ? tb.em.app.actions.keysFor("layout.edit") : []
                tip: tb.em.readOnly ? "" : ((tb.em.dirty ? "Save and close" : "Close") + (editKeys.length > 0 ? " (" + editKeys[0] + ")" : ""))
                onClicked: { tb.closePanels(); tb.em.done() }
                Keys.onTabPressed: { if (tb.editLayer) tb.editLayer.focusFirst() }
            }
        }
    }

    // ---- panels (over the host) ----
    // The panels live in panelLayer, an empty item over the whole shell body (like the outside-click catcher), never
    // inside this 52 px strip. Qt 6.11's hit test skips an item's whole subtree for a point outside the item once it
    // has cached "every child is inside my bounds" (QQuickItemPrivate::eventHandlingChildrenWithinBounds), and that
    // cache is never reset: the toolbar Loader caches it while still empty (before edit mode opens), so panels drawn
    // below the strip as children of tb got no hover and no click (Presets / Add island did nothing; 12.1.x Flatpak).
    // Rule: an interactive item must sit inside its parent's box all the way up (the panels are sized to fit the body).
    FocusScope {
        id: panelLayer
        objectName: "editPanelLayer"
        Keys.onEscapePressed: (event) => { tb.closePanels(); event.accepted = true }
        parent: tb.overlay ? tb.overlay : tb
        anchors.fill: parent
        z: 101
        visible: tb.visible && tb.overlay !== null   // never inside the 52 px strip (the bug), follows the toolbar
        enabled: tb.enabled
    }
    component Panel: Rectangle {
        parent: panelLayer
        radius: Tokens.radiusMd
        color: Th.surfaceOverlay
        border.width: 1
        border.color: Th.borderStrong
        z: 100
    }
    // the height left under y inside the body: no panel reaches past panelLayer's edge (Qt's cache again, one level up)
    function _room(y) { return Math.max(80, panelLayer.height - y - 8) }
    function _below(btn, w) {
        var p = btn.mapToItem(panelLayer, 0, btn.height)
        return { x: Math.max(8, Math.min(p.x, panelLayer.width - w - 8)), y: p.y + 6 }
    }

    // Presets ▾ (EDITMODE-UI §8): 360 wide, padding 4, one 72 px row per preset with its static schematic (96 × 60,
    // computed when the popover opens), name and line; the current preset checked; Previous when the working copy
    // differs from the start
    Panel {
        id: presetsPanel
        objectName: "editPanel:presets"
        visible: tb.panel === "presets"
        width: Math.min(360, panelLayer.width - 16)
        readonly property var pos: tb.panel === "presets" ? tb._below(presetsBtn, width) : ({ x: 0, y: 0 })
        x: pos.x
        y: pos.y
        height: Math.min(presetCol.implicitHeight + 8, tb._room(y))
        readonly property var presets: [
            { id: "classic", name: "Classic", line: qsTr("Spaces and rooms on the left, the room on the right.") },
            { id: "compact", name: "Compact", line: qsTr("Tighter gaps and a narrower room list.") },
            { id: "callFirst", name: "Call-first", line: qsTr("The call takes the big spot; chat sits beside it.") },
            { id: "sideMonitor", name: "Side monitor", line: qsTr("For a tall, narrow window: spaces across the top.") },
            { id: "handheld", name: "Handheld", line: qsTr("Rooms and widgets share a column as tabs.") }
        ]
        property var thumbs: ({})
        function refresh() {
            var out = ({})
            var ctx = tb.host ? tb.host.lastCtx : null
            if (!ctx) { presetsPanel.thumbs = out; return }
            var W = 96, H = 60
            var k = Math.min(W / Math.max(1, ctx.size.w), H / Math.max(1, ctx.size.h))
            for (var i = 0; i < presetsPanel.presets.length; i++) {
                var id = presetsPanel.presets[i].id
                var rects = []
                try {
                    var f = JSON.parse(String(tb.em.enginePreset(id))).form
                    var o = JSON.parse(String(tb.em.engineSolve(JSON.stringify(f), JSON.stringify(ctx))))
                    for (var r in o.islands) {
                        var ir = o.islands[r]
                        if (ir.vis === false || ir.w <= 0 || ir.h <= 0 || (ir.z || 0) >= 20) continue
                        rects.push({ main: r === "call" || r === "timeline", x: Math.round(ir.x * k), y: Math.round(ir.y * k),
                                     w: Math.max(1, Math.round(ir.w * k)), h: Math.max(1, Math.round(ir.h * k)) })
                    }
                } catch (e) {}
                out[id] = rects
            }
            presetsPanel.thumbs = out
        }
        Flickable {   // a short window: the list scrolls inside the body (never past its edge: see panelLayer)
            Controls.ScrollBar.vertical: FoxScrollBar {}
            anchors.fill: parent
            anchors.margins: Tokens.space2
            contentHeight: presetCol.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            Column {
                id: presetCol
                width: parent.width
                Repeater {
                    model: presetsPanel.presets
                    delegate: Rectangle {
                        id: prow
                        required property var modelData
                        objectName: "editPreset:" + modelData.id
                        width: presetCol.width
                        height: 72
                        radius: Tokens.radius
                        color: pma.containsMouse ? Th.surfaceHover : "transparent"
                        Rectangle {   // the schematic
                            id: thumb
                            x: 6
                            anchors.verticalCenter: parent.verticalCenter
                            width: 96
                            height: 60
                            radius: Tokens.radiusXs
                            color: Th.editmodePresetBg
                            clip: true
                            Repeater {
                                model: presetsPanel.thumbs[prow.modelData.id] || []
                                delegate: Rectangle {
                                    required property var modelData
                                    x: modelData.x; y: modelData.y; width: modelData.w; height: modelData.h
                                    radius: 2
                                    color: modelData.main ? Th.editmodePresetMain : Th.editmodePresetIsland
                                }
                            }
                        }
                        Column {
                            anchors.left: thumb.right
                            anchors.leftMargin: Tokens.space5
                            anchors.right: check.left
                            anchors.rightMargin: Tokens.space2
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: Tokens.space1
                            Text { textFormat: Text.PlainText; width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(13); font.weight: Font.DemiBold; color: Th.textPrimary; text: prow.modelData.name }
                            Text { textFormat: Text.PlainText; width: parent.width; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; font.pixelSize: Th.px(12); color: Th.textSecondary; text: prow.modelData.line }
                        }
                        Kirigami.Icon {
                            id: check
                            anchors.right: parent.right
                            anchors.rightMargin: Tokens.space2
                            anchors.verticalCenter: parent.verticalCenter
                            width: 16; height: 16
                            source: "checkmark-symbolic"
                            color: Th.accentBright
                            isMask: true
                            opacity: tb.em.currentPreset === prow.modelData.id ? 1 : 0
                        }
                        MouseArea {
                            id: pma
                            anchors.fill: parent
                            hoverEnabled: true
                            onClicked: { tb.closePanels(); tb.em.preset(prow.modelData.id) }
                        }
                    }
                }
                Rectangle {
                    visible: tb.em.formJson !== tb.em.startJson
                    width: presetCol.width
                    height: visible ? 44 : 0
                    radius: Tokens.radius
                    color: prevMa.containsMouse ? Th.surfaceHover : "transparent"
                    Kirigami.Icon { x: 10; anchors.verticalCenter: parent.verticalCenter; width: 16; height: 16; source: "edit-undo-symbolic"; color: Th.textPrimary; isMask: true }
                    Column {
                        x: 36
                        width: parent.width - 42
                        anchors.verticalCenter: parent.verticalCenter
                        Text { font.pixelSize: Th.px(13); font.weight: Font.DemiBold; color: Th.textPrimary; text: qsTr("Previous") }
                        Text { width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(12); color: Th.textSecondary; text: qsTr("What you had when you opened edit mode.") }
                    }
                    MouseArea { id: prevMa; anchors.fill: parent; hoverEnabled: true; onClicked: { tb.closePanels(); tb.em.preset("previous") } }
                }
            }
            FoxWheel {}
        }
    }

    // Add island ▾ (EDITMODE-UI §7): the hidden islands (Restore, or drag a row into the layout), New button island (the
    // rows for islands a newer Tin Hat placed are DEFERRED, as on the web)
    Panel {
        id: addPanel
        objectName: "editPanel:add"
        visible: tb.panel === "add"
        opacity: tb.em.dragRef.length > 0 ? 0 : 1      // a row being dragged: the panel steps aside, the press lives on
        width: Math.min(320, panelLayer.width - 16)
        readonly property var pos: tb.panel === "add" ? tb._below(addBtn, width) : ({ x: 0, y: 0 })
        x: pos.x
        y: pos.y
        height: Math.min(addCol.implicitHeight + 12, panelLayer.height * 0.6, tb._room(y))
        Flickable {
            Controls.ScrollBar.vertical: FoxScrollBar {}
            anchors.fill: parent
            anchors.margins: Tokens.space3
            contentHeight: addCol.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            Column {
                id: addCol
                width: parent.width
                Text {
                    visible: tb.em.hidden.length === 0
                    width: parent.width
                    padding: Tokens.space5
                    wrapMode: Text.Wrap
                    font.pixelSize: Th.px(12)
                    color: Th.textSecondary
                    text: qsTr("Nothing hidden. Hide an island from its ⋯ menu to keep it here.")
                }
                Repeater {
                    model: tb.em.hidden
                    delegate: Rectangle {
                        id: hrow
                        required property string modelData
                        readonly property var t: tb.em.textOf(modelData)
                        objectName: "editHidden:" + modelData
                        width: addCol.width
                        height: 44
                        radius: Tokens.radius
                        color: rowMa.containsMouse ? Th.surfaceHover : "transparent"
                        Kirigami.Icon { x: 10; anchors.verticalCenter: parent.verticalCenter; width: 20; height: 20; source: hrow.t.icon; color: Th.textPrimary; isMask: true }
                        Column {
                            x: 40
                            width: parent.width - 40 - restoreBtn.width - 12
                            anchors.verticalCenter: parent.verticalCenter
                            Text { textFormat: Text.PlainText; width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(13); font.weight: Font.DemiBold; color: Th.textPrimary; text: hrow.t.name }
                            Text { textFormat: Text.PlainText; width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(12); color: Th.textSecondary; text: hrow.t.about }
                        }
                        MouseArea {
                            id: rowMa
                            anchors.fill: parent
                            hoverEnabled: true
                            preventStealing: true
                            property real x0: 0
                            property real y0: 0
                            property bool dragging: false
                            onPressed: (mouse) => { rowMa.x0 = mouse.x; rowMa.y0 = mouse.y; rowMa.dragging = false }
                            onPositionChanged: (mouse) => {
                                if (!rowMa.pressed || !tb.host) return
                                var p = rowMa.mapToItem(tb.host, mouse.x, mouse.y)
                                if (!rowMa.dragging) {
                                    if (Math.hypot(mouse.x - rowMa.x0, mouse.y - rowMa.y0) < 4) return
                                    if (!tb.em.beginDrag(hrow.modelData, "pointer", p.x, p.y)) return
                                    rowMa.dragging = true
                                }
                                tb.em.movePointer(Math.round(p.x), Math.round(p.y))
                            }
                            onReleased: {
                                if (rowMa.dragging) { rowMa.dragging = false; tb.closePanels(); tb.em.dropDrag() }
                                else { tb.closePanels(); tb.em.restore(hrow.modelData) }
                            }
                            onCanceled: { if (rowMa.dragging) { rowMa.dragging = false; tb.em.cancelDrag() } }
                        }
                        TBtn {
                            id: restoreBtn
                            anchors.right: parent.right
                            anchors.rightMargin: Tokens.space2
                            anchors.verticalCenter: parent.verticalCenter
                            label: qsTr("Restore")
                            onClicked: { tb.closePanels(); tb.em.restore(hrow.modelData) }
                        }
                    }
                }
                Rectangle {   // New button island (after the buttons merge; ACTIONS.md: max 8)
                    objectName: "editHidden:new-buttons"
                    width: addCol.width
                    height: 44
                    radius: Tokens.radius
                    color: nbMa.containsMouse ? Th.surfaceHover : "transparent"
                    Kirigami.Icon { x: 10; anchors.verticalCenter: parent.verticalCenter; width: 20; height: 20; source: "list-add-symbolic"; color: Th.textPrimary; isMask: true }
                    Column {
                        x: 40
                        width: parent.width - 48
                        anchors.verticalCenter: parent.verticalCenter
                        Text { font.pixelSize: Th.px(13); font.weight: Font.DemiBold; color: Th.textPrimary; text: qsTr("New button island") }
                        Text { width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(12); color: Th.textSecondary; text: qsTr("A button row you fill yourself, Stream Deck style") }
                    }
                    MouseArea { id: nbMa; anchors.fill: parent; hoverEnabled: true; onClicked: { tb.closePanels(); tb.em.newButtonIsland() } }
                }
            }
            FoxWheel {}
        }
    }

    // Add button ▾ (EDITMODE-UI §7.2): the look of the new button, a search, and every action that may go into your own
    // button islands (ACTIONS.md §9.6, the row kind buttons.main) by group; a row = a new button island holding it
    Panel {
        id: buttonPanel
        objectName: "editPanel:button"
        visible: tb.panel === "button"
        width: Math.min(340, panelLayer.width - 16)
        readonly property var pos: tb.panel === "button" ? tb._below(buttonBtn, width) : ({ x: 0, y: 0 })
        x: pos.x
        y: pos.y
        height: Math.min(btnHead.implicitHeight + 8 + 6 + btnCol.implicitHeight + 12, 560, tb._room(y))
        readonly property var groups: {
            if (tb.panel !== "button") return []
            var app = tb.em.app
            if (!app || !app.actionsCtl || !app.actions) return []
            try { return JSON.parse(String(app.actionsCtl.drawer("buttons.main", app.actions.snapshotJson))).groups || [] } catch (e) { return [] }
        }
        readonly property var rows: {
            var q = tb.btnQuery.trim().toLowerCase(), out = []
            for (var g = 0; g < buttonPanel.groups.length; g++) {
                var gr = buttonPanel.groups[g], items = []
                for (var i = 0; i < gr.items.length; i++) {
                    if (gr.items[i].a === "layout.drawer.toggle") continue   // Add drawer places it (with its island)
                    if (q.length === 0 || String(gr.items[i].label).toLowerCase().indexOf(q) >= 0) items.push(gr.items[i])
                }
                if (items.length === 0) continue
                out.push({ head: true, label: gr.label })
                for (var k = 0; k < items.length; k++) out.push({ head: false, item: items[k] })
            }
            return out
        }
        Column {
            id: btnHead
            x: 8; y: 8
            width: parent.width - 16
            spacing: Tokens.space4
            Row {
                spacing: Tokens.space2
                Text { anchors.verticalCenter: parent.verticalCenter; rightPadding: Tokens.space2; font.pixelSize: Th.px(12); color: Th.textSecondary; text: qsTr("Look") }
                Repeater {
                    model: [{ id: "icon", label: qsTr("Icon") }, { id: "iconLabel", label: qsTr("Icon and label") }, { id: "label", label: qsTr("Label") }]
                    delegate: Rectangle {
                        required property var modelData
                        objectName: "editLook:" + modelData.id
                        height: 26
                        width: lookText.implicitWidth + 16
                        radius: Tokens.radiusSm
                        color: tb.btnLook === modelData.id ? Th.accentBase : (lookMa.containsMouse ? Th.surfaceHover : "transparent")
                        border.width: 1
                        border.color: tb.btnLook === modelData.id ? Th.accentBase : Th.borderStrong
                        Text { id: lookText; anchors.centerIn: parent; font.pixelSize: Th.px(12); color: tb.btnLook === parent.modelData.id ? Th.textOnAccent : Th.textPrimary; text: parent.modelData.label; textFormat: Text.PlainText }
                        MouseArea { id: lookMa; anchors.fill: parent; hoverEnabled: true; onClicked: tb.btnLook = parent.modelData.id }
                        activeFocusOnTab: true
                        Keys.onReturnPressed: tb.btnLook = modelData.id
                        Keys.onSpacePressed: tb.btnLook = modelData.id
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.label
                        Accessible.checked: tb.btnLook === modelData.id
                        Rectangle { anchors.fill: parent; anchors.margins: -3; radius: Tokens.radius; color: "transparent"; border.width: 2; border.color: Th.borderFocus; visible: parent.activeFocus }
                    }
                }
            }
            ThTextField {
                id: btnSearch
                objectName: "editButtonSearch"
                width: parent.width
                placeholderText: qsTr("Search actions…")
                text: tb.btnQuery
                onTextEdited: tb.btnQuery = text
            }
        }
        Flickable {
            Controls.ScrollBar.vertical: FoxScrollBar {}
            anchors.top: btnHead.bottom
            anchors.topMargin: Tokens.space3
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: Tokens.space2
            contentHeight: btnCol.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            Column {
                id: btnCol
                width: parent.width
                Text {
                    visible: buttonPanel.rows.length === 0
                    width: parent.width
                    padding: Tokens.space5
                    wrapMode: Text.Wrap
                    font.pixelSize: Th.px(12)
                    color: Th.textSecondary
                    text: qsTr("No action matches.")
                }
                Repeater {
                    model: buttonPanel.rows
                    delegate: Rectangle {
                        id: brow
                        required property var modelData
                        objectName: modelData.head ? "editButtonGroup:" + modelData.label : "editButtonAction:" + modelData.item.a
                        width: btnCol.width
                        height: modelData.head ? 26 : 32
                        radius: Tokens.radiusSm
                        color: !modelData.head && bMa.containsMouse ? Th.surfaceHover : "transparent"
                        Text {
                            visible: brow.modelData.head
                            x: 8
                            anchors.bottom: parent.bottom
                            anchors.bottomMargin: Tokens.space2
                            font.pixelSize: Th.px(11)
                            font.weight: Font.DemiBold
                            font.capitalization: Font.AllUppercase
                            color: Th.textSecondary
                            text: brow.modelData.head ? brow.modelData.label : ""
                            textFormat: Text.PlainText
                        }
                        Kirigami.Icon {
                            visible: !brow.modelData.head
                            x: 10; anchors.verticalCenter: parent.verticalCenter; width: 16; height: 16
                            source: !brow.modelData.head && brow.modelData.item.icon ? brow.modelData.item.icon : ""
                            color: Th.textPrimary; isMask: true
                        }
                        Text {
                            visible: !brow.modelData.head
                            x: 34
                            width: parent.width - 42
                            anchors.verticalCenter: parent.verticalCenter
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            font.pixelSize: Th.px(13)
                            color: Th.textPrimary
                            text: brow.modelData.head ? "" : brow.modelData.item.label
                        }
                        activeFocusOnTab: !modelData.head
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.head ? "" : modelData.item.label
                        function activate() { var em = tb.em, a = brow.modelData.item.a, look = tb.btnLook, t = tb; em.newActionButton({ a: a }, look); t.closePanels() }
                        Keys.onReturnPressed: if (!modelData.head) brow.activate()
                        Keys.onSpacePressed: if (!modelData.head) brow.activate()
                        Rectangle { anchors.fill: parent; radius: Tokens.radiusSm; color: "transparent"; border.width: 2; border.color: Th.borderFocus; visible: parent.activeFocus }
                        MouseArea {
                            id: bMa
                            enabled: !brow.modelData.head
                            anchors.fill: parent
                            hoverEnabled: true
                            // act first: closing the panel empties this list and destroys this delegate (and its scope)
                            onClicked: brow.activate()
                        }
                    }
                }
            }
            FoxWheel {}
        }
    }

    // Add drawer ▾ (EDITMODE-UI §7.3): the drawer button's icon, then the island to put in it (placed ones are hidden by
    // it; the room, the call and room info can't go into a drawer)
    Panel {
        id: drawerPanel
        objectName: "editPanel:drawer"
        visible: tb.panel === "drawer"
        width: Math.min(320, panelLayer.width - 16)
        readonly property var pos: tb.panel === "drawer" ? tb._below(drawerBtn, width) : ({ x: 0, y: 0 })
        x: pos.x
        y: pos.y
        readonly property var targets: tb.panel === "drawer" ? tb.em.drawerTargets() : []
        readonly property var icons: [
            { id: "drawer", icon: "sidebar-expand-left-symbolic" }, { id: "star", icon: "starred-symbolic" },
            { id: "music", icon: "emblem-music-symbolic" }, { id: "games", icon: "applications-games-symbolic" },
            { id: "people", icon: "system-users-symbolic" }, { id: "chat", icon: "dialog-messages-symbolic" },
            { id: "calendar", icon: "view-calendar-symbolic" }, { id: "grid", icon: "view-grid-symbolic" },
            { id: "info", icon: "documentinfo-symbolic" }, { id: "pin", icon: "pin-symbolic" }
        ]
        height: Math.min(drawerCol.implicitHeight + 16, tb._room(y))
        Flickable {
            Controls.ScrollBar.vertical: FoxScrollBar {}
            anchors.fill: parent
            anchors.margins: Tokens.space4
            contentHeight: drawerCol.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            Column {
                id: drawerCol
                width: parent.width
                spacing: Tokens.space3
                Text { width: parent.width; wrapMode: Text.Wrap; font.pixelSize: Th.px(12); color: Th.textSecondary; text: qsTr("A button opens the island in a drawer under it. Pick its icon, then the island.") }
                Flow {
                    width: parent.width
                    spacing: Tokens.space2
                    Repeater {
                        model: drawerPanel.icons
                        delegate: Rectangle {
                            required property var modelData
                            objectName: "editDrawerIcon:" + modelData.id
                            width: 28; height: 28; radius: Tokens.radiusSm
                            color: tb.drawerIcon === modelData.id ? Th.accentBase : (icMa.containsMouse ? Th.surfaceHover : "transparent")
                            border.width: 1
                            border.color: tb.drawerIcon === modelData.id ? Th.accentBase : Th.borderStrong
                            Kirigami.Icon { anchors.centerIn: parent; width: 16; height: 16; source: parent.modelData.icon; isMask: true
                                            color: tb.drawerIcon === parent.modelData.id ? Th.textOnAccent : Th.textPrimary }
                            MouseArea { id: icMa; anchors.fill: parent; hoverEnabled: true; onClicked: tb.drawerIcon = parent.modelData.id }
                            activeFocusOnTab: true
                            Keys.onReturnPressed: tb.drawerIcon = modelData.id
                            Keys.onSpacePressed: tb.drawerIcon = modelData.id
                            Accessible.checked: tb.drawerIcon === modelData.id
                            Rectangle { anchors.fill: parent; anchors.margins: -3; radius: Tokens.radius; color: "transparent"; border.width: 2; border.color: Th.borderFocus; visible: parent.activeFocus }
                            Accessible.role: Accessible.RadioButton
                            Accessible.name: parent ? modelData.id : ""
                        }
                    }
                }
                Repeater {
                    model: drawerPanel.targets
                    delegate: Rectangle {
                        id: drow
                        required property string modelData
                        readonly property var t: tb.em.textOf(modelData)
                        readonly property bool isHidden: tb.em.hidden.indexOf(modelData) >= 0
                        objectName: "editDrawerTarget:" + modelData
                        width: drawerCol.width
                        height: 44
                        radius: Tokens.radius
                        color: dMa.containsMouse ? Th.surfaceHover : "transparent"
                        Kirigami.Icon { x: 10; anchors.verticalCenter: parent.verticalCenter; width: 20; height: 20; source: drow.t.icon; color: Th.textPrimary; isMask: true }
                        Column {
                            x: 40
                            width: parent.width - 48
                            anchors.verticalCenter: parent.verticalCenter
                            Text { textFormat: Text.PlainText; width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(13); font.weight: Font.DemiBold; color: Th.textPrimary; text: drow.t.name }
                            Text { textFormat: Text.PlainText; width: parent.width; elide: Text.ElideRight; font.pixelSize: Th.px(12); color: Th.textSecondary
                                   text: drow.isHidden ? qsTr("Hidden now — a drawer brings it back") : qsTr("Moves into the drawer") }
                        }
                        function activate() { var em = tb.em, r = drow.modelData, ic = tb.drawerIcon, t = tb; em.newDrawer(r, ic); t.closePanels() }
                        activeFocusOnTab: true
                        Keys.onReturnPressed: drow.activate()
                        Keys.onSpacePressed: drow.activate()
                        Accessible.role: Accessible.Button
                        Accessible.name: t.name
                        Rectangle { anchors.fill: parent; radius: Tokens.radius; color: "transparent"; border.width: 2; border.color: Th.borderFocus; visible: parent.activeFocus }
                        MouseArea { id: dMa; anchors.fill: parent; hoverEnabled: true; onClicked: drow.activate() }
                    }
                }
            }
            FoxWheel {}
        }
    }

    // Cancel with changes: "Discard your layout changes?" — Keep editing / Discard (danger)
    Panel {
        id: confirmPanel
        objectName: "editPanel:confirm"
        visible: tb.panel === "confirm"
        width: confirmCol.implicitWidth + 24
        height: confirmCol.implicitHeight + 20
        readonly property var pos: tb.panel === "confirm" ? cancelBtn.mapToItem(panelLayer, cancelBtn.width, cancelBtn.height) : ({ x: 0, y: 0 })
        x: Math.max(8, Math.min(pos.x - width, panelLayer.width - width - 8))
        y: Math.max(8, Math.min(pos.y + 6, panelLayer.height - height - 8))
        Column {
            id: confirmCol
            x: 12
            y: 10
            spacing: Tokens.space5
            Text { font.pixelSize: Th.px(13); color: Th.textPrimary; text: qsTr("Discard your layout changes?") }
            Row {
                anchors.right: parent.right
                spacing: Tokens.space3
                TBtn { label: qsTr("Keep editing"); onClicked: tb.closePanels() }
                TBtn { objectName: "editTool:discard"; label: qsTr("Discard"); danger: true; onClicked: { tb.closePanels(); tb.em.cancel() } }
            }
        }
    }
}
