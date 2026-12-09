// TimelineAnchor.qml — UI audit ws02: the timeline keeps the reader's place, to the pixel, when rows arrive or leave
// ABOVE it (an older page, a hunt for the NEW line, a rebuild of the window). Plain logic, no visuals; the owner
// (ConversationView) wires the model's signals to it and calls restore() from the view's onCountChanged.
//
// How: the moment the MODEL changes (rowsAboutToBeInserted/Removed: the view has not applied anything yet, so this is
// exactly what is on screen) it remembers the row under the top edge, probed INSIDE the rows (the x = contentX gutter
// answers -1 for every row: see ConversationView._rowAtTop), by event id, with its delegate, the delegate's y and the
// sub-row offset. When the view has applied the change (countChanged), restore():
//   - the same delegate still shows that row (rows were INSERTED or removed around it — a ListView keeps its visible
//     delegates where they are): if it did not move, NOTHING is touched, so a running wheel/key glide or a flick runs
//     on untouched; if the layout moved it, contentY follows by the same delta;
//   - its delegate is gone (the model was cleared and refilled — a reset): the row is found by id and put back at the
//     same offset under the top edge.
// Either way `moved(dy)` reports the jump it made in content coordinates, so the owner can shift a running glide by the
// same amount (the glide then ends where it would have, relative to the text), and a flick that the correction had to
// interrupt is restarted with its velocity.
// tools: scripts/timeline-anchor-test.sh runs this file against a real ListView (inserted rows AND a model reset).
import QtQuick

