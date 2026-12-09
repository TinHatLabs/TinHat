// ThSwitch — the house switch. Every switch of the app is one; theme-lint refuses a stock Controls.Switch /
// SwitchDelegate anywhere else (fix/basic-switch-on, 2026-09-28).
//
// On QtQuick.Templates since ui/ws07-controls (2026-12-06): no platform style underneath, so it is the same switch on
// Plasma (Breeze), Windows and the Linux rig (Basic), and the same as the web's (tinhat-web src/ui/CheckBox.tsx
// Switch + CheckBox.module.css .sw/.track/.knob). It keeps the Basic geometry the web copies: a 56 × 28 indicator, a
// track inset 6 px top and bottom (radius 8), a 28 px round knob that slides with the position (drag works: the
// template tracks visualPosition), padding 6, spacing 6.
//   track   toggle.track             checked: toggle.track.checked (accent: PARITY P44, DECISIONS D2)
//   knob    toggle.handle.bg         hovered: toggle.indicator.bg.hover   pressed: toggle.handle.bg.pressed
//   frame   toggle.handle.border     (1 px; keyboard focus = visualFocus: 2 px toggle.handle.border.focus;
//                                    disabled: toggle.handle.border.disabled)
//   label   toggle.fg                disabled: toggle.fg.disabled, the whole switch at the disabled opacity
// Shapes and the disabled opacity come from ThControlMetrics. Keyboard: Space toggles (the template's own handling);
// Tab reaches it (focusPolicy StrongFocus). Its accessible name is its text unless the call site sets Accessible.name.
import QtQuick
import QtQuick.Templates as T
import dev.tinhat.app   // Th, Motion

T.Switch {
    id: sw
    readonly property ThControlMetrics m: ThControlMetrics {}

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding,
                             implicitIndicatorHeight + topPadding + bottomPadding)
    padding: Tokens.space3
    spacing: Tokens.space3
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    opacity: enabled ? 1.0 : m.disabledOpacity
    Accessible.name: text   // what the style sets once a screen reader is on, set always (a call site may override)

    indicator: Item {
        implicitWidth: sw.m.switchWidth
        implicitHeight: sw.m.switchHeight
        x: sw.text ? (sw.mirrored ? sw.width - width - sw.rightPadding : sw.leftPadding)
                   : sw.leftPadding + (sw.availableWidth - width) / 2
        y: sw.topPadding + (sw.availableHeight - height) / 2

        Rectangle {
            objectName: "thSwitchTrack"
            y: sw.m.trackInset
            width: parent.width
            height: parent.height - 2 * sw.m.trackInset
            radius: sw.m.trackRadius
            color: sw.checked ? Th.toggleTrackChecked : Th.toggleTrack
            Behavior on color { ColorAnimation { duration: Motion.durShort } }
        }
        Rectangle {
            objectName: "thSwitchKnob"
            width: sw.m.switchHeight
            height: sw.m.switchHeight
            radius: sw.m.knobRadius
            x: Math.max(0, Math.min(parent.width - width, sw.visualPosition * parent.width - width / 2))
            color: sw.down ? Th.toggleHandleBgPressed : (sw.hovered ? Th.toggleIndicatorBgHover : Th.toggleHandleBg)
            border.width: sw.visualFocus ? sw.m.ringWidth : sw.m.hairline
            border.color: !sw.enabled ? Th.toggleHandleBorderDisabled
                        : (sw.visualFocus ? Th.toggleHandleBorderFocus : Th.toggleHandleBorder)
            Behavior on x { enabled: !sw.down; NumberAnimation { duration: Motion.dur } }
            Behavior on color { ColorAnimation { duration: Motion.durShort } }
        }
    }

    contentItem: Text {
        textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
        leftPadding: sw.indicator && !sw.mirrored ? sw.indicator.width + sw.spacing : 0
        rightPadding: sw.indicator && sw.mirrored ? sw.indicator.width + sw.spacing : 0
        text: sw.text
        font: sw.font
        color: sw.enabled ? Th.toggleFg : Th.toggleFgDisabled
        elide: Text.ElideRight
        verticalAlignment: Text.AlignVCenter
    }
}
