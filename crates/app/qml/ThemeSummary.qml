// ThemeSummary.qml — the active theme's summary in Settings → Appearance and on the gallery page (themes step 1b,
// contract THEMES-UI.md §3.2; the web's ThemeSummary): name (bold, at most half the row) + "Dark theme · by ‹author› ·
// on this device", Undo after it (after an apply made while the Settings sheet is open), then "N colours adjusted for
// readability" and the offline "saved on this device" line when they apply. `compact` (the gallery toolbar): the
// row only, no adjusted note. 11.0 (THEMES-UI §13.1): a flat Customize… before Undo — the theme editor on the theme on
// screen (one of My themes → Edit…, any other → New theme from this).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the active theme (docs/MIGRATING-THEME.md)

ColumnLayout {
    id: sum
    property var app: null
    property var ctl: null               // ThemeController
    property var st: ({})                // parsed ctl.stateJson
    property bool undoVisible: false
    property bool customizeVisible: false
    property bool compact: false         // the gallery header: one row only (no adjusted line)
    signal undo()
    signal customize()

    spacing: Tokens.space2

    RowLayout {
        id: row
        Layout.fillWidth: true
        Layout.minimumHeight: 24
        spacing: Tokens.space4
        Controls.Label {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            text: Th.themeName
            color: Th.settingsThemeNameFg
            font.bold: true
            elide: Text.ElideRight
            Layout.maximumWidth: Math.max(0, Math.min(implicitWidth, row.width / 2))
        }
        Controls.Label {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.maximumWidth: Math.max(0, implicitWidth)
            elide: Text.ElideRight
            color: Th.settingsThemeMetaFg
            text: (Th.variant === "light" ? qsTr("Light theme") : "Dark theme")
                  + ((sum.ctl && sum.ctl.author.length > 0) ? " · by " + sum.ctl.author : "")
                  + ((sum.ctl && sum.ctl.overrideOn) ? " · on this device" : "")
        }
        Item { Layout.fillWidth: true }
        ThButton {
            app: sum.app
            visible: sum.customizeVisible
            flat: true
            text: qsTr("Customize…")
            icon.name: "document-edit-symbolic"
            Controls.ToolTip.text: qsTr("Change this theme's colours, fonts and look")
            Controls.ToolTip.visible: hovered
            Controls.ToolTip.delay: Tokens.tipDelay
            onClicked: sum.customize()
        }
        ThButton {
            app: sum.app
            visible: sum.undoVisible
            flat: true
            text: qsTr("Undo")
            icon.name: "edit-undo-symbolic"
            Controls.ToolTip.text: qsTr("Go back to the theme you had before")
            Controls.ToolTip.visible: hovered
            Controls.ToolTip.delay: Tokens.tipDelay
            onClicked: sum.undo()
        }
    }
    RowLayout {
        visible: !sum.compact && sum.ctl !== null && sum.ctl.adjusted > 0
        spacing: Tokens.space3
        Kirigami.Icon {
            Layout.preferredWidth: 16
            Layout.preferredHeight: 16
            source: "help-about-symbolic"
            color: Th.settingsThemeNoteIcon
            isMask: true
        }
        Controls.Label {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            color: Th.settingsThemeNoteFg
            text: sum.ctl ? (sum.ctl.adjusted === 1 ? "1 colour adjusted for readability"
                                                    : sum.ctl.adjusted + " colours adjusted for readability") : ""
        }
    }
    Controls.Label {
        visible: sum.st && sum.st.pending === true
        color: Th.settingsThemeMetaFg
        font.italic: true
        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
        text: qsTr("Saved on this device — it syncs when you're back online.")
    }
}
