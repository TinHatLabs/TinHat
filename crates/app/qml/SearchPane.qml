// SearchPane.qml — message search (docs/SEARCH.md): the right panel's "Search" tab. Tin Hat Web's search/SearchPane.tsx.
// Searches the open room only (search_ctl.rs SearchController; the rules and every sentence are search.rs, shared with
// the web):
//   unencrypted room   your server's search across the whole room (typing waits 400 ms; Enter = now); More results
//   encrypted room     on this device: the history is fetched (encrypted) and decrypted here, 1,000 messages a pass,
//                      matching as you type; the line under the field says how far back it searched and how many
//                      messages this device couldn't read; "Search further back" = one more pass
// Results newest first: avatar, name, time, the snippet with the hits marked; click / Enter = the message (a thread reply
// opens its thread). Keyboard: ↓ from the field into the results, ↑/↓/Home/End walk them, Enter opens, Escape clears
// the field, then closes the panel.
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import dev.tinhat.app

Item {
    id: sp
    required property var app
    property string roomId: ""
    property bool active: false      // the tab is showing
    signal openRequested(string eventId, string thread)
    signal closeRequested()

    SearchController { id: search }
    readonly property var ctl: search
    Timer { id: debounce; interval: 400; onTriggered: search.search() }

    function focusField() { field.forceActiveFocus(Qt.ShortcutFocusReason); field.selectAll() }
    function syncRoom() {
        if (!sp.active || sp.roomId.length === 0) return
        if (search.roomId !== sp.roomId) field.text = ""
        search.open(sp.roomId)   // the same room again: open() re-reads whether it is encrypted (search_ctl.rs)
    }
    onRoomIdChanged: syncRoom()
    onActiveChanged: { syncRoom(); if (sp.active) Qt.callLater(sp.focusField) }

    readonly property var rows: { search.rev; try { return JSON.parse(String(search.resultsJson || "[]")) } catch (e) { return [] } }
    readonly property bool hasWords: field.text.trim().length > 0
    readonly property string reach: {
        search.rev
        // no "Searched …" line over a failure (the error row says what happened)
        if (!search.searched || !sp.hasWords || String(search.errorText || "").length > 0) return ""
        var d = search.oldestTs > 0 ? Qt.formatDate(new Date(search.oldestTs), "ddd, MMM d, yyyy") : ""
        return String(search.reachText(d))
    }

    function esc(s) { return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;") }
    function segsHtml(segs) {
        var out = ""
        for (var i = 0; i < (segs || []).length; i++) {
            var t = sp.esc(segs[i].t)
            out += segs[i].hit ? "<b><font color=\"" + Th.panelLinkFg + "\">" + t + "</font></b>" : t
        }
        return out
    }
    function segsPlain(segs) {
        var out = ""
        for (var i = 0; i < (segs || []).length; i++) out += segs[i].t
        return out
    }
    function when(ts) {
        var d = new Date(ts), now = new Date()
        if (d.toDateString() === now.toDateString()) return Qt.formatTime(d, "h:mm AP")
        if (d.getFullYear() === now.getFullYear()) return Qt.formatDate(d, "MMM d")
        return Qt.formatDate(d, "MMM d, yyyy")
    }
    function openRow(i) {
        var r = sp.rows[i]
        if (r) sp.openRequested(String(r.id), String(r.thread || ""))
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Tokens.space2

        ThTextField {
            id: field
            Layout.fillWidth: true
            Layout.leftMargin: Tokens.space5; Layout.rightMargin: Tokens.space5; Layout.topMargin: Tokens.space4
            placeholderText: qsTr("Search messages")
            inputMethodHints: Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText
            Accessible.name: "Search messages in this room"
            Accessible.role: Accessible.EditableText
            onTextChanged: { search.setQuery(text); if (search.mode === "server") debounce.restart() }
            onAccepted: {
                debounce.stop()
                search.search()
            }
            Keys.onDownPressed: if (list.count > 0) { list.currentIndex = 0; list.forceActiveFocus(Qt.TabFocusReason) }
            Keys.onEscapePressed: (ev) => { if (field.text.length > 0) field.text = ""; else sp.closeRequested(); ev.accepted = true }
        }

        // where the search runs / how far it reached
        Controls.Label {
            id: scopeLine
            Layout.fillWidth: true
            Layout.leftMargin: Tokens.space6; Layout.rightMargin: Tokens.space6
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            visible: text.length > 0
            text: sp.reach
            color: Th.membersMetaFg
            font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
        }
        Controls.Label {
            Layout.fillWidth: true
            Layout.leftMargin: Tokens.space6; Layout.rightMargin: Tokens.space6
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            visible: text.length > 0 && sp.hasWords
            text: String(search.noteText || "")
            color: Th.membersMetaFg
            font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
        }
        // a failed search: the words + Try again
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Tokens.space6; Layout.rightMargin: Tokens.space4
            visible: String(search.errorText || "").length > 0
            Controls.Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                text: String(search.errorText || "")
                color: Th.panelFg
            }
            ThButton {
                text: qsTr("Try again")
                onClicked: search.search()   // server: the words again; device: resumes the pass where it stopped
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Th.panelHeaderDivider }

        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: sp.rows
            spacing: 0
            keyNavigationEnabled: true
            activeFocusOnTab: true
            Accessible.role: Accessible.List
            Accessible.name: "Search results"
            Controls.ScrollBar.vertical: FoxScrollBar { app: sp.app }
            Keys.onPressed: (ev) => {
                if (ev.key === Qt.Key_Home) { list.currentIndex = 0; ev.accepted = true }
                else if (ev.key === Qt.Key_End) { list.currentIndex = list.count - 1; ev.accepted = true }
                else if (ev.key === Qt.Key_Up && list.currentIndex <= 0) { field.forceActiveFocus(Qt.TabFocusReason); ev.accepted = true }
                else if (ev.key === Qt.Key_Return || ev.key === Qt.Key_Enter || ev.key === Qt.Key_Space) { sp.openRow(list.currentIndex); ev.accepted = true }
                else if (ev.key === Qt.Key_Escape) { sp.focusField(); ev.accepted = true }
            }
            // only under results, like the web's .foot: with no rows the empty state below carries the one
            // "Search further back" (both at once drew two buttons over "No messages match")
            footer: ColumnLayout {
                width: list.width
                visible: list.count > 0
                height: visible ? implicitHeight : 0
                spacing: Tokens.space2
                Controls.Label {
                    Layout.fillWidth: true
                    Layout.margins: Tokens.space5
                    visible: text.length > 0
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    horizontalAlignment: Text.AlignHCenter
                    text: String(search.capText || "")
                    color: Th.membersMetaFg
                    font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
                }
                ThButton {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.bottomMargin: Tokens.space5
                    visible: search.canMore && sp.hasWords && !search.busy && String(search.errorText || "").length === 0
                    text: LinkGate.plain(String(search.moreLabel || ""))
                    onClicked: search.more()
                }
                ThBusyIndicator {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.bottomMargin: Tokens.space5
                    size: 24
                    color: Th.loaderSpinnerFg
                    running: search.busy && list.count > 0
                    visible: running
                }
            }
            delegate: Rectangle {
                id: row
                required property var modelData
                required property int index
                width: list.width
                implicitHeight: rowCol.implicitHeight + 16
                color: (rowMa.containsMouse || (list.activeFocus && list.currentIndex === index)) ? Th.membersRowBgHover : "transparent"
                radius: Tokens.radius
                Accessible.role: Accessible.Button
                Accessible.name: String(modelData.name || "") + ", " + sp.when(modelData.ts) + ": " + sp.segsPlain(modelData.segs) + (modelData.thread ? ". In a thread" : "")
                Accessible.onPressAction: sp.openRow(index)
                border.width: list.activeFocus && list.currentIndex === index ? 2 : 0
                border.color: Th.bubbleReactionOwnBorder
                RowLayout {
                    id: rowCol
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: Tokens.space4 }
                    spacing: Tokens.space4
                    Avatar {
                        Layout.alignment: Qt.AlignTop
                        app: sp.app
                        size: 28
                        name: row.modelData.name || "?"
                        seed: row.modelData.sender || ""
                        imageSource: row.modelData.avatar ? String(row.modelData.avatar) : ""
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Tokens.space1
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Tokens.space3
                            Controls.Label {
                                Layout.fillWidth: true
                                textFormat: Text.PlainText
                                text: row.modelData.name || ""
                                font.weight: Font.DemiBold
                                font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
                                color: Th.panelFg
                                elide: Text.ElideRight
                            }
                            Controls.Label {
                                textFormat: Text.PlainText
                                text: (row.modelData.thread ? qsTr("in a thread · ") : "") + sp.when(row.modelData.ts)
                                color: Th.membersMetaFg
                                font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
                            }
                        }
                        Controls.Label {
                            Layout.fillWidth: true
                            textFormat: Text.StyledText
                            text: sp.segsHtml(row.modelData.segs)
                            wrapMode: Text.Wrap
                            maximumLineCount: 3
                            elide: Text.ElideRight
                            color: Th.panelFg
                        }
                    }
                }
                MouseArea {
                    id: rowMa
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: { list.currentIndex = row.index; sp.openRow(row.index) }
                }
            }
            // empty / waiting states (the list has no rows): just under the field, like the web's .empty
            ColumnLayout {
                anchors { top: parent.top; topMargin: Tokens.space12; horizontalCenter: parent.horizontalCenter }
                width: parent.width - 32
                visible: list.count === 0 && String(search.errorText || "").length === 0
                spacing: Tokens.space5
                ThBusyIndicator {
                    Layout.alignment: Qt.AlignHCenter
                    size: 28
                    color: Th.loaderSpinnerFg
                    running: sp.hasWords && (search.busy || search.pending)
                    visible: running
                }
                Controls.Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WordWrap
                    textFormat: Text.PlainText
                    text: sp.hasWords && (search.busy || search.pending) ? qsTr("Searching…") : String(search.emptyText || "")
                    color: Th.panelHintFg
                    font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
                }
                ThButton {
                    Layout.alignment: Qt.AlignHCenter
                    visible: sp.hasWords && search.canMore && !search.busy && search.mode === "device"
                    text: LinkGate.plain(String(search.moreLabel || ""))
                    onClicked: search.more()
                }
            }
            FoxWheel {}
        }
    }
}
