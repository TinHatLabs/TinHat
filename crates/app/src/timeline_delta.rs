//! UI audit ws01 (timeline paging): what the timeline's rows did since the QML view last saw them.
//!
//! The timeline reaches QML as one JSON array (`messagesJson`). Every older page, every incoming line and every
//! reaction used to replace that whole string, and the view parsed all of it again and re-serialised every row to
//! find what changed: with a deep window (thousands of rows) each page cost the GUI thread more than the last.
//! Now each change also publishes a small delta next to the full string (`messagesDelta`):
//!
//! ```text
//! {"rev":R,"base":B,"remove":[key…],"prepend":[row…],"append":[row…],"set":[row…]}   rows = the rows' own JSON
//! {"rev":R,"full":true}                                                              "parse messagesJson again"
//! ```
//!
//! A delta applies only to the view state of revision `base` (the previous publish), and only when the new row list
//! is `prepend ++ (old rows minus remove, in their order) ++ append`; `set` = kept rows whose JSON changed. Anything
//! else (a reorder, a row without an id, the first paint of a room) is `full`. Rows are keyed by their `id`, the key
//! ConversationView's model uses.

/// One row as published: (its key = the row's `id`, its JSON exactly as it appears in `messagesJson`).
pub type Row = (String, String);

/// What the view was last given (by this controller).
#[derive(Default)]
pub struct Shown {
    rev: u64,
    rows: Vec<Row>,
}

/// The rows of a timeline JSON array, each with its key; None when the text is not an array of objects that all
/// carry a non-empty string `id` (the caller then publishes it `full`). "" = no rows.
pub fn split_rows(json: &str) -> Option<Vec<Row>> {
    if json.is_empty() {
        return Some(Vec::new());
    }
    let raws: Vec<&serde_json::value::RawValue> = serde_json::from_str(json).ok()?;
    raws.into_iter().map(|r| Some((raw_key(r.get())?, r.get().to_owned()))).collect()
}

/// A row Value as (key, JSON); None when it has no non-empty string id.
pub fn row_of(v: &serde_json::Value) -> Option<Row> {
    let id = v.get("id")?.as_str().filter(|s| !s.is_empty())?;
    Some((id.to_owned(), serde_json::to_string(v).ok()?))
}

/// `[row,row,…]` — byte for byte what `serde_json::to_string(&Vec<Value>)` writes for the same rows.
pub fn join_rows(rows: &[Row]) -> String {
    let mut s = String::with_capacity(rows.iter().map(|r| r.1.len() + 1).sum::<usize>() + 2);
    s.push('[');
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&r.1);
    }
    s.push(']');
    s
}

fn raw_key(raw: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Id<'a> {
        #[serde(borrow)]
        id: Option<std::borrow::Cow<'a, str>>,
    }
    let id = serde_json::from_str::<Id>(raw).ok()?.id?;
    (!id.is_empty()).then(|| id.into_owned())
}

/// The ops that turn `old` into `new`, or None when they can't (see the module doc).
#[derive(Debug, PartialEq, Eq)]
pub struct Ops<'a> {
    pub remove: Vec<&'a str>,
    pub prepend: &'a [Row],
    pub append: &'a [Row],
    pub set: Vec<&'a Row>,
}

pub fn diff<'a>(old: &'a [Row], new: &'a [Row]) -> Option<Ops<'a>> {
    if old.is_empty() || new.is_empty() {
        return None;
    }
    let new_keys: std::collections::HashSet<&str> = new.iter().map(|r| r.0.as_str()).collect();
    if new_keys.len() != new.len() {
        return None; // a key twice: the view's model can't hold that
    }
    let remove: Vec<&str> = old.iter().map(|r| r.0.as_str()).filter(|k| !new_keys.contains(k)).collect();
    let kept: Vec<&Row> = old.iter().filter(|r| new_keys.contains(r.0.as_str())).collect();
    let first = kept.first()?;
    let p = new.iter().position(|r| r.0 == first.0)?;
    if p + kept.len() > new.len() {
        return None;
    }
    let mut set = Vec::new();
    for (k, n) in kept.iter().zip(&new[p..p + kept.len()]) {
        if k.0 != n.0 {
            return None; // reordered (a local echo swapped for its server row lands here)
        }
        if k.1 != n.1 {
            set.push(n);
        }
    }
    Some(Ops { remove, prepend: &new[..p], append: &new[p + kept.len()..], set })
}

fn push_rows<'r>(s: &mut String, name: &str, rows: impl Iterator<Item = &'r Row>) {
    s.push_str(",\"");
    s.push_str(name);
    s.push_str("\":[");
    for (i, r) in rows.enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&r.1);
    }
    s.push(']');
}

