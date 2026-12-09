//! SearchController — message search in the open room (docs/SEARCH.md; Tin Hat Web's features/chat/search). The rules
//! (what is searched, matching, snippets, every sentence) are search.rs, shared with the web by vectors; this file only
//! gathers the messages:
//!   server   an unencrypted room: the homeserver's /search for this room, newest first; "More results" = next_batch.
//!            The query goes to your own server, which already has these messages.
//!   device   an encrypted room (or one whose encryption isn't known yet: fail closed): the room's history fetched
//!            backwards 100 events a page (/messages: ciphertext), decrypted HERE with this device's keys, PASS events per
//!            pass ("Search further back" = one more pass); matching runs locally as you type over everything scanned.
//!            Neither the query nor any message text leaves the device. The scanned messages are kept in memory only
//!            (slimmed to what search reads, at most CORPUS_MAX messages, one room: dropped when another room is opened
//!            here, at sign-out or quit). Nothing is written to disk.
//! The mode is decided again at the REQUEST boundary: before every server page (a fresh search and "More results") the
//! room's encryption is read again (server_page_checked); anything but known-unencrypted (encrypted since the search
//! opened, not known, an error) turns this search into a device search for good, drops the server's pending work and
//! never sends the words. Opening the same room's search again re-reads it too. The web's session.ts does the same.

use core::pin::Pin;
use std::collections::HashMap;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{json, Value};

use crate::search::{self as S, Mode};

#[cxx_qt::bridge]
pub mod qobject {
    extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, room_id)] //       QML: roomId — the room the search is for (open())
        #[qproperty(QString, mode)] //          QML: mode — "server" | "device" ("" = no room)
        #[qproperty(QString, results_json)] //  QML: resultsJson — [{id, sender, name, avatar, ts, thread, segs: [{t, hit}]}]
        #[qproperty(bool, busy)] //             QML: busy — a search / a pass is on the wire
        #[qproperty(bool, can_more)] //         QML: canMore — More results / Search further back is possible
        #[qproperty(QString, more_label)] //    QML: moreLabel
        #[qproperty(QString, empty_text)] //    QML: emptyText — the list's empty state
        #[qproperty(QString, note_text)] //     QML: noteText — unreadable messages in the searched range ("" = none)
        #[qproperty(QString, cap_text)] //      QML: capText — "Showing the newest 200 of …" ("" = all shown)
        #[qproperty(QString, error_text)] //    QML: errorText — the last search failed ("" = fine)
        #[qproperty(bool, searched)] //         QML: searched — something has been searched (the reach line shows)
        #[qproperty(f64, oldest_ts)] //         QML: oldestTs — device: the oldest searched message's time (ms)
        #[qproperty(bool, pending)] //          QML: pending — server: the words changed since the shown answer (Searching…)
        #[qproperty(i32, rev)] //               QML: rev — bumped on every change (bindings that call reachText)
        type SearchController = super::SearchControllerRust;

        /// QML: open(roomId) — search this room (a different room drops the previous one's scanned messages).
        #[qinvokable]
        fn open(self: Pin<&mut SearchController>, room_id: &QString);
        /// QML: setQuery(text) — device: re-match at once (and start the first pass if nothing is scanned yet); server:
        /// remember it (QML debounces, then search()).
        #[qinvokable]
        fn set_query(self: Pin<&mut SearchController>, text: &QString);
        /// QML: search() — server: the first page for the query now; device: start the first pass if none ran yet.
        #[qinvokable]
        fn search(self: Pin<&mut SearchController>);
        /// QML: more() — server: the next page; device: one more pass back through the history.
        #[qinvokable]
        fn more(self: Pin<&mut SearchController>);
        /// QML: reachText(dateLabel) — how far the search reached (search.rs reach_text); dateLabel = the oldest searched
        /// message's day as QML writes days.
        #[qinvokable]
        fn reach_text(self: &SearchController, date_label: &QString) -> QString;
    }

    impl cxx_qt::Threading for SearchController {}
}

#[derive(Default)]
pub struct SearchControllerRust {
    room_id: QString,
    mode: QString,
    results_json: QString,
    busy: bool,
    can_more: bool,
    more_label: QString,
    empty_text: QString,
    note_text: QString,
    cap_text: QString,
    error_text: QString,
    searched: bool,
    oldest_ts: f64,
    pending: bool,
    rev: i32,

