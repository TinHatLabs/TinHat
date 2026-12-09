// ThSlider — the house slider. Every slider of the app is one; theme-lint refuses a stock Controls.Slider /
// RangeSlider anywhere else (fix/sliders-volume, 2026-09-28).
//
// On QtQuick.Templates since ui/ws07-controls (2026-12-06): no platform style underneath, so it is the same slider on
// Plasma (Breeze), Windows and the Linux rig (Basic), and the same as the web's (tinhat-web src/ui/Slider.tsx +
// Slider.module.css). Basic geometry, which the web copies: 200 × 40 (40 × 200 vertical), padding 6, a 6 px groove
// (radius 3) and a 28 px round handle.
//   groove  slider.track                fill  slider.fill (accent: PARITY P44)
//   handle  slider.handle.bg            pressed: slider.handle.bg.pressed
//   frame   slider.handle.border        hovered: 1 px slider.handle.border.focus; keyboard focus (visualFocus):
//                                       2 px slider.handle.border.focus; disabled: slider.handle.border.disabled
// `callHandle` = the call menus' and the pop-out's handle: call.slider.thumb with a call.slider.thumb.border ring (the
// web's menus.module.css .volSlider / Pip.module.css .slider — a window-coloured handle vanished on the black menu).
// Keyboard: the arrow keys step it (the template's own handling; Tab reaches it); Home / End go to either end and
// PageUp / PageDown move ten arrow steps (the WAI-ARIA slider keys, as the web's Slider.tsx onKey does), through
// increase() / decrease() so a call site's `value:` binding stays, and each ends with moved() like a drag.
// The wheel steps it only where the call site sets wheelEnabled: true (the volume dials do, so a list or page under
// any other slider still scrolls); a wheel step emits moved() without a press, so call sites save it at once.
// Shapes and the disabled opacity come from ThControlMetrics.
import QtQuick
import QtQuick.Templates as T
import dev.tinhat.app   // Th, Motion

T.Slider {
    id: sl
    readonly property ThControlMetrics m: ThControlMetrics {}
    property bool callHandle: false

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitHandleWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitHandleHeight + topPadding + bottomPadding)
    padding: Tokens.space3
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    opacity: enabled ? 1.0 : m.disabledOpacity
    Accessible.role: Accessible.Slider

    function _stepBy(n) {   // n > 0: up, n < 0: down; |n| arrow steps (the template's: stepSize, else 0.1)
        var before = value
        for (var i = 0; i < Math.abs(n); i++) { if (n > 0) increase(); else decrease() }
        if (value !== before) moved()
    }
    Keys.onPressed: function (event) {
        var span = Math.abs(to - from), step = stepSize > 0 ? stepSize : 0.1   // QQuickSlider::increase()'s step
        var all = Math.min(10000, Math.ceil(span / step)), page = 10
        var up = (from <= to) !== (horizontal && mirrored)
        if (event.key === Qt.Key_Home) _stepBy(up ? -all : all)
        else if (event.key === Qt.Key_End) _stepBy(up ? all : -all)
        else if (event.key === Qt.Key_PageUp) _stepBy(page)
        else if (event.key === Qt.Key_PageDown) _stepBy(-page)
        else return
        event.accepted = true
    }

    handle: Rectangle {
        objectName: "thSliderHandle"
        x: sl.leftPadding + (sl.horizontal ? sl.visualPosition * (sl.availableWidth - width) : (sl.availableWidth - width) / 2)
        y: sl.topPadding + (sl.horizontal ? (sl.availableHeight - height) / 2 : sl.visualPosition * (sl.availableHeight - height))
        implicitWidth: sl.m.handleSize
        implicitHeight: sl.m.handleSize
        radius: width / 2
        color: sl.pressed ? Th.sliderHandleBgPressed : (sl.callHandle ? Th.callSliderThumb : Th.sliderHandleBg)
        border.width: sl.visualFocus ? sl.m.ringWidth : sl.m.hairline
        border.color: !sl.enabled ? Th.sliderHandleBorderDisabled
                    : (sl.visualFocus || (sl.hovered && !sl.callHandle) ? Th.sliderHandleBorderFocus
                    : (sl.callHandle ? Th.callSliderThumbBorder : Th.sliderHandleBorder))
        Behavior on color { ColorAnimation { duration: Motion.durShort } }
    }

    background: Rectangle {
        objectName: "thSliderGroove"
        x: sl.leftPadding + (sl.horizontal ? 0 : (sl.availableWidth - width) / 2)
        y: sl.topPadding + (sl.horizontal ? (sl.availableHeight - height) / 2 : 0)
        implicitWidth: sl.horizontal ? sl.m.sliderLength : sl.m.grooveThickness
        implicitHeight: sl.horizontal ? sl.m.grooveThickness : sl.m.sliderLength
        width: sl.horizontal ? sl.availableWidth : implicitWidth
        height: sl.horizontal ? implicitHeight : sl.availableHeight
        radius: sl.m.grooveRadius
        color: Th.sliderTrack
        scale: sl.horizontal && sl.mirrored ? -1 : 1

        Rectangle {
            objectName: "thSliderFill"
            y: sl.horizontal ? 0 : sl.visualPosition * parent.height
            width: sl.horizontal ? sl.position * parent.width : parent.width
            height: sl.horizontal ? parent.height : sl.position * parent.height
            radius: sl.m.grooveRadius
            color: Th.sliderFill
        }
    }
}
