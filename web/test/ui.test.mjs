// The parts of vyrn-ui.js that need no document: which item a key moves to, and
// which source a copy button takes.
//
// Run: node --test web/test/
import { test } from "node:test";
import assert from "node:assert/strict";
import { addMonths, dayOf, holds, idOf, isShortcut, moveBy, nearestSource, nextWith, tagsIn, textOf, weeksOf } from "../vyrn-ui.js";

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

test("a day moved by months stays inside the month it comes to", () => {
  const move = (day, months) => textOf(addMonths(dayOf(day), months));
  assert.equal(move("2027-01-31", 1), "2027-02-28");
  assert.equal(move("2028-01-31", 1), "2028-02-29");
  assert.equal(move("2026-12-15", 1), "2027-01-15");
  assert.equal(move("2028-02-29", -12), "2027-02-28");
  assert.equal(move("0026-05-09", 1), "0026-06-09");
  assert.ok(Number.isNaN(dayOf("31.12.2026")));
});

test("the weeks of a month start with the day asked for and hold each day once", () => {
  const rows = (day, first) => weeksOf(dayOf(day), first).map((w) => w.map((d) => (d === null ? "." : new Date(d).getUTCDate())).join(" "));
  assert.deepEqual(rows("2026-12-26", 1), [". 1 2 3 4 5 6", "7 8 9 10 11 12 13", "14 15 16 17 18 19 20", "21 22 23 24 25 26 27", "28 29 30 31 . . ."]);
  assert.equal(rows("2026-12-01", 7)[0], ". . 1 2 3 4 5");
  assert.equal(rows("2027-02-10", 1).length, 4);
});

test("a search finds every word, whatever the case and the accents", () => {
  assert.ok(holds("Reykjav\u00edk, Iceland", "ICE reykjavik"));
  assert.ok(!holds("Oslo", "osl bergen"));
  assert.ok(holds("Oslo", ""));
});

test("a shortcut is its key and exactly its modifiers", () => {
  const e = (key, on = {}) => ({ key, code: "KeyK", ctrlKey: false, altKey: false, metaKey: false, shiftKey: false, ...on });
  assert.equal(isShortcut("Control+K Meta+K", e("k", { metaKey: true })), true);
  assert.equal(isShortcut("Control+K", e("K", { ctrlKey: true, shiftKey: true })), false);
  assert.equal(isShortcut("Control+K", e("\u043b", { ctrlKey: true })), true, "a Cyrillic keyboard");
  assert.equal(isShortcut("Control+K", e("t", { ctrlKey: true })), false, "a Dvorak keyboard has another letter there");
});

test("tags are trimmed and stand once", () => {
  assert.deepEqual(tagsIn(" art,, new books ,art"), ["art", "new books"]);
});