QtObject {
    id: anchor
    property ListView view: null
    property var model: null            // a ListModel whose rows carry `idRole`
    property string idRole: "eventId"
    property bool enabled: true         // off while the view is pinned to the bottom (that has its own rule)
    signal moved(real dy)               // the content moved by dy px to hold the row (owner: shift a running glide)
    // a row is held or its put-back is pending: the owner's bottom pin must not act meanwhile (a rebuild empties the model
    // for a moment, and an empty list is "at the bottom")
    // …nor while the keeper writes contentY: that write sits inside the view's layout pass, where contentHeight still
    // has the old (shorter) value, so "near the bottom" reads true for a moment and latched the pin (12.2.4 + ws02 fix3:
    // a reader at the top of the history was thrown to the end when a page landed)
    // …and for the whole batch, until the end-of-turn fallback has laid the view out: the view applies a landing in
    // steps (originY first, contentHeight in a later pass), and in between "near the bottom" reads true as well (fix5,
    // a PageUp landing: the pin latched in the fallback's layout pass and threw the reader to the end)
    readonly property bool busy: heldId.length > 0 || _pend !== null || _writing || _batch
    property bool _writing: false
    property bool _batch: false

    // what was on screen when the batch began; "" = nothing held
    property string heldId: ""
    property int _idx: -1               // the held row's index, followed through inserts/removals (-1 = lost: search)
    property Item _item: null           // its delegate at capture (auto-nulls if destroyed)
    property real _y: 0                 // the delegate's y at capture (content coordinates)
    property real _off: 0               // contentY - y at capture (how far the row's top is above the top edge)

    // The row under the top edge, probed inside the rows; walks down past what isn't a row (header, row spacing).
    function rowAtTop() {
        if (!view) return -1
        var x = view.contentX + view.width / 2
        for (var dy = 2; dy < view.height; dy += 8) {
            var i = view.indexAt(x, view.contentY + dy)
            if (i >= 0) return i
        }
        return -1
    }
    // The model is about to change (call from rowsAboutToBeInserted / rowsAboutToBeRemoved / modelAboutToBeReset).
    function capture() {
        if (heldId.length > 0 || !enabled || !view || !model || view.count === 0) return
        var i = rowAtTop()
        if (i < 0) return
        var it = view.itemAtIndex(i)
        if (!it) return
        heldId = String(model.get(i)[idRole])
        _idx = i; _item = it; _y = it.y; _off = view.contentY - it.y
        _batch = true
        Qt.callLater(anchor._fallback)
    }
    // Follow the held row's index (call from rowsInserted / rowsRemoved / modelReset).
    function inserted(first, last) { if (heldId.length > 0 && _idx >= first) _idx += last - first + 1 }
    function removed(first, last) {
        if (heldId.length === 0 || _idx < 0) return
        if (_idx > last) _idx -= last - first + 1
        else if (_idx >= first) _idx = -1
    }
    function reset() { _idx = -1 }
    function _find(id) {
        if (_idx >= 0 && _idx < model.count && String(model.get(_idx)[idRole]) === id) return _idx
        for (var r = 0; r < model.count; r++) if (String(model.get(r)[idRole]) === id) return r
        return -1
    }
    // The view has applied the change (call from its onCountChanged). true = the row was held (the caller does nothing
    // else with the position); false = nothing held, or the row is not in the model (yet: a reset empties the view and
    // counts 0 before the refill — the row stays held until it is back or the batch is over, see _fallback).
    function restore() {
        if (heldId.length === 0) return false
        _writing = true
        try { return _restore() } finally { _writing = false }
    }
    function _restore() {
        var id = heldId, it0 = _item, y0 = _y, off = _off
        var idx = _find(id)
        if (idx < 0) return false
        heldId = ""; _item = null; _idx = -1
        var before = view.contentY
        var flicking = view.flicking, vel = view.verticalVelocity
        var it = view.itemAtIndex(idx)
        if (it && it === it0) {
            var d = it.y - y0
            if (Math.abs(d) < 0.5) return true   // held by the view itself: touch nothing
            view.contentY += d
        } else {
            view.positionViewAtIndex(idx, ListView.Beginning)
            it = view.itemAtIndex(idx)
            if (!it) {
                // called from inside the view's own layout pass (its countChanged): the jump is only an estimate there
                // and the delegate is made later — finish it at the end of this event-loop turn, once the pass is over
                // positionViewAtIndex has already moved the content (by an estimate): report that part now, so a glide
                // that is running — or one a wheel notch starts before the finish — is shifted by exactly what happened
                _pend = { id: id, off: off, flicking: flicking, vel: vel }
                var d0 = view.contentY - before
                if (Math.abs(d0) >= 0.5) moved(d0)
                Qt.callLater(anchor._finish)
                return true
            }
            view.contentY = it.y + off
        }
        _done(before, flicking, vel)
        return true
    }
    property var _pend: null
    function _finish() {
        var p = _pend
        if (!p || !view) { _pend = null; return }
        _writing = true
        _pend = null
        try { _finishWrite(p) } finally { _writing = false }
    }
    // Reports only the move it makes itself, measured from where the content is NOW: a glide may have run (or started)
    // between the restore and this finish, and the part restore() made is already reported.
    function _finishWrite(p) {
        view.forceLayout()
        var idx = _find(p.id)
        if (idx < 0) return
        var before = view.contentY      // now, not at restore()
        view.positionViewAtIndex(idx, ListView.Beginning)
        var it = view.itemAtIndex(idx)
        if (it) view.contentY = it.y + p.off
        _done(before, p.flicking, p.vel)
    }
    function _done(before, flicking, vel) {
        var dy = view.contentY - before
        // a contentY write ends a flick: hand it its velocity back (verticalVelocity > 0 = content moving down the
        // list, i.e. contentY growing; flick() takes the drag's sign, the opposite)
        if (flicking && Math.abs(vel) > 1) view.flick(0, -vel)
        if (Math.abs(dy) >= 0.5) moved(dy)
    }
    // A batch the view applied without a count change (rows swapped one for one) never reaches restore() from
    // onCountChanged: apply it here, once the view has laid the change out.
    function _fallback() {
        try {
            if (!view) return
            view.forceLayout()                  // still busy: the view settles its geometry under the guard
            if (heldId.length === 0) return
            restore()
            heldId = ""; _item = null; _idx = -1   // the row left the model: nothing to hold
        } finally { _batch = false }
    }
}
