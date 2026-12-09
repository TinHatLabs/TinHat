// ConversationView.qml — THE timeline + composer. One component, three hosts: Legacy's room
// page (9.3) and the floating chat bubbles.
//
// 9.3 (the "Buggy chat" report): Legacy's room page used to carry its own copy of this view
// (Main.qml, ~900 lines) — the duplicated-view mistake in waiting: a fix applied to one of two
// duplicated timelines ships as done while the one people use keeps the bug (the
// "doesn't land at the bottom" bug was fixed in the room page only; the bubbles still had it).
// Now every host mounts this file. What changed for the chat itself:
//   • a room switch never shows the previous room's messages, never blanks, rebuilds once;
//     the draft you were typing and where you were scrolled are remembered per room
//   • what you send is on screen instantly (local echo: dimmed → sent; failed → Retry)
//   • the typing notice lives in a fixed-height strip: it can no longer push the timeline
//   • a NEW-messages divider where you left off, and "N new messages" on the jump chip
//   • hover action bar on every message (react · reply · edit · more), Up edits your last
//     message, `/me`, `:emoji:` autocomplete, click a quote to jump to it, staged
//     attachments with a preview before they go, link previews, @mention wash, pins
//
// RECEIPT-SAFETY (CRITICAL): `primary: true` = "this is the only view of this room"; it
// switches on the read marker and the typing notice. A floating bubble leaves it false and
// stays receipt-free. Two primary views of one room ping-pong receipts → notification churn
// → plasmashell FD exhaustion → the desktop crash this file's ancestor warned about. Set it
// true in at most one place per room, ever (bubble-gate.sh checks the defaults).
//
// CXX-Qt note: QML can't reliably bind a controller's property getters, so a short Timer
// mirrors `room.messagesJson`/`roomName`/… into plain QML props the delegates bind to.
import QtQuick
import QtQuick.Window
import QtQuick.Layouts
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the timeline.* / composer.* / gif.* tokens

