// persona-test.mjs — tile-avatars (2026-12-17): runs the pure functions of crates/app/qml/TilePicture.qml (between its
// BEGIN pure / END pure markers, the exact code the app runs) against testvectors/persona/vectors.json "tile", the SAME
// file Tin Hat Web's src/core/matrix/persona.test.ts reads, so a camera-off picture is the same size on both apps.
//   node --test tools/persona-test.mjs      (scripts/run-gates.sh runs it with the unit tests)
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import assert from "node:assert/strict";
import { test } from "node:test";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const qml = readFileSync(here("../crates/app/qml/TilePicture.qml"), "utf8");
const body = qml.split("// BEGIN pure")[1]?.split("// END pure")[0]?.replace(/^[^\n]*\n/, "");
assert.ok(body, "TilePicture.qml lost its BEGIN pure / END pure markers");
const ctx = vm.createContext({});
vm.runInContext(`${body}\nvar tp = { pictureDiameter: pictureDiameter, pictureCentreY: pictureCentreY, tileLabelRow: tileLabelRow };`, ctx);
const { pictureDiameter, pictureCentreY, tileLabelRow } = ctx.tp;
const vectors = JSON.parse(readFileSync(here("../testvectors/persona/vectors.json"), "utf8"));

test("the app's label row, margins and smallest picture are the ones the vectors (and the web) use", () => {
  assert.match(qml, /readonly property int labelRow: 22\b/);
  assert.match(qml, /readonly property int margin: Tokens\.space4\b/); // 8
  assert.match(qml, /readonly property int edge: Tokens\.space1\b/); // 2
  assert.match(qml, /readonly property int smallest: 16\b/);
  assert.match(qml, /labelRowNow: tileLabelRow\(labelRow, Th\.textScale\)/, "the label row follows the text size");
  for (const c of vectors.tile) { assert.equal(c.margin, 8, c.name); assert.equal(c.edge, 2, c.name); }
});

test("label row vectors: grows with the text size, never shrinks", () => {
  for (const r of vectors.labelRow) assert.equal(tileLabelRow(22, r.textScale), r.strip, String(r.textScale));
});

test("tile picture vectors: diameter + centre", () => {
  assert.ok(vectors.tile.length >= 20);
  for (const c of vectors.tile) {
    assert.equal(pictureDiameter(c.w, c.h, c.strip, c.margin, c.edge, 16), c.d, `${c.name}: diameter`);
    assert.equal(pictureCentreY(c.w, c.h, c.strip, c.margin, c.edge, 16), c.cy, `${c.name}: centre`);
  }
});

test("every tile size: inside the tile, never on the label, never more than 80 % of the short side", () => {
  for (const strip of [22, 28, 33]) for (let w = 40; w <= 1600; w += 13) for (let h = 30; h <= 1000; h += 11) {
    const d = pictureDiameter(w, h, strip, 8, 2, 16), cy = pictureCentreY(w, h, strip, 8, 2, 16), s = Math.min(w, h);
    const room = Math.min(w - 4, h - strip - 4);
    assert.ok(d >= 0 && (d <= Math.round(s * 0.8 + 0.5) || d <= s - 16), `${w}x${h}: ${d} too big`);
    if (d > 0) assert.ok(cy - d / 2 >= 1.5 && cy + d / 2 <= h - 1.5 && d <= w - 4, `${w}x${h}/${strip}: outside the tile`);
    // every picture shown stays above the label (review r1: the tiny-tile branch used to sit on it)
    if (d > 0) assert.ok(cy + d / 2 <= h - strip - 1.5 && d * 2 >= 16, `${w}x${h}/${strip}: on the label`);
    else assert.ok(room * 2 < 16, `${w}x${h}/${strip}: hidden only when too small`);
  }
});

