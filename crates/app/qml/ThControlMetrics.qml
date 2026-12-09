// ThControlMetrics — the house controls' shared shape numbers, in ONE place (ui/ws07-controls, 2026-12-06).
// ThButton, ThToolButton, ThTextField, ThSwitch and ThSlider each create one (`readonly property ThControlMetrics m:
// ThControlMetrics {}`) and read every radius, ring width and disabled opacity from it; none of them carries a literal.
// Not a singleton on purpose: the qmltestrunner harnesses import the qml/ folder by path, where a singleton would need
// a qmldir. Radius, track radius, focus ring and both disabled opacities point at the design tokens (UI audit ws08,
// one disabled opacity of 50 % everywhere); the knob/groove radii follow the shapes and the sizes have no token. Geometry that copies the Basic style (and the web's mirror of it, the
// tinhat-web src/ui/*.module.css files) is named below too, so the two sides can be compared line by line.
import QtQuick
import dev.tinhat.app   // Tokens (UI audit ws08)

QtObject {
    // ---- shape
    readonly property real radius: Tokens.radius            // ThButton / ThTextField / ThToolButton corners (web Button.module.css .th / .tool)
    readonly property real trackRadius: Tokens.radius   // ThSwitch track (web CheckBox.module.css .track)
    readonly property real knobRadius: 14       // ThSwitch knob: a circle of 28 (web .knob, 50%)
    readonly property real grooveRadius: 3      // ThSlider groove + fill (web Slider.module.css .groove)
    // ---- focus (drawn on visualFocus: keyboard focus only, never after a click)
    readonly property real ringWidth: Tokens.focusRingWidth   // focus ring, drawn inside the shape (web: inset 0 0 0 2px)
    readonly property real hairline: 1          // rest / hover frame
    // ---- states
    readonly property real disabledOpacity: Tokens.disabledOpacity   // a disabled button / tool button / switch / slider (web .th:disabled)
    readonly property real disabledFieldOpacity: Tokens.disabledOpacity // a disabled text field's frame (TH-DS-09; web TextField.module.css)
    readonly property real toolRestOpacity: 0.5    // the tool button's resting fill (Basic: palette.button at 0.5; web .tool::before)
    // ---- sizes (Basic geometry, which the web copies)
    readonly property real buttonHeight: 34
    readonly property real toolSize: 40
    readonly property real switchWidth: 56
    readonly property real switchHeight: 28
    readonly property real trackInset: 6           // the switch track sits 6 px inside the 28 px indicator, top and bottom
    readonly property real sliderLength: 200
    readonly property real sliderThickness: 40
    readonly property real grooveThickness: 6
    readonly property real handleSize: 28
}
