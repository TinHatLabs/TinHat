//! Message search (docs/SEARCH.md): the shared rules, line for line Tin Hat Web's src/features/chat/search/core.ts
//! (both replay testvectors/message-search/vectors.json). Pure: no Qt, no I/O, no network (search_ctl.rs gathers).
//!   text      what a message offers to search: its body (the newest edit applied, a reply's quoted fallback dropped),
//!             one line (whitespace runs → one space)
//!   fold      case- and accent-insensitive form: per code point NFKD, marks (General_Category=Mark) dropped,
//!             lowercased; `map` says which code point of the text each folded one came from
//!   match     every word of the query is in the text (any order, inside words too)
//!   snippet   ~160 code points around the first hit, as segments [{t, hit}] ("…" where it was cut)
//!   words     the sentences the panel shows (the same bytes in both apps)

use serde::Serialize;
use serde_json::Value;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub const PAGE: usize = 100; // events per /messages page (a device search)
pub const PASS: usize = 1000; // events per pass ("Search further back" adds one more)
pub const CORPUS_MAX: usize = 20000; // messages one room's device search keeps in memory
pub const RESULTS_MAX: usize = 200; // result rows shown
pub const MAX_TERMS: usize = 8;
pub const SNIPPET_MAX: usize = 160;
pub const SNIPPET_LEAD: usize = 40;
pub const QUOTE_MAX: usize = 60;

const SEARCHED_TYPES: [&str; 7] = ["m.text", "m.notice", "m.emote", "m.file", "m.image", "m.video", "m.audio"];

fn is_space(c: char) -> bool {
    matches!(c as u32, 0x20 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x85 | 0xa0 | 0x2028 | 0x2029 | 0x3000)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Seg {
    pub t: String,
    pub hit: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub sender: String,
    pub ts: f64,
    pub thread: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SearchResult {
    pub id: String,
    pub sender: String,
    pub ts: f64,
    pub thread: String,
    pub segs: Vec<Seg>,
}

/// One line: trimmed, every whitespace run one space.
pub fn flatten(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut sp = false;
    for ch in s.chars() {
        if is_space(ch) {
            sp = !out.is_empty();
            continue;
        }
        if sp {
            out.push(' ');
        }
        sp = false;
        out.push(ch);
    }
    out
}

fn fold_char(ch: char) -> String {
    let d: String = std::iter::once(ch).nfkd().filter(|c| !is_combining_mark(*c)).collect();
    d.to_lowercase()
}

/// The folded text as code points + for each, the index of the text's code point it came from.
pub fn fold(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut norm = Vec::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len());
    for (i, ch) in text.chars().enumerate() {
        for f in fold_char(ch).chars() {
            norm.push(f);
            map.push(i);
        }
    }
    (norm, map)
}

pub fn fold_string(text: &str) -> String {
    fold(text).0.into_iter().collect()
}

/// The query's words (folded, each once, at most MAX_TERMS).
pub fn terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in fold_string(&flatten(query)).split(' ') {
        if !w.is_empty() && !out.iter().any(|o| o == w) && out.len() < MAX_TERMS {
            out.push(w.to_string());
        }
    }
    out
}

/// Where the words are in `text` (code point ranges [start, end) of the text, sorted, merged), or None when a word is
/// missing. No words = no match.
pub fn hit_ranges(text: &str, words: &[String]) -> Option<Vec<(usize, usize)>> {
    if words.is_empty() {
        return None;
    }
    let (norm, map) = fold(text);
    let mut raw: Vec<(usize, usize)> = Vec::new();
    for w in words {
        let n: Vec<char> = w.chars().collect();
        let mut found = false;
        let mut i = 0;
        while !n.is_empty() && i + n.len() <= norm.len() {
            if norm[i..i + n.len()] == n[..] {
                raw.push((map[i], map[i + n.len() - 1] + 1));
                found = true;
                i += n.len();
            } else {
                i += 1;
            }
        }
        if !found {
            return None;
        }
    }
    raw.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for r in raw {
        match out.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => out.push(r),
        }
    }
    Some(out)
}

