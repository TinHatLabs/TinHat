pragma Singleton
import QtQuick
import dev.tinhat.app   // Tokens

// TilePicture.qml — tile-avatars (2026-12-17): how big a person's picture is on a call tile when their camera is off,
// and where it sits. About 80 % of the tile's shorter side, above the label row (the name + the mute and other marks)
// with a margin on every side, never cropped and never on the label; a small tile shrinks the margins to keep half the
// shorter side where it can. The SAME numbers as Tin Hat
// Web (src/core/matrix/persona.ts tilePicture), checked against testvectors/persona/vectors.json "tile" by
// tools/persona-test.mjs (the code between BEGIN pure / END pure, as the app runs it).
QtObject {
    id: tilePicture
    // at text size 100 %: the tile's label row (name + marks: the 5 px bottom margin + the 16 px marks + 1), the margin
    // around the picture, the smallest margin a small tile keeps, the smallest picture worth drawing above the label (px)
    readonly property int labelRow: 22
    readonly property int margin: Tokens.space4      // 8
    readonly property int edge: Tokens.space1        // 2
    readonly property int smallest: 16
    // asm-1232: a tap on a touch screen shows a picture tile's buttons this long (vectors "tileButtons.tapRevealMs")
    readonly property int tapRevealMs: 4000
    // the label row grows with the person's text size (the name is drawn at smallFont × Th.textScale)
    readonly property int labelRowNow: tileLabelRow(labelRow, Th.textScale)
    function diameter(w, h) { return pictureDiameter(w, h, labelRowNow, margin, edge, smallest) }
    function centreY(w, h) { return pictureCentreY(w, h, labelRowNow, margin, edge, smallest) }
    // BEGIN pure
    function halfUp(x) { return Math.floor(x + 0.5) }
    function tileLabelRow(base, scale) { return halfUp(base * Math.max(1, isFinite(scale) ? scale : 1)) }
    function pictureDiameter(w, h, strip, m, e, smallest) {
        var shortSide = Math.min(w, h)
        var room = Math.min(w - 2 * e, h - strip - 2 * e)
        // too small for a picture above the label: what fits above it, none below half the smallest (never on the label)
        if (room < smallest) return room * 2 >= smallest ? room : 0
        var target = halfUp(shortSide * 0.8)
        var fit = Math.min(w - 2 * m, h - strip - 2 * m)
        var floorD = Math.min(halfUp(shortSide * 0.5), room)
        return Math.max(0, Math.max(floorD, Math.min(target, fit)))
    }
    function pictureCentreY(w, h, strip, m, e, smallest) {
        return halfUp((h - strip) / 2)
    }
    // END pure
}
