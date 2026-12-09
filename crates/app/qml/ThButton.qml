// ThButton — the house push button (0.8.33; on QtQuick.Templates since 0.8.34: no
// platform style underneath — see ThComboBox). Stock Button API (text / icon.name /
// highlighted / flat / enabled / onClicked); dark rounded fill, accent when `highlighted`,
// transparent when `flat`, the icon drawn through ThIcon when `app` is given (the pack's
// glyph, white-on-dark on Windows too) or Kirigami.Icon otherwise. Colours: the button.* tokens of Th.
// ui/ws07-controls (2026-12-06): the one push button of the app (scripts/house-controls-lint.py refuses a stock
// Controls.Button outside its allow-list). A checkable button that is `checked` (the segmented pickers) draws like
// `highlighted`, as the Basic style did; the focus ring follows visualFocus (keyboard focus, not a click); the radius
// and the disabled opacity come from ThControlMetrics.
import QtQuick
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the active theme (docs/MIGRATING-THEME.md)

T.Button {
    id: btn
    property var app: null          // Main.qml root: enables the icon pack (ThIcon)
    property bool danger: false     // red fill (destructive)
    readonly property ThControlMetrics m: ThControlMetrics {}
    property real radius: m.radius
    readonly property bool isOn: btn.highlighted || btn.checked   // Basic drew checked like highlighted
    readonly property color fg: btn.danger ? Th.buttonDangerFg : (btn.isOn ? Th.buttonPrimaryFg : (btn.flat ? Th.buttonGhostFg : Th.buttonSecondaryFg))

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: m.buttonHeight
    leftPadding: Tokens.space7
    rightPadding: Tokens.space7
    spacing: Tokens.space3
    font.pointSize: Kirigami.Theme.defaultFont.pointSize * Th.textScale   // ENGINE.md §10: the theme's text size
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    Accessible.name: text   // what the style sets once a screen reader is on, set always (a call site may override)
    opacity: enabled ? 1.0 : m.disabledOpacity

    background: Rectangle {
        radius: btn.radius
        color: {
            if (btn.danger) return btn.pressed ? Th.buttonDangerBgPressed : (btn.hovered ? Th.buttonDangerBgHover : Th.buttonDangerBg)
            if (btn.isOn) return btn.pressed ? Th.buttonPrimaryBgPressed : (btn.hovered ? Th.buttonPrimaryBgHover : Th.buttonPrimaryBg)
            if (btn.flat) return btn.pressed ? Th.buttonGhostBgPressed : (btn.hovered ? Th.buttonGhostBgHover : "transparent")
            return btn.pressed ? Th.buttonSecondaryBgPressed : (btn.hovered ? Th.buttonSecondaryBgHover : Th.buttonSecondaryBg)
        }
        // 10.1 (TH-A11Y-09): a flat button still shows its focus ring; ws07: the ring follows visualFocus
        border.width: (btn.flat && !btn.visualFocus) ? 0 : (btn.flat ? btn.m.ringWidth : btn.m.hairline)
        border.color: btn.visualFocus ? Th.buttonBorderFocus : (btn.isOn || btn.danger ? "transparent" : Th.buttonSecondaryBorder)
        Behavior on color { ColorAnimation { duration: Motion.durShort } }
    }
    contentItem: Row {
        spacing: iconLoader.active ? btn.spacing : 0
        leftPadding: 0
        Loader {
            id: iconLoader
            active: btn.icon.name.length > 0
            anchors.verticalCenter: parent.verticalCenter
            sourceComponent: btn.app ? packIcon : plainIcon
        }
        Component {
            id: packIcon
            ThIcon { app: btn.app; name: btn.icon.name; width: 16; height: 16; color: btn.fg; isMask: true; hovered: btn.hovered }
        }
        Component {
            id: plainIcon
            Kirigami.Icon { source: btn.icon.name; implicitWidth: 16; implicitHeight: 16; color: btn.fg; isMask: true }
        }
        Text {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            anchors.verticalCenter: parent.verticalCenter
            text: btn.text
            font: btn.font
            color: btn.fg
            elide: Text.ElideRight
        }
    }
}