fn push(segs: &mut Vec<Seg>, t: String, hit: bool) {
    if t.is_empty() {
        return;
    }
    if let Some(last) = segs.last_mut() {
        if last.hit == hit {
            last.t.push_str(&t);
            return;
        }
    }
    segs.push(Seg { t, hit });
}

/// The snippet of `text` around its first hit, the hits marked.
pub fn snippet(text: &str, ranges: &[(usize, usize)]) -> Vec<Seg> {
    let cps: Vec<char> = text.chars().collect();
    let len = cps.len();
    let (mut start, mut end) = (0usize, len);
    if len > SNIPPET_MAX {
        let first = ranges.first().map(|r| r.0).unwrap_or(0);
        start = first.saturating_sub(SNIPPET_LEAD);
        end = len.min(start + SNIPPET_MAX);
        if end - start < SNIPPET_MAX {
            start = end.saturating_sub(SNIPPET_MAX);
        }
    }
    let piece = |a: usize, b: usize| -> String { cps[a..b].iter().collect() };
    let mut segs = Vec::new();
    if start > 0 {
        push(&mut segs, "…".into(), false);
    }
    let mut at = start;
    for &(a0, b0) in ranges {
        let a = a0.max(start);
        let b = b0.min(end);
        if a >= b {
            continue;
        }
        push(&mut segs, piece(at, a), false);
        push(&mut segs, piece(a, b), true);
        at = b;
    }
    push(&mut segs, piece(at, end), false);
    if end < len {
        push(&mut segs, "…".into(), false);
    }
    segs
}

fn s(v: Option<&Value>) -> &str {
    v.and_then(|v| v.as_str()).unwrap_or("")
}
fn o(v: Option<&Value>) -> Option<&serde_json::Map<String, Value>> {
    v.and_then(|v| v.as_object())
}

/// A reply's body starts with the quoted original ("> <@a:b> …" lines, then an empty line): dropped.
fn drop_reply_fallback(body: &str) -> String {
    if !body.starts_with("> ") {
        return body.to_string();
    }
    let lines: Vec<&str> = body.split('\n').collect();
    let mut i = 0;
    while i < lines.len() && lines[i].starts_with('>') {
        i += 1;
    }
    if i < lines.len() && lines[i].is_empty() {
        i += 1;
    }
    lines[i..].join("\n")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Msg { id: String, sender: String, ts: f64, thread: String, text: String },
    Edit { target: String, sender: String, ts: f64, text: String },
    Unreadable { id: String },
    Unsearchable { id: String },
    Skip,
}