Item {
    id: conv
    // 11.0 buttons: "Jump to the latest message" from a button of your own or the Ctrl+K palette (ActionsHost)
    function jumpToLatest() { msgView.jumpToLatest() }
    // The ApplicationWindow-like theme host (Main.qml `root`), for palette/tokens.
    required property var app
    // 10.1 (TH-FLOAT-08): the window that should show this view's lightbox and toasts. A floating
    // chat-head passes itself; the main window (the default) keeps everything in place.
    property var host: null
    readonly property var _hostObj: (host && host.showPassiveNotification) ? host : app
    function _toast(msg, t) { if (conv._hostObj && conv._hostObj.showPassiveNotification) conv._hostObj.showPassiveNotification(LinkGate.plain(msg), t) }
    // A RoomController instance already .open(roomId)'d by the parent (Legacy's shared `room`,
    // or a bubble's own controller).
    required property var room

    readonly property string myId: (app && app.mUserId) ? app.mUserId : ""

    // A shared GifController (gifCtl) passed down from Main.qml. Optional — the GIF button
    // hides when it's unset.
    property var gif: null
    // threads (docs/THREADS.md): "" = the room's main timeline; a root = this view is that thread's panel (its `room`
    // controller has the same threadRoot). The main view asks its host to open a thread (a summary, "Reply in thread");
    // `opener` = the control focus returns to when the thread closes (null = the message list).
    property string threadRoot: ""
    signal threadOpenRequested(string root, var opener)
    // threads: a loaded root has replies I haven't read (the header's Threads dot)
    property bool mThreadsUnread: false
    // threads: the summaries' "5 min ago" moves on once a minute
    property int threadTick: 0
    Timer { interval: 60000; running: conv.threadRoot.length === 0; repeat: true; onTriggered: conv.threadTick++ }
    function _canThread(md) {
        // a real, readable main-timeline message (Tin Hat Web's canThread)
        return conv.threadRoot.length === 0 && md && md.echo !== true && md.redacted !== true && md.undecryptable !== true
            && String(md.id || "").indexOf("$") === 0 && (md.threadId === undefined || String(md.threadId) === "")
    }
    // 10.0.6: since 9.4 the composer's buttons sit at the RIGHT end of the row, so a popup
    // anchored at its button's left edge (a Popup's x defaults to 0) opened past the window's right
    // edge and was clipped there — the GIF grid and the emoji picker showed one column. Popup x is
    // relative to the button: right-align the popup to it, then keep it inside the window.
    // ---- 11.0 buttons: the composer's two rows (composer.start / composer.end), the stored rows or the preset's
    // defaults (today's buttons). The room is the rows' context. Right-click the composer's buttons → "Edit buttons…".
    RowModel {
        id: crowStart
        app: conv.app
        islandRef: "composer"
        rowId: "start"
        context: conv.room && conv.room.roomId.length > 0 ? ({ room: conv.room.roomId }) : null
        bespoke: ["composer.attach"]
    }
    RowModel {
        id: crowEnd
        app: conv.app
        islandRef: "composer"
        rowId: "end"
        context: conv.room && conv.room.roomId.length > 0 ? ({ room: conv.room.roomId }) : null
        bespoke: ["composer.emoji", "composer.gif", "soundboard.open", "room.pinned.open", "composer.send"]
    }
    // right-click a composer row → "Edit buttons…" (the row editor), like the header, the account card and the call bar
    function openRowMenu(rm, title) { composerRowMenu.rowModel = rm; composerRowMenu.rowTitle = title; composerRowMenu.popup() }
    KeyMenu {
        id: composerRowMenu
        property var rowModel: null
        property string rowTitle: ""
        Controls.MenuItem {
            text: qsTr("Edit buttons…")
            icon.name: "document-edit-symbolic"
            onTriggered: if (composerRowMenu.rowModel) composerRowMenu.rowModel.edit(composerRowMenu.rowTitle)
        }
    }
    /** Open one of the composer's popups at a button (today's, or a generic one from the row). */
    function openPopupAt(popup, anchor) {
        popup.parent = anchor
        popup.open()
    }
    function openGifAt(anchor) {
        bubbleGifSearch.text = ""
        conv.openPopupAt(bubbleGifPopup, anchor)
        if (conv.gif) conv.gif.search("")   // trending on open
        bubbleGifSearch.forceActiveFocus()
    }
    /** The composer's own command for its context-only actions run from a generic button (ACTIONS.md §14.1). */
    function composerHandler(a) {
        switch (a) {
        case "composer.attach": return function (c) { attachDialog.open() }
        case "composer.emoji": return function (c) { conv.openPopupAt(bubbleEmojiPicker, c.anchor || bubbleEmojiButton) }
        case "composer.gif": return function (c) { conv.openGifAt(c.anchor || bubbleGifButton) }
        case "room.pinned.open": return function (c) { conv.openPopupAt(pinnedPopup, c.anchor || pinnedButton) }
        case "composer.send": return function (c) { conv.sendComposer() }
        }
        return null
    }

    function popupX(btn, w) {
        var win = conv.Window.window
        var _dep = conv.width + (btn ? btn.x : 0)   // re-evaluate when the view or the button moves
        if (!btn) return 0
        var want = btn.width - w
        if (!win) return want
        var left = btn.mapToItem(null, 0, 0).x
        return Math.max(8 - left, Math.min(want, win.width - w - 8 - left))
    }

    // The ONE view that owns this room's read marker + typing notice (see the header).
    property bool primary: false
    // 11.0 (islands C6/C7): the main window's dock host shows the composer section (the reply / edit bar, the staged
    // files, the message box) in an island of its own — `composerHost` is that island's content item and the section
    // moves there; it stays this view's (drafts, the reply target, staged files, focus). The composer island draws
    // the box (fill, frame — the focus colour through composerFocused — and radius), so the box draws none there.
    // Floating chats leave it null: the composer stays under their timeline, as before.
    property Item composerHost: null
    readonly property bool _inIsland: conv.composerHost !== null
    // 10.8 Flat layout: the composer island is flat, so the box draws its own card again (fill, frame, radius, margins)
    property bool boxCard: false
    readonly property bool _islandBox: conv._inIsland && !conv.boxCard
    readonly property real composerImplicitHeight: composerSection.implicitHeight
    readonly property bool composerFocused: composer.activeFocus
    // 9.3: the soundboard button in the composer (the room page wants it; a
    // floating bubble has no room for it).
    property bool showSoundboard: false
    // 9.3: Legacy hides the whole conversation while a call fills the app.
    property bool hidden: false
    // 10.1 (TL-03 / TH-NOTIF-01): "attending" = someone can actually SEE this view — it is on
    // screen, not tucked behind a maximised call, and its window is the active one. Only an
    // attending primary view sends read receipts, and only an attending view (main window or a
    // bubble) tells the notifier "they can already see it". Alt-tabbed into a game, messages
    // stay unread — badge, NEW line and notifications — until you come back.
    readonly property bool attending: !conv.hidden && conv.visible && conv.Window.active
    // 10.3: the view that READS the room — sends receipts and plays the receive sound. The primary
    // view always; a floating bubble only while the primary view is not showing this room (hidden
    // behind a maximised call, on another room, or in an inactive window). One reader at a time,
    // never none: reading to the bottom of a bubble during a call used to leave the badge climbing.
    // 12.1.17 round 2 (review #2, found by the lab): a thread's panel always reads ITS thread (a thread receipt never
    // touches the main one); the one-reader rule is for the main timeline. Before, a thread opened next to the same room's
    // main view never sent a receipt at all (docs/THREADS.md says it does when its end is on screen).
    readonly property bool reader: conv.primary || conv.threadRoot.length > 0 || !(conv.app && conv.app.conversationView && conv.app.conversationView !== conv
                                                    && conv.app.conversationView.attending && conv.app.conversationView.room && conv.room
                                                    && conv.app.conversationView.room.roomId === conv.room.roomId)
    onAttendingChanged: {
        if (conv.room) conv.room.setAttending(conv.attending)
        if (conv.attending && conv.reader && msgView && msgView.stickBottom && conv.room) conv.room.markRead()
    }
    onReaderChanged: if (conv.reader && conv.attending && msgView && msgView.stickBottom && conv.room) conv.room.markRead()
    // 12.1.17 round 2 (review #3): a photo the chat hides (it is in Memories) adds no row, so the row-change path above
    // never runs for it; when the view's hidden tail moves, it is read too (Rust readTail). Review r2 #2: only once the
    // poll below has applied that same load's rows (and a scroll place is restored), and only at the view's end.
    property bool _readTailPending: false
    Connections {
        target: conv.room
        function onReadTailChanged() { if (conv.room && String(conv.room.readTail || "").length > 0) conv._readTailPending = true }
    }
    Component.onCompleted: if (conv.room) conv.room.setAttending(conv.attending)
    // 9.3.2 gate hook: `--tinhat-scrolllog` logs one "[scroll]" line per wheel/page/bar gesture.
    readonly property bool _scrollLog: !!(app && app._hookArg && app._hookArg("--tinhat-scrolllog") !== null)
    // Emitted when a sender avatar / name is clicked, so a host can show a profile.
    signal avatarActivated(string mxid)
    // A host may want the composer to start focused (opening a chat from a keyboard route).
    function focusComposer() { composer.forceActiveFocus() }
    // 9.3: hosts (the pinned-messages popover, a notification) can jump to a message.
    function jumpTo(eventId) { conv._jumpTo(eventId) }
    // widgets W1: is the message loaded in this view (Main.qml's jumpToEvent waits for it after opening a room)
    function hasEvent(eventId) {
        for (var i = 0; i < msgModel.count; i++) if (msgModel.get(i).eventId === eventId) return true
        return false
    }

    // RESOLVED room display name, threaded in by the host. RoomController.roomName (mirrored as
    // mRoomName) returns the RAW room id for a DM / a room with no m.room.name, so we prefer
    // this resolved name and only fall back to mRoomName — never a raw "!…:server".
    property string displayName: ""
    readonly property string _shownName: {
        if (displayName.length > 0 && displayName.charAt(0) !== "!") return displayName
        var n = mRoomName
        return (n.length > 0 && n.charAt(0) !== "!") ? n : ""
    }

    // Readable sender name: the controller-resolved display name when present, else the
    // LOCALPART of the mxid — never the raw mxid.
    function _name(sn, sender) {
        if (sn !== undefined && sn !== null && String(sn).length > 0) return String(sn)
        var s = String(sender || "")
        if (s.length === 0) return ""
        return s.replace(/^@/, "").split(":")[0]
    }

    // ---- Controller mirror (no direct getter binding; see note above) ----
    // D09.3 (Sunday QoL): a DM whose other person hasn't accepted yet — "Waiting for Sam to join" (first_run.rs, the room
    // list's `waitingFor`; the web's ConversationView.tsx) as the empty state and under the last message
    readonly property string waitingFor: {
        var a = conv.app, id = conv.room ? String(conv.room.roomId || "") : ""
        if (!a || !id || typeof a._roomListEntry !== "function") return ""
        var e = a._roomListEntry(id)
        return e ? String(e.waitingFor || "") : ""
    }
    readonly property string waitingExplain: "They'll see your messages once they join."
    property var mMessages: []
    // mini games v1: the sender (mxid) of a loaded message, "" when it isn't loaded (a reply quote's prestige token)
    function senderOfEvent(id) {
        var ms = conv.mMessages
        if (!id || !ms) return ""
        for (var i = ms.length - 1; i >= 0; i--) if (ms[i] && ms[i].id === id) return String(ms[i].sender || "")
        return ""
    }
    property string _soundTail: ""   // 10.0: newest row id seen — a new REMOTE tail plays the receive sound
    property double _soundTailTs: 0   // 10.3: … and only when it is NEWER (a deleted tail slides back, no chime)
    // ws01 (timeline paging): the timeline arrives as deltas (Rust timeline_delta.rs, published with every
    // messagesJson): queued in order by onMessagesDeltaChanged, applied by the mirror tick. A "full" delta, a gap in
    // the chain or _needFull (room switch, ignore list) re-reads messagesJson whole.
    property var _deltaQ: []
    property bool _needFull: true
    property double _msgRev: -1
    // Side store for the keyed-revision timeline model: row key -> { payload, rawJson }.
    // MUTATED in place, never reassigned mid-room, so the per-row `rev` bump is the ONLY
    // thing that re-evaluates a delegate's payload.
    property var _msgById: ({})
    property string mRoomName: ""
    property bool mBusy: false
    property bool mLoadingOlder: false
    property bool mHasMore: false
    property bool mCanPin: false
    property bool mCanSendMessage: false   // voice notes: the mic button hides where we may not send messages

    // ---- voice notes (docs/VOICE-NOTES.md §2): one voice draft per room, the recorder row replaces the composer box
    // while one exists. VoiceNoteController's state is process-wide; this view polls its snapshot for the shown room
    // (fast while a draft is live, slowly when idle) and hands a send request to its RoomController.
    VoiceNoteController { id: voiceCtl }
    property var vs: ({ state: "idle" })
    property string _vnRoom: ""
    readonly property bool vnActive: String(conv.vs.state || "idle") !== "idle"
    readonly property bool vnInCall: conv.vs.inCall === true || (!!conv.app && conv.app.mInCall === true)
    // threads: no mic in a thread's composer (voice notes stay in the main composer for now) — Send shows instead
    readonly property bool vnShowMic: conv.threadRoot.length === 0 && !!conv.room && conv.room.roomId.length > 0 && conv.mCanSendMessage
                                      && composer.text.length === 0 && conv.staged.length === 0 && conv.editToId.length === 0
    property string _vnPrevState: "idle"
    // review r1 #7: the controller follows the shown room at once (room change → vnSync), and every action names its room
    function vnSync() {
        var rid = conv.room ? String(conv.room.roomId || "") : ""
        if (rid !== conv._vnRoom) { conv._vnRoom = rid; voiceCtl.show(rid) }
        return rid
    }
    function vnRefresh() {
        var rid = conv.vnSync()
        if (rid.length === 0) { conv.vs = ({ state: "idle" }); return }
        var v = {}
        try { v = JSON.parse(voiceCtl.snapshot()) } catch (e) { return }
        var evs = v.events || []
        for (var i = 0; i < evs.length; i++) conv._vnEvent(evs[i])
        conv.vs = v
        if (v.state === "sending") {
            var req = voiceCtl.takeSendRequest(rid)
            if (req.length > 0) conv.room.sendVoiceNote(req)
        }
        if (v.state !== conv._vnPrevState) {
            var was = conv._vnPrevState
            conv._vnPrevState = v.state
            if (v.state === "recording") Qt.callLater(voiceRow.focusStop)
            else if (v.state === "review" && was !== "sending") Qt.callLater(voiceRow.focusPlay)
            else if (v.state === "idle" && was !== "idle") Qt.callLater(composer.forceActiveFocus)
        }
    }
    function _vnEvent(ev) {
        var text = String(ev.text || "")
        if (ev.kind === "toast") conv._toast(text, "short")
        if (ev.kind === "sent" && conv.app && conv.app.playUiSound) conv.app.playUiSound("send")
        if (text.length > 0) conv._vnAnnounce(text)
        if (conv._vnGate.on) conv._vnGateEvent(ev)
    }
    // a polite announcement for screen readers ("Recording", "Recording stopped, 7 seconds", "Voice message sent", errors)
    function _vnAnnounce(text) {
        vnLive.text = text
        try { vnLive.Accessible.announce(text) } catch (e) { /* Qt < 6.8: the name change is all there is */ }
    }
    function vnStart() {
        if (conv.vnInCall) { conv._toast("You're in a call — voice messages are off until you leave", "short"); return }
        if (conv.vs.busyElsewhere === true) { conv._toast("A voice message is being recorded in another room", "short"); return }
        NowPlaying.recording()   // QOL A00.1: a note / clip playing in the timeline must not bleed into the recording
        voiceCtl.start(conv.vnSync()); conv.vnRefresh()
    }
    function vnStop() { voiceCtl.stop(conv.vnSync()); conv.vnRefresh() }
    function vnCancel() { voiceCtl.cancel(conv.vnSync()); conv.vnRefresh() }
    function vnSend() { voiceCtl.send(conv.vnSync()); conv.vnRefresh(); msgView.stickBottom = true; Qt.callLater(msgView.positionViewAtEnd) }
    function vnDelete() {
        var txn = voiceCtl.deleteDraft(conv.vnSync())
        if (txn.length > 0 && conv.room) conv.room.discardEcho(txn)   // the failed echo row of this note goes with it
        conv.vnRefresh()
    }
    function vnEscape() { msgView.forceActiveFocus() }   // review: Escape only moves focus away; the draft stays
    Timer {
        interval: conv.vnActive ? 100 : 1000
        running: conv.visible && !conv.hidden && !!conv.room
        repeat: true
        triggeredOnStart: true
        onTriggered: conv.vnRefresh()
    }
    Item {
        id: vnLive
        property string text: ""
        width: 0; height: 0
        Accessible.role: Accessible.StaticText
        Accessible.name: vnLive.text
    }
    // Gate hook (TINHAT_GUI_VOICENOTE="<roomId>,<secs>", unset in every real launch): in the primary view, once that
    // room is shown, record <secs> s from the selected input, SEND it as a voice note, log the event id, close the app.
    readonly property var _vnGate: {
        var g = String(voiceCtl.autoGate || "")
        var i = g.lastIndexOf(",")
        if (!conv.primary || i <= 0) return { on: false }
        return { on: true, room: g.substring(0, i), secs: Number(g.substring(i + 1)) || 5 }
    }
    property int _vnGateStep: 0     // 0 = waiting for the room, 1 = recording, 2 = sending, 3 = done
    property double _vnGateT0: 0
    function _vnGateEvent(ev) {
        if (ev.kind === "sent") {
            console.log("[voicenote-gate] SENT " + ev.eventId + " room=" + conv._vnGate.room)
            conv._vnGateStep = 3
            vnGateQuit.start()
        } else if (ev.kind === "toast" || ev.kind === "error") {
            console.log("[voicenote-gate] FAILED: " + ev.text)
            conv._vnGateStep = 3
            vnGateQuit.start()
        }
    }
    Timer {
        interval: 500
        repeat: true
        running: conv._vnGate.on && conv._vnGateStep < 3
        onTriggered: {
            if (!conv.room || conv.room.roomId !== conv._vnGate.room) {
                if (conv._vnGateT0 === 0) conv._vnGateT0 = Date.now()
                if (Date.now() - conv._vnGateT0 > 180000) { console.log("[voicenote-gate] FAILED: the room never opened"); conv._vnGateStep = 3; vnGateQuit.start() }
                return
            }
            if (conv._vnGateStep === 0 && conv.vs.state === "idle" && conv.mCanSendMessage) {
                console.log("[voicenote-gate] recording " + conv._vnGate.secs + " s in " + conv._vnGate.room)
                conv._vnGateStep = 1
                conv._vnGateT0 = Date.now()
                conv.vnStart()
            } else if (conv._vnGateStep === 1 && conv.vs.state === "recording" && Number(conv.vs.elapsedMs) >= conv._vnGate.secs * 1000) {
                console.log("[voicenote-gate] sending (" + conv.vs.elapsedMs + " ms captured)")
                conv._vnGateStep = 2
                conv.vnSend()
            } else if (Date.now() - conv._vnGateT0 > (conv._vnGate.secs + 90) * 1000) {
                console.log("[voicenote-gate] FAILED: timed out in state " + conv.vs.state)
                conv._vnGateStep = 3
                vnGateQuit.start()
            }
        }
    }
    Timer { id: vnGateQuit; interval: 3000; onTriggered: if (conv.app && conv.app.quitTinHat) conv.app.quitTinHat() }
    property var mTyping: []
    property string _typingRaw: ""
    property var mMembers: []
    // 10.4 (space tags): mxid -> {name, color} for members who hold a CUSTOM role in the space
    // (never Admin / Moderator / Everyone); ChatBubble colours the sender name with it and shows
    // the tag. Rebuilt with mMembers.
    property var mRoleTags: ({})
    property string _membersRaw: ""
    property var mPinned: []
    property string _pinnedRaw: ""
    readonly property int pinnedCount: mPinned.length

    // ---- compose targets (reply / edit) ----
    property string replyToId: ""
    property string replyToBody: ""
    property string editToId: ""
    property string editToBody: ""
    readonly property bool composing: replyToId.length > 0 || editToId.length > 0
    // L1 A09.1: the unsent draft {text, marks} set aside while an edit uses the box (draftStep below)
    property var _draftStash: null
    // L1: the refused edits/deletes (room.opFailedJson) and GIFs (gif.sendFailedJson) lists last read, and the newest
    // seq handled from each (a list holds the last 8: two failures between polls are both handled)
    property string _opFailRaw: ""
    property string _gifFailRaw: ""
    property real _opFailSeq: 0
    property real _gifFailSeq: 0

    // ---- 9.3: per-room memory (draft, compose target, scroll place) --------------------------
    // Lives on the host (`app.chatMemory`) so it survives the view being recreated; a bubble
    // without a host keeps its own.
    property var _localMemory: ({})
    readonly property var memory: (app && app.chatMemory) ? app.chatMemory : _localMemory
    property string _roomIdSeen: ""
    // The unread divider: my read receipt at the moment the room came on screen, frozen for
    // as long as it stays there (our own later receipts must not move the line under the
    // reader). "" = none. `unreadDividerId` = the first row after it that isn't mine.
    property string unreadMarker: ""
    property bool _markerFrozen: false
    property string unreadDividerId: ""
    property real _dividerTs: 0   // 12.1.17 round 2: the NEW row's time (dividerAfterHide)
    property real _frozenTailTs: 0   // 12.1.17 round 2: the freeze-time tail's time (dividerAfterHide's bound)
    property int _unreadHint: 0
    // 10.1 (TL-01): the newest row at freeze time. Nothing newer than it can ever become the NEW
    // line — the marker used to latch onto the first message that arrived while you were watching.
    property string _frozenTailId: ""
    property bool _dividerSettled: false
    // A35.1: the NEW line belongs above everything loaded (more unread than loaded rows, older history exists): it
    // waits for older pages instead of landing on the oldest loaded row
    property bool _newWaiting: false
    // P2 a: the NEW line has been on screen (or jumped to) since the room opened: the "Jump to NEW" pill goes
    property bool _newSeen: false
    // P2 a: older pages the pill may still load looking for the NEW line (0 = not looking)
    property int _newHunt: 0
    // A05.1 / A35.2: a reply quote / pin / notification jump to a message older than what is loaded pages back for it
    // (at most 12 pages of 50 — the web looks 6 pages of 100 back); "" = not looking
    property string _jumpHunt: ""
    property int _jumpPages: 0
    // a page one of the hunts asked for is on its way: the next timeline poll that finds it landed takes the next step
    // (review: the 120 ms poll can miss loadingOlder's whole true→false flip, so no edge of it is waited for)
    property bool _huntAsked: false
    property string _huntFirstId: ""   // the oldest row when that page was asked for
    // 10.1 (TL-06): the controller's status line ("Couldn't reach the server…"); "" = fine.
    property string mStatus: ""
    // "N new messages" on the jump chip while the reader is scrolled up.
    property int newBelow: 0
    // A row to flash (jump-to-reply / pinned jump).
    property string flashId: ""
    Timer { id: flashTimer; interval: 1600; onTriggered: conv.flashId = "" }

    function _sameDay(a, b) {
        var da = new Date(a), db = new Date(b)
        return da.getFullYear() === db.getFullYear() && da.getMonth() === db.getMonth() && da.getDate() === db.getDate()
    }
    function _dayLabel(ts) {
        var d = new Date(ts), now = new Date()
        if (_sameDay(ts, now.getTime())) return qsTr("Today")
        var y = new Date(now.getTime() - 86400000)
        if (_sameDay(ts, y.getTime())) return qsTr("Yesterday")
        return Qt.formatDate(d, conv.dayNeedsYear(ts, now.getTime()) ? "ddd, MMM d, yyyy" : "ddd, MMM d")   // A05.2
    }

    // Keyed-revision timeline model. Reassigning a JS-array model resets the ListView — EVERY
    // visible ChatBubble is destroyed/recreated per incoming message and a playing inline
    // embed collapses to its poster. So the ListView is driven by this ListModel with two flat
    // roles only ({eventId, rev}; payloads stay in conv._msgById as plain JS objects), and each
    // poll is DIFFED into it.
    ListModel { id: msgModel }

    function _msgKey(m, i) {
        return (m.id !== undefined && m.id !== null && String(m.id).length > 0)
            ? String(m.id) : ("noid:" + i)
    }

    function _rebuildTimeline(arr) {
        console.log("[timeline] FULL REBUILD, " + msgModel.count + " -> " + arr.length + " rows")
        msgModel.clear()
        conv._msgById = ({})
        var byId = conv._msgById
        for (var i = 0; i < arr.length; i++) {
            var key = conv._msgKey(arr[i], i)
            byId[key] = ({ payload: arr[i], rawJson: JSON.stringify(arr[i]) })
            msgModel.append({ eventId: key, rev: 0 })
        }
    }

    function _resetTimeline() {
        msgModel.clear()
        conv._msgById = ({})
        conv._needFull = true; conv._deltaQ = []
        conv.mMessages = []
        conv._soundTail = ""; conv._soundTailTs = 0
        conv._pinnedRaw = ""; conv.mPinned = []
        conv._typingRaw = ""; conv.mTyping = []
        msgView.olderAnchor = -1
        msgView.topIndex = 0
        msgView.stickBottom = true
        msgView._autoFills = 0
        msgView._armSettle()
        openWatch.restart()
        conv.replyToId = ""; conv.replyToBody = ""; conv.editToId = ""; conv.editToBody = ""
        conv.unreadMarker = ""; conv._markerFrozen = false; conv.unreadDividerId = ""
        conv._frozenTailId = ""; conv._dividerSettled = false
        conv._newWaiting = false; conv._newSeen = false; conv._newHunt = 0
        conv._jumpHunt = ""; conv._jumpPages = 0; conv._huntAsked = false
        conv.newBelow = 0
        conv.flashId = ""
        conv.staged = []
    }

    // 9.3: the room under this view changed (Legacy re-targets the shared controller; a bubble
    // gets its own). Remember where the old room was, start the new one clean, restore what
    // we remembered for it. The mirror below calls this the moment `room.roomId` differs.
    function _switchRoom(rid) {
        var old = conv._roomIdSeen
        if (old.length > 0) conv._remember(old)
        conv._roomIdSeen = rid
        conv._resetTimeline()
        conv._draftStash = null   // L1: the old room's set-aside draft went into its memory (_remember: draftToKeep)
        conv._opFailRaw = conv.room ? (conv.room.opFailedJson || "") : ""
        conv._gifFailRaw = conv.gif ? (conv.gif.sendFailedJson || "") : ""
        conv._opFailSeq = conv._newestSeq(conv._opFailRaw)
        conv._gifFailSeq = conv._newestSeq(conv._gifFailRaw)
        composer.text = ""
        composer._mentions = []
        var mem = conv.memory[rid]
        if (mem) {
            if (mem.draft) { composer.text = mem.draft; console.log("[chat] draft restored for " + rid) }
            if (mem.replyToId) { conv.replyToId = mem.replyToId; conv.replyToBody = mem.replyToBody || ""; conv.replyToName = mem.replyToName || "" }
            if (mem.staged && mem.staged.length > 0) conv.staged = mem.staged
            composer.cursorPosition = composer.text.length
        }
        // The composer takes focus when a room opens (Discord: you can just start typing).
        if (conv.primary) Qt.callLater(function() { if (conv.visible) composer.forceActiveFocus() })
        // Unread hint from the host's room list (the receipt clears the count the moment we
        // mark read, so it is read once, here).
        conv._unreadHint = 0
        if (conv.app && conv.app.mRooms) {
            var rooms = conv.app.mRooms
            for (var i = 0; i < rooms.length; i++) if (rooms[i].id === rid) { conv._unreadHint = conv.newLineHint(conv.threadRoot, rooms[i].unread || 0); break }
        }
    }
    function _remember(rid) {
        if (!rid || rid.length === 0) return
        var atBottom = msgView.stickBottom || msgView.calcNearBottom()
        var topId = ""
        if (!atBottom) {
            var idx = msgView._rowAtTop()   // 10.5.2 review: _topIndexProbe() always answered -1 here
            if (idx >= 0 && idx < msgModel.count) topId = msgModel.get(idx).eventId
        }
        conv.memory[rid] = ({
            draft: conv.draftToKeep(conv._draftState()),   // L1: never an edit's text, the draft it set aside
            replyToId: conv.replyToId, replyToBody: conv.replyToBody, replyToName: conv.replyToName,
            staged: conv.staged,   // 10.1 (TH-CONV-10): thumbnails survive a room switch like the draft does
            atBottom: atBottom, topId: topId
        })
        if (conv.app && conv.app.persistChatMemory) conv.app.persistChatMemory()   // 10.1 (TH-CONV-22)
    }
    // Different controller object => a fresh view of whatever room it holds.
    onRoomChanged: {
        conv._pushImageBox()   // ui-audit ws09: the new room's pictures are fetched for this view's box
        if (msgModel && msgView && conv.room) conv._switchRoom(conv.room.roomId)
        conv.vnRefresh()   // voice notes: another RoomController (or none) — the voice controller follows at once
    }

    // Diff one parsed poll into msgModel. An unchanged event keeps its payload INSTANCE so its
    // delegate re-evaluates nothing; only an event whose own JSON changed gets a new payload +
    // a rev bump.
    function _syncTimeline(arr) {
        var byId = conv._msgById
        var hadAnchor = msgView.olderAnchor >= 0
        var c0 = msgModel.count
        var present = ({})
        var i
        for (i = 0; i < arr.length; i++) present[conv._msgKey(arr[i], i)] = true
        for (var r = msgModel.count - 1; r >= 0; r--) {
            var rid = msgModel.get(r).eventId
            if (present[rid] !== true) { msgModel.remove(r); delete byId[rid] }
        }
        var row = 0
        var appended = 0
        for (i = 0; i < arr.length; i++) {
            var key = conv._msgKey(arr[i], i)
            var raw = JSON.stringify(arr[i])
            if (row < msgModel.count && msgModel.get(row).eventId === key) {
                if (byId[key] === undefined || byId[key].rawJson !== raw) {
                    byId[key] = ({ payload: arr[i], rawJson: raw })
                    msgModel.setProperty(row, "rev", msgModel.get(row).rev + 1)
                }
            } else if (byId[key] !== undefined) {
                // Key survived the removal pass but isn't at the walk position: the timeline
                // REORDERED (a local echo swapped for its server row lands here). Rebuild rather
                // than risk duplicate rows from an in-place merge.
                conv._rebuildTimeline(arr)
                if (hadAnchor) msgView.olderAnchor = -1
                return
            } else {
                byId[key] = ({ payload: arr[i], rawJson: raw })
                msgModel.insert(row, { eventId: key, rev: 0 })
                if (row === msgModel.count - 1 && arr[i].sender !== conv.myId && !(arr[i].echo === true)) appended++
            }
            row++
        }
        if (hadAnchor && msgModel.count !== c0) msgView.olderAnchor = -1
        // 9.3: count what arrived below a reader who has scrolled up.
        if (appended > 0 && !msgView.stickBottom && !msgView.settling) conv.newBelow += appended
    }

    // ws01: queue every delta in order (the tick applies them). Cheap: only the small delta string is read. A view
    // that isn't ticking (hidden) stops queueing after 64 and re-reads once when it is shown.
    Connections {
        target: conv.room
        ignoreUnknownSignals: true
        function onMessagesDeltaChanged() {
            if (conv._needFull) return   // the next tick reads the whole timeline anyway
            if (conv._deltaQ.length >= 64) { conv._deltaQ = []; conv._needFull = true; return }
            conv._deltaQ.push(String(conv.room.messagesDelta || ""))
        }
    }
    function _latestRev() {
        try { var d = JSON.parse(String(conv.room.messagesDelta || "")); return typeof d.rev === "number" ? d.rev : -1 } catch (e) { return -1 }
    }

    // BEGIN timeline-delta pure
    // tools/timeline-delta-test.mjs runs this block on testvectors/timeline-delta/vectors.json; the Rust side that writes
    // the deltas (src/timeline_delta.rs) is tested on the same file.
    // The parsed deltas of one tick, or null when they don't chain from `rev` (a full delta, a gap, a bad string).
    function timelineDeltaChain(texts, rev) {
        var out = []
        for (var i = 0; i < texts.length; i++) {
            var d = null
            try { d = JSON.parse(texts[i]) } catch (e) { d = null }
            if (!d || d.full === true || d.base !== rev || typeof d.rev !== "number") return null
            out.push(d); rev = d.rev
        }
        return out
    }
    // One delta onto `arr` (the rows the model holds, in its order). `keep(row)` = shown (the ignore filter). `m` does the
    // model side: m.rows(next) is called BEFORE each model change with the rows the model will then hold (the delegates
    // read their neighbours from it), then m.remove(i) (highest index first), m.insert(0, rows), m.append(rows),
    // m.changed(i, row). Returns { rows, appended (the rows added at the end) }.
    function applyTimelineDelta(arr, d, keep, m) {
        var i
        var rm = d.remove || []
        if (rm.length > 0) {
            var gone = ({}), at = [], kept = []
            for (i = 0; i < rm.length; i++) gone[rm[i]] = true
            for (i = 0; i < arr.length; i++) { if (gone[String(arr[i].id)] === true) at.push(i); else kept.push(arr[i]) }
            if (at.length > 0) {
                m.rows(kept)
                for (i = at.length - 1; i >= 0; i--) m.remove(at[i], arr[at[i]])
                arr = kept
            }
        }
        var pre = []
        for (i = 0; i < (d.prepend || []).length; i++) if (keep(d.prepend[i])) pre.push(d.prepend[i])
        if (pre.length > 0) { arr = pre.concat(arr); m.rows(arr); m.insert(0, pre) }
        var added = []
        for (i = 0; i < (d.append || []).length; i++) if (keep(d.append[i])) added.push(d.append[i])
        if (added.length > 0) { arr = arr.concat(added); m.rows(arr); m.append(added) }
        var set = d.set || []
        if (set.length > 0) {
            var by = ({})
            for (i = 0; i < set.length; i++) by[String(set[i].id)] = set[i]
            var left = set.length, hit = []
            arr = arr.slice()
            for (i = arr.length - 1; i >= 0 && left > 0; i--) {
                var nr = by[String(arr[i].id)]
                if (nr === undefined) continue
                left--
                if (!keep(nr)) continue
                arr[i] = nr
                hit.push(i)
            }
            if (hit.length > 0) { m.rows(arr); for (i = 0; i < hit.length; i++) m.changed(hit[i], arr[hit[i]]) }
        }
        return { rows: arr, appended: added }
    }
    // END timeline-delta pure

    // ws01: apply the queued deltas to mMessages + msgModel. Rows already in the model are never re-parsed or
    // re-serialised: an older page is ONE insert at index 0 (one rowsInserted, one countChanged, in the page's order),
    // new lines one append, a changed row (edit, reaction, receipt, redaction) bumps that row's rev only.
    // false = can't (a full delta, a broken chain, a model out of step): the caller re-reads messagesJson whole.
    function _applyDeltas() {
        var ds = conv.timelineDeltaChain(conv._deltaQ, conv._msgRev)
        conv._deltaQ = []
        if (ds === null || conv.mMessages.length !== msgModel.count) return false
        var byId = conv._msgById
        var hadAnchor = msgView.olderAnchor >= 0
        var c0 = msgModel.count
        var appended = 0
        var ign = []
        try { ign = conv._ignoredRaw.length > 0 ? JSON.parse(conv._ignoredRaw) : [] } catch (e) { ign = [] }
        function keep(r) { return !!r && (!ign.length || ign.indexOf(String(r.sender)) < 0) }
        function items(rows) {
            var out = []
            for (var j = 0; j < rows.length; j++) {
                byId[String(rows[j].id)] = ({ payload: rows[j], rawJson: JSON.stringify(rows[j]) })
                out.push({ eventId: String(rows[j].id), rev: 0 })
            }
            return out
        }
        var m = {
            rows: function (next) { conv.mMessages = next },
            remove: function (i, row) { delete byId[String(row.id)]; msgModel.remove(i) },
            insert: function (i, rows) { msgModel.insert(i, items(rows)) },
            append: function (rows) { msgModel.append(items(rows)) },
            changed: function (i, row) {
                byId[String(row.id)] = ({ payload: row, rawJson: JSON.stringify(row) })
                msgModel.setProperty(i, "rev", msgModel.get(i).rev + 1)
            }
        }
        var arr = conv.mMessages
        for (var k = 0; k < ds.length; k++) {
            var res = conv.applyTimelineDelta(arr, ds[k], keep, m)
            arr = res.rows
            for (var a = 0; a < res.appended.length; a++) if (res.appended[a].sender !== conv.myId && !(res.appended[a].echo === true)) appended++
            conv._msgRev = ds[k].rev
        }
        if (hadAnchor && msgModel.count !== c0) msgView.olderAnchor = -1
        if (appended > 0 && !msgView.stickBottom && !msgView.settling) conv.newBelow += appended
        return true
    }

    // BEGIN catching-up pure
    // tools/catching-up-test.mjs runs this block on testvectors/catching-up/vectors.json; the web's
    // src/features/chat/lib/catchup.ts is the same rules on a byte copy of the vectors.
    // A35.1: where the NEW line search starts when the read marker isn't among the loaded rows: `hint` (the room's
    // unread count) rows from the end. "more" = there are more unread than loaded rows and older history exists:
    // load older first (the line used to land on the oldest loaded row). null = no NEW line.
    // 12.1.16 fix 1-7: the unread count the NEW line may use: the room's on the main timeline, none in a thread's view
    // (the room's count doesn't describe a thread, so a thread shows no NEW line).
    function newLineHint(threadRoot, roomUnread) {
        return threadRoot.length > 0 ? 0 : Math.max(0, roomUnread)
    }
    function newLineStart(len, hint, canBack) {
        if (hint <= 0) return null
        if (hint >= len && canBack) return "more"
        return Math.max(-1, len - 1 - hint)
    }
    // P2 a: the "Jump to NEW" pill shows while there is a NEW line (or one waiting for older history) that hasn't
    // been on screen since the room opened.
    function newPillShown(hasLine, waiting, seen) {
        return (hasLine || waiting) && !seen
    }
    // A05.2: a day separator names the year when the day isn't in this year ("Tue, Jun 15, 2025").
    function dayNeedsYear(ts, nowTs) {
        return new Date(ts).getFullYear() !== new Date(nowTs).getFullYear()
    }
    // 12.1.17 round 2 (memories-hide-chat review #6 + its review): the row carrying NEW left the chat (its photo went into
    // Memories): NEW moves to the first row strictly later than it (a row at the same time may be older: NEW never moves
    // back) that is someone else's and no echo, never past the freeze-time tail (its row, else its time tailTs; 0 = no
    // limit); none left = "" (NEW goes). A divider still among the rows (or none) stays.
    function dividerAfterHide(rows, divider, dividerTs, me, tail, tailTs) {
        if (!divider) return divider
        for (var k = 0; k < rows.length; k++) if (rows[k].id === divider) return divider
        var end = rows.length
        if (tail) for (var t = rows.length - 1; t >= 0; t--) if (rows[t].id === tail) { end = t + 1; break }
        for (var i = 0; i < end; i++) {
            var r = rows[i]
            if (r.id !== divider && Number(r.ts) > dividerTs && (tailTs <= 0 || Number(r.ts) <= tailTs) && r.sender !== me && r.echo !== true) return r.id
        }
        return ""
    }
    // END catching-up pure

    // 9.3: where the NEW line goes — computed once the marker is frozen; stable afterwards.
    function _recomputeDivider() {
        // 12.1.17 round 2 (review #6): the row carrying NEW may have left the chat (its photo went into Memories)
        if (conv.unreadDividerId.length > 0) {
            var nx = conv.dividerAfterHide(conv.mMessages, conv.unreadDividerId, conv._dividerTs, conv.myId, conv._frozenTailId, conv._frozenTailTs)
            if (nx !== conv.unreadDividerId) { conv.unreadDividerId = nx; if (nx.length === 0) conv._dividerSettled = true }
            return
        }
        if (conv._dividerSettled) return
        var arr = conv.mMessages
        if (arr.length === 0) return
        // 10.1 (TL-01): only rows up to the freeze-time tail are candidates — and the unread count is measured from
        // there too (review: messages arriving meanwhile must not count as the older unread ones)
        var end = arr.length
        if (conv._frozenTailId.length > 0)
            for (var t = arr.length - 1; t >= 0; t--) if (arr[t].id === conv._frozenTailId) { end = t + 1; break }
        var start = -1
        var s0 = null
        if (conv.unreadMarker.length > 0) {
            for (var i = 0; i < arr.length; i++) if (arr[i].id === conv.unreadMarker) { start = i; break }
            // The marker is older than the loaded window (or on a hidden event type). 10.1 (TL-12): trust the room
            // list's count instead of calling the whole window new — the divider lands that many rows from the end.
            if (start < 0) s0 = conv.newLineStart(end, conv._unreadHint, conv.mHasMore)
            if (start < 0 && s0 === null) return
        } else {
            // no read marker at all: the same rule (A35.1 review: it used to call the whole loaded window new)
            s0 = conv.newLineStart(end, conv._unreadHint, conv.mHasMore)
            if (s0 === null) return
        }
        if (s0 === "more") { conv._newWaiting = true; return }   // A35.1
        if (s0 !== null) start = s0
        for (var j = start + 1; j < end; j++) {
            if (arr[j].sender !== conv.myId && arr[j].echo !== true) { conv.unreadDividerId = arr[j].id; conv._dividerTs = Number(arr[j].ts) || 0; conv._newWaiting = false; return }
        }
        conv._newWaiting = false
        // The frozen window has been scanned with no candidate: it stays that way for this open.
        if (conv._frozenTailId.length > 0) conv._dividerSettled = true
    }

    // 12.1.8 (docs/KEYS-IN-WINDOWS.md): a floating chat window is the main window's transient child, so its paging keys
    // only while that window has the keyboard (else they collide with the main timeline's and neither pages).
    readonly property bool _keysHere: conv.visible && conv.Window.activeFocusItem !== null
    // 10.1 (TL-21): PgUp/PgDn/Home/End page the timeline whenever no text field has focus (they
    // used to work only while the composer was focused — click a bubble and they died).
    readonly property bool _noTextFocus: !(conv.Window.activeFocusItem && ("cursorPosition" in conv.Window.activeFocusItem))
    Shortcut { sequence: "PgUp"; enabled: conv._keysHere && !conv.hidden && conv._noTextFocus; onActivated: msgView.pageBy(-1) }
    Shortcut { sequence: "PgDown"; enabled: conv._keysHere && !conv.hidden && conv._noTextFocus; onActivated: msgView.pageBy(1) }
    Shortcut { sequence: "End"; enabled: conv._keysHere && !conv.hidden && conv._noTextFocus; onActivated: msgView.jumpToLatest() }
    Shortcut { sequence: "Home"; enabled: conv._keysHere && !conv.hidden && conv._noTextFocus; onActivated: { msgView.positionViewAtBeginning(); msgView._maybeLoadOlder() } }
    // 10.1 (TL-17): the shared controller re-targets in place — react to the room id at once
    // instead of on the next 120 ms tick (the header switched, the old messages lingered).
    Connections {
        target: conv.room
        function onRoomIdChanged() { if (conv.room && msgModel && msgView && conv.room.roomId !== conv._roomIdSeen) conv._switchRoom(conv.room.roomId); conv.vnRefresh(); if (conv.room && conv.room.roomId) conv.room.inMyMemories(conv.room.roomId, "") }   // Memories photos: warm my list for the menu
    }
    Timer {
        // 11.0 (GPU.md §2.8, R14): 120 ms while the window is focused, 1 s otherwise (lowgpu interval_for)
        interval: Motion.focused ? 120 : 1000
        // Gated on effective visibility: a bubble minimized to its chat-head keeps this view
        // alive but hidden, and polling/parsing the whole timeline 8x/s for invisible pixels is
        // pure waste while gaming. 10.1 (TH-CONV-17): a call that fills the app hides the
        // conversation too — no parsing behind a 4K60 share. (TH-CONV-09): the first tick runs
        // at once, so the cached timeline paints before the "No messages" card can flash.
        running: conv.visible && !conv.hidden
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            if (!conv.room) return
            var rid = conv.room.roomId
            if (rid !== conv._roomIdSeen) conv._switchRoom(rid)
            conv.mRoomName = conv.room.roomName
            conv.mBusy = conv.room.busy
            conv.mStatus = conv.room.status || ""   // 10.1 (TL-06): a failed load says so
            if ((conv.room.opFailedJson || "") !== conv._opFailRaw) { conv._opFailRaw = conv.room.opFailedJson || ""; conv._opFailSeq = conv._eachNew(conv._opFailRaw, conv._opFailSeq, conv._opFailed) }
            if (conv.gif && (conv.gif.sendFailedJson || "") !== conv._gifFailRaw) { conv._gifFailRaw = conv.gif.sendFailedJson || ""; conv._gifFailSeq = conv._eachNew(conv._gifFailRaw, conv._gifFailSeq, conv._gifFailed) }
            conv.mLoadingOlder = conv.room.loadingOlder
            conv.mHasMore = conv.room.hasMore
            conv.mCanPin = conv.room.canPin === true
            conv.mCanSendMessage = conv.room.canSendMessage === true
            if (conv.room.typingJson !== conv._typingRaw) {
                conv._typingRaw = conv.room.typingJson
                conv.mTyping = conv._typingRaw.length > 0 ? JSON.parse(conv._typingRaw) : []
            }
            if (conv.room.membersJson !== conv._membersRaw) {
                conv._membersRaw = conv.room.membersJson
                conv.mMembers = conv._membersRaw.length > 0 ? JSON.parse(conv._membersRaw) : []
                var tags = {}
                for (var ti = 0; ti < conv.mMembers.length; ti++) {
                    var tm = conv.mMembers[ti]
                    if (tm && tm.tagName && String(tm.tagName).length > 0)
                        tags[tm.mxid] = { name: String(tm.tagName), color: String(tm.tagColor || "") }
                }
                conv.mRoleTags = tags
            }
            if (conv.room.pinnedJson !== conv._pinnedRaw) {
                conv._pinnedRaw = conv.room.pinnedJson
                // QA W1: a deleted pin is not counted or listed here (pins.rs shown_pins); the Pinned widget still shows it
                try { conv.mPinned = conv._pinnedRaw.length > 0 ? JSON.parse(conv._pinnedRaw).filter(function (r) { return r.deleted !== true }) : [] } catch (e) { conv.mPinned = [] }
            }
            if (conv._needFull || conv._deltaQ.length > 0) {
                // ws01: the queued deltas when they chain; else the whole timeline, as before
                var viaDelta = !conv._needFull && conv._applyDeltas()
                var parsed = conv.mMessages
                if (!viaDelta) {
                    conv._needFull = false; conv._deltaQ = []
                    conv._msgRev = conv._latestRev()
                    var raw = String(conv.room.messagesJson || "")
                    // 10.5.2 (timeline): a string that doesn't parse keeps the rows on screen.
                    parsed = null
                    try { parsed = raw.length > 0 ? JSON.parse(raw) : [] } catch (e) { parsed = null }
                    if (!Array.isArray(parsed)) {
                        console.warn("[timeline] unreadable timeline JSON (" + raw.length + " bytes) — kept what is on screen")
                        parsed = conv.mMessages
                    } else parsed = conv._dropIgnored(parsed)
                    conv.mMessages = parsed
                }
                var tu = false
                for (var ti = 0; ti < parsed.length && !tu; ti++) if (parsed[ti].thread && parsed[ti].thread.unread > 0) tu = true
                conv.mThreadsUnread = tu
                // 10.0 receive sound: a NEW newest row from someone else, in the primary view, and
                // not a history load. The first parse after a room open only seeds the tail.
                if (conv.mMessages.length > 0) {
                    var tail = conv.mMessages[conv.mMessages.length - 1]
                    var tailId = tail.id !== undefined ? String(tail.id) : ""
                    var tailTs = Number(tail.ts) || 0
                    // 10.3: a NEWER row only (the tail sliding back after a deletion used to chime), and
                    // the reading view chimes — a bubble too while the main view is hidden by a call.
                    // 10.6 (REACH A5.6, audit 15b): only while the window is ACTIVE, as on web — in the
                    // background the notifier's own "notify" sound covers it (two chimes used to play).
                    if (conv._soundTail.length > 0 && tailId !== conv._soundTail && conv.reader && tailTs > conv._soundTailTs
                        && tail.sender !== conv.myId && tail.echo !== true && tail.quiet !== true && msgView.olderAnchor < 0
                        && conv.Window.active
                        && conv.app && conv.app.playUiSound) conv.app.playUiSound("receive")
                    conv._soundTail = tailId; conv._soundTailTs = tailTs
                }
                if (!viaDelta) {
                    if (msgModel.count === 0) conv._rebuildTimeline(conv.mMessages)
                    else conv._syncTimeline(conv.mMessages)
                }
                if (conv._markerFrozen) conv._recomputeDivider()
            }
            // The marker is final once the first live load has landed (Rust publishes it before
            // that load). Freeze it then, and restore the remembered scroll place.
            if (!conv._markerFrozen && !conv.mBusy && rid.length > 0) {
                conv._markerFrozen = true
                conv.unreadMarker = conv.room.readMarkerId || ""
                conv._frozenTailId = conv.mMessages.length > 0 ? String(conv.mMessages[conv.mMessages.length - 1].id) : ""
                conv._frozenTailTs = conv.mMessages.length > 0 ? (Number(conv.mMessages[conv.mMessages.length - 1].ts) || 0) : 0
                conv._recomputeDivider()
                var mem = conv.memory[rid]
                if (mem && mem.atBottom === false && mem.topId) Qt.callLater(function() { conv._restoreScroll(mem.topId) })
            }
            // A35.1 (review): a waiting line is placed once messages AND hasMore are synced (the last page can only
            // end the history, with no new rows)
            if (conv._newWaiting && conv._markerFrozen) conv._recomputeDivider()
            // A05.1 + P2 a: a hunt's page has landed — the oldest row changed, the history ended, or the page failed
            // (loadingOlder alone isn't proof: the live loop clears it too)
            if (conv._huntAsked && !conv.room.loadingOlder
                    && ((msgModel.count > 0 && msgModel.get(0).eventId !== conv._huntFirstId) || !conv.mHasMore || conv.mStatus.length > 0)) {
                conv._huntAsked = false; conv._huntStep()
            }
            msgView._fillIfShort()   // 10.5.2
            // 12.1.17 round 2: the hidden tail, read after this pass applied its rows (review r2 #2)
            if (conv._readTailPending && conv._markerFrozen && !msgView.settling) {
                conv._readTailPending = false
                if (conv.reader && conv.attending && msgView.stickBottom) conv.room.markRead()
            }
        }
    }
    // 10.5.2 (timeline): field evidence — a conversation that is still empty 6 s after it was opened
    // while there is (or may be) something to show says so in the log, with what the controller was
    // doing, instead of being a silent blank.
    Timer {
        id: openWatch
        interval: 6000
        onTriggered: {
            if (!conv.room || msgModel.count > 0) return
            var st = String(conv.room.status || "")
            if (!(conv.room.busy || conv.room.hasMore || st.length > 0)) return   // a genuinely empty room
            console.warn("[chat] " + conv._roomIdSeen + " still empty 6 s after opening (busy=" + conv.room.busy
                         + " hasMore=" + conv.room.hasMore + " loadingOlder=" + conv.room.loadingOlder
                         + " autoFills=" + msgView._autoFills + " status=\"" + st + "\" visible=" + conv.visible
                         + " hidden=" + conv.hidden + ")")
        }
    }
    function _restoreScroll(topId) {
        for (var i = 0; i < msgModel.count; i++) {
            if (msgModel.get(i).eventId === topId) {
                msgView.settling = false; settleTimer.stop()
                msgView.stickBottom = false
                // 10.5.2 review: keep onCountChanged's prepend re-anchor (topIndex >= 0) off, as it has
                // always been in practice — see _rowAtTop()
                msgView.topIndex = -1
                msgView.positionViewAtIndex(i, ListView.Beginning)
                return
            }
        }
        console.log("[chat] the remembered place " + topId + " is not loaded any more — opening at the latest")
    }
    // threads: a jump to a reply in a thread opens the thread centred on it (the host routes it)
    signal threadJumpRequested(string root, string eventId)
    // P2 a: "Jump to NEW" — centre the NEW line (its first message flashes, as a reply jump does); when it waits for older history (A35.1), load
    // older pages until it lands (at most 12 pages of 50), then jump.
    function jumpToNew() {
        if (conv.unreadDividerId.length > 0) {
            for (var i = 0; i < msgModel.count; i++) {
                if (msgModel.get(i).eventId === conv.unreadDividerId) {
                    conv._newHunt = 0
                    wheelAnim.stop()
                    msgView.settling = false; settleTimer.stop()
                    msgView.stickBottom = false
                    msgView.positionViewAtIndex(i, ListView.Center)
                    conv.flashId = conv.unreadDividerId
                    flashTimer.restart()
                    conv._newSeen = true
                    return
                }
            }
        }
        if (conv._newWaiting && conv.mHasMore && conv.room) {
            if (conv._newHunt <= 0) conv._newHunt = 12
            if (!conv.room.loadingOlder) msgView._huntOlder()
            else { conv._huntAsked = true; conv._huntFirstId = msgModel.count > 0 ? msgModel.get(0).eventId : "" }   // the page already on its way counts as this step
            return
        }
        conv._newHunt = 0
        conv._newSeen = true   // nothing to find (the history ended): the pill goes
    }
    // A05.1 + P2 a: a page a hunt asked for has landed (the poll saw it): the message jump looks again; "Jump to NEW"
    // places the line if it can now (a page may change only hasMore), jumps, or asks for one more page
    function _huntStep() {
        if (conv._jumpHunt.length > 0) conv._jumpTo(conv._jumpHunt)
        if (conv._newHunt > 0) {
            if (conv._markerFrozen) conv._recomputeDivider()
            if (conv.unreadDividerId.length > 0) { conv.jumpToNew(); return }
            conv._newHunt--
            if (conv._newHunt > 0 && conv._newWaiting && conv.mHasMore && conv.room) msgView._huntOlder()
            else { conv._newHunt = 0; conv._newHuntDone() }
        }
    }
    // P2 a: the pill's pages ran out without the line: the history ended (nothing to find: the pill goes), or it is
    // further back than 12 pages — the pill stays for another try
    function _newHuntDone() {
        if (!conv.mHasMore || !conv._newWaiting) conv._newSeen = true
        else conv._toast("The NEW line is further back — scroll up to find it", "short")
    }
    // 12.1.17: a photo the chat hides lives in Memories: its viewer opens there (no hunt through older pages)
    function _jumpToMemories(eventId) {
        if (!(conv.room && conv.room.hiddenInChat && conv.room.hiddenInChat(String(conv.room.roomId || ""), eventId)
              && conv.app && typeof conv.app.openMemoryPhoto === "function")) return false
        conv._jumpHunt = ""; conv._jumpPages = 0
        conv.app.openMemoryPhoto(String(conv.room.roomId || ""), eventId, conv._shownName)
        return true
    }
    function _jumpTo(eventId) {
        for (var i = 0; i < msgModel.count; i++) {
            if (msgModel.get(i).eventId === eventId) {
                conv._jumpHunt = ""; conv._jumpPages = 0
                msgView.settling = false; settleTimer.stop()
                msgView.stickBottom = false
                msgView.positionViewAtIndex(i, ListView.Center)
                conv.flashId = eventId
                flashTimer.restart()
                return
            }
        }
        if (conv._jumpToMemories(eventId)) return   // 12.1.17: a photo the chat hides opens in Memories
        // threads (review #16): a message in a thread never shows in the main timeline — open its thread instead
        if (conv.threadRoot.length === 0 && conv.room && conv.room.threadOfEvent) {
            var t = String(conv.room.threadOfEvent(eventId) || "")
            if (t.length > 0) { conv.threadJumpRequested(t, eventId); return }
        }
        // A05.1 / A35.2: not loaded — look further back, as the web does, before giving up
        if (conv._jumpHunt !== eventId) { conv._jumpHunt = eventId; conv._jumpPages = 12 }
        if (conv._jumpPages > 0 && conv.mHasMore && conv.room) {
            conv._jumpPages--
            if (!conv.room.loadingOlder) msgView._huntOlder()
            else { conv._huntAsked = true; conv._huntFirstId = msgModel.count > 0 ? msgModel.get(0).eventId : "" }
            return
        }
        conv._jumpHunt = ""; conv._jumpPages = 0
        conv._toast("That message isn't loaded — scroll up to find it", "short")
    }
    // Media chip resolved (this view's own controller) → open externally.
    Connections {
        target: conv.room
        function onMediaOpenedChanged() {
            if (conv.room && conv.room.mediaOpened.length > 0) LinkGate.openMedia(conv.room.mediaOpened)   // security review 2026-10-26
        }
        // launch-gate's web review #8: a text-like attachment is shown in the app as plain text, never opened outside
        // (only here: the main view's controller is AppCore's `room` too, so a second handler there would show it twice)
        function onMediaTextChanged() {
            if (conv.room && conv.room.mediaText.length > 0) convTextViewer.show(conv.room.mediaText)
        }
    }
    TextViewerDialog { id: convTextViewer }
    // ui-audit ws09: a lightbox opened on a thumbnail gets the full picture when room.openImage has it
    property var _fullWanted: null   // {id, shown, host}
    function _wantFull(id, shown, host) {
        conv._fullWanted = { id: id, shown: shown, host: host }
        if (conv.room) conv.room.openImage(id)
    }
    Connections {
        target: conv.room
        function onImageFullChanged() {
            var w = conv._fullWanted
            var r = null
            try { r = JSON.parse(conv.room ? conv.room.imageFull : "") } catch (e) { r = null }
            if (!w || !r || r.id !== w.id) return
            conv._fullWanted = null
            if (r.url && r.url.length > 0 && w.host && w.host.upgradeLightbox) w.host.upgradeLightbox(w.shown, r.url)
        }
    }
    // ui-audit ws09: the picture box the timeline fetches for (a bubble's largest picture × the screen's ratio)
    readonly property real _imgCapW: Math.max(0, (msgView.width - msgView.barGutter) * 0.74 - 24)
    readonly property real _imgDpr: Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1
    function _pushImageBox() { if (conv.room && conv._imgCapW > 0) conv.room.setImageBox(conv._imgCapW, 360, conv._imgDpr) }
    on_ImgCapWChanged: conv._pushImageBox()
    on_ImgDprChanged: conv._pushImageBox()
    // Mirror of room.mediaResolved for the inline video players.
    property var mResolvedMedia: ({})
    property string _resolvedRaw: ""
    Connections {
        target: conv.room
        function onMediaResolvedChanged() {
            var r = conv.room ? conv.room.mediaResolved : ""
            if (r === conv._resolvedRaw) return
            conv._resolvedRaw = r
            try { conv.mResolvedMedia = r.length > 0 ? JSON.parse(r) : ({}) } catch (e) { conv.mResolvedMedia = ({}) }
        }
    }

    // account safety (safety.rs): what someone I ignore already sent stays off screen (the server sends no more); the
    // web's useRoomTimeline does the same. A change of the list re-reads the timeline.
    readonly property string _ignoredRaw: (conv.app && conv.app.settings) ? String(conv.app.settings.ignoredJson || "") : ""
    on_IgnoredRawChanged: conv._needFull = true   // the next poll re-parses (and filters) the timeline
    function _dropIgnored(rows) {
        var ign = []
        try { ign = conv._ignoredRaw.length > 0 ? JSON.parse(conv._ignoredRaw) : [] } catch (e) { ign = [] }
        if (!ign.length) return rows
        var out = []
        for (var i = 0; i < rows.length; i++) if (!rows[i] || ign.indexOf(String(rows[i].sender)) < 0) out.push(rows[i])
        return out
    }

    // ---- message action menu (right-click / long-press / the hover bar's "more") ----------
    property string ctxMsgId: ""
    property string ctxMsgBody: ""
    property bool ctxMsgMine: false
    property bool ctxMsgIsMedia: false
    property string ctxMsgSenderName: ""   // 10.1 (TH-CONV-07): for "Replying to <name>"
    property string ctxMsgSender: ""   // account safety: the sender's id (Report…)
    property bool ctxMsgRedacted: false
    property bool ctxMsgPinned: false
    property bool ctxMsgEcho: false
    // L1 A38.0: a failed send's own Retry / Delete in the message menu (the keyboard's way to them; the web's menu has them)
    property bool ctxMsgFailed: false
    property string ctxMsgTxn: ""
    property string ctxMsgName: ""
    property bool ctxMsgIsImage: false     // Memories photos: "Add to Memories" on my own image
    property real ctxMsgTs: 0
    property bool ctxMsgInMemories: false
    property bool ctxMsgIsDice: false   // widgets W3: a dice roll is never edited
    property bool ctxMsgIsPoll: false   // widgets W3: nor is a poll
    property bool ctxMsgCanThread: false   // threads: "Reply in thread" (main timeline only)

    function copyText(t) {
        if (conv.app && conv.app.copyToClipboard) { conv.app.copyToClipboard(String(t)); return }
        clip.text = String(t); clip.selectAll(); clip.copy(); clip.text = ""
    }
    TextEdit { id: clip; visible: false }

    function askSaveMedia(eventId, suggestedName) {
        conv._saveId = eventId
        saveMediaDialog.selectedFile = saveMediaDialog.currentFolder + "/" + suggestedName
        saveMediaDialog.open()
    }
    property string _saveId: ""
    FileDialog {
        id: saveMediaDialog
        title: qsTr("Save attachment")
        fileMode: FileDialog.SaveFile
        onAccepted: if (conv._saveId.length > 0) conv.room.saveMediaAs(conv._saveId, String(selectedFile))
    }
    FileDialog {
        id: attachDialog
        title: qsTr("Send a file or image")
        fileMode: FileDialog.OpenFiles
        onAccepted: { for (var i = 0; i < selectedFiles.length; i++) conv.stageFile(String(selectedFiles[i])) }
    }

    function _openMenuFor(md, mine, at) {
        var mt = md.msgtype !== undefined ? md.msgtype : "m.text"
        conv.ctxMsgId = md.id !== undefined ? String(md.id) : ""
        conv.ctxMsgBody = md.body !== undefined ? String(md.body) : ""
        conv.ctxMsgMine = mine
        conv.ctxMsgIsMedia = mt === "m.image" || mt === "m.video" || mt === "m.file" || mt === "m.audio"
        conv.ctxMsgName = (md.body !== undefined && String(md.body).length > 0) ? String(md.body) : "file"
        conv.ctxMsgRedacted = md.redacted === true || md.undecryptable === true   // 10.1: nothing to reply to / react to on a locked row
        conv.ctxMsgSenderName = md.senderName !== undefined ? String(md.senderName) : ""   // 10.1 (TH-CONV-07)
        conv.ctxMsgSender = md.sender !== undefined ? String(md.sender) : ""   // account safety
        conv.ctxMsgPinned = md.pinned === true
        conv.ctxMsgEcho = md.echo === true
        conv.ctxMsgFailed = md.echo === true && md.failed === true
        conv.ctxMsgTxn = md.txn !== undefined ? String(md.txn) : ""
        conv.ctxMsgIsDice = md.dice !== undefined && md.dice !== null && md.redacted !== true
        conv.ctxMsgIsPoll = md.poll !== undefined && md.poll !== null && md.redacted !== true
        conv.ctxMsgIsImage = mt === "m.image"
        conv.ctxMsgTs = Number(md.ts) || Date.now()
        conv.ctxMsgInMemories = conv.ctxMsgIsImage && mine && md.id !== undefined && conv.room.inMyMemories(conv.room.roomId, String(md.id))
        conv.ctxMsgCanThread = conv._canThread(md)
        if (conv.ctxMsgId.length === 0) return
        // from the keyboard (a11y pass): at the message, not at the mouse pointer
        if (at) {
            msgMenu.popup(at, Math.min(24, at.width / 2), Math.min(16, at.height / 2))
            // opened from a key: the menu must HAVE the keyboard (it showed, but Up/Down/Escape stayed with the list)
            msgMenu.forceActiveFocus(Qt.PopupFocusReason)
            msgMenu.currentIndex = 0
        } else msgMenu.popup()
    }
    // 10.1 (TH-CONV-07): the bar names WHO you are replying to (three people said "yeah").
    property string replyToName: ""
    function startReply(id, body, name) {
        msgView.kbHold = false   // a11y pass: the composer takes the focus on purpose
        conv._draft({ op: "reply", id: id, body: body })   // L1: leaving an edit for a reply gives the draft back
        conv.replyToName = (name !== undefined && name !== null) ? String(name) : ""
        composer.forceActiveFocus()
    }
    function startEdit(id, body) {
        msgView.kbHold = false   // a11y pass: the composer takes the focus on purpose
        conv._draft({ op: "edit", id: id, body: body })   // L1 A09.1: the unsent draft is set aside, not overwritten
        composer.forceActiveFocus(); composer.cursorPosition = composer.text.length
    }
    KeyMenu {
        id: msgMenu
        // a11y pass: a keyboard-opened menu hands the focus back to the message list; if an action took it elsewhere
        // (Reply → the composer), the keyboard row is cleared as when the focus leaves the list
        onClosed: Qt.callLater(function () {   // after the popup handed the focus back
            // Qt gives a closing popup's focus to the window's focus chain (it lands in the composer): a menu opened
            // from the list hands it back to the list — unless the action put it somewhere on purpose (Reply / Edit
            // clear kbHold; a dialog it opened keeps its focus)
            var a = conv.Window.activeFocusItem
            if (msgView.kbHold && (!a || a === composer || a === conv.Window.contentItem)) msgView.forceActiveFocus(Qt.PopupFocusReason)
            msgView.kbHold = false
            if (!msgView.activeFocus) { msgView.kbIndex = -1; msgView.kbEventId = "" }
        })
        ThMenuBase {
            id: reactSub
            title: qsTr("React")
            enabled: !conv.ctxMsgRedacted && !conv.ctxMsgEcho
            Repeater {
                model: ["👍", "❤️", "😂", "🔥", "🎉", "🦊"]
                delegate: Controls.MenuItem {
                    required property var modelData
                    text: LinkGate.plain(modelData)
                    onTriggered: conv.room.react(conv.ctxMsgId, modelData)
                }
            }
            Controls.MenuSeparator {}
            Controls.MenuItem {
                text: qsTr("More…")
                icon.name: "list-add-symbolic"
                onTriggered: reactPicker.open()
            }
        }
        Controls.MenuItem {
            text: qsTr("Reply")
            icon.name: "mail-reply-sender-symbolic"
            visible: !conv.ctxMsgRedacted && !conv.ctxMsgEcho
            height: visible ? implicitHeight : 0
            onTriggered: conv.startReply(conv.ctxMsgId, conv.ctxMsgBody, conv.ctxMsgSenderName)
        }
        Controls.MenuItem {
            // threads (docs/THREADS.md): open (or start) this message's thread in the Threads panel
            text: qsTr("Reply in thread")
            icon.name: "dialog-messages-symbolic"
            visible: conv.ctxMsgCanThread
            height: visible ? implicitHeight : 0
            onTriggered: conv.threadOpenRequested(conv.ctxMsgId, null)
        }
        Controls.MenuItem {
            text: qsTr("Edit")
            icon.name: "document-edit-symbolic"
            // 10.1 (TH-MSG-01): never on media — an edit sends m.text, which REPLACES the attachment.
            visible: conv.ctxMsgMine && !conv.ctxMsgRedacted && !conv.ctxMsgEcho && !conv.ctxMsgIsMedia && !conv.ctxMsgIsDice && !conv.ctxMsgIsPoll
            height: visible ? implicitHeight : 0
            onTriggered: conv.startEdit(conv.ctxMsgId, conv.ctxMsgBody)
        }
        Controls.MenuItem {
            text: conv.ctxMsgPinned ? qsTr("Unpin") : qsTr("Pin message")
            icon.name: "window-pin-symbolic"   // 10.1 (TH-ICON-01): "pin-symbolic" is not in the pack
            visible: conv.mCanPin && !conv.ctxMsgRedacted && !conv.ctxMsgEcho
            height: visible ? implicitHeight : 0
            onTriggered: conv.room.pinMessage(conv.ctxMsgId, !conv.ctxMsgPinned)
        }
        Controls.MenuItem {
            text: qsTr("Save as…")
            icon.name: "document-save-symbolic"
            visible: conv.ctxMsgIsMedia && !conv.ctxMsgRedacted && !conv.ctxMsgEcho
            height: visible ? implicitHeight : 0
            onTriggered: conv.askSaveMedia(conv.ctxMsgId, conv.ctxMsgName)
        }
        Controls.MenuItem {
            // Memories photos (docs/MEMORIES-PHOTOS.md): my own image onto / off my Memories list; removing
            // never deletes the message (the web's "memories-photo" menu item, the same words)
            text: LinkGate.plain(conv.ctxMsgInMemories ? qsTr("Remove from Memories") : qsTr("Add to Memories"))
            icon.name: conv.ctxMsgInMemories ? "list-remove-symbolic" : "image-x-generic"
            visible: conv.ctxMsgIsImage && conv.ctxMsgMine && !conv.ctxMsgRedacted && !conv.ctxMsgEcho && conv.ctxMsgId.indexOf("$") === 0
            height: visible ? implicitHeight : 0
            onTriggered: {
                if (conv.ctxMsgInMemories) conv.room.removeFromMemories(conv.room.roomId, conv.ctxMsgId, false)
                else conv.room.addToMemories(conv.room.roomId, conv.ctxMsgId, conv.ctxMsgTs)
            }
        }
        Controls.MenuItem {
            text: "Copy text"
            icon.name: "edit-copy-symbolic"
            visible: !conv.ctxMsgRedacted
            height: visible ? implicitHeight : 0
            onTriggered: { conv.copyText(conv.ctxMsgBody); conv._toast("Text copied", "short") }   // A39.5: as Copy link does
        }
        Controls.MenuItem {
            text: qsTr("Copy link")
            icon.name: "link-symbolic"
            visible: !conv.ctxMsgEcho
            height: visible ? implicitHeight : 0
            onTriggered: {
                conv.copyText(conv.app.messageLink(conv.room.roomId, conv.ctxMsgId))   // 12.0.6: share_link.rs
                conv._toast("Message link copied", "short")
            }
        }
        Controls.MenuItem {
            text: "Retry"
            icon.name: "view-refresh"
            visible: conv.ctxMsgFailed && conv.ctxMsgTxn.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: conv.room.retrySend(conv.ctxMsgTxn)
        }
        Controls.MenuItem {
            text: "Delete"
            icon.name: "delete-symbolic"
            visible: conv.ctxMsgFailed && conv.ctxMsgTxn.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: conv.room.discardEcho(conv.ctxMsgTxn)
        }
        Controls.MenuSeparator {}
        Controls.MenuItem {
            text: qsTr("Delete")
            icon.name: "delete-symbolic"
            // A30.0: a moderator (the room's redact level) may delete anyone's message, as the role promises
            visible: (conv.ctxMsgMine || (!!conv.room && conv.room.canRedactOthers === true)) && !conv.ctxMsgRedacted && !conv.ctxMsgEcho
            height: visible ? implicitHeight : 0
            onTriggered: msgDeleteConfirm.open()
        }
        // account safety (safety.rs): someone else's message → Report… (the web's message-menu entry, after Delete)
        Controls.MenuSeparator {
            visible: reportMsgItem.visible
            height: visible ? implicitHeight : 0
        }
        Controls.MenuItem {
            id: reportMsgItem
            text: LinkGate.plain(conv.app && conv.app.safety ? String(conv.app.safety.w.report) : "")
            icon.name: "dialog-warning"
            visible: !conv.ctxMsgMine && !conv.ctxMsgEcho && conv.ctxMsgSender.length > 0 && conv.ctxMsgId.length > 0
                     && conv.ctxMsgId.charAt(0) === "$" && !!conv.app && !!conv.app.safety
            height: visible ? implicitHeight : 0
            onTriggered: conv.app.safety.openReport(conv.ctxMsgSender, conv.room.roomId, conv.ctxMsgId, conv.ctxMsgSenderName)
        }
    }
    EmojiPicker {
        id: reactPicker
        app: conv.app
        parent: conv
        x: Math.round((conv.width - width) / 2)
        y: Math.round((conv.height - height) / 2)
        onPicked: (emoji) => { if (conv.ctxMsgId.length > 0) conv.room.react(conv.ctxMsgId, emoji) }
    }
    ConfirmDialog {
        id: msgDeleteConfirm
        app: conv.app
        dialogTitle: qsTr("Delete message?")
        confirmText: qsTr("Delete")
        destructive: true
        message: qsTr("Delete this message for everyone?")
        onConfirmed: conv.room.redactMessage(conv.ctxMsgId)
    }
    // P21: "/word" that isn't a command asks before it goes out as text (web Composer.tsx + lib/markdown.ts
    // unknownSlashWords: the same words); Cancel keeps the text in the box.
    ConfirmDialog {
        id: slashConfirm
        app: conv.app
        property string cmd: ""
        // 4-4: what the question is about, taken when it opens (_sendSnap); "Send as text" sends only that
        property var asked: null
        dialogTitle: "Unknown command — send as text?"
        confirmText: "Send as text"
        message: "There's no /" + cmd + " command. The ones you can use: /me, /shrug, /tableflip, /unflip, /lenny."
        onConfirmed: {
            if (slashConfirm.asked && conv.draftSame(slashConfirm.asked, conv._sendSnap())) conv.sendComposer(true)
            else conv._notify("The message box changed, so nothing was sent. Check it and send again.")
            slashConfirm.asked = null
        }
        onClosed: composer.forceActiveFocus()
    }

    // ---- 9.3: staged attachments (preview before they go) ------------------------------------
    // Drop / pick → a strip above the composer with a thumbnail (or a file chip) and an ✕;
    // Send sends the text and then each file (each shows up at once as a local echo).
    property var staged: []
    function stageFile(url) {
        if (!url || url.length === 0) return
        var name = decodeURIComponent(String(url).replace(/^.*\//, ""))
        var lower = name.toLowerCase()
        var isImage = /\.(png|jpe?g|gif|webp|bmp|avif)$/.test(lower)
        var arr = conv.staged.slice()
        for (var i = 0; i < arr.length; i++) if (arr[i].url === url) return
        // QOL A08.7: the size shows on the chip (RoomController.localFileSize: the file's bytes, 0 = unknown)
        var size = conv.room && conv.room.localFileSize ? Number(conv.room.localFileSize(String(url))) : 0
        arr.push({ url: String(url), name: name, isImage: isImage, size: size })
        conv.staged = arr
        composer.forceActiveFocus()
    }
    /// QOL A08.7: a staged file's size (ChatBubble.fmtSize's rule = the web's lib/format fmtSize)
    function fmtSize(bytes) {
        if (!bytes || bytes <= 0) return ""
        var u = ["B", "KB", "MB", "GB"]
        var i = 0
        var n = bytes
        while (n >= 1024 && i < u.length - 1) { n /= 1024; i++ }
        return (i === 0 ? n : n.toFixed(1)) + " " + u[i]
    }
    function unstage(i) { var arr = conv.staged.slice(); arr.splice(i, 1); conv.staged = arr }
    // 9.3.2: Ctrl+V with an image (a screenshot, a browser's "Copy image") or files copied in a
    // file manager stages them like a drop — no dragging needed. Returns false for a text-only
    // clipboard so the TextArea's own paste runs. Rust saves the image as a PNG first.
    function pasteAttachments() {
        if (!conv.room || conv.room.roomId.length === 0 || !conv.room.clipboardAttachments) return false
        var urls = []
        try { urls = JSON.parse(conv.room.clipboardAttachments()) } catch (e) { urls = [] }
        if (!urls || urls.length === 0) return false
        for (var i = 0; i < urls.length; i++) conv.stageFile(String(urls[i]))
        console.log("[chat] pasted " + urls.length + " attachment(s) from the clipboard")
        return true
    }
    DropArea {
        anchors.fill: parent
        z: 40
        keys: ["text/uri-list"]   // 10.0.1: files only — never the Spaces rail's reorder drag
        onDropped: (drop) => {
            if (!conv.room || conv.room.roomId.length === 0) return
            if (drop.hasUrls && drop.urls.length > 0) {
                for (var i = 0; i < drop.urls.length; i++) conv.stageFile(String(drop.urls[i]))
                drop.accept()
            }
        }
        Rectangle {
            anchors.fill: parent
            visible: parent.containsDrag
            color: Th.dropInlineBg
            radius: Tokens.radius
            border.width: 2
            border.color: Th.dropInlineBorder
            Controls.Label {
                anchors.centerIn: parent
                text: qsTr("Drop to attach — you can add a message before it goes")
                color: Th.dropInlineFg
                font.bold: true
            }
        }
    }

    // the room's shared background + particles (docs/AMBIENCE.md), behind the message list: the scene everywhere, its
    // particles only in the main view (pop-out chats get the still scene)
    AmbienceLayer {
        app: conv.app
        x: msgView.x; y: msgView.y; width: msgView.width; height: msgView.height
        visible: !conv.hidden && shown
        list: msgView
        // particles only in the room's MAIN view (3-7, as on the web): a floating chat passes its own window as host, a
        // thread panel is not primary; hidden runs nothing
        particles: conv.primary && conv.host === null && !conv.hidden
        imageSource: conv.room ? String(conv.room.backgroundImage) : ""
        imageCells: conv.room ? String(conv.room.backgroundImageCells) : ""
        background: {
            var raw = conv.room ? String(conv.room.backgroundJson) : ""
            if (!conv.app || !conv.app.ambience) return ({ kind: "unset", preset: null, effect: "none", image: null, by: "" })
            if (raw.length === 0) return JSON.parse(conv.app.ambience.parse("", ""))
            var o = JSON.parse(raw)
            return JSON.parse(conv.app.ambience.parse(JSON.stringify(o.content), o.sender))
        }
        // the game people here play, where the room set no background of its own (docs: testvectors/gamebg)
        artShown: chatGameArt.hasArt
        GameArtLayer {
            id: chatGameArt
            app: conv.app
            roomId: conv.room ? String(conv.room.roomId) : ""
            backgroundJson: {
                var raw = conv.room ? String(conv.room.backgroundJson) : ""
                if (raw.length === 0) return ""
                try { return JSON.stringify(JSON.parse(raw).content) } catch (e) { return "" }
            }
            backgroundsOn: !!conv.app && conv.app.mChatBackgrounds
            gameArtOn: !!conv.app && conv.app.mChatGameArt
            viewHidden: conv.hidden
            roleColours: {
                var out = []
                for (var k in conv.mRoleTags) {
                    var c = String(conv.mRoleTags[k].color || "")
                    if (c.length > 0 && out.indexOf(c) < 0) out.push(c)
                }
                return out.sort()
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        visible: !conv.hidden

        // ---- Timeline ----
        ListView {
            id: msgView
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: msgModel
            spacing: Kirigami.Units.smallSpacing
            leftMargin: Kirigami.Units.smallSpacing
            rightMargin: Kirigami.Units.smallSpacing + 12   // room for the scroll bar
            // Big rooms: keep delegates around while scrolling back and forth.
            cacheBuffer: 600

            // a11y pass (the web's message list does the same, ConversationView.tsx onLogKey): the list is a Tab stop of
            // its own (controls inside messages keep theirs); Up/Down walk the messages (Up into the list = the newest),
            // Home/End the ends, Return / Menu key / Shift+F10 opens the message's action menu at it, Escape goes back
            // to the composer. Tabbing in selects nothing and scrolls nothing (as on the web); the keyboard row follows its
            // MESSAGE (kbEventId) when history loads above it, and clears when the focus leaves the list (not for its own
            // menu). Its own index, not currentIndex (the view's scroll logic never moves for it), painted as the
            // active-row wash (ChatBubble kbCurrent) and read out through an accessibility announcement.
            property int kbIndex: -1
            property string kbEventId: ""
            property bool kbHold: false      // the keyboard row's menu is open: the focus comes back to the list
            activeFocusOnTab: true
            keyNavigationEnabled: false
            // no current item: a ListView is a focus scope that hands its focus to the current delegate (a plain Item
            // with no accessibility interface), so the list's own focus was never reported to a screen reader
            currentIndex: -1
            Accessible.role: Accessible.List
            Accessible.name: "Messages"
            onActiveFocusChanged: if (!activeFocus && !kbHold) { kbIndex = -1; kbEventId = "" }
            function kbResolve() {   // the keyboard row's index from its message (history prepends shift the rows)
                if (kbEventId.length === 0) return
                for (var i = 0; i < count; i++) if (msgModel.get(i).eventId === kbEventId) { kbIndex = i; return }
                kbIndex = -1; kbEventId = ""
            }
            function kbGo(i) {
                if (count === 0) return
                kbIndex = Math.max(0, Math.min(count - 1, i))
                kbEventId = msgModel.get(kbIndex).eventId
                positionViewAtIndex(kbIndex, ListView.Contain)
                _afterScroll()
                var it = itemAtIndex(kbIndex)
                if (it && typeof Accessible.announce === "function") Accessible.announce(it.spoken)
            }
            function _kbKey(event) {   // the keys this list consumes (Keys.onShortcutOverride and Keys.onPressed agree)
                if (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) return false
                var k = event.key
                return k === Qt.Key_Up || k === Qt.Key_Down || k === Qt.Key_Home || k === Qt.Key_End || k === Qt.Key_Escape
                    || k === Qt.Key_Return || k === Qt.Key_Enter || k === Qt.Key_Menu || (k === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))
            }
            // the window's Home/End/Escape shortcuts (paging, back to the bottom) yield while the list has the keyboard
            Keys.onShortcutOverride: (event) => { if (_kbKey(event)) event.accepted = true }
            Keys.onPressed: (event) => {
                if (!_kbKey(event)) return
                var k = event.key
                if (k === Qt.Key_Up) kbGo(kbIndex < 0 ? count - 1 : kbIndex - 1)
                else if (k === Qt.Key_Down) kbGo(kbIndex < 0 ? count - 1 : kbIndex + 1)
                else if (k === Qt.Key_Home) kbGo(0)
                else if (k === Qt.Key_End) kbGo(count - 1)
                else if (k === Qt.Key_Escape) composer.forceActiveFocus()
                else if (kbIndex >= 0) {   // Return / Menu / Shift+F10: the row's menu (scrolled back into view first)
                    positionViewAtIndex(kbIndex, ListView.Contain)
                    var it = itemAtIndex(kbIndex)
                    if (it) { kbHold = true; it.openMenuFromKeys() }
                }
                event.accepted = true
            }

            // 9.3.2: scrolling with energy. Qt's Flickable turns every wheel notch into a flick
            // IMPULSE (velocity + 1500 px/s² deceleration) — "trekking through mud" — and the raw
            // ListView lost Kirigami's ScrollablePage wheel handling and scroll bar when the room
            // page became a plain Page in 9.3.0. Chromium/Discord move a fixed distance per notch
            // with a short ease-out; touchpads (pixelDelta) track the fingers 1:1; the ends stop
            // dead instead of rubber-banding. The house scroll bar (FoxScrollBar) is always there
            // when there is something to scroll.
            boundsBehavior: Flickable.StopAtBounds
            // 10.0.3: the bar shows only while scrolling or while the pointer is on the
            // right edge (was AlwaysOn since 9.3.2), and the delegates stop short of its gutter.
            Controls.ScrollBar.vertical: FoxScrollBar {
                app: conv.app
                policy: Controls.ScrollBar.AsNeeded
                idleAlpha: 0.6
                track: true
                edgeHovered: edgeHover.hovered
                onPressedChanged: if (!pressed) msgView._afterScroll()
            }
            // The right-edge hover strip that reveals the bar (hover only — clicks and the wheel pass through).
            Item {
                anchors.right: parent.right; anchors.top: parent.top; anchors.bottom: parent.bottom
                width: 28
                HoverHandler { id: edgeHover }
            }
            // Width the delegates leave free on the right for the bar (thumb 10 + padding + breathing room).
            readonly property int barGutter: 16
            readonly property real wheelStep: Kirigami.Units.gridUnit * 6   // px per notch (≈ 3 chat lines)
            property real wheelGoal: 0
            property real wheelRun: 0   // px asked for in the current run (the gate reads it)
            NumberAnimation {
                id: wheelAnim
                target: msgView; property: "_glideY"   // ws02: drives contentY through _glideShift (below)
                duration: Motion.durSlow; easing.type: Easing.OutCubic
                onFinished: msgView._afterScroll()
            }
            // UI audit ws02: the glide animates _glideY and contentY follows it plus _glideShift, so when rows land above
            // the reader and the anchor has to move the content (TimelineAnchor.moved), the glide is shifted by the same
            // amount and runs on — it used to be stopped by every page landing.
            property real _glideY: 0
            property real _glideShift: 0
            on_GlideYChanged: if (wheelAnim.running) contentY = _glideY + _glideShift
            function _shiftGlide(dy) { if (wheelAnim.running) { _glideShift += dy; wheelGoal += dy } }
            function _clampY(y) { return Math.max(originY, Math.min(y, originY + Math.max(0, contentHeight - height))) }
            // Scroll by `dy` px: animated (wheel notches, PgUp/PgDn — successive notches extend
            // the same run, so five quick clicks glide five steps) or immediate (touchpads, sub-notch wheels).
            function scrollBy(dy, animate) {
                settling = false; settleTimer.stop()
                var from = wheelAnim.running ? wheelGoal : contentY
                if (!wheelAnim.running) wheelRun = 0
                wheelRun += dy
                var goal = _clampY(from + dy)
                wheelAnim.stop()
                if (!animate || Math.abs(goal - contentY) < 2) { contentY = goal; _afterScroll(); return }
                wheelGoal = goal
                _glideShift = 0
                wheelAnim.from = contentY; wheelAnim.to = goal; wheelAnim.start()
            }
            // What onMovementEnded does for drags/flicks, for programmatic moves (wheel, keys,
            // the scroll bar): re-derive the bottom pin, remember the top row, mark read at the
            // end, pull older history at the top.
            // 10.1 (TL-16): the point 2 px under the top edge can land in the gap BETWEEN rows
            // (indexAt = -1, "no row remembered"); probe a little further down before giving up.
            function _topIndexProbe() {
                var i = indexAt(contentX, contentY + 2)
                if (i < 0) i = indexAt(contentX, contentY + 2 + Kirigami.Units.smallSpacing)
                if (i < 0) i = indexAt(contentX, contentY + 14)
                return i
            }
            // 10.5.2 review (fix/timeline verification): the row under the top edge, probed INSIDE the
            // rows. _topIndexProbe() probes at x = contentX, which is the leftMargin gutter (a ListView
            // with leftMargin rests at contentX = -leftMargin): indexAt() answered -1 for every row, so
            // _remember() never stored a place and a room you had scrolled up in always reopened at the
            // latest (qmltestrunner, leftMargin 4: indexAt(contentX, contentY + 2) = -1,
            // indexAt(contentX + width / 2, contentY + 2) = 50). Only _remember() uses this: the other
            // _topIndexProbe() callers (topIndex's prepend re-anchor, the older-page anchor) have only
            // ever run with -1 and are left as they are. Walks down past what isn't a row (the "start of
            // the conversation" header at the very top, the spacing between rows) to the first row.
            function _rowAtTop() {
                var x = contentX + width / 2
                for (var dy = 2; dy < height; dy += 8) {
                    var i = indexAt(x, contentY + dy)
                    if (i >= 0) return i
                }
                return -1
            }
            // 10.1 (TL-14): pull the next page while there is still a screen and a half above the
            // reader. Was: only at the very top.
            // UI audit ws02: where the page lands is anchorKeeper's job (the row under the top edge, held to the pixel,
            // whatever moment the rows arrive in); olderAnchor only marks "a page asked for by scrolling is in flight"
            // for the code that reads it (the bottom pin, the receive sound, the auto-fill). It used to anchor on the
            // probe at x = contentX — the leftMargin gutter, always -1 — so it fell back to row 0 and the page landed
            // with row 0 at the top: a jump of up to a screen and a half, and the glide stopped.
            function _maybeLoadOlder() {
                if (!(conv.mHasMore && !conv.mLoadingOlder && conv.room)) return
                if ((contentY - originY) >= height * 1.5) return
                olderAnchorOff = 0
                olderAnchor = count
                _anchorProbeArm()
                conv.room.loadOlder()
            }
            property real olderAnchorOff: 0
            // 10.5.2 (timeline): a window that doesn't fill the view pulls the next page by itself.
            // Only scroll gestures ever loaded older history, so a room whose newest events are mostly
            // call media-key traffic came back with a handful of rows — or none, drawn as "No
            // messages" — with nothing on screen to scroll. Waits for the view to settle; at most 8
            // pages per open (each page is one budgeted pass in Rust).
            // A view with NO rows keeps going (every page moves further back; 60 pages ≈ 54,000 events)
            // and shows the spinner meanwhile; a page that failed stops it (status set — a scroll retries).
            property int _autoFills: 0
            readonly property int _fillCap: count > 0 ? 8 : 60
            readonly property bool fillingEmpty: count === 0 && conv.mHasMore && conv.mStatus.length === 0 && _autoFills < 60
            function _fillIfShort() {
                if (!conv.room || conv.hidden || !conv.visible) return
                if (conv.mBusy || !conv.mHasMore || conv.mLoadingOlder || settling || olderAnchor >= 0) return
                if (conv.mStatus.length > 0) return
                if (count > 0 && contentHeight > height) return
                if (_autoFills >= _fillCap) return
                _autoFills++
                console.log("[timeline] " + count + " rows don't fill the view — loading older history (" + _autoFills + "/" + _fillCap + ")")
                conv.room.loadOlder()
            }
            function _afterScroll() {
                stickBottom = calcNearBottom()
                topIndex = _topIndexProbe()
                if (conv.reader && conv.attending && atYEnd && conv.room) conv.room.markRead()
                _maybeLoadOlder()
                if (conv._scrollLog) console.log("[scroll] y=" + Math.round(contentY - originY) + "/" + Math.round(Math.max(0, contentHeight - height))
                                                 + " run=" + Math.round(wheelRun) + " atEnd=" + atYEnd + " atTop=" + atYBeginning)
            }
            // ws01 (timeline paging): ask for the next older page DURING a glide — a wheel run (each notch extends
            // the animation, so onFinished only comes when the reader pauses), a flick or a drag — the moment the
            // view comes within _maybeLoadOlder's distance of the top, not when the movement ends. A reader gliding
            // up used to reach the top and wait there for the page. Reads the controller's own loadingOlder (the
            // mirrored flag lags a tick), so a page in flight is never asked for twice.
            Connections {
                target: msgView
                function onContentYChanged() {
                    if (!(msgView.moving || wheelAnim.running) || msgView.olderAnchor >= 0) return
                    if (!conv.room || conv.room.loadingOlder || !conv.mHasMore) return
                    if ((msgView.contentY - msgView.originY) >= msgView.height * 1.5) return
                    msgView._maybeLoadOlder()
                }
            }
            // ui-audit ws03: the wheel. Notches glide wheelStep each; sub-notch angleDelta (Windows precision touchpads,
            // high-resolution wheels) and pixelDelta move 1:1 at once. The rules: TimelineWheel.qml.
            TimelineWheel {
                scroller: msgView
                notchPx: msgView.wheelStep
                log: conv._scrollLog
            }
            // --tinhat-scrolllog (ui-audit ws03): one "[wy]" line per position change next to the "[wheel]" lines above,
            // so a gate can measure the distance asked vs moved, the lag behind the input and the tail after it. y = contentY
            // (what moves on screen); originY is printed apart: it shifts whenever the list re-estimates the rows above
            // (variable row heights) while nothing visible moves.
            Connections {
                target: msgView
                enabled: conv._scrollLog
                function onContentYChanged() { console.log("[wy] t=" + Date.now() + " y=" + msgView.contentY.toFixed(2) + " oy=" + msgView.originY.toFixed(2)) }
            }

            property bool stickBottom: true
            readonly property real bottomSlack: Kirigami.Units.gridUnit * 2
            // A FUNCTION, deliberately, not a bound property: a binding on contentY is not
            // guaranteed to have re-evaluated by the time onContentYChanged runs.
            function calcNearBottom() {
                return contentHeight <= height
                    || (contentY - originY) >= contentHeight - height - bottomSlack   // originY-relative
            }
            // ws02: not while the anchor holds a row — a page that arrives as a rebuild empties the model for a moment, and
            // "near the bottom" of an empty list latched the pin, which then threw the reader to the end
            onContentYChanged: if (!settling && !anchorKeeper.busy) stickBottom = calcNearBottom()
            // P2 a: every scroll may bring the NEW line on screen (the pill goes then)
            Connections {
                target: msgView
                function onContentYChanged() { if (!conv._newSeen && conv.unreadDividerId.length > 0) msgView._newCheckSeen() }
            }
            Connections {
                target: conv
                function onUnreadDividerIdChanged() { if (conv.unreadDividerId.length > 0) Qt.callLater(msgView._newCheckSeen) }
            }
            // P2 a: the NEW line's row is on screen: the pill has done its job. The row's index is cached (rows only move
            // on a prepend).
            property int _newIdx: -1
            function _newIndex() {
                var id = conv.unreadDividerId
                if (_newIdx >= 0 && _newIdx < count && msgModel.get(_newIdx).eventId === id) return _newIdx
                _newIdx = -1
                for (var i = count - 1; i >= 0; i--) if (msgModel.get(i).eventId === id) { _newIdx = i; break }
                return _newIdx
            }
            function _newCheckSeen() {
                if (conv._newSeen || conv.unreadDividerId.length === 0) return
                var di = _newIndex()
                var it = di >= 0 ? itemAtIndex(di) : null
                if (it && it.y + it.height > contentY && it.y < contentY + height) conv._newSeen = true
            }
            // P2 a: one older page for "Jump to NEW", anchored like _maybeLoadOlder (but wherever the reader is)
            function _huntOlder() {
                var ti = _topIndexProbe()
                if (ti < 0) ti = 0
                var it = itemAtIndex(ti)
                olderAnchorOff = it ? (contentY - it.y) : 0
                olderAnchor = count - ti
                stickBottom = false
                conv._huntAsked = true
                conv._huntFirstId = count > 0 ? msgModel.get(0).eventId : ""
                conv.room.loadOlder()
            }
            onStickBottomChanged: if (stickBottom) conv.newBelow = 0
            property int olderAnchor: -1
            property int topIndex: 0
            // Root cause B: a load-older round-trip that adds ZERO rows never hits the
            // anchor consume; on the falling edge of loadingOlder clear whatever survived.
            onOlderAnchorChanged: {}
            Connections {
                target: conv
                function onMLoadingOlderChanged() {
                    if (!conv.mLoadingOlder && msgView.olderAnchor >= 0)
                        Qt.callLater(function() {
                            if (!conv.mLoadingOlder && msgView.olderAnchor >= 0) {
                                msgView.olderAnchor = -1
                                msgView.stickBottom = msgView.calcNearBottom()
                            }
                        })
                }
            }
            // UI audit ws02: what a page landing does to the reader, measured (--tinhat-scrolllog only). Armed when a
            // scroll asks for an older page. The first model change of the landing (the view has not applied it yet, so
            // this is what is on screen) takes the row under the top edge and its screen y; then the row's screen y is
            // sampled 8 times, one frame (16 ms) apart, whatever happens in between (inserted rows, a
            // reset, a deferred fix-up). One "[anchor] landed" line per page: the frame-by-frame moves of that row (a
            // glide moves it a few px a frame; a jump shows as one big move or as "gone" = not even instantiated, more
            // than the view's cache away), and whether a wheel/key glide or a flick ran before and after.
            property bool _probeArmed: false
            property string _probeId: ""
            property real _probePre: 0
            property bool _probeGlidePre: false
            property bool _probeFlickPre: false
            property int _probeCount0: 0
            property var _probeYs: []
            function _anchorProbeArm() {
                if (!conv._scrollLog || _probeId.length > 0) return
                _probeArmed = true
                console.log("[anchor] page asked: rows=" + count + " y=" + Math.round(contentY - originY)
                            + " glide=" + wheelAnim.running + " flick=" + flicking)
            }
            function _probeYOf(id) {
                for (var r = 0; r < count; r++) if (msgModel.get(r).eventId === id) { var it = itemAtIndex(r); return it ? it.y - contentY : NaN }
                return NaN
            }
            function _anchorProbeBefore() {
                if (!_probeArmed || _probeId.length > 0) return
                var i = _rowAtTop()
                var it = i >= 0 ? itemAtIndex(i) : null
                if (!it) return
                _probeId = msgModel.get(i).eventId
                _probePre = it.y - contentY
                _probeCount0 = count
                _probeGlidePre = wheelAnim.running
                _probeFlickPre = flicking
                _probeYs = []
            }
            function _anchorProbeFrame() {
                if (_probeId.length === 0) return
                var ys = _probeYs
                ys.push(_probeYOf(_probeId))
                _probeYs = ys
                if (ys.length < 8) return
                var moves = [], prev = _probePre
                for (var k = 0; k < ys.length; k++) { moves.push(isNaN(ys[k]) ? "gone" : String(Math.round((ys[k] - prev) * 10) / 10)); if (!isNaN(ys[k])) prev = ys[k] }
                if (count > _probeCount0) {
                    console.log("[anchor] landed: +" + (count - _probeCount0) + " rows; top row y " + Math.round(_probePre * 10) / 10
                                + " moves per frame " + moves.join(" ")
                                + " | glide " + _probeGlidePre + "->" + wheelAnim.running + " flick " + _probeFlickPre + "->" + flicking)
                    _probeArmed = false
                }
                _probeId = ""
            }
            Connections {
                target: msgModel
                enabled: msgView._probeArmed
                function onRowsAboutToBeInserted() { msgView._anchorProbeBefore() }
                function onRowsAboutToBeRemoved() { msgView._anchorProbeBefore() }
                function onModelAboutToBeReset() { msgView._anchorProbeBefore() }
            }
            // ~one sample a frame (16 ms) — a Timer, so an idle window (no frames) still finishes the line
            Timer { interval: 16; repeat: true; running: msgView._probeId.length > 0; onTriggered: msgView._anchorProbeFrame() }
            // 10.1 (TL-04): rows appended at the tail move nothing above the reader — only a
            // change of the FIRST row (a prepend / rebuild) needs the top row re-anchored.
            property string _firstId: ""
            onCountChanged: {
                kbResolve()   // a11y pass: the keyboard row stays on its message
                var first = count > 0 ? msgModel.get(0).eventId : ""
                var prepended = _firstId.length > 0 && first !== _firstId
                _firstId = first
                // UI audit ws02: rows that arrived or left above a reader who is not at the bottom (an older page, a
                // hunt, a rebuild) leave the row under the top edge where it was, to the pixel; a running glide or
                // flick runs on. Replaces the olderAnchor index jump (wheelAnim.stop + positionViewAtIndex on every
                // row) and the topIndex re-anchor (topIndex was always -1: the gutter probe).
                if (anchorKeeper.restore() || anchorKeeper.busy) {
                } else if (stickBottom) {
                    positionViewAtEnd()
                    // One receipt per sync BATCH, not per row (deferred + deduped).
                    if (conv.reader && conv.attending && !_markReadQueued) { _markReadQueued = true; Qt.callLater(msgView._markReadAtBottom) }
                }
            }
            TimelineAnchor {
                id: anchorKeeper
                view: msgView
                model: msgModel
                enabled: !msgView.stickBottom
                onMoved: (dy) => msgView._shiftGlide(dy)
            }
            Connections {
                target: msgModel
                function onRowsAboutToBeInserted() { anchorKeeper.capture() }
                function onRowsAboutToBeRemoved() { anchorKeeper.capture() }
                function onModelAboutToBeReset() { anchorKeeper.capture() }
                function onRowsInserted(parent, first, last) { anchorKeeper.inserted(first, last) }
                function onRowsRemoved(parent, first, last) { anchorKeeper.removed(first, last) }
                function onModelReset() { anchorKeeper.reset() }
            }
            property bool _markReadQueued: false
            function _markReadAtBottom() { _markReadQueued = false; if (conv.reader && conv.attending && conv.room) conv.room.markRead() }
            onMovementEnded: {
                stickBottom = calcNearBottom()
                topIndex = _topIndexProbe()
                if (conv.reader && conv.attending && atYEnd && conv.room) conv.room.markRead()
                _maybeLoadOlder()
            }
            // After a room switch the delegates size asynchronously (images, embeds) and
            // a growth can tick contentY before contentHeight; onContentYChanged then read "not
            // near the bottom" and latched stickBottom OFF. `settling` holds the pin through
            // that window: armed on a room switch, re-armed by every content growth, released
            // 900 ms after the last one (4 s hard cap) — or the moment the user scrolls.
            property bool settling: false
            property double _settleStart: 0
            function _armSettle() { settling = true; _settleStart = Date.now(); settleTimer.restart() }
            Timer { id: settleTimer; interval: 900; onTriggered: msgView.settling = false }
            onMovingChanged: if (moving) { settling = false; settleTimer.stop() }
            onDraggingChanged: if (dragging) { settling = false; settleTimer.stop() }
            function pinBottom() { if ((stickBottom || settling) && olderAnchor < 0 && !anchorKeeper.busy) positionViewAtEnd() }
            onContentHeightChanged: {
                if (settling) {
                    if (Date.now() - _settleStart > 4000) settling = false
                    else settleTimer.restart()
                }
                pinBottom()
            }
            onHeightChanged: pinBottom()
            // Wheel-free keyboard scrolling from the composer (PageUp/PageDown, Esc → bottom).
            function pageBy(dir) { scrollBy(dir * height * 0.85, true) }
            function jumpToLatest() {
                wheelAnim.stop()
                stickBottom = true
                positionViewAtEnd()
                conv.newBelow = 0
                if (conv.reader && conv.room) conv.room.markRead()
                conv._newHunt = 0; conv._jumpHunt = ""; conv._jumpPages = 0; conv._huntAsked = false   // no hunt pulls the view back up
                olderAnchor = -1; olderAnchorOff = 0   // …nor the page it asked for (its anchor would restore the old place)
                if (conv.room && conv.room.trimToLatest) conv.room.trimToLatest()   // A35.4: back to the default depth
            }

            // 10.1 (TL-14): the start of the conversation is a stable header row — hitting the
            // beginning used to look exactly like a load that stopped working.
            // UI audit ws02: while older history exists the header is placeholder rows instead (TimelineSkeleton) —
            // where the next page lands; they breathe while it loads. Hidden after a failed page (the status says so).
            header: Item {
                width: msgView.width
                readonly property bool skeleton: conv.mHasMore && msgView.count > 0 && conv.mStatus.length === 0
                height: (!conv.mHasMore && msgView.count > 0) ? Kirigami.Units.gridUnit * 2.4
                      : skeleton ? skel.implicitHeight : 0
                visible: height > 0
                Controls.Label {
                    anchors.centerIn: parent
                    visible: !conv.mHasMore
                    text: qsTr("This is the start of the conversation")
                    color: Th.timelineStartFg
                    font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                }
                TimelineSkeleton {
                    id: skel
                    width: parent.width - msgView.barGutter
                    height: implicitHeight
                    visible: parent.skeleton
                    loading: conv.mLoadingOlder
                }
            }
            // D09.3: "Waiting for Sam to join" under the last message of a DM the other person hasn't accepted yet
            footer: Item {
                width: msgView.width
                height: (conv.waitingFor.length > 0 && msgView.count > 0) ? Kirigami.Units.gridUnit * 2.4 : 0
                visible: height > 0
                Controls.Label {
                    anchors.centerIn: parent
                    textFormat: Text.PlainText
                    text: conv.waitingFor
                    color: Th.timelineStartFg
                    font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                }
            }
            // The history spinner floats over the viewport instead of inserting itself as a
            // header (which shoved the content down ~36 px on every page).
            ThBusyIndicator {   // 11.0 (GPU.md §2.5): still
                parent: msgView
                z: 20
                anchors.top: parent.top
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.topMargin: Kirigami.Units.smallSpacing
                label: "Loading older messages"   // QOL A29.0: its screen-reader name
                running: conv.mLoadingOlder
                visible: running
                size: 27
            }

            // P2 a: "Jump to NEW" (pinned to the top of the viewport) — back to where you left off in a busy room. Shows
            // until the NEW line has been on screen; loads older history first when the line is above what is loaded.
            Rectangle {
                id: newPill
                parent: msgView
                z: 20
                anchors.top: parent.top
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.topMargin: Kirigami.Units.largeSpacing
                visible: msgView.count > 0 && conv.newPillShown(conv.unreadDividerId.length > 0, conv._newWaiting, conv._newSeen)
                implicitWidth: newPillRow.implicitWidth + 22
                implicitHeight: 32
                radius: 16
                color: Th.timelineJumpBgUnread
                border.width: 1
                border.color: Th.timelineJumpBorderUnread
                Accessible.role: Accessible.Button
                Accessible.name: "Jump to NEW"
                Accessible.description: qsTr("Jump to where you left off")
                Accessible.onPressAction: conv.jumpToNew()
                Row {
                    id: newPillRow
                    anchors.centerIn: parent
                    spacing: Tokens.space3
                    ThIcon {
                        anchors.verticalCenter: parent.verticalCenter
                        width: 16; height: 16
                        app: conv.app
                        name: "go-up-symbolic"
                        color: Th.timelineJumpIconUnread
                        isMask: true
                    }
                    Controls.Label {
                        textFormat: Text.PlainText
                        anchors.verticalCenter: parent.verticalCenter
                        text: "Jump to NEW"
                        color: Th.timelineJumpFgUnread
                        font.bold: true
                        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                    }
                }
                MouseArea {
                    id: newPillMa
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: conv.jumpToNew()
                }
                Controls.ToolTip.text: qsTr("Jump to where you left off")
                Controls.ToolTip.visible: newPillMa.containsMouse
                Controls.ToolTip.delay: Tokens.tipDelay
            }

            // Jump-to-latest chip (pinned to the viewport). 9.3: says how many arrived below.
            Rectangle {
                parent: msgView
                z: 20
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.rightMargin: Kirigami.Units.largeSpacing
                anchors.bottomMargin: Kirigami.Units.largeSpacing
                visible: msgView.count > 0 && !msgView.atYEnd && !msgView.stickBottom
                implicitWidth: conv.newBelow > 0 ? jumpRow.implicitWidth + 22 : 36
                implicitHeight: 36
                radius: 18
                color: conv.newBelow > 0 ? Th.timelineJumpBgUnread : Th.timelineJumpBg
                border.width: 1
                border.color: conv.newBelow > 0 ? Th.timelineJumpBorderUnread : Th.timelineJumpBorder
                Row {
                    id: jumpRow
                    anchors.centerIn: parent
                    spacing: Tokens.space3
                    Controls.Label {
                        textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                        anchors.verticalCenter: parent.verticalCenter
                        visible: conv.newBelow > 0
                        text: conv.newBelow + (conv.newBelow === 1 ? " new message" : " new messages")
                        color: Th.timelineJumpFgUnread
                        font.bold: true
                        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                    }
                    ThIcon {   // 10.1 (TL-20): a pack glyph, not U+2913 (no glyph in the Windows UI font)
                        anchors.verticalCenter: parent.verticalCenter
                        width: 16; height: 16
                        app: conv.app
                        name: "go-bottom-symbolic"
                        color: conv.newBelow > 0 ? Th.timelineJumpIconUnread : Th.timelineJumpIcon
                        isMask: true
                    }
                }
                MouseArea {
                    id: jumpMa
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: msgView.jumpToLatest()
                }
                Controls.ToolTip.text: conv.newBelow > 0 ? qsTr("Jump to the new messages") : qsTr("Jump to the latest message")
                Controls.ToolTip.visible: jumpMa.containsMouse
                Controls.ToolTip.delay: Tokens.tipDelay
            }

            delegate: Item {
                id: msgDelegate
                required property string eventId
                required property int rev
                required property int index
                // a11y pass: the keyboard row (msgView.kbIndex) — its menu opens at the bubble, and what is read out
                readonly property string spoken: conv._name(modelData.senderName, modelData.sender) + ": " + (modelData.body !== undefined ? String(modelData.body) : "")
                function openMenuFromKeys() { conv._openMenuFor(modelData, mine, msgBubble) }
                // chat backgrounds (docs/AMBIENCE.md): this row's panels for the particle layer
                function ambRects(target, out) {
                    if (daypill.parent.visible) {
                        var p = daypill.mapToItem(target, 0, 0)
                        out.push({ id: eventId + ":d", x: p.x, y: p.y, w: daypill.width, h: daypill.height, rl: daypill.height / 2, rr: daypill.height / 2 })
                    }
                    msgBubble.ambRects(target, eventId, out)
                }
                function ambNameColour() { return msgBubble.ambNameColour() }
                readonly property var modelData: (rev, conv._msgById[eventId] ? conv._msgById[eventId].payload : ({}))
                width: ListView.view ? ListView.view.width - ListView.view.barGutter : 0   // 10.0.3: clear the scroll bar
                implicitHeight: col.implicitHeight

                readonly property bool mine: modelData.sender === conv.myId
                readonly property var prev: (index > 0 && index - 1 < conv.mMessages.length) ? conv.mMessages[index - 1] : null
                readonly property bool newDay: !prev || !conv._sameDay(prev.ts, modelData.ts)
                readonly property bool isDivider: conv.unreadDividerId.length > 0 && conv.unreadDividerId === eventId
                // Group under the previous message: same sender, same day, within 7 minutes
                // (Discord's grouping window), and never across the NEW line.
                readonly property bool grouped: prev && !newDay && prev.sender === modelData.sender
                                                && !isDivider && (modelData.ts - prev.ts) < 7 * 60 * 1000
                readonly property real maxBubble: width * 0.74

                Column {
                    id: col
                    width: parent.width
                    spacing: Tokens.space1
                    // P22: the space above a new sender's group follows the person's density (Compact ½, Comfortable ×2)
                    topPadding: msgDelegate.grouped ? 1 : Th.gap(Kirigami.Units.smallSpacing)

                    // Date separator at day boundaries.
                    Item {
                        width: parent.width
                        visible: msgDelegate.newDay
                        height: visible ? daypill.implicitHeight + Kirigami.Units.smallSpacing : 0
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            id: daypill
                            anchors.centerIn: parent
                            text: conv._dayLabel(msgDelegate.modelData.ts)
                            font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                            color: Th.timelineDayPillFg
                            leftPadding: Tokens.space5; rightPadding: Tokens.space5; topPadding: Tokens.space1; bottomPadding: Tokens.space1
                            background: Rectangle { color: Th.timelineDayPillBg; radius: height / 2 }
                        }
                    }

                    // 9.3: the NEW line — where you left off.
                    Item {
                        width: parent.width
                        visible: msgDelegate.isDivider
                        height: visible ? 18 : 0
                        Rectangle {
                            anchors.left: parent.left; anchors.right: newTag.left
                            anchors.rightMargin: Tokens.space3
                            anchors.verticalCenter: parent.verticalCenter
                            height: 1
                            // the token's alpha stays the item's opacity (docs/MIGRATING-THEME.md §3.8)
                            color: Qt.alpha(Th.timelineNewLineDivider, 1)
                            opacity: Th.timelineNewLineDivider.a
                        }
                        Controls.Label {
                            id: newTag
                            anchors.right: parent.right
                            anchors.rightMargin: Tokens.space2
                            anchors.verticalCenter: parent.verticalCenter
                            text: qsTr("NEW")
                            font.bold: true
                            font.pointSize: Kirigami.Theme.smallFont.pointSize * 0.85 * Th.textScale
                            color: Th.timelineNewLineFg
                        }
                    }

                    ChatBubble {
                        id: msgBubble
                        app: conv.app
                        width: parent.width
                        kbCurrent: msgView.activeFocus && msgView.kbIndex === msgDelegate.index
                        // 11.0 (GPU.md §2.6): in the viewport (not only in ListView's cache) — GIFs play only then
                        inView: msgDelegate.y + msgDelegate.height > msgView.contentY && msgDelegate.y < msgView.contentY + msgView.height
                        mine: msgDelegate.mine
                        grouped: msgDelegate.grouped
                        body: msgDelegate.modelData.body !== undefined ? msgDelegate.modelData.body : ""
                        sender: msgDelegate.modelData.sender !== undefined ? msgDelegate.modelData.sender : ""
                        senderName: conv._name(msgDelegate.modelData.senderName, msgDelegate.modelData.sender)
                        roleName: (conv.mRoleTags[msgDelegate.modelData.sender] || {}).name || ""     // 10.4 space tags
                        roleColor: (conv.mRoleTags[msgDelegate.modelData.sender] || {}).color || ""
                        formatted: msgDelegate.modelData.formatted !== undefined ? msgDelegate.modelData.formatted : ""
                        msgtype: msgDelegate.modelData.msgtype !== undefined ? msgDelegate.modelData.msgtype : "m.text"
                        media: msgDelegate.modelData.media !== undefined ? msgDelegate.modelData.media : ""
                        mediaFull: msgDelegate.modelData.mediaFull !== false   // ui-audit ws09 (absent = an older row: the file)
                        mediaBusy: conv.room ? String(conv.room.mediaBusy || "") : ""   // 10.1 (TH-MSG-13)
                        mimetype: msgDelegate.modelData.mimetype !== undefined ? msgDelegate.modelData.mimetype : ""
                        canOpen: msgDelegate.modelData.canOpen === true   // security review 2026-10-26 (viewer.rs)
                        durationMs: msgDelegate.modelData.durationMs !== undefined ? msgDelegate.modelData.durationMs : 0
                        voiceNote: msgDelegate.modelData.voice === true   // voice notes (MSC3245)
                        voiceProbe: voiceCtl.probe === true               // TINHAT_GUI_VOICEPROBE=1: the player logs its load
                        fileSize: msgDelegate.modelData.size !== undefined ? msgDelegate.modelData.size : 0
                        imageW: msgDelegate.modelData.w !== undefined ? msgDelegate.modelData.w : 0
                        imageH: msgDelegate.modelData.h !== undefined ? msgDelegate.modelData.h : 0
                        onImageClicked: (url, w, h, alt) => {
                            var h_ = (conv.host && conv.host.openLightbox) ? conv.host : conv.app   // 10.1 (TH-FLOAT-08)
                            if (h_ && h_.openLightbox) h_.openLightbox(url, w, h, alt)
                        }
                        onFullImageWanted: (id, shown) => conv._wantFull(id, shown, (conv.host && conv.host.openLightbox) ? conv.host : conv.app)
                        onMediaClicked: (id) => conv.room.openMedia(id)
                        onSaveRequested: (eventId, suggestedName) => conv.askSaveMedia(eventId, suggestedName)
                        onVideoPlayRequested: (id) => conv.room.resolveMedia(id)
                        resolvedMedia: conv.mResolvedMedia
                        embeds: msgDelegate.modelData.embeds !== undefined ? msgDelegate.modelData.embeds : []
                        onlyEmbed: msgDelegate.modelData.onlyEmbed === true
                        preview: msgDelegate.modelData.preview !== undefined ? msgDelegate.modelData.preview : null
                        calContainer: msgDelegate.modelData.calContainer !== undefined ? msgDelegate.modelData.calContainer : ""
                        calEvent: msgDelegate.modelData.calEvent !== undefined ? msgDelegate.modelData.calEvent : ""
                        themeShare: msgDelegate.modelData.themeShare !== undefined ? msgDelegate.modelData.themeShare : null
                        dice: msgDelegate.modelData.dice !== undefined ? msgDelegate.modelData.dice : null   // widgets W3
                        gameCard: msgDelegate.modelData.game !== undefined ? msgDelegate.modelData.game : null   // mini games v1 (§6.6)
                        gameRoomId: conv.room ? String(conv.room.roomId) : ""
                        poll: msgDelegate.modelData.poll !== undefined ? msgDelegate.modelData.poll : null   // widgets W3
                        onPollVote: (a) => conv.room.votePoll(msgDelegate.modelData.id, JSON.stringify(a))
                        onPollEnd: conv.room.endPoll(msgDelegate.modelData.id)
                        onCalendarClicked: (c, e) => { if (conv.app && conv.app.openCalendarEvent) conv.app.openCalendarEvent(c, e) }
                        onCalendarRsvp: (c, e, s) => { if (conv.app && conv.app.calendarRsvp) conv.app.calendarRsvp(c, e, s) }
                        reactions: msgDelegate.modelData.reactions !== undefined ? msgDelegate.modelData.reactions : []
                        receipts: msgDelegate.modelData.receipts !== undefined ? msgDelegate.modelData.receipts : []
                        replyToId: msgDelegate.modelData.replyTo !== undefined ? msgDelegate.modelData.replyTo : ""
                        replyToSender: msgDelegate.modelData.replyToSender !== undefined ? msgDelegate.modelData.replyToSender : ""
                        replyToSenderId: (msgDelegate.modelData.replyTo !== undefined && msgDelegate.modelData.replyToSender !== undefined) ? conv.senderOfEvent(msgDelegate.modelData.replyTo) : ""   // mini games v1
                        roomId: conv.room ? String(conv.room.roomId || "") : ""   // mini games v1: the sender's prestige rank server
                        replyToBody: msgDelegate.modelData.replyToBody !== undefined ? msgDelegate.modelData.replyToBody : ""
                        edited: msgDelegate.modelData.edited === true
                        redacted: msgDelegate.modelData.redacted === true
                        undecryptable: msgDelegate.modelData.undecryptable === true
                        hostView: msgView   // 10.1 (TH-MSG-21): so the hover bar knows when it is at the top
                        pending: msgDelegate.modelData.pending === true
                        txn: msgDelegate.modelData.txn !== undefined ? String(msgDelegate.modelData.txn) : ""
                        failed: msgDelegate.modelData.failed === true
                        sendError: msgDelegate.modelData.error !== undefined ? msgDelegate.modelData.error : ""
                        mentionsMe: msgDelegate.modelData.mentionsMe === true
                        pinned: msgDelegate.modelData.pinned === true
                        flash: conv.flashId.length > 0 && conv.flashId === msgDelegate.eventId
                        canPin: conv.mCanPin
                        eventId: msgDelegate.modelData.id !== undefined ? msgDelegate.modelData.id : ""
                        onReact: (key) => conv.room.react(msgDelegate.modelData.id, key)
                        onUnreact: (reactionId) => conv.room.unreact(reactionId)
                        onMenuRequested: conv._openMenuFor(msgDelegate.modelData, msgDelegate.mine)
                        onReplyRequested: conv.startReply(msgDelegate.modelData.id, msgDelegate.modelData.body || "", msgDelegate.modelData.senderName || "")
                        // threads (docs/THREADS.md): the summary under a root (main timeline only) + "Reply in thread"
                        canThread: conv._canThread(msgDelegate.modelData)
                        threadInfo: (conv.threadRoot.length === 0 && msgDelegate.modelData.thread) ? msgDelegate.modelData.thread : null
                        threadText: threadInfo ? (conv.threadTick, conv.room.threadSummaryText(threadInfo.count, threadInfo.lastName || "", threadInfo.lastTs)) : ""
                        threadLabel: threadInfo ? (conv.threadTick, conv.room.threadSummaryLabel(threadInfo.count, threadInfo.lastName || "", threadInfo.lastTs)) : ""
                        onThreadRequested: (opener) => conv.threadOpenRequested(msgDelegate.modelData.id, opener)
                        onEditRequested: conv.startEdit(msgDelegate.modelData.id, msgDelegate.modelData.body || "")
                        onMoreReactRequested: { conv.ctxMsgId = msgDelegate.modelData.id; reactPicker.open() }
                        onQuoteClicked: (id) => conv._jumpTo(id)
                        onRetryRequested: (txn) => conv.room.retrySend(txn)
                        onDiscardRequested: (txn) => conv.room.discardEcho(txn)
                        onPinRequested: (on) => conv.room.pinMessage(msgDelegate.modelData.id, on)
                        onAvatarClicked: (mxid) => conv.avatarActivated(mxid)
                        ts: msgDelegate.modelData.ts !== undefined ? msgDelegate.modelData.ts : 0
                        maxBubble: msgDelegate.maxBubble
                        avatarSource: msgDelegate.modelData.avatar !== undefined ? msgDelegate.modelData.avatar : ""
                    }
                }
            }

            // Empty / loading states. The host's EmptyState (furry-aware) when there is a host.
            // 10.1 (TH-TL-07): pinned to the viewport like the jump chip — as a plain child of the
            // ListView it was reparented into the (0-high) content item and centred on its top edge.
            RoomMissing { id: roomMissing }
            Loader {
                id: emptyLoader
                parent: msgView
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                // 10.1 (TH-CONV-09): not before the first live load has landed — the cached timeline
                // paints first, and a genuinely empty room says so only once that is known.
                active: msgView.count === 0 && !!conv.app && (conv._markerFrozen || conv.mBusy || conv.mStatus.length > 0)
                sourceComponent: EmptyState {
                    app: conv.app
                    // 10.5.2: still paging back to the first message is loading, not "No messages".
                    readonly property bool _loading: conv.mBusy || msgView.fillingEmpty
                    loading: _loading
                    // 10.1 (TL-06): a load that FAILED is not an empty room.
                    // a link to a room this account isn't in (RoomMissing.qml; the web's roomMissing.ts says the same)
                    readonly property bool _missing: roomMissing.isMissing(conv.mStatus)
                    iconName: conv.mStatus.length > 0 && !_missing ? "network-disconnect-symbolic" : (conv.waitingFor.length > 0 ? "contact-new-symbolic" : "dialog-messages-symbolic")
                    title: _loading ? "" : (_missing ? roomMissing.title : conv.mStatus.length > 0 ? qsTr("Couldn't load this conversation") : (conv.waitingFor.length > 0 ? conv.waitingFor : qsTr("No messages")))
                    explanation: _loading ? "" : (conv.mStatus.length > 0 ? conv.mStatus : (conv.waitingFor.length > 0 ? conv.waitingExplain : qsTr("Say something to get started.")))
                    // QOL A29.0 / A29.3: the loading state says what loads; a failed load is no dead end (a missing room has
                    // its own way back instead of Try again)
                    loadingLabel: "Loading messages…"
                    actionText: !_loading && conv.mStatus.length > 0 && !_missing ? qsTr("Try again") : ""
                    onActionClicked: { conv.room.refresh() }
                    action: _missing && conv.primary ? missingBack : null
                }
            }
            Component {
                id: missingBack
                ThButton {
                    app: conv.app
                    text: roomMissing.button
                    onClicked: { conv.app.settings.applyUiPref("last-room", ""); conv.app.roomShown = false }
                }
            }
            Controls.Label {
                parent: msgView   // 10.1 (TH-TL-07)
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: msgView.count === 0 && !conv.mBusy && !conv.app
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                color: Th.timelineEmptyFg
                text: qsTr("No messages yet — say something.")
            }
            ThBusyIndicator {   // 11.0 (GPU.md §2.5): still
                parent: msgView   // 10.1 (TH-TL-07)
                anchors.centerIn: parent
                running: msgView.count === 0 && conv.mBusy && !conv.app
                visible: running
                size: 48
            }
        }

        Kirigami.Separator { Layout.fillWidth: true }

        // 9.3: the typing notice in a FIXED-height strip. It used to be an animated row whose
        // height went 0 → 18 → 0 every time anyone started or stopped typing — and every change
        // resized the timeline (the "chat bounces while someone types" report). Nothing
        // moves: only the text fades. 10.1.2: ABOVE the composer now (was under it) so
        // the box can sit level with the rail's + and the room-list footer card.
        Item {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing + 4
            Layout.rightMargin: Kirigami.Units.smallSpacing
            Layout.topMargin: 1
            implicitHeight: Math.max(14, typingLabel.implicitHeight)   // 10.0.3: ≥ the 14 px above the composer box; 10.1 (TL-18): never shorter than its own text
            RowLayout {
                anchors.fill: parent
                spacing: Kirigami.Units.smallSpacing
                opacity: conv.mTyping.length > 0 ? 1 : 0
                Behavior on opacity { NumberAnimation { duration: Motion.durSlow } }
                Row {
                    id: typingDots
                    Layout.alignment: Qt.AlignVCenter
                    spacing: 3
                    // 11.0 (GPU.md §2.2, R6 — the web's TypingStrip): STATIC dots. The lit one moves ONE step only when
                    // the typing state changes (someone starts or stops typing), as a `dur` transition while the motion
                    // switch is on — never on a timer (it stepped every 400 ms for as long as anyone typed). The strip
                    // appearing lights the first dot.
                    property int phase: 0
                    readonly property string who: conv.mTyping.join("\n")
                    property string _prevWho: ""
                    onWhoChanged: {
                        var was = typingDots._prevWho
                        typingDots._prevWho = typingDots.who
                        if (typingDots.who.length === 0) return      // stopped: the strip fades out as it is
                        typingDots.phase = was.length > 0 ? (typingDots.phase + 1) % 3 : 0
                    }
                    Repeater {
                        model: 3
                        delegate: Rectangle {
                            required property int index
                            width: 5; height: 5; radius: 2.5
                            anchors.verticalCenter: parent.verticalCenter
                            color: Th.typingDot
                            opacity: index === typingDots.phase ? 1.0 : 0.35
                            Behavior on opacity { NumberAnimation { duration: Motion.dur } }
                        }
                    }
                }
                Controls.Label {
                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                    id: typingLabel
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    text: {
                        var t = conv.mTyping
                        if (t.length === 0) return ""
                        if (t.length === 1) return t[0] + " is typing…"
                        if (t.length === 2) return t[0] + " and " + t[1] + " are typing…"
                        var rest = t.length - 2
                        return t[0] + ", " + t[1] + " and " + rest + (rest === 1 ? " other are typing…" : " others are typing…")
                    }
                    color: Th.typingFg
                    font.italic: true
                    font.pointSize: Kirigami.Theme.smallFont.pointSize * 0.95 * Th.textScale
                }
            }
        }

        // 11.0 (islands C6/C7): the composer section sits here, under the timeline — or in the composer island (composerHost)
        Item {
            id: composerSlot
            Layout.fillWidth: true
            Layout.preferredHeight: conv._inIsland ? 0 : composerSection.implicitHeight
        }

    }

    ColumnLayout {
        id: composerSection
        parent: conv.composerHost ? conv.composerHost : composerSlot
        anchors.fill: parent
        spacing: 0
        visible: !conv.hidden

            // Reply / edit context bar. Height animates so it slides in rather than snapping the
            // footer; `visible: implicitHeight > 0` takes it out of the layout at rest.
            Rectangle {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.smallSpacing
                Layout.rightMargin: Kirigami.Units.smallSpacing
                Layout.topMargin: conv.composing ? Kirigami.Units.smallSpacing : 0
                clip: true
                visible: implicitHeight > 0
                implicitHeight: conv.composing ? ctxBarRow.implicitHeight + Kirigami.Units.smallSpacing : 0
                opacity: conv.composing ? 1 : 0
                Behavior on implicitHeight { NumberAnimation { duration: Motion.durSlow; easing.type: Easing.OutCubic } }
                Behavior on opacity { NumberAnimation { duration: Motion.dur } }
                color: Th.replyBg
                radius: Tokens.radiusSm
                RowLayout {
                    id: ctxBarRow
                    anchors.fill: parent
                    anchors.leftMargin: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing
                    Rectangle { width: 3; Layout.fillHeight: true; radius: 1.5; color: Th.replyStripe }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            text: conv.editToId.length > 0 ? qsTr("Editing message") : ("Replying to " + (conv.replyToName.length > 0 ? conv.replyToName : "a message"))
                            color: Th.replyTitleFg
                            font.bold: true
                            font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                        }
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            Layout.fillWidth: true
                            text: conv.editToId.length > 0 ? conv.editToBody : conv.replyToBody
                            color: Th.replyBodyFg
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                        }
                    }
                    ThToolButton {
                        icon.name: "window-close-symbolic"
                        Controls.ToolTip.text: "Cancel (Esc)"
                        Controls.ToolTip.visible: hovered
                        Controls.ToolTip.delay: Tokens.tipDelay
                        // L1 A09.0: the ✕ does what Escape does: drop the reply/edit target, keep the typed text
                        // and the staged files (it used to wipe both on one click)
                        onClicked: { conv.cancelTarget(); composer.forceActiveFocus() }
                    }
                }
            }

            // 9.3: staged attachments strip.
            Flow {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.smallSpacing
                Layout.rightMargin: Kirigami.Units.smallSpacing
                Layout.topMargin: visible ? Kirigami.Units.smallSpacing : 0
                visible: conv.staged.length > 0
                spacing: Tokens.space3
                Repeater {
                    model: conv.staged
                    delegate: Rectangle {
                        required property var modelData
                        required property int index
                        width: modelData.isImage ? 96 : Math.min(240, fileChip.implicitWidth + 40)
                        height: modelData.isImage ? 96 : 40
                        radius: Tokens.radius
                        color: Th.composerStagedBg
                        border.width: 1
                        border.color: Th.composerStagedBorder
                        clip: true
                        Image {
                            anchors.fill: parent
                            anchors.margins: 3
                            visible: modelData.isImage
                            source: modelData.isImage ? modelData.url : ""
                            fillMode: Image.PreserveAspectCrop
                            asynchronous: true
                            sourceSize.width: 192
                            autoTransform: true
                        }
                        RowLayout {
                            id: fileChip
                            anchors.fill: parent
                            anchors.leftMargin: Tokens.space4; anchors.rightMargin: 30
                            visible: !modelData.isImage
                            spacing: Tokens.space3
                            Kirigami.Icon { source: "document-send-symbolic"; Layout.preferredWidth: 18; Layout.preferredHeight: 18 }
                            Controls.Label { textFormat: Text.PlainText; Layout.fillWidth: true; text: modelData.name; elide: Text.ElideMiddle; color: Th.composerStagedFg; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale }
                            Controls.Label { textFormat: Text.PlainText; visible: text.length > 0; text: conv.fmtSize(modelData.size); color: Th.composerStagedFg; opacity: 0.7; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale }
                        }
                        Rectangle {
                            anchors.top: parent.top; anchors.right: parent.right; anchors.margins: 3
                            width: 20; height: 20; radius: 10
                            color: Th.composerStagedRemoveBg
                            ThIcon { anchors.centerIn: parent; width: 12; height: 12; app: conv.app; name: "window-close-symbolic"; color: Th.composerStagedRemoveIcon; isMask: true }
                            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: conv.unstage(index) }
                        }
                        Controls.ToolTip.text: modelData.name + (conv.fmtSize(modelData.size).length > 0 ? " · " + conv.fmtSize(modelData.size) : "")
                        Controls.ToolTip.visible: chipHover.hovered
                        Controls.ToolTip.delay: Tokens.tipDelay
                        HoverHandler { id: chipHover }
                    }
                }
            }

            // ---- voice notes: the recorder / review row replaces the composer box while a voice draft exists ----
            VoiceRecorderRow {
                id: voiceRow
                app: conv.app
                conv: conv
                vs: conv.vs
                visible: conv.vnActive
                Layout.fillWidth: true
                Layout.leftMargin: conv._islandBox ? 0 : Kirigami.Units.smallSpacing
                Layout.rightMargin: conv._islandBox ? 0 : Kirigami.Units.smallSpacing
                Layout.topMargin: (conv.composing || conv.staged.length > 0) ? 4 : 1
                Layout.bottomMargin: conv._islandBox ? 0 : 9
            }

            // ---- Composer box: the toolbar (attach + emoji + GIF + Send) and the input. ----
            Rectangle {
                id: composerBox
                visible: !conv.vnActive
                // 10.0.3 gate hook: --tinhat-layoutlog prints where the box sits relative to the window.
                Timer {
                    interval: 2500; running: Qt.application.arguments.indexOf("--tinhat-layoutlog") >= 0
                    onTriggered: {
                        var w = composerBox.Window.window
                        var top = composerBox.mapToItem(null, 0, 0).y, bot = top + composerBox.height
                        var convBot = conv.mapToItem(null, 0, conv.height).y
                        console.log("[layout] window h=" + (w ? w.height : -1) + " conv bottom=" + Math.round(convBot)
                                    + " composer top=" + Math.round(top) + " bottom=" + Math.round(bot)
                                    + " (below composer: conv " + Math.round(convBot - bot) + " px, window " + Math.round((w ? w.height : 0) - bot) + " px)")
                    }
                }
                Layout.fillWidth: true
                Layout.leftMargin: conv._islandBox ? 0 : Kirigami.Units.smallSpacing
                Layout.rightMargin: conv._islandBox ? 0 : Kirigami.Units.smallSpacing
                // 10.1.2: the box sits 9 px off the window edge — level with the rail's + disc and
                // the room-list footer card (everything on the bottom row sits 9 px up). The typing strip
                // that used to sit under it (10.0.3 centred the box between divider and edge) is above it
                // now; with the reply/edit bar or staged files showing, the box hugs them.
                Layout.topMargin: (conv.composing || conv.staged.length > 0) ? 4 : 1
                Layout.bottomMargin: conv._islandBox ? 0 : 9
                // islands C2 (ISLANDS-ARCH §4.2): a whole number of pixels at 1-3 lines (the dock host measures it)
                implicitHeight: Math.ceil(composerGrid.implicitHeight) + 8
                radius: Tokens.radiusLg
                // 9.3: a real field in Legacy too — the Basic style (Windows, the rig) draws no frame,
                // so the composer was a bare placeholder line floating over the typing strip.
                color: conv._islandBox ? "transparent" : Th.composerBg
                border.width: conv._islandBox ? 0 : 1
                border.color: composer.activeFocus ? Th.composerBorderFocus : Th.composerBorder
                Behavior on border.color { ColorAnimation { duration: Motion.dur } }
            // 9.4: ONE row — [+] [the input, growing up to 8 lines] [emoji] [GIF] [soundboard] [pins]
            // [Send], the buttons riding the bottom line (Discord's shape). Was: a toolbar row above
            // the input.
            RowLayout {
                id: composerGrid
                anchors.fill: parent
                anchors.margins: Tokens.space2
                spacing: Tokens.space1

                // 11.0 buttons: the composer's left row (composer.start: the + by default) — a one-row grid in the
                // composer's first cell; the row's order places the composer's own buttons (Layout.column), anything
                // else is an ActionButton (generics). Right-click → "Edit buttons…".
                GridLayout {
                    Layout.alignment: Qt.AlignBottom
                    visible: crowStart.cells.length > 0
                    rows: 1
                    rowSpacing: 0
                    columnSpacing: 0
                    TapHandler { acceptedButtons: Qt.RightButton; onTapped: conv.openRowMenu(crowStart, "Message box — left") }
                    ThToolButton {
                        Layout.row: 0; Layout.column: Math.max(0, crowStart.colOf("composer.attach"))
                        visible: crowStart.shows("composer.attach")
                        app: conv.app
                        iconName: "list-add-symbolic"
                        tip: qsTr("Attach a file or image (or drag one into the chat)")
                        enabled: conv.room && conv.room.roomId.length > 0
                        onClicked: attachDialog.open()
                    }
                    Repeater {
                        model: crowStart.generics
                        delegate: ActionButton {
                            required property var modelData
                            Layout.row: 0
                            Layout.column: modelData.col
                            app: conv.app
                            item: modelData.item
                            rowStyle: crowStart.result.style
                            rowScale: crowStart.result.scale
                            onRun: (anchor) => crowStart.run(modelData.item, anchor, { handler: conv.composerHandler(modelData.item.a) })
                            onHold: (anchor, down) => crowStart.run(modelData.item, anchor, { hold: down ? "down" : "up" })
                        }
                    }
                }
            // ---- Composer (multiline; Enter sends, Shift+Enter newline) ----
            Controls.ScrollView {
                Controls.ScrollBar.vertical: FoxScrollBar {}
                Layout.fillWidth: true
                Layout.minimumWidth: Kirigami.Units.gridUnit * 8   // 10.1 (TH-CONV-12): the input wins the shrink fight
                Layout.maximumHeight: Kirigami.Units.gridUnit * 8
                Controls.TextArea {
                    id: composer
                    // ENGINE.md §10: the theme's chat font (type.chat, else type.ui) — the message you write
                    font.family: Th.fontChat.length > 0 ? Th.fontChat : Qt.application.font.family
                    color: palette.text
                    placeholderTextColor: palette.placeholderText
                    Component.onCompleted: { background = null; leftPadding = 10; rightPadding = 10; topPadding = 7; bottomPadding = 6 }
                    // ws10b spell check (docs/SPELLCHECK.md): ComposerSpellCheck draws the underline and owns the menu on every
                    // style (its right-button area takes the press before the Basic/Fusion stock menu or Breeze's own can open;
                    // it switches Qt 6.9+'s stock menu off with a Qt-6.8-safe Binding, see there). The Breeze
                    // style's own Sonnet highlighter stays off even when KDE's "spell check by default" is on.
                    Kirigami.SpellCheck.enabled: false
                    ComposerSpellCheck {
                        id: composerSpell
                        anchors.fill: parent
                        target: composer
                        app: conv.app
                        pasteHandler: function () { return conv.pasteAttachments() }
                        mentionNames: composer._mentions.map(function (m) { return m.name })
                    }
                    property bool _typingActive: false
                    // @mentions picked from autocomplete: [{name, userId}].
                    property var _mentions: []
                    property int _mentionStart: -1
                    // 9.3: :emoji: autocomplete.
                    property int _emojiStart: -1
                    function _mxLocalpart(mx) { return ("" + mx).replace(/^@/, "").split(":")[0] }
                    // A "@partial" token at the cursor opens the member list; a ":partial" (2+ chars)
                    // opens the emoji list. Picking inserts the full thing plus a space, which
                    // dismisses the popup.
                    function _updateMention() {
                        var c = composer.cursorPosition
                        var pre = composer.text.substring(0, c)
                        var m = pre.match(/(?:^|\s)@([^\s@]*)$/)
                        if (m && conv.room && conv.room.roomId.length > 0) {
                            emojiPopup.close()
                            composer._mentionStart = c - m[1].length - 1
                            var q = m[1].toLowerCase()
                            var list = (conv.mMembers || []).filter(function (mem) {
                                if (mem.membership && mem.membership !== "join") return false   // 10.1 (TH-GAP-12): not the invited / banned
                                return (("" + (mem.name || "")).toLowerCase().indexOf(q) !== -1)
                                    || (composer._mxLocalpart(mem.mxid).toLowerCase().indexOf(q) !== -1)
                            }).slice(0, 8)
                            if ("room".indexOf(q) === 0 && q.length > 0) list.unshift({ name: "room", mxid: "@room", room: true })
                            mentionList.model = list
                            if (mentionList.model.length > 0) {
                                mentionList.currentIndex = 0
                                if (!mentionPopup.visible) mentionPopup.open()
                            } else mentionPopup.close()
                            return
                        }
                        mentionPopup.close()
                        var e = pre.match(/(?:^|\s):([a-z0-9_+-]{2,})$/i)
                        if (e) {
                            composer._emojiStart = c - e[1].length - 1
                            var eq = e[1].toLowerCase()
                            var all = bubbleEmojiPicker.allEmojis || []
                            var hits = []
                            for (var i = 0; i < all.length && hits.length < 8; i++) {
                                var k = all[i].k
                                if (k.indexOf(eq) === 0 || k.indexOf(" " + eq) !== -1) hits.push(all[i])
                            }
                            emojiList.model = hits
                            if (hits.length > 0) {
                                emojiList.currentIndex = 0
                                if (!emojiPopup.visible) emojiPopup.open()
                            } else emojiPopup.close()
                        } else emojiPopup.close()
                    }
                    function _pickMention(member) {
                        var c = composer.cursorPosition
                        var before = composer.text.substring(0, composer._mentionStart)
                        var after = composer.text.substring(c)
                        var ins = "@" + member.name + " "
                        composer.text = before + ins + after
                        composer.cursorPosition = (before + ins).length
                        if (member.room !== true) {
                            var arr = composer._mentions
                            arr.push({ name: member.name, userId: member.mxid })
                            composer._mentions = arr
                        }
                        mentionPopup.close()
                        composer.forceActiveFocus()
                    }
                    function _pickEmoji(item) {
                        var c = composer.cursorPosition
                        var before = composer.text.substring(0, composer._emojiStart)
                        var after = composer.text.substring(c)
                        var ins = item.e + " "
                        composer.text = before + ins + after
                        composer.cursorPosition = (before + ins).length
                        emojiPopup.close()
                        composer.forceActiveFocus()
                    }
                    // 9.3: Up in an empty composer edits your last message (Discord / Slack).
                    function _editLastMine() {
                        for (var i = conv.mMessages.length - 1; i >= 0; i--) {
                            var m = conv.mMessages[i]
                            if (m.sender === conv.myId && m.echo !== true && m.redacted !== true
                                && (m.msgtype === "m.text" || m.msgtype === "m.emote" || m.msgtype === undefined)) {
                                conv.startEdit(m.id, m.body || "")
                                return true
                            }
                        }
                        return false
                    }
                    wrapMode: TextEdit.Wrap
                    placeholderText: conv.editToId.length > 0 ? qsTr("Edit your message…")
                        : (conv.replyToId.length > 0 ? qsTr("Reply…") : (conv.threadRoot.length > 0 ? qsTr("Reply in thread…") : "Message " + conv._shownName))
                    // a11y pass: a screen reader names the field after what it is for (the web's aria-label)
                    Accessible.name: placeholderText
                    Keys.onUpPressed: (event) => {
                        if (mentionPopup.visible && mentionList.count > 0) {
                            mentionList.currentIndex = (mentionList.currentIndex - 1 + mentionList.count) % mentionList.count
                            event.accepted = true
                        } else if (emojiPopup.visible && emojiList.count > 0) {
                            emojiList.currentIndex = (emojiList.currentIndex - 1 + emojiList.count) % emojiList.count
                            event.accepted = true
                        } else if (composer.text.length === 0 && conv.editToId.length === 0) {
                            event.accepted = composer._editLastMine()
                        } else event.accepted = false
                    }
                    Keys.onDownPressed: (event) => {
                        if (mentionPopup.visible && mentionList.count > 0) {
                            mentionList.currentIndex = (mentionList.currentIndex + 1) % mentionList.count
                            event.accepted = true
                        } else if (emojiPopup.visible && emojiList.count > 0) {
                            emojiList.currentIndex = (emojiList.currentIndex + 1) % emojiList.count
                            event.accepted = true
                        } else event.accepted = false
                    }
                    Keys.onTabPressed: (event) => {
                        if (mentionPopup.visible && mentionList.count > 0) {
                            composer._pickMention(mentionList.model[mentionList.currentIndex]); event.accepted = true
                        } else if (emojiPopup.visible && emojiList.count > 0) {
                            composer._pickEmoji(emojiList.model[emojiList.currentIndex]); event.accepted = true
                        } else composer._tabOut(event, true)
                    }
                    // a11y pass: Tab / Shift+Tab LEAVE the composer, like the web's message field. A TextArea types a tab
                    // character instead, and the composer has the focus whenever a room opens — the keyboard could
                    // never leave it (a keyboard trap: the room header, the message list, the nav were unreachable).
                    Keys.onBacktabPressed: (event) => composer._tabOut(event, false)
                    function _tabOut(event, forward) {
                        var next = composer.nextItemInFocusChain(forward)
                        if (next && next !== composer) { next.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason); event.accepted = true }
                        else event.accepted = false
                    }
                    Keys.onEscapePressed: {
                        if (mentionPopup.visible) mentionPopup.close()
                        else if (emojiPopup.visible) emojiPopup.close()
                        // 10.1 (TH-CONV-04): Escape cancels the reply/edit TARGET only — never the text you
                        // typed or the files you staged (L1 A09.0: so does the reply bar's ✕; a thumbnail's
                        // ✕ removes that file). Leaving an edit gives back the draft it set aside (A09.1);
                        // leaving a reply keeps what you wrote.
                        else if (conv.composing) conv.cancelTarget()
                        else msgView.jumpToLatest()   // Discord: Esc = back to the newest, mark read
                    }
                    Keys.onPressed: (event) => {
                        if (event.key === Qt.Key_PageUp) { msgView.pageBy(-1); event.accepted = true }
                        else if (event.key === Qt.Key_PageDown) { msgView.pageBy(1); event.accepted = true }
                        else if (event.matches(StandardKey.Paste)) { if (conv.pasteAttachments()) event.accepted = true }
                        // ws10b: the Menu key / Shift+F10 open the composer's menu (spelling suggestions) at the caret
                        else if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) { composerSpell.openAtCaret(); event.accepted = true }
                    }
                    Keys.onReturnPressed: (event) => composer._enter(event)
                    Keys.onEnterPressed: (event) => composer._enter(event)
                    function _enter(event) {
                        if (mentionPopup.visible && mentionList.count > 0) {
                            composer._pickMention(mentionList.model[mentionList.currentIndex]); event.accepted = true
                        } else if (emojiPopup.visible && emojiList.count > 0) {
                            composer._pickEmoji(emojiList.model[emojiList.currentIndex]); event.accepted = true
                        } else if (event.modifiers & Qt.ShiftModifier) { event.accepted = false }
                        else { event.accepted = true; conv.sendComposer() }
                    }
                    onTextChanged: { conv.composerTextChanged(); composer._updateMention() }

                    // @mention autocomplete — focus:false so typing stays in the composer.
                    ThPopup {
                        id: mentionPopup
                        focus: false
                        y: -height - 4
                        x: 0
                        width: 280
                        height: Math.min(Math.max(mentionList.count, 1) * 34 + 8, 210)
                        padding: Tokens.space2
                        closePolicy: Controls.Popup.CloseOnPressOutside
                        background: Rectangle { color: Th.composerAutocompleteBg; border.color: Th.composerAutocompleteBorder; border.width: 1; radius: Tokens.radius }
                        ListView {
                            id: mentionList
                            Controls.ScrollBar.vertical: FoxScrollBar {}
                            anchors.fill: parent
                            clip: true
                            model: []
                            delegate: Controls.ItemDelegate {
                                required property var modelData
                                required property int index
                                width: ListView.view ? ListView.view.width : 0
                                height: 34
                                highlighted: ListView.isCurrentItem
                                onClicked: composer._pickMention(modelData)
                                contentItem: RowLayout {
                                    spacing: Tokens.space3
                                    Avatar {
                                        app: conv.app; size: 24
                                        name: modelData.name !== undefined ? modelData.name : ""
                                        seed: modelData.mxid !== undefined ? modelData.mxid : (modelData.name !== undefined ? modelData.name : "")
                                        imageSource: modelData.avatar !== undefined ? modelData.avatar : ""
                                    }
                                    PrestigeToken {   // mini games v1: 4 px before the name (the row's 6 less 2)
                                        mxid: modelData.room === true || modelData.mxid === undefined ? "" : String(modelData.mxid)
                                        roomId: conv.room ? String(conv.room.roomId || "") : ""
                                        gap: false
                                        Layout.rightMargin: -2
                                    }
                                    Controls.Label {
                                        textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                        Layout.fillWidth: true
                                        text: modelData.room === true ? qsTr("@room — everyone here") : (modelData.name !== undefined ? modelData.name : "")
                                        color: Th.composerAutocompleteFg
                                        elide: Text.ElideRight
                                    }
                                }
                            }
                            FoxWheel {}
                        }
                    }
                    // 9.3: :emoji: autocomplete.
                    ThPopup {
                        id: emojiPopup
                        focus: false
                        y: -height - 4
                        x: 0
                        width: 260
                        height: Math.min(Math.max(emojiList.count, 1) * 30 + 8, 250)
                        padding: Tokens.space2
                        closePolicy: Controls.Popup.CloseOnPressOutside
                        background: Rectangle { color: Th.composerAutocompleteBg; border.color: Th.composerAutocompleteBorder; border.width: 1; radius: Tokens.radius }
                        ListView {
                            id: emojiList
                            Controls.ScrollBar.vertical: FoxScrollBar {}
                            anchors.fill: parent
                            clip: true
                            model: []
                            delegate: Controls.ItemDelegate {
                                required property var modelData
                                required property int index
                                width: ListView.view ? ListView.view.width : 0
                                height: 30
                                highlighted: ListView.isCurrentItem
                                onClicked: composer._pickEmoji(modelData)
                                contentItem: RowLayout {
                                    spacing: Tokens.space4
                                    Controls.Label { textFormat: Text.PlainText; text: modelData.e; font.pixelSize: Th.px(18) }
                                    Controls.Label {
                                        textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                        Layout.fillWidth: true
                                        text: ":" + String(modelData.k).split(" ")[0] + ":"
                                        color: Th.composerAutocompleteHintFg
                                        elide: Text.ElideRight
                                        font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale
                                    }
                                }
                            }
                            FoxWheel {}
                        }
                    }
                }
                FoxWheel {}
            }
            // 11.0 buttons: the composer's right row (composer.end) — a one-row GridLayout (was a RowLayout; the same
            // geometry) so the row's order places the composer's own buttons; anything else is an ActionButton.
            GridLayout {
                Layout.alignment: Qt.AlignBottom
                rows: 1
                rowSpacing: 0
                columnSpacing: 0
                TapHandler { acceptedButtons: Qt.RightButton; onTapped: conv.openRowMenu(crowEnd, "Message box — right") }

                ThToolButton {
                    id: bubbleEmojiButton
                    Layout.row: 0; Layout.column: Math.max(0, crowEnd.colOf("composer.emoji"))
                    visible: crowEnd.shows("composer.emoji")
                    app: conv.app
                    iconName: "face-smile-symbolic"
                    tip: qsTr("Insert emoji (type :name: for quick search)")
                    onClicked: conv.openPopupAt(bubbleEmojiPicker, bubbleEmojiButton)
                    EmojiPicker {
                        id: bubbleEmojiPicker
                        app: conv.app
                        y: -height - 6
                        x: conv.popupX(parent, width)
                        // 10.1 (TH-CONV-15): stays open across picks (its search keeps focus);
                        // Escape or a click on the composer closes it and hands focus back.
                        stayOpen: true
                        onPicked: (emoji) => composer.insert(composer.cursorPosition, emoji)
                        onClosed: composer.forceActiveFocus()
                    }
                }

                ThToolButton {   // 10.1 (TH-CONV-06): the house button (it was a raw ToolButton showing bold text "GIF")
                    id: bubbleGifButton
                    Layout.row: 0; Layout.column: Math.max(0, crowEnd.colOf("composer.gif"))
                    app: conv.app
                    iconName: "image-x-generic"
                    label: qsTr("GIF")
                    visible: crowEnd.shows("composer.gif") && conv.gif !== null
                    tip: qsTr("Send a GIF")
                    onClicked: conv.openGifAt(bubbleGifButton)
                    ThPopup {
                        id: bubbleGifPopup
                        y: -height - 6
                        x: conv.popupX(parent, width)
                        width: 430   // 10.1 (TH-VIS-05): three columns, not two clipped ones
                        height: 430
                        padding: Tokens.space4
                        modal: false
                        focus: true
                        closePolicy: Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnPressOutside
                        // Do NOT clear() the SHARED GifController on close — it also backs every other
                        // popup. We just stop mirroring while hidden; on reopen search("") repopulates.
                        onClosed: { bubbleGifPopup.gifs = []; bubbleGifPopup._gifsRaw = "" }
                        property var gifs: []
                        property string _gifsRaw: ""
                        Timer {
                            interval: 150
                            running: bubbleGifPopup.visible && conv.gif !== null
                            repeat: true
                            onTriggered: {
                                if (!conv.gif) return
                                if (conv.gif.resultsJson !== bubbleGifPopup._gifsRaw) {
                                    bubbleGifPopup._gifsRaw = conv.gif.resultsJson
                                    bubbleGifPopup.gifs = bubbleGifPopup._gifsRaw.length > 0 ? JSON.parse(bubbleGifPopup._gifsRaw) : []
                                }
                            }
                        }
                        background: Rectangle {
                            color: Th.gifBg
                            border.color: Th.gifBorder
                            border.width: 1
                            radius: Tokens.radiusMd
                        }
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Tokens.space3
                            Kirigami.SearchField {
                                id: bubbleGifSearch
                                Layout.fillWidth: true
                                placeholderText: qsTr("Search GIFs…")
                                Kirigami.Theme.inherit: false
                                Kirigami.Theme.backgroundColor: Th.gifSearchBg
                                Kirigami.Theme.textColor: Th.gifSearchFg
                                palette.base: Th.gifSearchBg
                                palette.text: Th.gifSearchFg
                                palette.placeholderText: Th.gifSearchPlaceholder
                                palette.highlight: Th.gifSearchBorderFocus
                                color: Th.gifSearchFg
                                placeholderTextColor: Th.gifSearchPlaceholder
                                onTextChanged: if (conv.gif) conv.gif.search(text)
                            }
                            GridView {
                                id: bubbleGifGrid
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                clip: true
                                cellWidth: Math.floor((width - 14) / 3)   // 10.1 (TH-VIS-05): three across, bar reserved
                                cellHeight: 100
                                model: bubbleGifPopup.gifs
                                Controls.ScrollBar.vertical: FoxScrollBar { app: conv.app }
                                delegate: Item {
                                    required property var modelData
                                    width: bubbleGifGrid.cellWidth
                                    height: bubbleGifGrid.cellHeight
                                    Rectangle {
                                        anchors.fill: parent
                                        anchors.margins: 3
                                        radius: Tokens.radiusSm
                                        clip: true
                                        color: Th.gifTileBg
                                        Kirigami.ShadowedImage {
                                            anchors.fill: parent
                                            radius: 6
                                            color: "transparent"
                                            fillMode: Image.PreserveAspectCrop
                                            source: (modelData.preview !== undefined) ? modelData.preview : ""
                                            asynchronous: true
                                        }
                                        MouseArea {
                                            anchors.fill: parent
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: {
                                                if (conv.gif && conv.room && conv.room.roomId.length > 0)
                                                    conv.gif.pick(conv.room.roomId, modelData.url)
                                                bubbleGifPopup.close()
                                            }
                                        }
                                    }
                                }
                                FoxWheel {}
                            }
                            Controls.Label {
                                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                visible: bubbleGifPopup.gifs.length === 0
                                text: (conv.gif && conv.gif.loading) ? qsTr("Loading…")
                                    : (conv.gif && conv.gif.error.length > 0 ? conv.gif.error : qsTr("No GIFs"))
                                color: Th.gifStatusFg
                                font.pixelSize: Math.round(Kirigami.Theme.smallFont.pixelSize * Th.textScale)
                            }
                            // QOL A08.5: a failed load is no dead end (the same search again)
                            ThButton {
                                id: gifRetry
                                Layout.alignment: Qt.AlignHCenter
                                app: conv.app
                                flat: true
                                visible: bubbleGifPopup.gifs.length === 0 && !!conv.gif && !conv.gif.loading && conv.gif.error.length > 0
                                text: "Try again"
                                onClicked: conv.gif.search(bubbleGifSearch.text)
                            }
                            Controls.Label {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignRight
                                text: qsTr("Powered by GIPHY")
                                color: Qt.alpha(Th.gifCreditFg, 1)   // the token's alpha is the item's opacity (§3.8)
                                opacity: Th.gifCreditFg.a
                                font.pointSize: Kirigami.Theme.smallFont.pointSize * 0.85 * Th.textScale
                            }
                        }
                    }
                }

                // The soundboard — one of the most-used things, so it sits in the composer.
                ThToolButton {
                    Layout.row: 0; Layout.column: Math.max(0, crowEnd.colOf("soundboard.open"))
                    visible: crowEnd.shows("soundboard.open") && conv.showSoundboard && !!conv.app && !!conv.app.soundboardCtl && !!conv.app.soundboardPanel
                    opacity: crowEnd.dimmed("soundboard.open") ? 0.5 : 1
                    app: conv.app
                    iconName: "audio-speakers-symbolic"
                    tip: qsTr("Soundboard — Ctrl+Shift+S")
                    enabled: conv.room && conv.room.roomId.length > 0
                    onClicked: { conv.app.soundboardCtl.refresh(conv.room.roomId); conv.app.soundboardPanel.openOrRaise() }
                }

                // 9.3: pinned messages, when there are any.
                ThToolButton {
                    id: pinnedButton
                    Layout.row: 0; Layout.column: Math.max(0, crowEnd.colOf("room.pinned.open"))
                    visible: crowEnd.shows("room.pinned.open") && conv.pinnedCount > 0
                    text: LinkGate.plain("📌 " + conv.pinnedCount)
                    display: Controls.AbstractButton.TextOnly
                    Controls.ToolTip.text: qsTr("Pinned messages")
                    Controls.ToolTip.visible: hovered
                    Controls.ToolTip.delay: Tokens.tipDelay
                    onClicked: conv.openPopupAt(pinnedPopup, pinnedButton)
                    ThPopup {
                        id: pinnedPopup
                        y: -height - 6
                        x: conv.popupX(parent, width)
                        width: 360
                        height: Math.min(420, pinnedList.contentHeight + 46)
                        padding: Tokens.space4
                        modal: false
                        focus: true
                        closePolicy: Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnPressOutside
                        background: Rectangle { color: Th.composerPinnedBg; border.color: Th.composerPinnedBorder; border.width: 1; radius: Tokens.radiusMd }
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Tokens.space2
                            Controls.Label { text: qsTr("Pinned messages"); color: Th.composerPinnedTitleFg; font.bold: true }
                            ListView {
                                id: pinnedList
                                Controls.ScrollBar.vertical: FoxScrollBar {}
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                clip: true
                                model: conv.mPinned
                                spacing: Tokens.space2
                                delegate: Rectangle {
                                    required property var modelData
                                    width: ListView.view ? ListView.view.width : 0
                                    height: pinCol.implicitHeight + 12
                                    radius: Tokens.radiusSm
                                    color: pinMa.containsMouse ? Th.composerPinnedRowBgHover : "transparent"
                                    ColumnLayout {
                                        id: pinCol
                                        anchors.left: parent.left; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                                        anchors.margins: Tokens.space3
                                        spacing: 1
                                        RowLayout { spacing: 0   // mini games v1: the author's prestige token
                                        PrestigeToken { mxid: String(modelData.sender || ""); roomId: conv.room ? String(conv.room.roomId || "") : "" }
                                        Controls.Label { textFormat: Text.PlainText; text: (modelData.senderName || "") + " · " + Qt.formatDateTime(new Date(modelData.ts || 0), "MMM d") + ", " + ((conv.app && conv.app.fmtClock) ? conv.app.fmtClock(modelData.ts || 0) : Qt.formatTime(new Date(modelData.ts || 0), Locale.ShortFormat)); color: Th.composerPinnedRowMetaFg; font.bold: true; font.pointSize: Kirigami.Theme.smallFont.pointSize * Th.textScale }
                                        }
                                        Controls.Label { textFormat: Text.PlainText; Layout.fillWidth: true; text: modelData.body || ""; color: Th.composerPinnedRowFg; wrapMode: Text.Wrap; maximumLineCount: 3; elide: Text.ElideRight }
                                    }
                                    MouseArea {
                                        id: pinMa
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: { pinnedPopup.close(); conv._jumpTo(modelData.id) }
                                    }
                                }
                                FoxWheel {}
                            }
                        }
                    }
                }

                // voice notes (§2 "Entry"): the mic sits where Send is while the composer is empty; typing swaps Send back
                ThToolButton {
                    id: vnMicButton
                    Layout.row: 0; Layout.column: Math.max(0, crowEnd.colOf("composer.send"))
                    visible: crowEnd.shows("composer.send") && conv.vnShowMic
                    // "disabled" in a call keeps its tooltip (a disabled control gets no hover): dimmed, a press explains
                    opacity: (conv.vnInCall || conv.vs.busyElsewhere === true) ? 0.5 : 1
                    app: conv.app
                    iconName: "audio-input-microphone-symbolic"
                    tip: conv.vnInCall ? qsTr("You're in a call — voice messages are off until you leave")
                         : (conv.vs.busyElsewhere === true ? qsTr("A voice message is being recorded in another room") : qsTr("Record a voice message"))
                    Accessible.name: "Record a voice message"
                    Accessible.description: conv.vnInCall ? qsTr("You're in a call — voice messages are off until you leave")
                                            : (conv.vs.busyElsewhere === true ? qsTr("A voice message is being recorded in another room") : "")
                    onClicked: conv.vnStart()
                }
                GlowButton {
                    Layout.row: 0; Layout.column: Math.max(0, crowEnd.colOf("composer.send"))
                    visible: crowEnd.shows("composer.send") && !conv.vnShowMic
                    app: conv.app
                    text: conv.width < 360 ? "" : (conv.editToId.length > 0 ? qsTr("Save") : qsTr("Send"))
                    icon.name: "document-send-symbolic"
                    enabled: composer.text.trim().length > 0 || conv.staged.length > 0
                    Controls.ToolTip.text: conv.editToId.length > 0 ? qsTr("Save the edit") : qsTr("Send (Enter · Shift+Enter for a new line)")
                    Controls.ToolTip.visible: hovered
                    Controls.ToolTip.delay: Tokens.tipDelay
                    onClicked: conv.sendComposer()
                }
                Repeater {
                    model: crowEnd.generics
                    delegate: ActionButton {
                        required property var modelData
                        Layout.row: 0
                        Layout.column: modelData.col
                        app: conv.app
                        item: modelData.item
                        rowStyle: crowEnd.result.style
                        rowScale: crowEnd.result.scale
                        onRun: (anchor) => crowEnd.run(modelData.item, anchor, { handler: conv.composerHandler(modelData.item.a) })
                        onHold: (anchor, down) => crowEnd.run(modelData.item, anchor, { hold: down ? "down" : "up" })
                    }
                }
                Repeater {
                    model: crowEnd.seps
                    delegate: Rectangle {
                        required property var modelData
                        Layout.row: 0
                        Layout.column: modelData.col
                        Layout.alignment: Qt.AlignVCenter
                        implicitWidth: 1
                        implicitHeight: 30
                        color: Th.actionSeparator
                    }
                }
            }

            }   // composerGrid
            }   // composerBox
    }

    // ---- the draft rules (L1 "don't lose what I typed") ------------------------------------------
    // BEGIN composer-draft pure
    // The composer's draft rules (L1 "don't lose what I typed"), shared with Tin Hat Web (src/features/chat/lib/composerDraft.ts)
    // through testvectors/composer-draft/vectors.json. draftStep(state, op) -> {st, fx}; state = {text, marks, target ("" |
    // "reply" | "edit"), id, body, stash (null | {text, marks}: the draft set aside while an edit uses the box)}.
    function draftStep(st, op) {
        var s = { text: st.text, marks: st.marks, target: st.target, id: st.id, body: st.body, stash: st.stash }
        var fx = ""
        function clear() { s.target = ""; s.id = ""; s.body = "" }
        function back() {
            var b = s.stash
            s.stash = null
            s.text = b ? b.text : ""
            s.marks = b ? b.marks : []
        }
        var has = String(s.text).trim().length > 0
        if (op.op === "type") {
            s.text = op.text
            if (op.marks) s.marks = op.marks
        } else if (op.op === "reply") {
            if (s.target === "edit") back()
            s.target = "reply"; s.id = op.id; s.body = op.body
        } else if (op.op === "edit") {
            if (s.target !== "edit") s.stash = { text: s.text, marks: s.marks }
            s.text = op.body; s.marks = []
            s.target = "edit"; s.id = op.id; s.body = op.body
        } else if (op.op === "cancel") {
            if (s.target === "edit") back()
            clear()
        } else if (op.op === "send") {
            var files = op.files || 0
            if (s.target === "edit") {
                if (!has) fx = "empty-edit"
                else {
                    // unchanged = the same text but trailing whitespace (a new leading indent is a code block), nobody picked
                    var rtrim = function (t) { return String(t).replace(/\s+$/, "") }
                    fx = (s.body.length > 0 && rtrim(s.text) === rtrim(s.body) && (!s.marks || s.marks.length === 0)) ? "unchanged" : "edit"
                    back(); clear()
                }
            } else if (s.target === "reply") {
                if (!has) fx = files > 0 ? "reply-needs-text" : "none"
                else { fx = "reply"; s.text = ""; s.marks = []; clear() }
            } else if (!has && files === 0) fx = "none"
            else { fx = "send"; s.text = ""; s.marks = [] }
        } else if (op.op === "failed") {
            if (s.target === "") {
                s.stash = { text: s.text, marks: s.marks }
                s.text = op.text; s.marks = []
                s.target = "edit"; s.id = op.id; s.body = ""
                fx = "put-back"
            } else fx = "kept-out"
        }
        return { st: s, fx: fx }
    }
    // What the room remembers as its draft: never the text of an edit (that was the old message), the draft set aside.
    function draftToKeep(st) { return st.target === "edit" ? (st.stash ? st.stash.text : "") : st.text }
    // A failed edit / delete / GIF in plain words. cls: forbidden | too-large | rate | network | other (failClass).
    function failText(kind, cls, putBack) {
        var why = cls === "forbidden" ? "you don't have permission here"
            : cls === "too-large" ? "it's too large for the server"
            : cls === "rate" ? "the server is busy, try again in a moment"
            : cls === "network" ? "no connection" : ""
        var head = kind === "edit" ? "Your edit wasn't saved" : kind === "delete" ? "The message wasn't deleted" : "Your GIF wasn't sent"
        return head + (why.length > 0 ? " (" + why + ")." : ".") + (putBack ? " It's back in the message box." : "")
    }
    // 4-4 (L8 P21): "Send as text" sends only what the question was asked about: the room, the text, the reply/edit
    // target, the picked people, the staged files (the set-aside draft doesn't count). asked/now = {room, state, files}.
    function draftSame(a, b) {
        function key(x) {
            var s = x.state
            return JSON.stringify([x.room, s.text, s.target, s.id, s.marks || [], x.files || []])
        }
        return key(a) === key(b)
    }
    // END composer-draft pure

    // The rules' state from the view's own (composer text + picked mentions, the reply/edit target, the stash) and back.
    function _draftState() {
        var ed = conv.editToId.length > 0
        return { text: composer.text, marks: composer._mentions, target: ed ? "edit" : (conv.replyToId.length > 0 ? "reply" : ""),
                 id: ed ? conv.editToId : conv.replyToId, body: ed ? conv.editToBody : conv.replyToBody, stash: conv._draftStash }
    }
    function _draftApply(st) {
        conv._draftStash = st.stash
        conv.editToBody = st.target === "edit" ? st.body : ""
        conv.editToId = st.target === "edit" ? st.id : ""
        conv.replyToBody = st.target === "reply" ? st.body : ""
        conv.replyToId = st.target === "reply" ? st.id : ""
        if (st.target !== "reply") conv.replyToName = ""
        if (composer.text !== st.text) { composer.text = st.text; composer.cursorPosition = composer.text.length }
        composer._mentions = st.marks
    }
    // 4-4: the send's inputs now (draftSame)
    function _sendSnap() {
        // a copy: the picked-people list can change in place
        return JSON.parse(JSON.stringify({ room: conv._roomIdSeen, state: conv._draftState(), files: conv.staged.map(function (f) { return String(f.url) }) }))
    }
    function _draft(op) { var r = conv.draftStep(conv._draftState(), op); conv._draftApply(r.st); return r.fx }
    function _notify(text) { if (conv.app && conv.app.notify) conv.app.notify(text, "long") }
    // A failures list (opFailedJson / sendFailedJson): the newest seq in it, and `fn` for each record newer than `seen`
    // (returns the new newest).
    function _failList(raw) { try { var a = JSON.parse(raw || "[]"); return Array.isArray(a) ? a : [] } catch (e) { return [] } }
    function _newestSeq(raw) { var a = conv._failList(raw), n = 0; for (var i = 0; i < a.length; i++) n = Math.max(n, a[i].seq || 0); return n }
    function _eachNew(raw, seen, fn) {
        var a = conv._failList(raw), n = seen
        for (var i = 0; i < a.length; i++) if ((a[i].seq || 0) > seen) { fn(a[i]); n = Math.max(n, a[i].seq || 0) }
        return n
    }
    // A refused edit comes back into the box (A20.0); a refused delete says so. Plain words (failText), no SDK error.
    function _opFailed(f) {
        if (!f || f.room !== conv._roomIdSeen) return
        if (f.kind === "edit") {
            var back = conv.primary || conv.visible
            var fx = back ? conv._draft({ op: "failed", id: f.id, text: f.text || "" }) : "kept-out"
            conv._notify(conv.failText("edit", f.cls, fx === "put-back"))
            if (fx === "put-back") composer.forceActiveFocus()
        } else if (f.kind === "delete") conv._notify(conv.failText("delete", f.cls, false))
    }
    // A20.1: a GIF that didn't go used to vanish without a word
    function _gifFailed(f) {
        if (f && f.room === conv._roomIdSeen && conv.visible) conv._notify(conv.failText("gif", f.cls, false))
    }

    // ---- send paths -------------------------------------------------------------------------
    // Slash commands (Discord's everyday set): /me, /shrug, /tableflip, /unflip, /lenny.
    function _expandSlash(t) {
        var s = t
        if (/^\/shrug\b/i.test(s)) s = s.replace(/^\/shrug\s?/i, "") + " ¯\\_(ツ)_/¯"
        else if (/^\/tableflip\b/i.test(s)) s = s.replace(/^\/tableflip\s?/i, "") + " (╯°□°)╯︵ ┻━┻"
        else if (/^\/unflip\b/i.test(s)) s = s.replace(/^\/unflip\s?/i, "") + " ┬─┬ノ( º _ ºノ)"
        else if (/^\/lenny\b/i.test(s)) s = s.replace(/^\/lenny\s?/i, "") + " ( ͡° ͜ʖ ͡°)"
        return s.trim()
    }
    // P21: the commands the composer knows (web lib/markdown.ts SLASH_COMMANDS + unknownSlash: the same rule).
    // "" for normal text, a known command, "//escaped" and paths like "/home/me".
    function _unknownSlash(t) {
        var m = /^\/([A-Za-z][\w-]*)(?:\s|$)/.exec(String(t).replace(/^\s+/, ""))
        if (!m) return ""
        return ["me", "shrug", "tableflip", "unflip", "lenny"].indexOf(m[1].toLowerCase()) !== -1 ? "" : m[1]
    }
    function sendComposer(asText) {
        var t = composer.text
        if (!conv.room) return
        var hasText = t.trim().length > 0
        // L1: what this send does comes from the shared draft rules; nothing changes until it goes
        var st0 = conv._draftState()
        var plan = conv.draftStep(st0, { op: "send", files: conv.staged.length }).fx
        if (plan === "none") return
        // P21: "Send as text" sends exactly what was typed (no face expansion: "/shrug-test" stays "/shrug-test")
        var expand = asText === true ? function (s) { return String(s).trim() } : conv._expandSlash
        if (hasText && asText !== true && conv.editToId.length === 0 && conv._unknownSlash(t).length > 0) {
            slashConfirm.cmd = conv._unknownSlash(t)
            slashConfirm.asked = conv._sendSnap()
            slashConfirm.open()
            return
        }
        // 10.1 (TH-CONV-05): attachments can't carry a reply relation yet, so sending files
        // under an armed reply used to leave the reply ARMED — and the next line you typed was
        // quietly threaded under a message from ten minutes ago. Ask for a line of text instead.
        if (plan === "reply-needs-text") {
            if (conv.app && conv.app.notify) conv.app.notify(qsTr("Type something to go with the reply, or cancel the reply first"), "short")
            return
        }
        // A09.4: an empty edit is refused (it used to close the edit and do nothing)
        if (plan === "empty-edit") {
            if (conv.app && conv.app.notify) conv.app.notify("An edit can't be empty. To remove the message, use Delete in its menu.", "short")
            return
        }
        if (hasText) {
            if (plan === "edit") {
                // L1 A09.3: the people picked while editing go with it (the original's links are kept in Rust)
                conv.room.editMessageMentions(st0.id, t, JSON.stringify(composer._mentions))
            } else if (plan === "unchanged") {
                // A09.4: nothing changed, nothing is sent (no "(edited)" on an identical message)
            } else if (conv.replyToId.length > 0) {
                // 10.1 (TH-GAP-14): "/me" inside a reply used to post literally.
                var rt = /^\/me\s+\S/i.test(t) ? "* " + expand(t.replace(/^\/me\s+/i, "")) : expand(t)
                // 10.6 (REACH A5.2): mentions picked while replying are kept (with their links); the
                // parent's sender is mentioned by Rust, so the person replied to is notified.
                var rlive = composer._mentions.filter(function (m) { return t.indexOf("@" + m.name) !== -1 })
                if (rlive.length > 0) conv.room.sendReplyMentions(conv.replyToId, rt, JSON.stringify(rlive))
                else conv.room.sendReply(conv.replyToId, rt)
            } else if (/^\/me\s+\S/i.test(t)) {
                conv.room.sendEmote(t.replace(/^\/me\s+/i, ""))
            } else if (composer._mentions.length > 0) {
                var live = composer._mentions.filter(function (m) { return t.indexOf("@" + m.name) !== -1 })
                if (live.length > 0) conv.room.sendWithMentions(expand(t), JSON.stringify(live))
                else conv.room.send(expand(t))
            } else {
                conv.room.send(expand(t))
            }
        }
        for (var i = 0; i < conv.staged.length; i++) conv.room.sendAttachment(conv.staged[i].url)
        if (conv.app && conv.app.playUiSound && (plan !== "unchanged" || conv.staged.length > 0)) conv.app.playUiSound("send")   // 10.0
        // Whatever was sent, the compose target is consumed (TH-CONV-05); an edit gives back the draft it set aside (A09.1).
        conv._draft({ op: "send", files: conv.staged.length })
        conv.staged = []
        mentionPopup.close(); emojiPopup.close()
        conv.stopTyping()
        // Sending = you are at the bottom now.
        msgView.stickBottom = true
        Qt.callLater(msgView.positionViewAtEnd)
    }
    // 10.1 (TH-CONV-04): drop the reply/edit target, keep the draft. L1 A09.1: leaving an edit gives back the draft it
    // set aside (it used to empty the box: the draft was gone).
    function cancelTarget() {
        conv._draft({ op: "cancel" })
        mentionPopup.close(); emojiPopup.close()
    }

    // Typing notice: `true` on the first keystroke, auto-cleared after 4 s idle (or on send /
    // cancel / empty). Only a `primary` view sends it — a bubble must stay silent.
    function composerTextChanged() {
        if (!conv.primary || !conv.room) return
        if (composer.text.length > 0 && conv.editToId.length === 0) {
            if (!composer._typingActive) { composer._typingActive = true; conv.room.setTyping(true) }
            typingStopTimer.restart()
        } else if (composer._typingActive) {
            conv.stopTyping()
        }
    }
    function stopTyping() {
        if (composer._typingActive && conv.room) { composer._typingActive = false; conv.room.setTyping(false) }
        typingStopTimer.stop()
    }
    Timer { id: typingStopTimer; interval: 4000; onTriggered: conv.stopTyping() }
    Component.onDestruction: { if (conv.primary) conv.stopTyping(); conv._remember(conv._roomIdSeen); voiceCtl.show("") }   // voice notes: detach
}