    query: String,
    seq: u64,
    /// the slimmed events scanned (device) or found (server), newest pages first
    events: Vec<Value>,
    /// device: messages scanned / unreadable among them; the next /messages token; reached the start of the room
    scanned: usize,
    unreadable: usize,
    from: Option<String>,
    at_start: bool,
    /// server: the query the events answer, the next page's token
    server_query: String,
    next_batch: Option<String>,
    /// the failed step to repeat on the next search()/more()
    failed: bool,
    /// mxid → (name, avatar url)
    people: HashMap<String, (String, String)>,
    entries: Vec<S::Entry>,
}

/// What search reads of an event, nothing more (formatted bodies, media keys and the rest are dropped).
fn slim(v: &Value) -> Value {
    let c = v.get("content").cloned().unwrap_or(Value::Null);
    let mut content = serde_json::Map::new();
    for k in ["msgtype", "body"] {
        if let Some(x) = c.get(k) {
            content.insert(k.into(), x.clone());
        }
    }
    if let Some(rel) = c.get("m.relates_to") {
        content.insert("m.relates_to".into(), rel.clone());
    }
    if let Some(nc) = c.get("m.new_content") {
        content.insert("m.new_content".into(), json!({ "msgtype": nc.get("msgtype"), "body": nc.get("body") }));
    }
    json!({
        "type": v.get("type"),
        "event_id": v.get("event_id"),
        "sender": v.get("sender"),
        "origin_server_ts": v.get("origin_server_ts"),
        "content": content,
    })
}

fn room_of(room_id: &str) -> Option<matrix_sdk::Room> {
    let client = crate::session::client()?;
    let rid = matrix_sdk::ruma::RoomId::parse(room_id).ok()?;
    client.get_room(&rid)
}

/// Names + avatars of the senders not resolved yet (local store reads, no network beyond avatar thumbnails).
async fn resolve_people(room: &matrix_sdk::Room, senders: Vec<String>) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    let mut avatars = HashMap::new();
    for s in senders {
        let name = crate::room::resolve_member_name(room, &s).await;
        let avatar = crate::room::sender_avatar(room, &s, &mut avatars).await;
        out.insert(s, (name, avatar));
    }
    out
}

fn new_senders(events: &[Value], known: &HashMap<String, (String, String)>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in events {
        if let Some(s) = e.get("sender").and_then(|s| s.as_str()) {
            if !s.is_empty() && !known.contains_key(s) && !out.iter().any(|o| o == s) {
                out.push(s.to_string());
            }
        }
    }
    out
}

/// One /messages pass back from `from` (None = the newest): at most PASS events, slimmed. → (events, next token,
/// reached the start). An error after some pages keeps what was fetched (the next pass resumes from there).
async fn device_pass(room: &matrix_sdk::Room, from: Option<String>) -> (Vec<Value>, Option<String>, bool, Option<String>) {
    use matrix_sdk::room::MessagesOptions;
    use matrix_sdk::ruma::UInt;
    let mut out = Vec::new();
    let mut token = from;
    let mut requests = 0;
    while out.len() < S::PASS && requests < (S::PASS / S::PAGE) * 3 {
        requests += 1;
        let mut opts = MessagesOptions::backward();
        opts.from = token.clone();
        opts.limit = UInt::from(S::PAGE as u32);
        opts.filter.types = Some(vec!["m.room.message".to_string(), "m.room.encrypted".to_string()]);
        let resp = match room.messages(opts).await {
            Ok(r) => r,
            Err(e) => {
                let code = e.client_api_error_kind().map(|k| k.errcode().to_string()).unwrap_or_default();
                eprintln!("[search] /messages failed: {e}");
                return (out, token, false, Some(code));
            }
        };
        for ev in resp.chunk.iter() {
            // decrypted here when this device has the key; else it stays m.room.encrypted (counted as unreadable)
            if let Ok(v) = ev.raw().deserialize_as::<Value>() {
                out.push(slim(&v));
            }
        }
        match resp.end {
            Some(end) if Some(&end) != token.as_ref() => token = Some(end),
            _ => return (out, None, true, None),
        }
    }
    (out, token, false, None)
}

