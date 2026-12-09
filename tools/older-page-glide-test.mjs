// older-page-glide-test.mjs — UI audit ws01 (timeline paging): the next older page is asked for DURING a glide (wheel run,
// flick, drag), not only when the movement ends. Tin Hat Web checks the same rule: src/features/chat/olderPage.test.ts.
//   node --test tools/older-page-glide-test.mjs
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { test } from "node:test";

const cv = readFileSync(fileURLToPath(new URL("../crates/app/qml/ConversationView.qml", import.meta.url)), "utf8");

test("a glide asks for the older page within _maybeLoadOlder's distance of the top", () => {
  const m = cv.match(/target: msgView\s+function onContentYChanged\(\) \{\s+if \(!\(msgView\.moving \|\| wheelAnim\.running\) \|\| msgView\.olderAnchor >= 0\) return\s+if \(!conv\.room \|\| conv\.room\.loadingOlder \|\| !conv\.mHasMore\) return\s+if \(\(msgView\.contentY - msgView\.originY\) >= msgView\.height \* 1\.5\) return\s+msgView\._maybeLoadOlder\(\)/);
  assert.ok(m, "the glide's contentY watch that asks for the older page is gone or changed");
  // the same distance as _maybeLoadOlder's own gate (a page asked for there must also pass that gate)
  assert.match(cv, /if \(\(contentY - originY\) >= height \* 1\.5\) return/);
  // a page in flight is never asked for twice: the controller's own flag, not the mirrored one (it lags a tick)
  assert.doesNotMatch(m[0], /conv\.mLoadingOlder/);
});

test("movement end still asks too (a slow drag that stops short of the distance)", () => {
  assert.match(cv, /onMovementEnded: \{[\s\S]{0,300}_maybeLoadOlder\(\)/);
  assert.match(cv, /function _afterScroll\(\) \{[\s\S]{0,300}_maybeLoadOlder\(\)/);
});
