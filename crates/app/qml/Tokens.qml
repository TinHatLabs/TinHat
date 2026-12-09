pragma Singleton
// Tokens.qml — the app-wide non-colour design tokens (UI audit ws08, 12.2.x): corner radii, the spacing scale, the
// tooltip delay, the disabled opacity and the focus ring. Colours stay in Th (the theme), durations in Motion. The web's
// copy is src/ui/tokens.css (--th-radius-*, --th-space-*, --th-tip-delay, --th-disabled-opacity, --th-focus-ring):
// keep the two identical. No literal of these kinds in components: scripts/ui-tokens-lint.py fails on one (its
// baseline lists the literals left on purpose), tools/ui-tokens/sweep.py replaces them where the mapping is exact.
//   radius*    corners of rectangles that are NOT circles/pills (a dot or a pill keeps `radius: height / 2`)
//   spaceN     N × 2 px: the gaps, margins and paddings the app really uses (2 … 16, 24); 0 stays a literal
//   tipDelay   how long the pointer rests before a hover tooltip shows (ms); not for tooltips that report a state
//   disabledOpacity  a disabled control is drawn at this opacity (text colours for "disabled" stay theme tokens)
//   focusRingWidth   the keyboard focus ring; rings show on `visualFocus` (Tab / Backtab / shortcut), never on a click
import QtQuick

QtObject {
    // corner radii
    readonly property int radiusXs: 4      // tags, key caps, tiny chips
    readonly property int radiusSm: 6      // small buttons, checkboxes, inputs inside rows (was 5 + 6: merged at 6)
    readonly property int radius: 8        // buttons, fields, rows, menus — THE default
    readonly property int radiusMd: 10     // tiles, cards inside a window
    readonly property int radiusLg: 12     // panels, popovers, islands' inner cards
    readonly property int radiusXl: 16     // sheets, big cards
    // spacing: a 2 px grid
    readonly property int spaceUnit: 2
    readonly property int space1: spaceUnit        // 2
    readonly property int space2: spaceUnit * 2    // 4  (Kirigami smallSpacing)
    readonly property int space3: spaceUnit * 3    // 6  (Kirigami mediumSpacing)
    readonly property int space4: spaceUnit * 4    // 8  (Kirigami largeSpacing)
    readonly property int space5: spaceUnit * 5    // 10
    readonly property int space6: spaceUnit * 6    // 12
    readonly property int space7: spaceUnit * 7    // 14
    readonly property int space8: spaceUnit * 8    // 16
    readonly property int space12: spaceUnit * 12  // 24
    // behaviour
    readonly property int tipDelay: 400            // hover tooltips (the web's Tooltip default)
    readonly property real disabledOpacity: 0.5
    readonly property int focusRingWidth: 2
}
