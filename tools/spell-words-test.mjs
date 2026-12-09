// spell-words-test.mjs — ws10b spell check: runs the composer's word picker from crates/app/qml/ComposerSpellCheck.qml
// (between its BEGIN spell-words pure / END spell-words pure markers, the code the app runs) on the vectors
// testvectors/spell-words/vectors.json: which words are checked, which are skipped (links, mentions, code, …), and the
// word still being typed. Tin Hat Web uses the browser's own spell check (docs/WEB-EXCEPTIONS.md), so there is no web
// mirror of this rule; the web's mirrored test is the pref (src/features/chat/spellPref.test.ts).
//   node --test tools/spell-words-test.mjs
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import assert from "node:assert/strict";
import { test } from "node:test";

const file = (p) => readFileSync(fileURLToPath(new URL(p, import.meta.url)), "utf8");
const qml = file("../crates/app/qml/ComposerSpellCheck.qml");
const V = JSON.parse(file("../testvectors/spell-words/vectors.json"));
const pure = qml.split("// BEGIN spell-words pure")[1]?.split("// END spell-words pure")[0]?.replace(/^[^\n]*\n/, "");

test("spellWords: the shared vectors", () => {
  assert.ok(pure, "ComposerSpellCheck.qml has no BEGIN spell-words pure / END spell-words pure block");
  const ctx = vm.createContext({});
  vm.runInContext(pure, ctx);
  assert.ok(V.cases.length >= 20);
  for (const c of V.cases) {
    const got = JSON.parse(JSON.stringify(ctx.spellWords(c.text, c.caret, c.names || [])));
    assert.deepEqual(got.map((w) => w.w), c.want, c.name);
    for (const w of got) assert.equal(c.text.slice(w.s, w.e), w.w, `${c.name}: offsets of ${w.w}`);
    if (c.offsets) assert.deepEqual(got.map((w) => [w.s, w.e]), c.offsets, `${c.name}: offsets`);
  }
});

test("spellWords: at most 400 words per scan (a pasted essay stays cheap)", () => {
  const ctx = vm.createContext({});
  vm.runInContext(pure, ctx);
  assert.equal(ctx.spellWords("word ".repeat(1000), -1, []).length, 400);
});

test("every app.mSpell* the component reads is on Main's root (an alias) and in AppCore", () => {
  // the 12.2.4-era rule (Main.qml: `property alias mReducedMotion: core.mReducedMotion`): `conv.app` is Main's root,
  // the state lives in AppCore. A missing alias = "Cannot assign to non-existent property" at run time.
  const main = file("../crates/app/qml/Main.qml");
  const core = file("../crates/app/qml/AppCore.qml");
  const used = [...new Set([...qml.matchAll(/sc\.app\.(mSpell\w+)/g)].map((m) => m[1]))].sort();
  assert.deepEqual(used, ["mSpellCheck", "mSpellLang", "mSpellWords"]);
  for (const p of used) {
    assert.match(main, new RegExp(`property alias ${p}: core\\.${p}\\b`), `Main.qml alias ${p}`);
    assert.match(core, new RegExp(`property (bool|string|var) ${p}:`), `AppCore.qml property ${p}`);
  }
  const pane = file("../crates/app/qml/AppearancePane.qml");
  for (const m of pane.matchAll(/pane\.app\.(mSpell\w+)/g)) assert.ok(used.includes(m[1]), `AppearancePane uses ${m[1]}`);
});
