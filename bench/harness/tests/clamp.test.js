// site/guide/tests.vyrn in JavaScript, for tools.py.
const { test } = require("node:test");
const assert = require("node:assert/strict");

function clamp(x, lo, hi) {
  if (x < lo) return lo;
  if (x > hi) return hi;
  return x;
}

test("clamp holds the bounds", () => {
  assert.equal(clamp(5, 0, 10), 5);
  assert.equal(clamp(-3, 0, 10), 0);
  assert.equal(clamp(99, 0, 10), 10);
});

test("clamp leaves a value inside them alone", () => {
  assert.ok(clamp(7, 0, 10) === 7);
});
