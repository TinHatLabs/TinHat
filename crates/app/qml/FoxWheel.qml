// FoxWheel — the house mouse-wheel / touchpad behaviour for every scrollable view (UI audit ws04, 12.2.5).
//
// The chat timeline has scrolled "with energy" since 9.3.2 (ConversationView.qml, msgView): a mouse-wheel notch moves a
// fixed distance with a short ease-out and quick notches extend the same glide; a touchpad (pixel deltas) tracks the
// fingers 1:1; the ends stop dead. Every other list still had Qt's stock Flickable wheel: each notch is a flick IMPULSE
// (velocity + deceleration, "trekking through mud") and small touchpad deltas are smoothed into a coast. FoxWheel gives
// any Flickable / ListView / GridView / ScrollView the timeline's behaviour. Declare it inside the view:
//
//     ListView { …  FoxWheel {} }
//     ScrollView { …content…  FoxWheel {} }   // LAST: a ScrollView hands its children to its inner Flickable, and the
//                                              // first child must stay the content (or the Flickable you supply)
//
// It adds, over the timeline:
//   - wheel chaining: a view with nothing left to scroll that way scrolls the nearest view around it that can (a widget
//     body inside the widget column, a list inside a settings page), except within one running gesture (a touchpad
//     swipe or a run of notches that reached the end stays with its view, like a browser). Qt's WheelHandler always
//     consumes the event (it has `blocking`, set before the signal, and never reads `accepted`), so FoxWheel moves the
//     outer view itself; a view that is not `interactive` disables its FoxWheel and the event goes past it;
//   - horizontal views: a ListView with `orientation: ListView.Horizontal` (or a view that can only move sideways)
//     takes the vertical wheel sideways; any view that can move sideways takes sideways touchpad swipes;
//   - a step capped to most of a short view, so a 120 px popup list never jumps past a whole page per notch.
// `handle(ev)` is public: a layer that sits ON a view and must see the wheel first (a live video tile) forwards to it.
// tools/scroll/foxscroll.py puts FoxWheel + FoxScrollBar on every view and its lint fails a bare one.
import QtQuick
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Motion: the duration steps (0 while reduce motion is on)

