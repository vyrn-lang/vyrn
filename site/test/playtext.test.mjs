import { test } from "node:test";
import assert from "node:assert/strict";
import { after, apply, before, editEach, History, inverse, merged, moved, shifted, withAll, withLine, withNext, wordAt } from "../public/play-text.js";

const caret = (at) => ({ anchor: at, head: at });
const range = (anchor, head) => ({ anchor, head });
const heads = (selections) => selections.map((s) => [s.anchor, s.head]);

test("edits are of the text before them, and their inverse takes them back", () => {
  const text = "one two three";
  const edits = [{ from: 0, to: 3, put: "1" }, { from: 4, to: 4, put: "and " }, { from: 8, to: 13, put: "" }];
  const next = apply(text, edits);
  assert.equal(next, "1 and two ");
  assert.equal(apply(next, inverse(text, edits)), text);
  assert.deepEqual([0, 3, 7, 13].map((at) => shifted(at, edits)), [0, 1, 9, 10]);
});

test("selections that touch become one, and the main one stays last", () => {
  assert.deepEqual(heads(merged([range(0, 4), range(3, 6), caret(9)])), [[0, 6], [9, 9]]);
  assert.deepEqual(heads(merged([caret(9), range(6, 3), range(4, 0)])), [[9, 9], [6, 0]]);
  assert.deepEqual(heads(merged([range(0, 2), range(2, 4)])), [[0, 2], [2, 4]]);
});

test("one edit runs at every selection, and each caret stands after its own", () => {
  const put = ({ from, to }) => ({ from, to, put: "xy", select: [from + 2, from + 2] });
  const { edits, selections } = editEach("a b c", [range(0, 1), range(4, 5), caret(3)], null, put);
  assert.equal(apply("a b c", edits), "xy bxy xy");
  assert.deepEqual(heads(selections).sort((a, b) => a[0] - b[0]), [[2, 2], [6, 6], [9, 9]]);
  assert.equal(editEach("a", [caret(0)], null, () => null), null);
});

test("a step is one character as a reader counts it", () => {
  const text = "a\u{1F600}e\u0301b";
  assert.deepEqual([after(text, 1), after(text, 3), before(text, 5), before(text, 3)], [3, 5, 3, 1]);
});

test("a word is moved over, and a line keeps the column it is left at", () => {
  const text = "let abc = 1\nx\nlonger line";
  const go = (at, name, extend = false) => moved(text, [caret(at)], name, extend, 1);
  assert.deepEqual(heads(go(4, "wordRight")), [[7, 7]]);
  assert.deepEqual(heads(go(7, "wordLeft", true)), [[7, 4]]);
  const down = go(6, "down");
  assert.deepEqual(heads(down), [[13, 13]]);
  assert.deepEqual(heads(moved(text, down, "down", false, 1)), [[20, 20]]);
  assert.deepEqual(wordAt(text, 5), [4, 7]);
});

test("the next match, every match and the next line get a caret", () => {
  const text = "ab ab\nab";
  const word = withNext(text, [caret(1)]);
  assert.deepEqual(heads(word), [[0, 2]]);
  assert.deepEqual(heads(withNext(text, word)), [[0, 2], [3, 5]]);
  assert.deepEqual(heads(withNext(text, withNext(text, [range(6, 8)]))), [[0, 2], [6, 8], [3, 5]]);
  assert.equal(withAll(text, [caret(0)]).length, 3);
  assert.deepEqual(heads(withLine(text, [caret(1)], "down")), [[1, 1], [7, 7]]);
});

test("typing without a pause is one step of the past, and a new edit drops the future", () => {
  const history = new History();
  let text = "";
  const type = (put, now) => {
    const edits = [{ from: text.length, to: text.length, put }];
    history.add({ text, edits, before: [caret(text.length)], after: [caret(text.length + put.length)], kind: "type", now });
    text = apply(text, edits);
  };
  const go = (step) => (step.edits.forEach((edits) => (text = apply(text, edits))), heads(step.selections)[0][0]);
  [..."ab"].forEach((c, i) => type(c, i));
  type("c", 5000);
  assert.equal(go(history.back()), 2);
  assert.equal(go(history.back()), 0);
  assert.equal(history.back(), null);
  assert.equal(go(history.forth()), 2);
  assert.equal(text, "ab");
  type("z", 5001);
  assert.equal(history.forth(), null);
});
