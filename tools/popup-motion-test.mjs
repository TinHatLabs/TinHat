// popup-motion-test.mjs — ui-audit ws06: menus, popups and dialogs share ONE enter / exit, and its values are the ones
// both apps use. Checks crates/app/qml/Motion.qml (popup*) against the shared vector testvectors/popup-motion/
// popup-motion.json (the web's src/ui/popupMotion.test.ts checks tokens.css against the same file), that the two
// transitions read only those values (no literal there), and that every base type carries them.
//   node --test tools/popup-motion-test.mjs     (scripts/run-gates.sh runs it with the unit tests)
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { test } from "node:test";

const rd = (p) => readFileSync(fileURLToPath(new URL(`../${p}`, import.meta.url)), "utf8");
const V = JSON.parse(rd("testvectors/popup-motion/popup-motion.json"));
const motion = rd("crates/app/qml/Motion.qml");
const prop = (name) => {
  const m = motion.match(new RegExp(`readonly property \\w+ ${name}:\\s*([^/\\n]+)`));
  assert.ok(m, `Motion.qml has no ${name}`);
  return m[1].trim();
};
const STEP = { dur: "dur", short: "durShort", slow: "durSlow", long: "durLong" };
const defaultMs = (step) => Number(motion.match(new RegExp(`property int step${step[0].toUpperCase()}${step.slice(1)}:\\s*(\\d+)`))?.[1]);

test("durations: the shared steps, 0 while motion is off", () => {
  assert.equal(prop("popupEnterDur"), STEP[V.enterStep]);
  assert.equal(prop("popupExitDur"), STEP[V.exitStep]);
  assert.equal(defaultMs("dur"), V.enterMs);
  assert.equal(defaultMs("short"), V.exitMs);
  // the steps themselves are 0 while `animate` is off (Reduce motion: the app's switch OR the platform's)
  assert.match(motion, /readonly property int dur: animate && !probing \? stepDur : 0/);
  assert.match(motion, /readonly property int durShort: animate && !probing \? stepShort : 0/);
});

test("easing and scales: the shared values", () => {
  assert.equal(prop("popupEnterEasing"), `Easing.${V.enterEasing}`);
  assert.equal(prop("popupExitEasing"), `Easing.${V.exitEasing}`);
  assert.equal(Number(prop("popupEnterScale")), V.popupEnterScale);
  assert.equal(Number(prop("popupExitScale")), V.popupExitScale);
  assert.equal(Number(prop("dialogEnterScale")), V.dialogEnterScale);
});

test("the two transitions read only Motion.popup* (no literal duration, easing or scale)", () => {
  for (const f of ["ThPopupEnter", "ThPopupExit"]) {
    const src = rd(`crates/app/qml/${f}.qml`).split("\n").filter((l) => !l.trim().startsWith("//")).join("\n");
    assert.match(src, /^Transition \{/m, `${f} is a Transition`);
    for (const m of src.matchAll(/(duration|easing\.type):\s*([^;}\n]+)/g)) assert.match(m[2].trim(), /^Motion\.popup\w+$/, `${f}: ${m[0]}`);
    for (const m of src.matchAll(/\b(to|from):\s*([^;}\n]+)/g)) assert.match(m[2].trim(), /^(0|1|fromScale|Motion\.popup\w+)$/, `${f}: ${m[0]}`);
  }
  assert.match(rd("crates/app/qml/ThPopupEnter.qml"), /property real fromScale: Motion\.popupEnterScale/);
});

test("every base type carries the house enter / exit", () => {
  const want = { ThPopup: "Controls.Popup", ThDialog: "Controls.Dialog", ThMenuBase: "Controls.Menu", ThPromptDialog: "Kirigami.PromptDialog" };
  for (const [f, root] of Object.entries(want)) {
    const src = rd(`crates/app/qml/${f}.qml`);
    assert.match(src, new RegExp(`^${root.replace(".", "\\.")} \\{`, "m"), `${f} is a ${root}`);
    assert.match(src, /^\s+enter: ThPopupEnter \{[^}]*\}$/m, `${f} enter`);
    assert.match(src, /^\s+exit: ThPopupExit \{\}$/m, `${f} exit`);
  }
  assert.match(rd("crates/app/qml/ThDialog.qml"), /fromScale: Motion\.dialogEnterScale/);
  assert.match(rd("crates/app/qml/KeyMenu.qml"), /^ThMenuBase \{/m, "KeyMenu (ThMenu, NewMenu, …) is built on ThMenuBase");
  assert.match(rd("crates/app/qml/ConfirmDialog.qml"), /^ThDialog \{/m, "ConfirmDialog is a ThDialog");
  assert.match(rd("crates/app/qml/ThVeil.qml"), /Behavior on opacity \{\s*NumberAnimation \{ duration: Motion\.popupEnterDur/);
});

test("nothing takes a click while it fades out: every base type carries the exit shield", () => {
  const ids = { ThPopup: "p", ThDialog: "d", ThMenuBase: "mb", ThPromptDialog: "pd", EcOutputsPopup: "pop" };
  for (const [f, id] of Object.entries(ids)) {
    const src = rd(`crates/app/qml/${f}.qml`);
    assert.match(src, new RegExp(`^    id: ${id}$`, "m"), `${f} id`);
    assert.match(src, new RegExp(`^    property Item exitShield: ThExitShield \\{ popup: ${id} \\}`, "m"), `${f} exit shield`);
  }
  const sh = rd("crates/app/qml/ThExitShield.qml");
  assert.match(sh, /^MouseArea \{/m);
  assert.match(sh, /function onAboutToHide\(\) \{ shield\.armed = true \}/, "armed from aboutToHide");
  assert.match(sh, /function onClosed\(\) \{ shield\.armed = false \}/, "disarmed at closed");
  assert.match(sh, /function onAboutToShow\(\) \{ shield\.armed = false \}/, "disarmed at the next open");
  assert.match(sh, /^    enabled: armed$/m);
  assert.doesNotMatch(sh.split("\n").filter((l) => !l.trim().startsWith("//")).join("\n"), /popup\.enabled|\.enabled\s*=/, "never touches enabled");
});