WheelHandler {
    id: fw
    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
    // The view this scrolls: the Flickable it is declared in. Qt puts a handler declared in a Flickable on the
    // Flickable's contentItem (so it sees the wheel over the content); in a ScrollView, on its inner Flickable's.
    readonly property Item view: {
        for (var p = fw.parent, i = 0; p && i < 3; p = p.parent, i++)
            if (fw._isFlick(p)) return p
        return null
    }
    enabled: fw.view !== null && fw.view.interactive
    // px per mouse-wheel notch: the timeline's (≈ 3 chat lines), at most 85 % of the scrolled view's length (a short
    // popup list must not skip a whole page per notch) and never under one grid unit
    readonly property real baseStep: Kirigami.Units.gridUnit * 6
    readonly property real wheelStep: Math.max(Kirigami.Units.gridUnit, Math.min(baseStep, fw._len(fw._tgt, fw._axis) * 0.85))
    // the glide: the timeline's
    property int duration: Motion.durSlow
    // a gesture: events closer together than this stay with this view at its end (no chaining mid-swipe)
    property int latchMs: 250
    // how far the current run has asked for, px (gates read it); the goal of the running glide
    property real wheelRun: 0
    property real wheelGoal: 0
    // emitted when a step has been applied (immediately for a touchpad, at the end of the glide for a notch)
    signal scrolled()

    // what the current run scrolls: the view, or (chained) a view around it; and along which axis
    property Item _tgt: fw.view
    property string _axis: "y"
    property double _lastMs: 0
    readonly property NumberAnimation _anim: NumberAnimation {
        target: fw._tgt
        property: fw._axis === "x" ? "contentX" : "contentY"
        duration: fw.duration
        easing.type: Easing.OutCubic
        onFinished: fw._settle()
    }
    // a drag or flick by hand takes over from a running glide
    readonly property Connections _hand: Connections {
        target: fw.view
        function onMovementStarted() { fw._anim.stop() }
    }

    onWheel: (ev) => fw.handle(ev)

    // ---- THE WHEEL RULE ---------------------------------------------------------------------------------------------
    // The chat timeline's rule (UI audit ws03, TimelineWheel.qml: notches glide wheelStep each; sub-notch angleDelta from
    // Windows precision touchpads and high-resolution wheels, and pixelDelta, move 1:1 at once, with the ListView's pixel
    // snap carried into the next direct move). route() and move() are TimelineWheel's, verbatim but for this map:
    // scroller.contentY → fw._pos(fw._tgt), !scroller → !fw._tgt, scroller. → fw., notchPx → wheelStep.
    // scripts/foxwheel-test.qml (test_00) applies the same map and FAILS when the two differ: when TimelineWheel.qml's
    // rule changes, copy its route()/move() (and constants) here with that map. `ev` carries the scrolled axis in `.y`.
    readonly property int notch: 120              // as TimelineWheel
    readonly property int preciseHoldMs: 250      // as TimelineWheel
    readonly property real snapMaxPx: 1           // as TimelineWheel
    property double _preciseUntil: 0
    property real _carry: 0
    property double _lastDirectMs: -1e9
    function route(angleY, pixelY, nowMs) {
        if (pixelY !== 0) return { dy: -pixelY, animate: false }
        if (angleY === 0) return null
        var precise = angleY % notch !== 0 || nowMs < _preciseUntil
        if (precise) _preciseUntil = nowMs + preciseHoldMs
        return { dy: -(angleY / notch) * wheelStep, animate: !precise }
    }

    function move(r, nowMs) {
        if (!r || !fw._tgt) return
        if (r.animate) { _carry = 0; fw.scrollBy(r.dy, true); return }
        if (nowMs - _lastDirectMs > preciseHoldMs) _carry = 0   // a new stream starts clean
        _lastDirectMs = nowMs
        var dy = r.dy + _carry, want = fw._pos(fw._tgt) + dy
        fw.scrollBy(dy, false)
        var left = want - fw._pos(fw._tgt)
        _carry = Math.abs(left) < snapMaxPx ? left : 0
    }

    function rule(ev) {
        var now = Date.now()
        fw.move(fw.route(ev.angleDelta.y, ev.pixelDelta.y, now), now)
    }

    // Which axis an event scrolls, which view (this one, or the nearest around it that can still move that way), and the
    // event as the rule sees it (that axis's deltas in .y). Public: a layer on top of a view forwards its wheel here.
    function handle(ev) {
        var v = fw.view
        ev.accepted = true
        if (!v || !v.interactive) return
        var canX = v.contentWidth > v.width + 0.5, canY = v.contentHeight > v.height + 0.5
        var sideways = v.orientation === ListView.Horizontal || (canX && !canY)
        var px = ev.pixelDelta, ad = ev.angleDelta
        var axis, p, a
        if (sideways) {
            // a sideways list: a vertical wheel scrolls it too (the x delta wins when there is one)
            axis = "x"; p = px.x !== 0 ? px.x : px.y; a = ad.x !== 0 ? ad.x : ad.y
        } else if (canX && Math.abs(px.x) + Math.abs(ad.x) > Math.abs(px.y) + Math.abs(ad.y)) {
            axis = "x"; p = px.x; a = ad.x
        } else {
            axis = "y"; p = px.y; a = ad.y
        }
        if (p === 0 && a === 0) return
        var dir = -(p !== 0 ? p : a)
        var now = Date.now(), inGesture = now - fw._lastMs < fw.latchMs
        var tgt = v
        if (!fw._canMove(v, axis, dir)) {
            // at this view's end: within a gesture that was scrolling this view, stay (no surprise jump of the page)
            if (inGesture && fw._tgt === v) { fw._lastMs = now; return }
            tgt = fw._outer(axis, dir)
            if (!tgt) { fw._lastMs = now; return }
        }
        if (tgt !== fw._tgt || axis !== fw._axis) { fw._anim.stop(); fw._tgt = tgt; fw._axis = axis }
        fw._lastMs = now
        fw.rule({ pixelDelta: Qt.point(0, p), angleDelta: Qt.point(0, a), inverted: ev.inverted, phase: ev.phase,
                  modifiers: ev.modifiers, x: ev.x, y: ev.y })
    }

    // Scroll by `d` px along the current axis: animated (wheel notches; successive notches extend the same run, so
    // five quick clicks glide five steps) or immediate (touchpad). The timeline's scrollBy, axis-generic.
    function scrollBy(d, animate) {
        var t = fw._tgt
        if (!t) return
        var cur = fw._pos(t)
        var from = fw._anim.running ? fw.wheelGoal : cur
        if (!fw._anim.running) fw.wheelRun = 0
        fw.wheelRun += d
        var goal = fw._clamp(t, from + d)
        fw._anim.stop()
        if (!animate || fw.duration <= 0 || Math.abs(goal - cur) < 2) { fw._set(t, goal); fw._settle(); return }
        fw.wheelGoal = goal
        fw._anim.from = cur; fw._anim.to = goal; fw._anim.start()
    }

    function _isFlick(p) { return !!p && p.contentY !== undefined && p.flickableDirection !== undefined }
    // the nearest interactive view around this one that can still move `dir` along `axis`
    function _outer(axis, dir) {
        for (var p = fw.view ? fw.view.parent : null; p; p = p.parent)
            if (fw._isFlick(p) && p.interactive && fw._canMove(p, axis, dir)) return p
        return null
    }
    function _len(t, axis) { return t ? (axis === "x" ? t.width : t.height) : 0 }
    function _min(t, axis) { return axis === "x" ? t.originX - t.leftMargin : t.originY - t.topMargin }
    function _max(t, axis) {
        return axis === "x" ? Math.max(_min(t, axis), t.originX + t.contentWidth + t.rightMargin - t.width)
                            : Math.max(_min(t, axis), t.originY + t.contentHeight + t.bottomMargin - t.height)
    }
    function _clamp(t, p) { return Math.max(_min(t, fw._axis), Math.min(p, _max(t, fw._axis))) }
    function _pos(t) { return fw._axis === "x" ? t.contentX : t.contentY }
    function _set(t, p) { if (fw._axis === "x") t.contentX = p; else t.contentY = p }
    function _canMove(t, axis, dir) {
        var at = (fw._anim.running && t === fw._tgt && axis === fw._axis) ? fw.wheelGoal : (axis === "x" ? t.contentX : t.contentY)
        return dir > 0 ? at < _max(t, axis) - 0.5 : at > _min(t, axis) + 0.5
    }
    // after a step: a list whose estimated length changed under the glide is put back inside its ends
    function _settle() {
        var t = fw._tgt
        if (!t) return
        var p = fw._pos(t), c = fw._clamp(t, p)
        if (Math.abs(c - p) > 0.5) fw._set(t, c)
        fw.scrolled()
    }
}