// the tile's name label (CallIsland.qml): its width never goes NaN (Qt ignores a NaN width and keeps the first pass's 0,
// so every name vanished from the tiles in a lab build) and it reserves only the marks that are shown
test("the tile name label keeps its width: shown marks only, the row's spacing token, never NaN", () => {
  const island = readFileSync(here("../crates/app/qml/CallIsland.qml"), "utf8");
  const i = island.indexOf("id: tileNameLabel");
  assert.ok(i > 0, "the tile name label");
  const label = island.slice(i, i + 1600);
  assert.match(label, /if \(c === tileNameLabel \|\| !c\.visible\) continue/, "only shown marks are reserved");
  assert.match(label, /if \(isFinite\(cw\)\) w \+= cw \+ Tokens\.space3/, "the row's own spacing token");
  assert.doesNotMatch(label, /row\.spacing/, "not the spacing read through parent (undefined on the first pass)");
  assert.match(label, /if \(!isFinite\(room\)\) room = /, "never a NaN width");
  assert.doesNotMatch(label, /- 60 - \(waveRow\.visible \? 43 \+ 6 : 0\) - 70/, "not the fixed 12.3.0 reserve (\"Te…\" on a strip tile)");
});

test("small picture tiles keep their buttons for their own hover (as the web)", () => {
  const island = readFileSync(here("../crates/app/qml/CallIsland.qml"), "utf8");
  assert.match(island, /readonly property bool quietButtons: modelData\.kind === "avatar" \|\| \(modelData\.cameraMuted === true && modelData\.screenshare !== true\)\n/, "every picture tile (a muted camera too): buttons on the tile's own hover");
  assert.match(island, /readonly property bool chromeOn: island\.app\.callChromeShown \|\| tapReveal\.shown\n/, "asm-1232: a tap shows the tile's buttons");
  assert.match(island, /readonly property bool revealed: tileHover\.hovered \|\| tapReveal\.shown\n/);
  assert.match(island, /function btnLive\(on\) \{ return chromeOn && \(!quietButtons \|\| revealed \|\| on === true\) \}/);
  assert.equal((island.match(/enabled: tile\.btnLive\(/g) || []).length, 8, "review r2: a hidden button takes no clicks");
  const half = island.match(/opacity: tile\.chromeOn \? \(\(tile\.revealed \|\| hovered[^\n]*/g) || [];
  assert.ok(half.length >= 8, "the tile buttons");
  for (const l of half) assert.match(l, /\? 1\.0 : \(tile\.quietButtons \? 0\.0 : 0\.5\)\) : 0\.0/, l.trim());
});

// asm-1232 (12.3.2): a touch screen has no hover, so a tap on a picture tile shows its buttons for the shared time
// (testvectors/persona "tileButtons"; Tin Hat Web Tile.tsx tapShown). Real touch delivery: scripts/tile-tap-reveal-test.qml.
test("a tap on a touch screen shows a picture tile's buttons for the shared time (mouse keeps its hover)", () => {
  assert.equal(typeof vectors.rules.buttons, "string");
  assert.match(qml, new RegExp(`readonly property int tapRevealMs: ${vectors.tileButtons.tapRevealMs}\\b`), "the vectors' number");
  const rev = readFileSync(here("../crates/app/qml/TileTapReveal.qml"), "utf8");
  assert.match(rev, /property int revealMs: TilePicture\.tapRevealMs\n/);
  assert.match(rev, /TapHandler \{\n\s+acceptedDevices: PointerDevice\.TouchScreen\n\s+onTapped: reveal\.show\(\)/, "touch screen taps only");
  assert.match(rev, /function show\(\) \{ shown = true; hideTimer\.restart\(\) \}/, "each tap restarts the time");
  const island = readFileSync(here("../crates/app/qml/CallIsland.qml"), "utf8");
  assert.equal((island.match(/TileTapReveal \{ id: tapReveal; anchors\.fill: parent \}/g) || []).length, 1, "the tile's view layer");
  assert.doesNotMatch(island, /opacity: app\.callChromeShown \? \(\(tileHover\.hovered/, "every tile button follows the tap too");
});
