// ThToolButton.qml — the house tool button: an icon (the icon pack, through ThIcon) with an optional label.
//
// 0.8.30: a stock ToolButton renders `icon.name` through the style: the pack's STATIC glyph, no hover story, and a
// typeset emoji where a name was missing (😊 📌 🎧 ⏺ 🔖). The pack only animates through ThIcon, so every utility
// button now draws its glyph with one (hover → the story runs, `active` / `checked` holds the end pose).
// ui/ws07-controls (2026-12-06): on QtQuick.Templates, no platform style underneath, and the one tool button of the
// app (scripts/house-controls-lint.py refuses a stock Controls.ToolButton outside its allow-list): the same chrome on
// Plasma, Windows and the Linux rig, and the same as the web's (tinhat-web src/ui/Button.tsx ToolButton +
// Button.module.css .tool):
//   fill    button.tool.bg at the rest opacity (Basic's 0.5)     checked: button.tool.bg.checked, full opacity
//           hovered: the fill at full opacity + the button.ghost.bg.hover wash     pressed: button.tool.bg.pressed
//   ring    2 px button.tool.border.focus on visualFocus (keyboard focus only, never after a click)
//   glyph   iconColor (button.tool.fg; a stock `icon.color` is honoured)    disabled: the disabled opacity
// Stock ToolButton API: `icon.name` works like `iconName`, `text` shows beside the glyph unless display is IconOnly
// (`label` always shows, bold). Accessible name: the tip's text (its trailing "(shortcut)" becomes the description),
// else the label / text, else the tooltip text a call site set with Controls.ToolTip.text.
// Shapes, the ring and the opacities come from ThControlMetrics.
import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import QtQuick.Controls as Controls   // the attached ToolTip
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th, Motion

T.ToolButton {
    id: tb
    readonly property ThControlMetrics m: ThControlMetrics {}
    property var app: null               // Main.qml root (icon pack); optional
    property string iconName: icon.name  // a stock `icon.name` works too
    property string tip: ""
    property string label: ""            // optional bold text beside the glyph
    property bool active: false          // "on" state: holds the story's end pose (like checked)
    property color iconColor: icon.color.a > 0 ? icon.color : Th.buttonToolFg
    property int iconSize: Kirigami.Units.iconSizes.smallMedium
    // a glyph that came from a stock `icon.name` (the swapped ToolButtons) is sized as the style sized it: icon.width
    // (Basic: 24) at most, fitted into the padded box (a 22 px row button drew a 10 px glyph, not a 22 px one)
    readonly property bool stockIcon: icon.name.length > 0 && iconName === icon.name
    readonly property real glyphSize: stockIcon
        ? Math.max(0, Math.min(icon.width > 0 ? icon.width : 24, availableWidth > 0 ? availableWidth : 24, availableHeight > 0 ? availableHeight : 24))
        : iconSize
    readonly property string shownText: label.length > 0 ? label
                                       : (display === T.AbstractButton.IconOnly ? "" : text)

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    padding: Tokens.space3
    spacing: Kirigami.Units.smallSpacing
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    opacity: enabled ? 1.0 : m.disabledOpacity
    font.bold: label.length > 0          // the 0.8.30 label is bold; a stock `text` keeps the control's weight

    Accessible.role: Accessible.Button
    // A31.6: a screen reader hears the button's name; the shortcut in the tip's trailing "(…)" is its description
    // (scripts/a11y-tip-test.qml evaluates this rule)
    function tipParts(t) { var m = /^(.*?)\s*\(([^()]*(?:Ctrl|Alt|Shift|Meta|Esc|Enter|Space|F\d+)[^()]*|[A-Z0-9])\)\s*$/.exec(t); return m ? [m[1], m[2]] : [t, ""] }
    Accessible.name: tip.length > 0 ? tipParts(tip)[0] : label.length > 0 ? label
                   : (text.length > 0 ? text : Controls.ToolTip.text)   // ws07: a stock tool button's tooltip names it
    Accessible.description: tip.length > 0 ? tipParts(tip)[1] : ""
    Controls.ToolTip.text: tip
    Controls.ToolTip.visible: hovered && tip.length > 0
    Controls.ToolTip.delay: Tokens.tipDelay

    background: Item {
        implicitWidth: tb.m.toolSize
        implicitHeight: tb.m.toolSize
        Rectangle {
            objectName: "thToolFill"
            anchors.fill: parent
            radius: tb.m.radius
            color: tb.down ? Th.buttonToolBgPressed : (tb.checked ? Th.buttonToolBgChecked : Th.buttonToolBg)
            opacity: tb.down || tb.checked || (tb.hovered && tb.enabled) ? 1.0 : tb.m.toolRestOpacity
            Behavior on opacity { NumberAnimation { duration: Motion.durShort } }
        }
        Rectangle {
            objectName: "thToolWash"
            anchors.fill: parent
            radius: tb.m.radius
            color: Th.buttonGhostBgHover
            visible: tb.hovered && tb.enabled && !tb.down
        }
        Rectangle {
            objectName: "thToolRing"
            anchors.fill: parent
            radius: tb.m.radius
            color: "transparent"
            border.width: tb.m.ringWidth
            border.color: Th.buttonToolBorderFocus
            visible: tb.visualFocus
        }
    }

    contentItem: RowLayout {
        spacing: tb.spacing
        ThIcon {
            visible: tb.iconName.length > 0 && (tb.display !== T.AbstractButton.TextOnly || tb.label.length > 0)
            Layout.preferredWidth: tb.glyphSize
            Layout.preferredHeight: tb.glyphSize
            Layout.alignment: Qt.AlignCenter
            app: tb.app
            name: tb.iconName
            color: tb.iconColor
            isMask: true
            hovered: tb.hovered
            active: tb.active || tb.checked
        }
        Text {
            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
            visible: tb.shownText.length > 0
            Layout.alignment: Qt.AlignVCenter
            Layout.fillWidth: true
            horizontalAlignment: tb.iconName.length > 0 ? Text.AlignLeft : Text.AlignHCenter
            text: tb.shownText
            font: tb.font
            color: tb.iconColor
            elide: Text.ElideRight
        }
    }
}
