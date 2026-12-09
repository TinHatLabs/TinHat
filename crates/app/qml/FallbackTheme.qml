// FallbackTheme — the non-colour metrics (radii, paddings, durations) and small helpers for components that take
// `property var app` and may run without it. Every colour comes from the Th singleton (docs/MIGRATING-THEME.md).
import QtQuick
import dev.tinhat.app

QtObject {
    readonly property string baseFontFamily: ""
    readonly property var font: ({ family: "" })
    readonly property real radiusSm: Tokens.radiusSm
    readonly property real radius: Tokens.radius
    readonly property real radiusLg: Tokens.radiusLg
    readonly property real radiusXl: Tokens.radiusXl
    readonly property real pad: Tokens.space4
    readonly property real padLg: Tokens.space6
    // 11.0 (GPU.md §1): the duration token's steps follow the app-wide motion switch (0 while it is off)
    readonly property int dur: Motion.dur
    readonly property int durShort: Motion.durShort
    readonly property int durSlow: Motion.durSlow
    readonly property int durLong: Motion.durLong
    readonly property int durVeryLong: Motion.durVeryLong
    readonly property bool animate: Motion.animate
    function senderColor(s) { return Th.accentBright }
    function localpart(s) { return s ? String(s).replace(/^@/, "").split(":")[0] : "" }
}