/// One page of the server's /search for `term` in this room. Only server_page_checked calls it.
async fn server_page(client: &matrix_sdk::Client, room_id: &str, term: &str, next: Option<String>) -> Result<(Vec<Value>, Option<String>), String> {
    use matrix_sdk::ruma::api::client::search::search_events::v3::{Categories, Criteria, OrderBy, Request};
    let rid = matrix_sdk::ruma::RoomId::parse(room_id).map_err(|_| String::new())?;
    let mut crit = Criteria::new(term.to_string());
    crit.filter.rooms = Some(vec![rid]);
    crit.order_by = Some(OrderBy::Recent);
    let mut cats = Categories::new();
    cats.room_events = Some(crit);
    let mut req = Request::new(cats);
    req.next_batch = next;
    let resp = client.send(req).await.map_err(|e| {
        eprintln!("[search] /search failed: {e}");
        e.client_api_error_kind().map(|k| k.errcode().to_string()).unwrap_or_default()
    })?;
    let re = resp.search_categories.room_events;
    let evs = re.results.iter().filter_map(|r| r.result.as_ref()?.deserialize_as::<Value>().ok()).map(|v| slim(&v)).collect();
    Ok((evs, re.next_batch))
}

/// The room's encryption as known now: the client's state (kept current by sync); not known yet → the state event is
/// asked for (never the words). Only NotEncrypted counts: encrypted, unknown or an error = no.
async fn known_unencrypted(room: &matrix_sdk::Room) -> bool {
    matches!(room.latest_encryption_state().await, Ok(matrix_sdk::EncryptionState::NotEncrypted))
}

/// What the request boundary gave.
enum Checked {
    /// the server's page (events, next_batch)
    Page(Vec<Value>, Option<String>),
    /// not known-unencrypted: nothing was sent; search on the device from here on
    Device,
    /// the server's /search failed (errcode, "" = none)
    Failed(String),
}

/// The request boundary: the room's encryption read again right before the words would go to the server; only a room
/// known to be unencrypted gets them. No client / no room / encrypted / not known / an error → Device (nothing sent).
/// The web's session.ts serverPageChecked does the same.
async fn server_page_checked(client: Option<&matrix_sdk::Client>, room_id: &str, term: &str, next: Option<String>) -> Checked {
    let Some(client) = client else { return Checked::Device };
    let room = matrix_sdk::ruma::RoomId::parse(room_id).ok().and_then(|rid| client.get_room(&rid));
    let Some(room) = room else { return Checked::Device };
    if !known_unencrypted(&room).await {
        return Checked::Device;
    }
    match server_page(client, room_id, term, next).await {
        Ok((evs, nb)) => Checked::Page(evs, nb),
        Err(code) => Checked::Failed(code),
    }
}

impl qobject::SearchController {
    fn mode_now(&self) -> Mode {
        Mode::parse(&self.rust().mode.to_string())
    }

    /// Rebuild every derived property from the state.
    fn rebuild(mut self: Pin<&mut Self>) {
        let mode = self.mode_now();
        let q = self.rust().query.clone();
        let (results, total) = if mode == Mode::Server {
            if S::terms(&self.rust().server_query) == S::terms(&q) && !S::terms(&q).is_empty() {
                let words = S::terms(&q);
                let all = &self.rust().entries;
                let shown: Vec<S::SearchResult> = all
                    .iter()
                    .take(S::RESULTS_MAX)
                    .map(|e| S::SearchResult { id: e.id.clone(), sender: e.sender.clone(), ts: e.ts, thread: e.thread.clone(), segs: S::snippet(&e.text, &S::hit_ranges(&e.text, &words).unwrap_or_default()) })
                    .collect();
                (shown, all.len())
            } else {
                (Vec::new(), 0)
            }
        } else {
            S::match_entries(&self.rust().entries, &q)
        };
        let people = &self.rust().people;
        let rows: Vec<Value> = results
            .iter()
            .map(|r| {
                let (name, avatar) = people.get(&r.sender).cloned().unwrap_or_else(|| (r.sender.trim_start_matches('@').split(':').next().unwrap_or("").to_string(), String::new()));
                json!({ "id": r.id, "sender": r.sender, "name": name, "avatar": avatar, "ts": r.ts, "thread": r.thread, "segs": r.segs })
            })
            .collect();
        let shown = rows.len();
        let unreadable = self.rust().unreadable;
        let can_more = match mode {
            Mode::Server => self.rust().next_batch.is_some() && !S::terms(&q).is_empty(),
            Mode::Device => !self.rust().at_start && self.rust().searched && self.rust().scanned < S::CORPUS_MAX,
        };
        // words typed while the mode is still being read wait (= "Searching…" in the pane), like a debounced server query
        let pending = !S::terms(&q).is_empty()
            && (self.mode_unknown() || (mode == Mode::Server && S::terms(&self.rust().server_query) != S::terms(&q)));
        let rev = self.rust().rev.wrapping_add(1);
        self.as_mut().set_pending(pending);
        self.as_mut().set_results_json(QString::from(Value::Array(rows).to_string().as_str()));
        let unknown = self.mode_unknown();
        self.as_mut().set_empty_text(QString::from(if unknown { String::new() } else { S::empty_text(mode, &q) }.as_str()));
        self.as_mut().set_cap_text(QString::from(S::cap_text(shown, total).as_str()));
        self.as_mut().set_note_text(QString::from(if mode == Mode::Device { S::unreadable_text(unreadable) } else { String::new() }.as_str()));
        self.as_mut().set_more_label(QString::from(S::more_label(mode).as_str()));
        self.as_mut().set_can_more(can_more);
        self.as_mut().set_rev(rev);
    }

