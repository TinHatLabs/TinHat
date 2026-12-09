// TimelineWheel — the timeline's wheel input (ui-audit ws03). A WheelHandler that turns each wheel event into one
// `scroller.scrollBy(dy, animate)` call; `scroller` is any Flickable with the timeline's scrollBy (ConversationView's
// msgView: animate = glide to the goal, successive calls extend the glide; otherwise move at once).
//
// What arrives, and what each does:
//   - A mouse wheel: angleDelta in whole notches (notch = 120 per notch), no pixelDelta. One notch = `notchPx` with
//     the scroller's short glide (9.3.2's feel, unchanged).
//   - A Windows precision touchpad, and high-resolution / free-spinning wheels (Windows, Linux libinput): many SMALL
//     angleDelta values below one notch and no pixelDelta. Each moves angle / notch × notchPx (the same distance per
//     unit as a notch) at once: 1:1 with the fingers, no glide (one glide per event trails the fingers and slides on
//     after they stop) and no rounding (the fraction goes straight into contentY, nothing is dropped or held back).
//     Windows draws a touchpad's inertia as more small deltas after the lift, so the kinetic end is the system's own
//     and tracks 1:1 too; the scroller stops dead at the ends.
//   - Touchpads that report pixels (Wayland, X11 libinput, macOS): pixelDelta px, 1:1 at once (unchanged since 9.3.2).
// A precise device can also send a whole multiple of notch (a fast swipe); for preciseHoldMs after a sub-notch
// delta every angleDelta counts as precise, so one stream never mixes glides and direct moves.
// A ListView with rows of different heights snaps contentY to a whole pixel when it lays rows out during the move
// (measured: 300 sub-notch events on Windows, and in qmltestrunner, lost 4-10 px of 1300-4000), so a direct move
// carries what the list took off (under snapMaxPx: a clamp at the ends or a real re-anchor is never carried) into
// the next direct move of the same stream.
//
// route() is the whole decision, a function of the event and the clock; move() applies it with the carry. Lift both
// as they are into any other scrollable.
import QtQuick

WheelHandler {
    id: wheel
    property var scroller: null          // has scrollBy(dy, animate)
    property real notchPx: 108           // px one notch moves (the host binds its own step)
    property bool log: false             // --tinhat-scrolllog: one "[wheel]" line per event
    readonly property int notch: 120     // angleDelta units per wheel notch (Qt: eighths of a degree, 15° a notch)
    readonly property int preciseHoldMs: 250   // a precise stream stays precise this long after its last sub-notch delta
    readonly property real snapMaxPx: 1        // a residue below this is the list's pixel snap, carried to the next move
    property double _preciseUntil: 0
    property real _carry: 0                    // px the list's snap took off the last direct move
    property double _lastDirectMs: -1e9

    // → { dy: px to move down (negative = up), animate: glide or not }, or null (nothing vertical to do)
    function route(angleY, pixelY, nowMs) {
        if (pixelY !== 0) return { dy: -pixelY, animate: false }
        if (angleY === 0) return null
        var precise = angleY % notch !== 0 || nowMs < _preciseUntil
        if (precise) _preciseUntil = nowMs + preciseHoldMs
        return { dy: -(angleY / notch) * notchPx, animate: !precise }
    }

    // Applies route()'s answer to the scroller: a glide as is; a direct move plus the carry, then records the new carry.
    function move(r, nowMs) {
        if (!r || !scroller) return
        if (r.animate) { _carry = 0; scroller.scrollBy(r.dy, true); return }
        if (nowMs - _lastDirectMs > preciseHoldMs) _carry = 0   // a new stream starts clean
        _lastDirectMs = nowMs
        var dy = r.dy + _carry, want = scroller.contentY + dy
        scroller.scrollBy(dy, false)
        var left = want - scroller.contentY
        _carry = Math.abs(left) < snapMaxPx ? left : 0
    }

    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
    onWheel: (ev) => {
        var now = Date.now(), r = route(ev.angleDelta.y, ev.pixelDelta.y, now)
        move(r, now)
        if (log && scroller) console.log("[wheel] t=" + Date.now() + " ay=" + ev.angleDelta.y + " py=" + ev.pixelDelta.y
                                         + " step=" + notchPx.toFixed(2) + " y=" + scroller.contentY.toFixed(2)
                                         + " mode=" + (!r ? "none" : r.animate ? "glide" : "direct"))
    }
}
