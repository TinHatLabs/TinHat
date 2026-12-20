import QtQuick
import dev.tinhat.app   // TilePicture

// TileTapReveal.qml — asm-1232 (12.3.2): a touch screen has no hover, so a call tile's buttons that wait for the
// pointer (CallIsland.qml tile.quietButtons: a tile showing a picture) are shown for TilePicture.tapRevealMs after a
// tap on the tile; each tap restarts the time. Only a touch screen's tap counts: mouse and touchpad keep their hover
// (tileHover), a click never reveals. Same rule and number as Tin Hat Web (src/features/callui/Tile.tsx tapShown),
// testvectors/persona/vectors.json "rules.buttons" + "tileButtons.tapRevealMs"; real touch in
// scripts/tile-tap-reveal-test.qml.
Item {
    id: reveal
    property int revealMs: TilePicture.tapRevealMs
    property bool shown: false
    function show() { shown = true; hideTimer.restart() }
    Timer { id: hideTimer; interval: reveal.revealMs; onTriggered: reveal.shown = false }
    TapHandler {
        acceptedDevices: PointerDevice.TouchScreen
        onTapped: reveal.show()
    }
}