/// What one event is for a search. The "N messages" line counts Msg, Unreadable and Unsearchable (a message with no
/// text to search: a location, a deleted message, a type we don't search); an edit and every other event count never.
pub fn item_of(ev: &Value) -> Item {
    let ty = s(ev.get("type"));
    let id = s(ev.get("event_id")).to_string();
    if ty == "m.room.encrypted" {
        return Item::Unreadable { id };
    }
    if ty != "m.room.message" {
        return Item::Skip;
    }
    let empty = serde_json::Map::new();
    let c = o(ev.get("content")).unwrap_or(&empty);
    let rel = o(c.get("m.relates_to")).unwrap_or(&empty);
    let ts = ev.get("origin_server_ts").and_then(|t| t.as_f64()).unwrap_or(0.0);
    let sender = s(ev.get("sender")).to_string();
    if s(rel.get("rel_type")) == "m.replace" && !s(rel.get("event_id")).is_empty() {
        let nc = o(c.get("m.new_content")).unwrap_or(&empty);
        let text = flatten(s(nc.get("body")));
        if text.is_empty() || !SEARCHED_TYPES.contains(&s(nc.get("msgtype"))) {
            return Item::Skip;
        }
        return Item::Edit { target: s(rel.get("event_id")).to_string(), sender, ts, text };
    }
    if !SEARCHED_TYPES.contains(&s(c.get("msgtype"))) {
        return Item::Unsearchable { id };
    }
    let mut body = s(c.get("body")).to_string();
    if o(rel.get("m.in_reply_to")).map(|m| !m.is_empty()).unwrap_or(false) {
        body = drop_reply_fallback(&body);
    }
    let text = flatten(&body);
    if text.is_empty() || id.is_empty() {
        return Item::Unsearchable { id };
    }
    let thread = if s(rel.get("rel_type")) == "m.thread" { s(rel.get("event_id")).to_string() } else { String::new() };
    Item::Msg { id, sender, ts, thread, text }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entries {
    pub entries: Vec<Entry>,
    pub messages: usize,
    pub unreadable: usize,
}

/// The searchable messages among `events` (any order), the newest edit of each applied (an edit whose message isn't
/// among them stands for it), newest first (ts, then id). `messages` = how many events count as messages (each event id
/// once), `unreadable` = how many of those this device couldn't decrypt.
pub fn entries_of(events: &[Value]) -> Entries {
    let mut order: Vec<String> = Vec::new();
    let mut msgs: std::collections::HashMap<String, Entry> = std::collections::HashMap::new();
    let mut edit_order: Vec<String> = Vec::new();
    let mut edits: std::collections::HashMap<String, (String, f64, String)> = std::collections::HashMap::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let (mut messages, mut unreadable) = (0usize, 0usize);
    for ev in events {
        let it = item_of(ev);
        let counted_id = match &it {
            Item::Msg { id, .. } | Item::Unreadable { id } | Item::Unsearchable { id } => Some(id.clone()),
            _ => None,
        };
        if let Some(id) = counted_id {
            if !id.is_empty() && seen.contains(&id) {
                continue;
            }
            if !id.is_empty() {
                seen.insert(id);
            }
            messages += 1;
        }
        match it {
            Item::Unreadable { .. } => unreadable += 1,
            Item::Msg { id, sender, ts, thread, text } => {
                if !msgs.contains_key(&id) {
                    order.push(id.clone());
                    msgs.insert(id.clone(), Entry { id, sender, ts, thread, text });
                }
            }
            Item::Edit { target, sender, ts, text } => {
                let newer = edits.get(&target).map(|had| ts > had.1).unwrap_or(true);
                if newer {
                    if !edits.contains_key(&target) {
                        edit_order.push(target.clone());
                    }
                    edits.insert(target, (sender, ts, text));
                }
            }
            _ => {}
        }
    }
    for target in edit_order {
        let (sender, ts, text) = edits.remove(&target).unwrap_or_default();
        match msgs.get_mut(&target) {
            Some(m) => {
                if m.sender == sender {
                    m.text = text;
                }
            }
            None => {
                order.push(target.clone());
                msgs.insert(target.clone(), Entry { id: target, sender, ts, thread: String::new(), text });
            }
        }
    }
    let mut entries: Vec<Entry> = order.into_iter().filter_map(|id| msgs.remove(&id)).collect();
    // newest first; same ts: event id in code-unit order (the web compares JS strings: UTF-16 units; ids are ASCII)
    entries.sort_by(|a, b| b.ts.partial_cmp(&a.ts).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.id.cmp(&b.id)));
    Entries { entries, messages, unreadable }
}

/// The entries that match `query`, in their order, at most RESULTS_MAX; the second value = how many matched.
pub fn match_entries(entries: &[Entry], query: &str) -> (Vec<SearchResult>, usize) {
    let words = terms(query);
    let mut results = Vec::new();
    let mut total = 0;
    if words.is_empty() {
        return (results, total);
    }
    for e in entries {
        let Some(r) = hit_ranges(&e.text, &words) else { continue };
        total += 1;
        if results.len() < RESULTS_MAX {
            results.push(SearchResult { id: e.id.clone(), sender: e.sender.clone(), ts: e.ts, thread: e.thread.clone(), segs: snippet(&e.text, &r) });
        }
    }
    (results, total)
}

/// 1050 → "1,050".
pub fn digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{} {many}", digits(n)) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Server,
    Device,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        if s == "server" { Mode::Server } else { Mode::Device }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Server => "server",
            Mode::Device => "device",
        }
    }
}

