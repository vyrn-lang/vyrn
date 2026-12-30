import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { asset } from "./out.mjs";
import { runVyrn } from "../../web/wasi-min.js";

const { exports: parts } = await runVyrn(await readFile(asset("parts.wasm")));
const tree = (more) => parts.treeHtml(JSON.stringify({ files: [], folders: [], shut: [], changes: {}, icons: {}, current: "", ...more }));
const paths = (html) => [...html.matchAll(/data-path="([^"]*)"/g)].map((m) => m[1]);

test("the tree has a row for each file and folder, and folders come first", () => {
  const html = tree({ files: ["z.vyrn", "a/b/x.ts", "lib/q.vyrn"], folders: ["empty"], shut: ["lib"], changes: { "z.vyrn": "added" }, current: "z.vyrn" });
  assert.deepEqual(paths(html), ["a/b", "a/b/x.ts", "empty", "lib", "lib/q.vyrn", "z.vyrn"]);
  assert.equal(html.match(/<details open/g).length, 2);
  assert.match(html, /<button[^>]*data-path="z\.vyrn"[^>]*aria-current="true"|aria-current="true"[^>]*data-path="z\.vyrn"/);
});

test("a name that holds markup is text in the tree and in the changes", () => {
  const name = '<img src=x onerror="1">.vyrn';
  // Between two quotes of an attribute a `<` is a character like any other.
  const markup = (html) => html.replace(/"[^"]*"/g, '""');
  assert.ok(!markup(tree({ files: [name] })).includes("<img"));
  assert.ok(!markup(parts.changesHtml(name, "a", "<img src=x>", false, true, "")).includes("<img"));
  assert.ok(!parts.previewHtml("a.md", "<img src=x onerror=1> [a](javascript:x)", false).match(/<img|href="javascript/));
});

test("a file has the icon its project gives it, in the tree, in the changes and alone", () => {
  const own = '<svg xmlns="http://www.w3.org/2000/svg" onload="a"><path fill="red" d="M0 0h9v9z"/></svg>';
  const src = 'src="data:image/svg+xml,' + encodeURIComponent(own) + '"';
  const count = (html) => html.split(src).length - 1;
  assert.equal(count(tree({ files: ["a.calc", "b.calc"], icons: { "a.calc": own } })), 1);
  assert.equal(count(parts.changesHtml("a.calc", "a", "b", false, true, own)), 1);
  assert.equal(count(parts.iconHtml("a.calc", own)), 1);
  assert.match(parts.iconHtml("a.calc", own.replace("red", "currentColor")), /<span[^>]*style="--icon: url\(data:image/);
  assert.match(parts.iconHtml("a.calc", ""), /^<svg/);
});

test("one hunk is taken back, and the others stay", () => {
  const from = Array.from({ length: 30 }, (_, i) => `l${i}`);
  const [a, b] = [from.join("\n"), from.toSpliced(2, 1, "new").toSpliced(25, 0, "more").join("\n")];
  assert.equal(parts.newLines(a, b), "2,25");
  assert.equal(parts.changesHtml("a", a, b, false, true, "").match(/data-undo/g).length, 2);
  assert.equal(parts.restored(a, b, 0n), from.toSpliced(25, 0, "more").join("\n"));
  assert.equal(parts.restored(a, b, 1n), from.toSpliced(2, 1, "new").join("\n"));
  assert.equal(parts.restored(a, b, 9n), b);
  assert.ok(!parts.changesHtml("a", a, b, false, false, "").includes("data-undo"), "a commit is not edited");
});

test("a file that is new has nothing to take back", () => {
  const html = parts.changesHtml("a.vyrn", "", "one\n", false, true, "");
  assert.ok(html.includes('data-act="open"') && !html.includes("data-undo") && !html.includes('data-act="restore"'));
});

test("the colours are counted in units of UTF-16", () => {
  const src = "// é😀\nconst a = 'x';";
  const inks = JSON.parse(parts.inksJson("a.ts", src));
  assert.deepEqual(inks.map(([at, n, cls]) => [src.slice(at, at + n), cls]).filter(([, cls]) => cls === "c" || cls === "s"), [["// é😀", "c"], ["'x'", "s"]]);
  assert.deepEqual(JSON.parse(parts.inksJson("a.unknown", src)), []);
});

test("a Markdown file and a patch have a preview, and other files have none", () => {
  assert.match(parts.previewHtml("a.md", "# T\n\n*b*", false), /<h1[^>]*>T<\/h1>[^]*<em>b<\/em>/);
  assert.deepEqual(paths(parts.previewHtml("a.patch", "--- a/x.py\n+++ b/x.py\n@@ -1 +1 @@\n-a\n+b\n", false)), ["x.py"]);
  assert.equal(parts.previewHtml("a.vyrn", "fn main() {}", false), "");
});

test("each palette the page offers has its colours in the sheet", () => {
  const sheet = parts.sheet();
  for (const name of parts.paletteList().split("\n")) assert.ok(sheet.includes(`[data-palette="${name}"]`), name);
});