impl Shown {
    /// Record `rows` (None = not splittable) as what the view now has; the delta that takes it there.
    pub fn publish(&mut self, rows: Option<Vec<Row>>) -> String {
        let base = self.rev;
        self.rev += 1;
        let rows = rows.unwrap_or_default();
        let delta = match diff(&self.rows, &rows) {
            Some(ops) => {
                let mut s = format!("{{\"rev\":{},\"base\":{base}", self.rev);
                s.push_str(",\"remove\":");
                s.push_str(&serde_json::to_string(&ops.remove).unwrap_or_else(|_| "[]".into()));
                push_rows(&mut s, "prepend", ops.prepend.iter());
                push_rows(&mut s, "append", ops.append.iter());
                push_rows(&mut s, "set", ops.set.into_iter());
                s.push('}');
                s
            }
            None => format!("{{\"rev\":{},\"full\":true}}", self.rev),
        };
        self.rows = rows;
        delta
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(spec: &[(&str, &str)]) -> Vec<Row> {
        spec.iter().map(|(k, b)| (k.to_string(), format!("{{\"id\":\"{k}\",\"body\":\"{b}\"}}"))).collect()
    }
    fn parse(delta: &str) -> serde_json::Value {
        serde_json::from_str(delta).expect("a delta is JSON")
    }
    fn ids(v: &serde_json::Value, f: &str) -> Vec<String> {
        v[f].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn split_and_join_round_trip_byte_for_byte() {
        let json = r#"[{"id":"$a","body":"x \"q\" ✓","n":1.5},{"id":"~txn1","echo":true}]"#;
        let r = split_rows(json).unwrap();
        assert_eq!(r.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["$a", "~txn1"]);
        assert_eq!(join_rows(&r), json);
        let vals: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        let via_values: Vec<Row> = vals.iter().map(|v| row_of(v).unwrap()).collect();
        assert_eq!(join_rows(&via_values), serde_json::to_string(&vals).unwrap());
        assert_eq!(split_rows(""), Some(vec![]));
        assert_eq!(split_rows("[]"), Some(vec![]));
        assert_eq!(split_rows("{}"), None);
        assert_eq!(split_rows(r#"[{"body":"no id"}]"#), None);
        assert_eq!(split_rows(r#"[{"id":""}]"#), None);
        assert_eq!(split_rows("[{\"id\":\"$a\"}"), None); // cut short
    }

    #[test]
    fn an_older_page_is_a_prepend_only() {
        let mut s = Shown::default();
        assert_eq!(parse(&s.publish(Some(rows(&[("c", "3"), ("d", "4")])))), serde_json::json!({"rev": 1, "full": true}));
        let d = parse(&s.publish(Some(rows(&[("a", "1"), ("b", "2"), ("c", "3"), ("d", "4")]))));
        assert_eq!(d["rev"], 2);
        assert_eq!(d["base"], 1);
        assert_eq!(ids(&d, "prepend"), ["a", "b"]);
        assert!(d["append"].as_array().unwrap().is_empty());
        assert!(d["set"].as_array().unwrap().is_empty());
        assert!(d["remove"].as_array().unwrap().is_empty());
    }

    #[test]
    fn new_lines_edits_reactions_and_deletions_of_loaded_rows() {
        let mut s = Shown::default();
        s.publish(Some(rows(&[("a", "1"), ("b", "2"), ("c", "3")])));
        // b edited, c gone (a hidden row), e new at the tail, an older page at the top — all in one load
        let d = parse(&s.publish(Some(rows(&[("z", "0"), ("a", "1"), ("b", "2 (edited)"), ("e", "5")]))));
        assert_eq!(ids(&d, "prepend"), ["z"]);
        assert_eq!(ids(&d, "append"), ["e"]);
        assert_eq!(ids(&d, "set"), ["b"]);
        assert_eq!(d["set"][0]["body"], "2 (edited)");
        assert_eq!(d["remove"], serde_json::json!(["c"]));
        assert_eq!(d["base"], 1);
    }

    #[test]
    fn what_cannot_be_a_delta_is_full() {
        let mut s = Shown::default();
        s.publish(Some(rows(&[("a", "1"), ("b", "2")])));
        // reorder (an echo swapped for its server row)
        assert_eq!(parse(&s.publish(Some(rows(&[("b", "2"), ("a", "1")]))))["full"], true);
        // everything replaced (a window rebuild)
        assert_eq!(parse(&s.publish(Some(rows(&[("x", "1")]))))["full"], true);
        // the view emptied, or rows that can't be keyed
        assert_eq!(parse(&s.publish(Some(vec![])))["full"], true);
        assert_eq!(parse(&s.publish(None))["full"], true);
        // a duplicate key
        s.publish(Some(rows(&[("a", "1")])));
        assert_eq!(parse(&s.publish(Some(rows(&[("a", "1"), ("a", "1")]))))["full"], true);
        // and after a full, deltas chain again from it
        s.publish(Some(rows(&[("a", "1")])));
        let d = parse(&s.publish(Some(rows(&[("a", "1"), ("b", "2")]))));
        assert_eq!(ids(&d, "append"), ["b"]);
        assert_eq!(d["base"].as_u64().unwrap() + 1, d["rev"].as_u64().unwrap());
    }

    /// The shared vectors (testvectors/timeline-delta; ConversationView.qml's applier replays the same file in
    /// tools/timeline-delta-test.mjs): every publish writes exactly the listed delta.
    #[test]
    fn the_shared_vectors() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/timeline-delta/vectors.json")).expect("vectors");
        let seqs = v["sequences"].as_array().expect("sequences");
        assert!(seqs.len() >= 4);
        for seq in seqs {
            let name = seq["name"].as_str().unwrap();
            let steps = seq["steps"].as_array().unwrap();
            let deltas = seq["deltas"].as_array().unwrap();
            assert_eq!(steps.len(), deltas.len(), "{name}");
            let mut s = Shown::default();
            for (i, (step, want)) in steps.iter().zip(deltas).enumerate() {
                let rows: Option<Vec<Row>> = step.as_array().unwrap().iter().map(row_of).collect();
                assert_eq!(&parse(&s.publish(rows)), want, "{name}: step {i}");
            }
        }
    }

    #[test]
    fn an_unchanged_publish_is_an_empty_delta() {
        let mut s = Shown::default();
        s.publish(Some(rows(&[("a", "1")])));
        let d = parse(&s.publish(Some(rows(&[("a", "1")]))));
        for f in ["prepend", "append", "set", "remove"] {
            assert!(d[f].as_array().unwrap().is_empty(), "{f}");
        }
    }
}