/// How far the search reached (under the field). `date_label` = the oldest searched message's day, as the app writes
/// days.
pub fn reach_text(mode: Mode, scanned: usize, date_label: &str, at_start: bool) -> String {
    if mode == Mode::Server {
        return "Searched by your server, across the whole room.".into();
    }
    if at_start && scanned == 0 {
        return "This room has no messages this device can search.".into();
    }
    if at_start {
        return format!("Searched {} on this device, back to the start of the room.", count(scanned, "message", "messages"));
    }
    format!("Searched {} on this device, back to {date_label}.", count(scanned, "message", "messages"))
}

pub fn unreadable_text(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "1 message in that range can't be read on this device (no key), so it wasn't searched.".into(),
        _ => format!("{} messages in that range can't be read on this device (no key), so they weren't searched.", digits(n)),
    }
}

fn quote(query: &str) -> String {
    let q: Vec<char> = flatten(query).chars().collect();
    if q.len() > QUOTE_MAX {
        q[..QUOTE_MAX].iter().collect::<String>() + "…"
    } else {
        q.into_iter().collect()
    }
}

/// The list's empty state: no words yet, or nothing matched.
pub fn empty_text(mode: Mode, query: &str) -> String {
    if terms(query).is_empty() {
        return if mode == Mode::Device {
            "Search this room's messages. The room is encrypted, so the search runs on this device and what you type is never sent.".into()
        } else {
            "Search this room's messages.".into()
        };
    }
    format!("No messages match “{}”.", quote(query))
}

pub fn cap_text(shown: usize, total: usize) -> String {
    if total > shown { format!("Showing the newest {} of {} matches.", digits(shown), digits(total)) } else { String::new() }
}

pub fn more_label(mode: Mode) -> String {
    if mode == Mode::Server { "More results".into() } else { "Search further back".into() }
}