    pub fn open(mut self: Pin<&mut Self>, room_id: &QString) {
        let rid = room_id.to_string();
        if self.rust().room_id.to_string() == rid && !rid.is_empty() {
            // the same room again: it may have been encrypted while its search stayed open (only server → device; the
            // words and what was scanned stay). The web's openRoom does the same.
            if !self.mode_unknown() && self.mode_now() == Mode::Server {
                let seq = self.rust().seq;
                let room = room_of(&rid);
                let qt = self.qt_thread();
                crate::bridge::runtime().spawn(async move {
                    let server = match room {
                        Some(room) => known_unencrypted(&room).await,
                        None => false,
                    };
                    if !server {
                        let _ = qt.queue(move |o| {
                            if o.rust().seq == seq && !o.mode_unknown() && o.mode_now() == Mode::Server {
                                o.to_device();
                            }
                        });
                    }
                });
            }
            return;
        }
        // known now: encrypted → device, not encrypted → server; not known yet (no state read since start) → "" while
        // latest_encryption_state() asks (words typed meanwhile wait); no room / an error → device (fail closed: a query
        // never goes to the server for a room that may be encrypted). The web's session.ts openRoom/modeOf do the same.
        let room = room_of(&rid);
        let mode: Option<Mode> = match room.as_ref().map(|r| r.encryption_state()) {
            Some(matrix_sdk::EncryptionState::NotEncrypted) => Some(Mode::Server),
            Some(matrix_sdk::EncryptionState::Unknown) => None,
            _ => Some(Mode::Device),
        };
        let seq = self.rust().seq.wrapping_add(1);
        {
            let mut r = self.as_mut().rust_mut();
            r.seq = seq;
            r.query = String::new();
            r.events = Vec::new();
            r.scanned = 0;
            r.unreadable = 0;
            r.from = None;
            r.at_start = false;
            r.server_query = String::new();
            r.next_batch = None;
            r.failed = false;
            r.people = HashMap::new();
            r.entries = Vec::new();
        }
        self.as_mut().set_room_id(room_id.clone());
        self.as_mut().set_mode(QString::from(match (rid.is_empty(), mode) {
            (false, Some(m)) => m.as_str(),
            _ => "",
        }));
        self.as_mut().set_busy(false);
        self.as_mut().set_error_text(QString::default());
        self.as_mut().set_searched(false);
        self.as_mut().set_oldest_ts(0.0);
        self.as_mut().rebuild();
        if let (Some(room), None) = (room, mode) {
            let qt = self.qt_thread();
            crate::bridge::runtime().spawn(async move {
                let m = match room.latest_encryption_state().await {
                    Ok(matrix_sdk::EncryptionState::NotEncrypted) => Mode::Server,
                    _ => Mode::Device,
                };
                let _ = qt.queue(move |mut o| {
                    if o.rust().seq != seq {
                        return; // another room since
                    }
                    o.as_mut().set_mode(QString::from(m.as_str()));
                    o.as_mut().rebuild();
                    // words typed while the mode was being read
                    if !S::terms(&o.rust().query).is_empty() {
                        match m {
                            Mode::Server => o.server_search(false),
                            Mode::Device => o.device_more(),
                        }
                    }
                });
            });
        }
    }

    /// The mode is still being read (open() on a room whose encryption state isn't known yet).
    fn mode_unknown(&self) -> bool {
        self.rust().mode.is_empty()
    }

    pub fn set_query(mut self: Pin<&mut Self>, text: &QString) {
        self.as_mut().rust_mut().query = text.to_string();
        let start = !self.mode_unknown() && self.mode_now() == Mode::Device && !self.rust().searched && !self.rust().busy && !S::terms(&text.to_string()).is_empty();
        self.as_mut().rebuild();
        if start {
            self.device_more();
        }
    }

