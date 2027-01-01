import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { asset } from "./out.mjs";
import { instantiatePlay } from "../public/play-wasm.js";
import { lineCol } from "../public/play-edit.js";
import { hoverHtml, markOf, splitParams } from "../public/play-intel.js";
import { matchOf, prefixAt, ranked, snippetOf } from "../public/play-suggest.js";
import { sheet } from "./sheet.mjs";

const root = new URL("../../", import.meta.url);
const intelJs = (await Promise.all(["intel", "suggest"].map((n) => readFile(fileURLToPath(new URL(`site/public/play-${n}.js`, root)), "utf8")))).join("");
const play = await instantiatePlay(await readFile(asset("play.wasm")));
const labels = (answer) => answer.items.map((i) => i.label);

const FIELD_PATH = 'import { fieldPath } from "std/json/decoder"\n\nfn main() -> Int64 {\n    let parts = fieldPath("a,b", ",")\n    return 0\n}\n';

test("a caret maps to a 1-based line and a column in code points", () => {
  assert.deepEqual(lineCol("ab\n\u{1F600}c", 6), { line: 2, col: 3 });
  assert.deepEqual(lineCol("", 0), { line: 1, col: 1 });
});

test("the prefix is the identifier run before the caret", () => {
  assert.deepEqual(prefixAt("xs.pu", 5), { start: 3, prefix: "pu" });
  assert.deepEqual(prefixAt("xs.", 3), { start: 3, prefix: "" });
});

test("a prefix beats a word inside a name, and that beats letters in order", () => {
  const items = ["bytePush", "pickUpHere", "push", "map", "push"].map((label) => ({ label }));
  assert.deepEqual(ranked(items, "pu").map(({ item }) => item.label), ["push", "bytePush", "pickUpHere"]);
  assert.equal(ranked(items, "").length, 4);
  assert.deepEqual(matchOf("parseDate", "pd").at, [0, 5]);
  assert.equal(matchOf("push", "hs"), null);
});

test("a name to import is offered from its second letter, after a name in scope", () => {
  const items = [{ label: "readLine", module: "std/io" }, { label: "readings" }];
  assert.deepEqual(ranked(items, "r").map(({ item }) => item.label), ["readings"]);
  assert.deepEqual(ranked(items, "re").map(({ item }) => item.label), ["readings", "readLine"]);
});

test("a snippet's places are found in the text it puts in, the last one last", () => {
  const { text, stops } = snippetOf(["for ${1:x} in ${2:xs} {", "\tuse($1)$0", "}"], "  ");
  assert.equal(text, "for x in xs {\n  \tuse(x)\n  }");
  assert.deepEqual(stops.map((s) => s.map(([a, b]) => text.slice(a, b))), [["x", "x"], ["xs"], [""]]);
  assert.deepEqual(snippetOf(["a"]).stops, [[[1, 1]]]);
});

test("a name of std that no import brings in is not in scope", () => {
  const src = (head) => `${head}fn main() -> Int64 {\n    \n    return 0\n}\n`;
  const prints = (head, line) => labels(play.complete(src(head), {}, line, 5)).filter((l) => l === "print").length;
  assert.equal(prints("", 2), 0);
  assert.equal(prints('import { print } from "std/io"\n', 3), 1);
});

test("std's exports come with their module, and the import of one is an edit", () => {
  const { items, snippets } = play.stdExports();
  assert.equal(items.find((i) => i.label === "parseDate").module, "std/time");
  assert.ok(Object.values(snippets).every((s) => s.prefix && s.body));
  assert.deepEqual(play.importEdit(FIELD_PATH, "trailing", "std/json/decoder"), { line: 1, col: 19, text: ", trailing" });
});

test("a refused name brings the import that answers it", () => {
  const [d] = play.check("fn main() -> Int64 {\n    printError(\"a\")\n    return 0\n}\n", "vyrn").diagnostics;
  assert.deepEqual(d.fixes, [{ title: 'Import `printError` from "std/io"', edits: [[1, 1, 1, 'import { printError } from "std/io"\n\n']] }]);
});

test("a name whose type the line does not show has a hint, and a refused type has none", () => {
  const hints = (src) => play.names(src, {}).hints;
  assert.ok(hints(FIELD_PATH).some((h) => JSON.stringify(h).includes(": String")), JSON.stringify(hints(FIELD_PATH)));
  assert.doesNotMatch(JSON.stringify(hints("fn main() -> Int64 {\n    let x = nope()\n    return 0\n}\n")), /error/);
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
  assert.ok(classes.size > 1, [...classes].join(" "));
  const css = sheet.replace(/\/\*[\s\S]*?\*\//g, "");
  const leaks = [];
  for (const [, selectors] of css.matchAll(/([^{}]+)\{[^{}]*\}/g)) {
    for (const sel of selectors.split(",")) {
      for (const c of classes) {
        if (new RegExp(`\\.${c}(?![\\w-])`).test(sel) && !/\.intel(?![\w-])/.test(sel)) leaks.push(`${sel.trim()} styles .${c}`);
      }
    }
  }
  assert.deepEqual(leaks, []);
});

const PUSHED = 'fn main() -> Int64 {\n    print("hello")\n    let xs: Array<Int64, 2> = [1, 2]\n    xs.push(3)\n    return 0\n}\nimport { print } from "std/io"\n';

test("the hover box shows each name of the buffer that resolves, a builtin function included", async () => {
  assert.match(await hoverHtml(play, PUSHED, {}, 1, 4, []), /<pre class="sig">.*main/);
  // What a lens knows of the function declared there stands under the signature.
  const more = (at) => (String(at) === "1,4" ? "Runs on the GPU." : undefined);
  assert.match(await hoverHtml(play, PUSHED, {}, 1, 4, [], undefined, more), /<pre class="sig">.*main.*<div class="doc">.*Runs on the GPU\./s);
  assert.doesNotMatch(await hoverHtml(play, PUSHED, {}, 2, 6, [], undefined, more), /Runs on/);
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
