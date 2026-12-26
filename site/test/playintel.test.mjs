import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { instantiatePlay } from "../public/play-wasm.js";
import { hoverHtml, lineCol, markOf, prefixAt, rank, splitParams } from "../public/play-intel.js";
import { sheet } from "./sheet.mjs";

const root = new URL("../../", import.meta.url);
const intelJs = await readFile(fileURLToPath(new URL("site/public/play-intel.js", root)), "utf8");
const play = await instantiatePlay(await readFile(fileURLToPath(new URL("out/play.wasm", root))));
const labels = (answer) => answer.items.map((i) => i.label);

const FIELD_PATH = 'import { fieldPath } from "std/jsondec"\n\nfn main() -> Int64 {\n    let parts = fieldPath("a,b", ",")\n    return 0\n}\n';

test("a caret maps to a 1-based line and a column in code points", () => {
  assert.deepEqual(lineCol("ab\n\u{1F600}c", 6), { line: 2, col: 3 });
  assert.deepEqual(lineCol("", 0), { line: 1, col: 1 });
});

test("the prefix is the identifier run before the caret", () => {
  assert.deepEqual(prefixAt("xs.pu", 5), { start: 3, prefix: "pu" });
  assert.deepEqual(prefixAt("xs.", 3), { start: 3, prefix: "" });
});

test("prefix matches rank before substring matches, once per label", () => {
  const items = ["popAll", "push", "unshift", "push", "map"].map((label) => ({ label }));
  assert.deepEqual(rank(items, "pu").map((i) => i.label), ["push"]);
  assert.deepEqual(rank(items, "sh").map((i) => i.label), ["push", "unshift"]);
  assert.deepEqual(rank(items, "").length, 4);
});

test("the active parameter is cut out at depth zero", () => {
  const sig = "fn put(m: Map<String, Int64>, k: String) -> Bool";
  assert.deepEqual(splitParams(sig, 1), ["fn put(m: Map<String, Int64>,", " k: String", ") -> Bool"]);
  assert.equal(splitParams(sig, 2), null);
  assert.equal(splitParams("Int64", 0), null);
});

test("typing a dot after an array offers the array's members", () => {
  const src = "fn main() -> Int64 {\n    let xs = [1,2]; xs.\n    return 0\n}\n";
  const got = labels(play.complete(src, {}, 2, 24));
  for (const m of ["at", "length", "copy"]) assert.ok(got.includes(m), `${m} in ${got}`);
});

test("a name offers the locals, the imports and the keywords", () => {
  const got = labels(play.complete(FIELD_PATH, {}, 5, 5));
  for (const m of ["parts", "fieldPath", "return"]) assert.ok(got.includes(m), `${m} in ${got}`);
});

test("hovering a std function shows its signature and its doc", () => {
  const h = play.hover(FIELD_PATH, {}, 4, 18);
  assert.match(h.signature, /fn fieldPath\(parent: String, field: String\) -> String/);
  assert.match(h.doc, /^A dotted path extended by a record field/);
});

test("inside a call the signature names the argument under the caret", () => {
  const h = play.signature(FIELD_PATH, {}, 4, 34);
  assert.match(h.signature, /fn fieldPath/);
  assert.equal(h.arg, 1);
  assert.deepEqual(play.signature(FIELD_PATH, {}, 5, 5), {});
});

test("a floating box's classes are styled only under .intel, so no shell rule reaches it", () => {
  const classes = new Set([...intelJs.matchAll(/floating\("([^"]+)"\)/g)].flatMap((m) => m[1].split(" ")));
  assert.ok(classes.has("intel") && classes.size > 1, [...classes].join(" "));
  const css = sheet.replace(/\/\*[\s\S]*?\*\//g, "");
  const leaks = [];
  for (const [, selectors] of css.matchAll(/([^{}]+)\{[^{}]*\}/g)) {
    for (const sel of selectors.split(",")) {
      for (const c of classes) {
        if (c !== "intel" && new RegExp(`\\.${c}(?![\\w-])`).test(sel) && !/\.intel(?![\w-])/.test(sel)) leaks.push(`${sel.trim()} styles .${c}`);
      }
    }
  }
  assert.deepEqual(leaks, []);
});

const PUSHED = 'fn main() -> Int64 {\n    print("hello")\n    let xs: Array<Int64, 2> = [1, 2]\n    xs.push(3)\n    return 0\n}\nimport { print } from "std/io"\n';

test("the hover box shows each name of the buffer that resolves, a builtin function included", async () => {
  assert.match(await hoverHtml(play, PUSHED, {}, 1, 4, []), /<pre class="sig">.*main/);
  assert.match(await hoverHtml(play, PUSHED, {}, 2, 6, []), /<pre class="sig">.*print/);
  assert.match(await hoverHtml(play, PUSHED, {}, 3, 9, []), /<pre class="sig">.*xs/);
  assert.equal(await hoverHtml(play, PUSHED, {}, 1, 21, []), "");
});

test("a refused call marks from its callee's name and hovers there", async () => {
  const [d] = play.check(PUSHED, "vyrn").diagnostics;
  assert.deepEqual([d.line, d.col], [4, 8]);
  assert.equal(markOf(d, "    xs.push(3)  ")[0], 8);
  assert.match(await hoverHtml(play, PUSHED, {}, 4, 9, [d]), /^<div class="diag error">.*needs an Array/);
});

test("a diagnostic without a column marks its line's text and hovers there", async () => {
  const [at] = play.check(PUSHED, "vyrn").diagnostics;
  const d = { ...at, col: 0, endCol: 0 };
  assert.deepEqual(markOf(d, "    xs.push(3)  "), [5, 15]);
  assert.equal(markOf(d, "   "), null);
  assert.match(await hoverHtml(play, PUSHED, {}, 4, 6, [d]), /^<div class="diag error">.*needs an Array/);
});

test("without a Vyrn reader a hover shows the diagnostic and no name", async () => {
  const d = { line: 1, col: 1, endCol: 7, severity: "error", message: "a grammar refusal" };
  assert.equal(await hoverHtml(null, "syntax T\n", {}, 1, 2, [d]), '<div class="diag error">a grammar refusal</div>');
  assert.equal(await hoverHtml(null, "fn main\n", {}, 1, 2, []), "");
});

test("a fixed-size array is not offered push", () => {
  const src = "fn main() -> Int64 {\n    let xs = [1, 2]; xs.\n    return 0\n}\n";
  const got = labels(play.complete(src, {}, 2, 25));
  assert.ok(got.includes("at") && !got.includes("push"), got.join(" "));
});

test("the editor answers from the project's other tabs", () => {
  const files = { "app/shape.vyrn": "export type Point = { export x: Int64 }\nexport fn at(x: Int64) -> Point { return Point { x: x } }\n" };
  const src = 'import { at } from "./shape"\nfn main() -> Int64 {\n    let p = at(1)\n    return p.x\n}\n';
  const project = { path: "app/main.vyrn", files };
  assert.deepEqual(labels(play.complete(src, project, 4, 14)).filter((l) => l === "x"), ["x"]);
  assert.match(play.hover(src, project, 3, 13).signature, /fn at\(x: Int64\) -> Point/);
  assert.equal(play.signature(src, project, 3, 16).arg, 0);
});
