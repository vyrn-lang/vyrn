// The goal panel prints what `vyrn/goals` answers: each goal's hypotheses,
// then its target, before and after the tactic, with the source's `<` escaped.
//
// Run: node --test editor/vscode/test/*.test.mjs   (no install needed)
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { goalsHtml } = require(fileURLToPath(new URL("../extension.js", import.meta.url)));

test("a tactic shows its goals before and after, hypotheses first", () => {
  const html = goalsHtml({
    before: [{ hyps: ["xs: List<T>", "ih: rev(xs) == xs"], target: "rev(rev(xs)) == xs" }],
    after: [],
  });
  assert.match(html, /<h3>Before<\/h3><pre>xs: List&lt;T&gt;\nih: rev\(xs\) == xs\n\|- rev\(rev\(xs\)\) == xs<\/pre>/);
  assert.match(html, /<h3>After<\/h3><p>no goals<\/p>/);
});

test("an arm shows its one goal and no after", () => {
  const html = goalsHtml({ before: [{ hyps: [], target: "a == a" }], after: null });
  assert.ok(!html.includes("After"), html);
});

test("no tactic under the cursor says so", () => {
  assert.match(goalsHtml(null), /on no tactic/);
});