    pub fn search(mut self: Pin<&mut Self>) {
        if self.rust().room_id.is_empty() || self.mode_unknown() {
            return;
        }
        match self.mode_now() {
            Mode::Server => self.server_search(false),
            Mode::Device => {
                if !self.rust().searched || self.rust().failed {
                    self.device_more();
                } else {
                    self.as_mut().rebuild();
                }
            }
        }
    }

    pub fn more(self: Pin<&mut Self>) {
        if self.mode_unknown() {
            return;
        }
        match self.mode_now() {
            Mode::Server => self.server_search(true),
            Mode::Device => self.device_more(),
        }
    }

    pub fn reach_text(&self, date_label: &QString) -> QString {
        let s = S::reach_text(self.mode_now(), self.rust().scanned, &date_label.to_string(), self.rust().at_start);
        QString::from(s.as_str())
    }

    fn server_search(mut self: Pin<&mut Self>, more: bool) {
        let q = self.rust().query.clone();
        if S::terms(&q).is_empty() {
            return;
        }
        // the server gets the words as typed (one line)
        let term = S::flatten(&q);
        let next = if more { self.rust().next_batch.clone() } else { None };
        if more && next.is_none() {
            return;
        }
        let seq = self.rust().seq.wrapping_add(1);
        self.as_mut().rust_mut().seq = seq;
        self.as_mut().set_busy(true);
        self.as_mut().set_error_text(QString::default());
        let room_id = self.rust().room_id.to_string();
        let known = self.rust().people.clone();
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let client = crate::session::client();
            let res = server_page_checked(client.as_ref(), &room_id, &term, next).await;
            let people = match (&res, room_of(&room_id)) {
                (Checked::Page(evs, _), Some(room)) => resolve_people(&room, new_senders(evs, &known)).await,
                _ => HashMap::new(),
            };
            let _ = qt.queue(move |mut o| {
                if o.rust().seq != seq {
                    return; // newer words, or another room
                }
                o.as_mut().set_busy(false);
                match res {
                    Checked::Device => return o.to_device(),
                    Checked::Page(evs, nb) => {
                        {
                            let mut r = o.as_mut().rust_mut();
                            if !more {
                                r.events.clear();
                            }
                            r.events.extend(evs);
                            r.next_batch = nb;
                            r.server_query = term;
                            r.failed = false;
                            r.people.extend(people);
                            r.entries = S::entries_of(&r.events).entries;
                        }
                        o.as_mut().set_searched(true);
                        o.as_mut().set_error_text(QString::default());
                    }
                    Checked::Failed(code) => {
                        o.as_mut().rust_mut().failed = true;
                        o.as_mut().set_error_text(QString::from(S::error_text(&code).as_str()));
                    }
                }
                o.as_mut().rebuild();
            });
        });
    }

    /// Not known-unencrypted at a request boundary: a device search from here on (it never goes back to the server for
    /// this room's search), the server's results dropped, a server page still on the wire ignored when it answers (seq),
    /// and the words typed searched on this device. The web's session.ts toDevice.
    fn to_device(mut self: Pin<&mut Self>) {
        let seq = self.rust().seq.wrapping_add(1);
        {
            let mut r = self.as_mut().rust_mut();
            r.seq = seq;
            r.events = Vec::new();
            r.scanned = 0;
            r.unreadable = 0;
            r.from = None;
            r.at_start = false;
            r.server_query = String::new();
            r.next_batch = None;
            r.failed = false;
            r.entries = Vec::new();
        }
        self.as_mut().set_mode(QString::from(Mode::Device.as_str()));
        self.as_mut().set_busy(false);
        self.as_mut().set_error_text(QString::default());
        self.as_mut().set_searched(false);
        self.as_mut().set_oldest_ts(0.0);
        self.as_mut().rebuild();
        if !S::terms(&self.rust().query).is_empty() {
            self.device_more();
        }
    }

    fn device_more(mut self: Pin<&mut Self>) {
        if self.rust().busy || self.rust().at_start || self.rust().room_id.is_empty() {
            return;
        }
        if self.rust().scanned >= S::CORPUS_MAX {
            return;
        }
        let seq = self.rust().seq;
        let from = self.rust().from.clone();
        let room_id = self.rust().room_id.to_string();
        let known = self.rust().people.clone();
        self.as_mut().set_busy(true);
        self.as_mut().set_error_text(QString::default());
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let Some(room) = room_of(&room_id) else {
                let _ = qt.queue(move |mut o| {
                    if o.rust().seq == seq {
                        o.as_mut().set_busy(false);
                        o.as_mut().set_error_text(QString::from(S::error_text("").as_str()));
                    }
                });
                return;
            };
            let (evs, token, at_start, err) = device_pass(&room, from).await;
            let people = resolve_people(&room, new_senders(&evs, &known)).await;
            let _ = qt.queue(move |mut o| {
                if o.rust().seq != seq {
                    return; // another room since
                }
                {
                    let mut r = o.as_mut().rust_mut();
                    r.events.extend(evs);
                    if err.is_none() || token.is_some() {
                        r.from = token;
                    }
                    r.at_start = at_start;
                    r.failed = err.is_some();
                    r.people.extend(people);
                    let all = S::entries_of(&r.events);
                    r.scanned = all.messages;
                    r.unreadable = all.unreadable;
                    r.entries = all.entries;
                }
                let oldest = o.rust().events.iter().filter_map(|e| e.get("origin_server_ts").and_then(|t| t.as_f64())).fold(f64::INFINITY, f64::min);
                o.as_mut().set_oldest_ts(if oldest.is_finite() { oldest } else { 0.0 });
                o.as_mut().set_busy(false);
                o.as_mut().set_searched(true);
                o.as_mut().set_error_text(match &err {
                    Some(code) => QString::from(S::error_text(code).as_str()),
                    None => QString::default(),
                });
                o.as_mut().rebuild();
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slim_keeps_only_what_search_reads() {
        let v = json!({"type": "m.room.message", "event_id": "$e", "sender": "@a:x", "origin_server_ts": 5, "unsigned": {"age": 1},
            "content": {"msgtype": "m.image", "body": "cat.jpg", "file": {"key": {"k": "SECRET"}, "url": "mxc://x/y"}, "formatted_body": "<b>x</b>",
                        "m.new_content": {"msgtype": "m.text", "body": "b", "formatted_body": "<i>b</i>"}}});
        let s = slim(&v).to_string();
        assert!(!s.contains("SECRET") && !s.contains("mxc://") && !s.contains("formatted_body") && !s.contains("unsigned"), "{s}");
        assert_eq!(S::entries_of(&[slim(&v)]).entries.len(), 1);
    }

    #[test]
    fn the_device_search_never_calls_the_server_search() {
        // privacy: device_pass (the encrypted-room path) only pages /messages; /search (server_page) is reached from
        // server_search alone, which runs only in Mode::Server (an unencrypted room)
        let src = include_str!("search_ctl.rs");
        let pass = &src[src.find("async fn device_pass").unwrap()..src.find("/// One page of the server's /search").unwrap()];
        assert!(!pass.contains("server_page") && !pass.contains("search_events"));
        let dm = &src[src.find("fn device_more(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        assert!(!dm.contains("server_page"));
        let ss = &src[src.find("pub fn search(mut self").unwrap()..src.find("pub fn more(self").unwrap()];
        assert!(ss.contains("Mode::Server => self.server_search(false)"));
    }

    #[test]
    fn the_more_button_shows_once_when_nothing_matched() {
        // the list footer (cap line + More results / Search further back) belongs under results only; the empty
        // state has its own button. The web gates its .foot on rows.length > 0 the same way.
        let qml = include_str!("../qml/SearchPane.qml");
        let foot = &qml[qml.find("footer: ColumnLayout {").expect("footer")..qml.find("delegate: Rectangle {").expect("delegate")];
        assert!(foot.contains("visible: list.count > 0"), "the footer must hide when the list is empty");
        let empty = &qml[qml.find("// empty / waiting states").expect("empty state")..];
        assert!(empty.contains("visible: list.count === 0"), "the empty state shows only when the list is empty");
    }

    // ---- the request boundary (docs/SEARCH.md "Privacy"), against a real matrix-sdk client and a recording homeserver.
    // The web's session.test.ts runs the same steps through its session.

    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const ROOM: &str = "!r:lab.test";

    /// A homeserver that answers what the client asks for and records every request ("METHOD /path").
    struct Hs {
        url: String,
        log: Arc<Mutex<Vec<String>>>,
        encrypted: Arc<AtomicBool>,
        state_fails: Arc<AtomicBool>,
    }

    impl Hs {
        fn count(&self, what: &str) -> usize {
            self.log.lock().unwrap().iter().filter(|l| l.contains(what)).count()
        }
    }

    fn ev(kind: &str, id: &str, state_key: Option<&str>, content: Value) -> Value {
        let mut e = json!({"type": kind, "event_id": id, "sender": "@tester:lab.test", "origin_server_ts": 1000, "content": content});
        if let Some(k) = state_key {
            e["state_key"] = json!(k);
        }
        e
    }

    fn answer(method: &str, path: &str, encrypted: bool, state_fails: bool) -> (u16, Value) {
        let enc = ev("m.room.encryption", "$enc", Some(""), json!({"algorithm": "m.megolm.v1.aes-sha2"}));
        if path.ends_with("/versions") {
            return (200, json!({"versions": ["v1.1", "v1.11"]}));
        }
        if path.ends_with("/sync") {
            let mut state = vec![
                ev("m.room.create", "$c", Some(""), json!({"room_version": "10"})),
                ev("m.room.member", "$m", Some("@tester:lab.test"), json!({"membership": "join"})),
            ];
            let mut timeline = vec![ev("m.room.message", "$t", None, json!({"msgtype": "m.text", "body": "hello there"}))];
            if encrypted {
                state.push(enc.clone());
                timeline.push(enc);
            }
            return (200, json!({"next_batch": if encrypted { "s2" } else { "s1" },
                "rooms": {"join": {ROOM: {"state_after": {"events": state}, "timeline": {"events": timeline, "limited": false}}}}}));
        }
        if path.contains("/state/m.room.encryption") {
            if state_fails {
                // a refusal (a 5xx is retried by the SDK with backoff: the search just stays busy, still sending nothing)
                return (403, json!({"errcode": "M_FORBIDDEN", "error": "no"}));
            }
            return if encrypted { (200, json!({"algorithm": "m.megolm.v1.aes-sha2"})) } else { (404, json!({"errcode": "M_NOT_FOUND", "error": "no"})) };
        }
        if method == "POST" && path.ends_with("/search") {
            let r = ev("m.room.message", "$s1", None, json!({"msgtype": "m.text", "body": "hello from the server"}));
            return (200, json!({"search_categories": {"room_events": {"count": 1, "results": [{"rank": 1.0, "result": r}], "next_batch": "nb1"}}}));
        }
        if path.ends_with("/messages") {
            let m = ev("m.room.message", "$d1", None, json!({"msgtype": "m.text", "body": "hello from the device"}));
            return (200, json!({"start": "t0", "chunk": [m]}));
        }
        if path.ends_with("/keys/upload") {
            return (200, json!({"one_time_key_counts": {"signed_curve25519": 50}}));
        }
        if path.ends_with("/keys/query") {
            return (200, json!({"device_keys": {}, "failures": {}}));
        }
        (200, json!({}))
    }

    fn serve(mut s: std::net::TcpStream, log: Arc<Mutex<Vec<String>>>, encrypted: Arc<AtomicBool>, state_fails: Arc<AtomicBool>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            let n = match s.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
        while buf.len() < head_end + len {
            match s.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let mut first = head.lines().next().unwrap_or("").split(' ');
        let method = first.next().unwrap_or("").to_string();
        let path = first.next().unwrap_or("").split('?').next().unwrap_or("").to_string();
        let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
        log.lock().unwrap().push(format!("{method} {path} {body}"));
        let (code, v) = answer(&method, &path, encrypted.load(Ordering::SeqCst), state_fails.load(Ordering::SeqCst));
        let out = v.to_string();
        let reason = if code == 200 { "OK" } else { "Error" };
        let _ = write!(s, "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
    }

    fn homeserver() -> Hs {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let encrypted = Arc::new(AtomicBool::new(false));
        let state_fails = Arc::new(AtomicBool::new(false));
        let (lg, en, sf) = (log.clone(), encrypted.clone(), state_fails.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (lg, en, sf) = (lg.clone(), en.clone(), sf.clone());
                std::thread::spawn(move || serve(s, lg, en, sf));
            }
        });
        Hs { url, log, encrypted, state_fails }
    }

    async fn signed_in(hs: &Hs) -> matrix_sdk::Client {
        // main.rs installs it at start; a test run may reach here first (as restore_err.rs / storekey.rs tests do)
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = matrix_sdk::Client::builder().homeserver_url(&hs.url).build().await.unwrap();
        let session: matrix_sdk::authentication::matrix::MatrixSession =
            serde_json::from_value(json!({"user_id": "@tester:lab.test", "device_id": "FIXDEV", "access_token": "lab-token"})).unwrap();
        client.restore_session(session).await.unwrap();
        client.sync_once(matrix_sdk::config::SyncSettings::default()).await.unwrap();
        client
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
    }

    #[test]
    fn encrypted_while_the_search_is_open_sends_zero_search_requests() {
        let hs = homeserver();
        rt().block_on(async {
            let client = signed_in(&hs).await;
            // control: unencrypted when the search opens → the words go to the room's own server
            match server_page_checked(Some(&client), ROOM, "hello", None).await {
                Checked::Page(evs, nb) => assert!(evs.len() == 1 && nb.as_deref() == Some("nb1")),
                _ => panic!("an unencrypted room's search must reach its server"),
            }
            assert_eq!(hs.count("/search"), 1);
            // m.room.encryption arrives by sync while the search stays open
            hs.encrypted.store(true, Ordering::SeqCst);
            client.sync_once(matrix_sdk::config::SyncSettings::default()).await.unwrap();
            // a fresh search (typed words) and More results: nothing sent, the device path instead
            assert!(matches!(server_page_checked(Some(&client), ROOM, "hello", None).await, Checked::Device), "typed words: device");
            assert!(matches!(server_page_checked(Some(&client), ROOM, "hello", Some("nb1".into())).await, Checked::Device), "More results: device");
            assert_eq!(hs.count("/search"), 1, "the words went to /search for an encrypted room: {:?}", hs.log.lock().unwrap());
            let before = hs.count("/messages");
            let room = client.get_room(&matrix_sdk::ruma::RoomId::parse(ROOM).unwrap()).unwrap();
            let (evs, _, at_start, err) = device_pass(&room, None).await;
            assert!(err.is_none() && at_start);
            assert!(hs.count("/messages") > before, "the device pass pages /messages");
            assert_eq!(S::entries_of(&evs).entries.len(), 1, "device results");
            assert_eq!(hs.count("/search"), 1);
            assert!(!hs.log.lock().unwrap().iter().any(|l| l.contains("/messages") && l.contains("hello")), "the words never leave the device");
        });
    }

    #[test]
    fn not_known_or_unreadable_encryption_fails_closed() {
        let hs = homeserver();
        rt().block_on(async {
            let client = signed_in(&hs).await;
            // sync v2 never says "not encrypted": the state is asked for; an error there = device
            hs.state_fails.store(true, Ordering::SeqCst);
            assert!(matches!(server_page_checked(Some(&client), ROOM, "hello", None).await, Checked::Device));
            assert!(hs.count("/state/m.room.encryption") >= 1);
            assert!(matches!(server_page_checked(Some(&client), "!other:lab.test", "hello", None).await, Checked::Device), "a room this client doesn't have");
            assert!(matches!(server_page_checked(None, ROOM, "hello", None).await, Checked::Device), "no client");
            assert_eq!(hs.count("/search"), 0);
        });
    }

    #[test]
    fn every_server_page_goes_through_the_request_boundary() {
        let src = include_str!("search_ctl.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        // server_page: its definition + the one call in server_page_checked
        assert_eq!(code.matches("server_page(").count(), 2, "server_page must be reached only through server_page_checked");
        let checked = &code[code.find("async fn server_page_checked").unwrap()..code.find("impl qobject::SearchController").unwrap()];
        let gate = checked.find("known_unencrypted(&room).await").expect("the re-read");
        assert!(checked.find("server_page(client").unwrap() > gate, "the re-read comes before the request");
        let ss = &code[code.find("fn server_search(").unwrap()..code.find("fn to_device(").unwrap()];
        assert!(ss.contains("server_page_checked(") && ss.contains("Checked::Device => return o.to_device()"));
        // the same room again re-reads it; the pane asks for that
        let open = &code[code.find("pub fn open(").unwrap()..code.find("fn mode_unknown(").unwrap()];
        let same = &open[..open.find("// known now:").unwrap()];
        assert!(same.contains("known_unencrypted(&room).await") && same.contains("o.to_device()"));
        let qml = include_str!("../qml/SearchPane.qml");
        let sync = &qml[qml.find("function syncRoom()").unwrap()..qml.find("onRoomIdChanged").unwrap()];
        assert!(!sync.contains("search.roomId === sp.roomId) return"), "the pane must call open() for the same room too");
    }
}
