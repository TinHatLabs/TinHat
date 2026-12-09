// timeline-delta-test.mjs — UI audit ws01 (timeline paging): runs the pure functions of crates/app/qml/ConversationView.qml
// (between its BEGIN timeline-delta pure / END timeline-delta pure markers, the exact code the app runs) on the shared
// vectors testvectors/timeline-delta/vectors.json (src/timeline_delta.rs writes those deltas, tested on the same file),
// with a stand-in ListModel; and checks that the view wires them.
//   node --test tools/timeline-delta-test.mjs
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import assert from "node:assert/strict";
import { test } from "node:test";

const file = (p) => readFileSync(fileURLToPath(new URL(p, import.meta.url)), "utf8");
const cv = file("../crates/app/qml/ConversationView.qml");
const body = cv.split("// BEGIN timeline-delta pure")[1]?.split("// END timeline-delta pure")[0];
assert.ok(body, "ConversationView.qml lost its BEGIN timeline-delta pure / END timeline-delta pure markers");
const ctx = vm.createContext({});
vm.runInContext(`${body}\nvar td = { chain: timelineDeltaChain, apply: applyTimelineDelta };`, ctx);
const { chain, apply } = ctx.td;
const V = JSON.parse(file("../testvectors/timeline-delta/vectors.json"));
const ids = (rows) => Array.from(rows, (r) => r.id); // a plain array of this realm (the block runs in its own vm context)

// a ListModel stand-in: the ids it holds, every call recorded; `rows` must always run before the model moves
function model(start) {
  const m = { ids: ids(start), log: [], next: null };
  m.api = {
    rows: (next) => { m.next = next; m.log.push("rows"); },
    remove: (i, row) => { assert.equal(m.ids[i], row.id, "removes the row it names"); m.ids.splice(i, 1); m.log.push("remove"); },
    insert: (i, rows) => { assert.ok(m.next, "rows() before insert"); m.ids.splice(i, 0, ...ids(rows)); m.log.push("insert"); assert.deepEqual(m.ids, ids(m.next), "after insert = the rows announced"); },
    append: (rows) => { m.ids.push(...ids(rows)); m.log.push("append"); assert.deepEqual(m.ids, ids(m.next), "after append = the rows announced"); },
    changed: (i, row) => { assert.equal(m.ids[i], row.id); m.log.push("changed"); },
  };
  return m;
}

test("the shared vectors: each delta takes the previous step's rows to the next step's, minus the ignored", () => {
  assert.ok(V.sequences.length >= 4);
  for (const seq of V.sequences) {
    const keep = (r) => !!r && !seq.ignored.includes(String(r.sender));
    let rows = null;
    let rev = -1;
    seq.steps.forEach((step, i) => {
      const d = seq.deltas[i];
      const ds = chain([JSON.stringify(d)], rev);
      if (d.full === true) {
        assert.equal(ds, null, `${seq.name} step ${i}: a full delta never applies`);
        rows = step.filter(keep); // the view re-reads messagesJson whole
        rev = d.rev;
        return;
      }
      assert.ok(ds, `${seq.name} step ${i}: chains from ${rev}`);
      const m = model(rows);
      const res = apply(rows, ds[0], keep, m.api);
      rows = res.rows;
      rev = d.rev;
      assert.deepEqual(JSON.parse(JSON.stringify(rows)), step.filter(keep), `${seq.name} step ${i}: rows`);
      assert.deepEqual(m.ids, ids(step.filter(keep)), `${seq.name} step ${i}: the model`);
      assert.ok(m.log.filter((x) => x === "insert").length <= 1, `${seq.name} step ${i}: one insert per page`);
      assert.deepEqual(ids(res.appended), ids((d.append || []).filter(keep)), `${seq.name} step ${i}: appended`);
    });
  }
});

test("a chain breaks on a gap, a full delta or a bad string; consecutive deltas chain", () => {
  const d = (rev, base) => JSON.stringify({ rev, base, remove: [], prepend: [], append: [], set: [] });
  assert.equal(chain([d(3, 2)], 1), null);
  assert.equal(chain([JSON.stringify({ rev: 2, full: true })], 1), null);
  assert.equal(chain(["{"], 1), null);
  assert.equal(chain([d(2, 1), d(4, 3)], 1), null);
  assert.equal(chain([d(2, 1), d(3, 2)], 1).length, 2);
  assert.equal(chain([], 7).length, 0);
});

test("an older page of rows already on screen: only the page is touched, in one insert at the top", () => {
  const old = Array.from({ length: 1000 }, (_, i) => ({ id: `$o${i}`, sender: "@a:lab", body: "x" }));
  const page = Array.from({ length: 150 }, (_, i) => ({ id: `$p${i}`, sender: "@a:lab", body: "y" }));
  const m = model(old);
  const res = apply(old, { rev: 2, base: 1, remove: [], prepend: page, append: [], set: [] }, () => true, m.api);
  assert.deepEqual(m.log, ["rows", "insert"]);
  assert.equal(res.rows.length, 1150);
  assert.equal(res.rows[150], old[0], "the rows already loaded keep their objects (nothing re-parsed)");
});

test("the view wires it: deltas queued on messagesDeltaChanged, applied by the tick, full read only as the fallback", () => {
  assert.match(cv, /function onMessagesDeltaChanged\(\) \{[\s\S]{0,400}conv\._deltaQ\.push\(String\(conv\.room\.messagesDelta \|\| ""\)\)/);
  assert.match(cv, /var viaDelta = !conv\._needFull && conv\._applyDeltas\(\)/);
  assert.match(cv, /var ds = conv\.timelineDeltaChain\(conv\._deltaQ, conv\._msgRev\)/);
  assert.match(cv, /var res = conv\.applyTimelineDelta\(arr, ds\[k\], keep, m\)/);
  assert.match(cv, /insert: function \(i, rows\) \{ msgModel\.insert\(i, items\(rows\)\) \}/, "a page is one ListModel.insert of all its rows");
  assert.doesNotMatch(cv, /conv\.room\.messagesJson !== conv\._messagesRaw/, "the tick compares the whole timeline string again");
});