/// A failed search's words: `code` = the Matrix errcode ("" = no answer).
pub fn error_text(code: &str) -> String {
    match code {
        "M_LIMIT_EXCEEDED" => "The server is busy. Try again in a moment.".into(),
        "M_UNRECOGNIZED" => "This server doesn't offer message search.".into(),
        _ => "Search failed: the server didn't answer. Try again.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v() -> Value {
        serde_json::from_str(include_str!("../../../testvectors/message-search/vectors.json")).unwrap()
    }
    fn strs(v: &Value) -> Vec<String> {
        v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
    }
    fn segs_json(segs: &[Seg]) -> Value {
        serde_json::to_value(segs).unwrap()
    }
    fn entries_json(e: &[Entry]) -> Value {
        serde_json::to_value(e).unwrap()
    }
    fn entries_from(v: &Value) -> Vec<Entry> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|e| Entry {
                id: e["id"].as_str().unwrap().into(),
                sender: e["sender"].as_str().unwrap().into(),
                ts: e["ts"].as_f64().unwrap(),
                thread: e["thread"].as_str().unwrap().into(),
                text: e["text"].as_str().unwrap().into(),
            })
            .collect()
    }
    /// serde_json prints 3.0 for an f64 timestamp, JSON.stringify 3: compare as numbers.
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).map(|q| same(p, q)).unwrap_or(false)),
            _ => a == b,
        }
    }

    #[test]
    fn constants() {
        let c = &v()["constants"];
        for (k, n) in [("PAGE", PAGE), ("PASS", PASS), ("CORPUS_MAX", CORPUS_MAX), ("RESULTS_MAX", RESULTS_MAX), ("MAX_TERMS", MAX_TERMS), ("SNIPPET_MAX", SNIPPET_MAX), ("SNIPPET_LEAD", SNIPPET_LEAD), ("QUOTE_MAX", QUOTE_MAX)] {
            assert_eq!(c[k].as_u64(), Some(n as u64), "{k}");
        }
    }
    #[test]
    fn flatten_fold_terms() {
        let v = v();
        for c in v["flatten"].as_array().unwrap() {
            assert_eq!(flatten(c["in"].as_str().unwrap()), c["out"].as_str().unwrap(), "{c}");
        }
        assert!(v["fold"].as_array().unwrap().len() >= 10);
        for c in v["fold"].as_array().unwrap() {
            let i = c["in"].as_str().unwrap();
            assert_eq!(fold_string(i), c["out"].as_str().unwrap(), "{i}");
            let map: Vec<usize> = c["map"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap() as usize).collect();
            assert_eq!(fold(i).1, map, "{i}");
        }
        for c in v["terms"].as_array().unwrap() {
            assert_eq!(terms(c["q"].as_str().unwrap()), strs(&c["terms"]), "{c}");
        }
    }
    #[test]
    fn ranges_and_snippets() {
        let v = v();
        for c in v["ranges"].as_array().unwrap() {
            let got = hit_ranges(c["text"].as_str().unwrap(), &strs(&c["words"]));
            let want: Option<Vec<(usize, usize)>> = c["ranges"].as_array().map(|a| a.iter().map(|r| (r[0].as_u64().unwrap() as usize, r[1].as_u64().unwrap() as usize)).collect());
            assert_eq!(got, want, "{c}");
        }
        for c in v["snippet"].as_array().unwrap() {
            let t = c["text"].as_str().unwrap();
            let r = hit_ranges(t, &terms(c["q"].as_str().unwrap())).unwrap_or_default();
            assert_eq!(segs_json(&snippet(t, &r)), c["segs"], "{}", c["q"]);
        }
    }
    #[test]
    fn entries() {
        let v = v();
        assert!(v["entries"].as_array().unwrap().len() >= 10);
        for c in v["entries"].as_array().unwrap() {
            let r = entries_of(c["events"].as_array().unwrap());
            assert!(same(&entries_json(&r.entries), &c["entries"]), "{}: {:?}", c["name"], r.entries);
            assert_eq!(r.messages as u64, c["messages"].as_u64().unwrap(), "{}", c["name"]);
            assert_eq!(r.unreadable as u64, c["unreadable"].as_u64().unwrap(), "{}", c["name"]);
        }
    }
    #[test]
    fn matching() {
        for c in v()["match"].as_array().unwrap() {
            let (res, total) = match_entries(&entries_from(&c["entries"]), c["q"].as_str().unwrap());
            assert!(same(&serde_json::to_value(&res).unwrap(), &c["results"]), "{}", c["name"]);
            assert_eq!(total as u64, c["total"].as_u64().unwrap(), "{}", c["name"]);
        }
    }
    #[test]
    fn words() {
        for c in v()["words"].as_array().unwrap() {
            let a = &c["args"];
            let got = match c["fn"].as_str().unwrap() {
                "reachText" => reach_text(Mode::parse(a[0].as_str().unwrap()), a[1].as_u64().unwrap() as usize, a[2].as_str().unwrap(), a[3].as_bool().unwrap()),
                "unreadableText" => unreadable_text(a[0].as_u64().unwrap() as usize),
                "emptyText" => empty_text(Mode::parse(a[0].as_str().unwrap()), a[1].as_str().unwrap()),
                "capText" => cap_text(a[0].as_u64().unwrap() as usize, a[1].as_u64().unwrap() as usize),
                "moreLabel" => more_label(Mode::parse(a[0].as_str().unwrap())),
                "errorText" => error_text(a[0].as_str().unwrap()),
                "digits" => digits(a[0].as_u64().unwrap() as usize),
                f => panic!("unknown {f}"),
            };
            assert_eq!(got, c["out"].as_str().unwrap(), "{c}");
        }
    }
    #[test]
    fn a_hit_in_an_edit_only_shows_the_edited_text() {
        let evs = vec![
            json!({"type": "m.room.message", "event_id": "$m", "sender": "@a:x", "origin_server_ts": 1, "content": {"msgtype": "m.text", "body": "old"}}),
            json!({"type": "m.room.message", "event_id": "$e", "sender": "@a:x", "origin_server_ts": 2, "content": {"msgtype": "m.text", "body": "* new", "m.new_content": {"msgtype": "m.text", "body": "new"}, "m.relates_to": {"rel_type": "m.replace", "event_id": "$m"}}}),
        ];
        let e = entries_of(&evs).entries;
        assert_eq!(match_entries(&e, "old").1, 0);
        assert_eq!(match_entries(&e, "new").0[0].id, "$m");
    }
}
