// The parts of vyrn-ui.js that need no document: which item a key moves to, and
// which source a copy button takes.
//
// Run: node --test web/test/
import { test } from "node:test";
import assert from "node:assert/strict";
import { idOf, moveBy, nearestSource, nextWith } from "../vyrn-ui.js";

test("arrow keys wrap, and Home and End reach the ends", () => {
  assert.deepEqual(["ArrowRight", "ArrowLeft", "Home", "End"].map((k) => moveBy(k, 2, 3)), [0, 1, 0, 2]);
  assert.equal(moveBy("ArrowLeft", 0, 3), 2);
  assert.equal(moveBy("ArrowRight", 0, 0), -1);
  assert.equal(moveBy("a", 0, 3), -1);
});

test("keys follow the text direction and the orientation", () => {
  assert.equal(moveBy("ArrowLeft", 0, 3, { rtl: true }), 1);
  assert.equal(moveBy("ArrowRight", 0, 3, { rtl: true }), 2);
  assert.equal(moveBy("ArrowDown", 0, 3, { vertical: true, rtl: true }), 1);
  // A vertical list leaves the horizontal keys to the page.
  assert.equal(moveBy("ArrowRight", 0, 3, { vertical: true }), -1);
});

test("a copy button takes the source nearest to it", () => {
  const box = (source, parentElement) => ({ querySelector: () => source, parentElement });
  const page = box("first on the page", null);
  assert.equal(nearestSource(box(null, box(null, box("its block", page)))), "its block");
  assert.equal(nearestSource(box(null, box(null, null))), null);
});

test("a letter moves to the next item that starts with it, past the end too", () => {
  const items = ["Copy page", " Open ", "copy link"];
  assert.equal(nextWith("c", 0, items), 2);
  assert.equal(nextWith("C", 2, items), 0);
  assert.equal(nextWith("o", 1, items), 1);
  assert.equal(nextWith("x", 0, items), -1);
});

test("a hash that does not decode names nothing", () => {
  assert.equal(idOf("#a%20b"), "a b");
  assert.deepEqual(["", "#", "#%", "#%zz"].map(idOf), [null, null, null, null]);
});
