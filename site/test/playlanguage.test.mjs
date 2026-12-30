import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { runVyrn } from "../../web/wasi-min.js";
import { asset } from "./out.mjs";
import { instantiatePlay } from "../public/play-wasm.js";
import { difference, edited, indexOf } from "../public/play-edit.js";
import { matches } from "../public/play-commands.js";
import { goalAt } from "../public/play-why.js";

const root = new URL("../../", import.meta.url);
const read = (path) => readFile(fileURLToPath(new URL(path, root)), "utf8");
const play = await instantiatePlay(await readFile(asset("play.wasm")));

const commands = JSON.parse(await read("site/play/commands.json"));

const MAIN = "modules/main.vyrn";
const SHAPE = "modules/shape.vyrn";
const files = { [MAIN]: await read(`site/play/${MAIN}`), [SHAPE]: await read(`site/play/${SHAPE}`) };
const project = { path: MAIN, files };

// The 1-based line and code-point column one past the start of the last `text` in `src`.
function cursor(src, text) {
  const before = src.slice(0, src.lastIndexOf(text) + 1).split("\n");
  return [before.length, [...before.at(-1)].length + 1];
}

test("a definition in another tab names the tab, and one in std carries its text", () => {
  const there = play.definition(files[MAIN], project, ...cursor(files[MAIN], "area("));
  assert.equal(there.file, SHAPE);
  assert.equal(there.text, undefined);
  const line = files[SHAPE].split("\n")[there.line - 1];
  assert.equal([...line].slice(there.col - 1, there.endCol - 1).join(""), "area");
  const std = play.definition(files[MAIN], project, ...cursor(files[MAIN], "print("));
  assert.equal(std.file, "std/io.vyrn");
  assert.match(std.text, /export intrinsic fn print/);
});

test("a rename edits every tab, and the renamed project compiles", () => {
  const at = cursor(files[MAIN], "area(");
  assert.deepEqual(play.rename(files[MAIN], project, ...at, ""), { name: "area" });
  const { edits } = play.rename(files[MAIN], project, ...at, "surface");
  assert.deepEqual(Object.keys(edits).sort(), [MAIN, SHAPE]);
  const renamed = Object.fromEntries(Object.entries(files).map(([path, text]) => [path, edited(text, edits[path])]));
  for (const text of Object.values(renamed)) assert.doesNotMatch(text, /\barea\b/);
  assert.ok(play.compile(renamed[MAIN], { path: MAIN, files: renamed }).module);
  for (const no of ["fn", "1x"]) assert.match(play.rename(files[MAIN], project, ...at, no).error, /not a valid identifier/);
});

test("the references of a name are found in every tab", () => {
  const got = play.references(files[MAIN], project, ...cursor(files[MAIN], "area("));
  assert.deepEqual([...new Set(Object.keys(got.files))].sort(), [MAIN, SHAPE]);
});

test("every kind of file the editor registers has an icon of its own", async () => {
  const { icons, endings } = JSON.parse(await read("std/codekit/files.json"));
  const { contributes } = JSON.parse(await read("editor/vscode/package.json"));
  const own = contributes.languages.flatMap((l) => l.extensions ?? []).map((ext) => endings[ext.slice(1)]);
  assert.ok(own.length > 3 && own.every((name) => icons[name]), String(own));
  assert.equal(new Set(own).size, own.length);
});

test("a run starts in the file that declares main", async () => {
  const main = "fn main() -> Int64 {\n    return 0\n}\n";
  const lib = "export fn f() -> Int64 {\n    return 1\n}\n";
  const at = (path, files) => play.main(files[path], { path, files }).path;
  assert.equal(at("a/lib.vyrn", { "a/lib.vyrn": lib, "main.vyrn": main, "a/z.vyrn": main }), "a/z.vyrn");
  assert.equal(at("a/lib.vyrn", { "a/lib.vyrn": lib, "b/c/x.vyrn": main, "main.vyrn": main }), "main.vyrn");
  assert.equal(at("z.vyrn", { "a.vyrn": main, "z.vyrn": main }), "z.vyrn");
  assert.equal(at("lib.vyrn", { "lib.vyrn": lib }), undefined);
  assert.equal(at("bad.vyrn", { "bad.vyrn": 'let s = "open\n', "main.vyrn": main }), "bad.vyrn");
});

test("the format is the one `vyrn fmt` writes, and a text that does not lex says where", () => {
  const messy = files[MAIN].replaceAll("    ", "  ");
  assert.equal(play.format(messy, project).text, files[MAIN]);
  assert.ok(play.format('fn main() { "abc\n', {}).error);
});

test("each test block is an export, and one that fails leaves the next to run", async () => {
  const src = (await read("site/play/tests/main.vyrn")).replace("0, 10), 5)", "0, 10), 6)");
  assert.equal(play.tests(src).tests.length, 2);
  const { module } = play.compileTests(src, {});
  let said = "";
  const { exports } = await runVyrn(module, { onStderr: (t) => (said += t) });
  await assert.rejects(async () => exports.__vyrn_body_0());
  assert.match(said, /assertion failed at line \d+: 5 != 6/);
  await exports.__vyrn_body_1();
});

test("the proof template has a proved check, a kept one, and goals at the caret", async () => {
  const src = await read("site/play/proof/main.vyrn");
  const why = play.why(src, {});
  const verbs = why.functions.flatMap((f) => f.rows.map((r) => r.verb));
  assert.ok(verbs.includes("check proved") && verbs.includes("check kept"), String(verbs));
  const proved = why.functions.flatMap((f) => f.rows).find((r) => r.verb === "check proved");
  assert.ok(why.proofs.some(([line]) => line === proved.line));
  const glyphs = why.marks.filter(([line]) => line === proved.line).map(([, , label, hover]) => [label, hover]);
  assert.ok(glyphs.some(([label, hover]) => label.startsWith("\u21d2") && hover.startsWith("**\u21d2 Always safe, no check needed**\n\n")), JSON.stringify(glyphs));
  assert.ok(why.marks.some(([, , label, hover, more]) => label.startsWith("?") && hover.startsWith("**? Checked when this runs") && more === "Show full reason"), JSON.stringify(why.marks));
  const goal = goalAt(why.goals, ...cursor(src, "simp(append, ih)"));
  assert.match(goal.before[0].target, /append\(Cons\(h, t\), Nil\) == Cons\(h, t\)/);
  assert.deepEqual(goal.after, []);
  assert.equal(goalAt(why.goals, src.split("\n").length, 1), null);
});

test("of the steps that hold the caret, the goal is the one that starts last", () => {
  const goal = (from, to) => ({ from, to });
  const outer = goal([1, 1], [9, 1]);
  const inner = goal([3, 5], [3, 20]);
  assert.equal(goalAt([outer, inner], 3, 8), inner);
  assert.equal(goalAt([inner, outer], 3, 8), inner);
  assert.equal(goalAt([outer, inner], 4, 1), outer);
});

test("a column counts code points, and edits on one line do not move each other", () => {
  assert.equal(indexOf("ab\n\u{1F600}c", 2, 2), 5);
  assert.equal(edited("a + a\n\u{1F600}a", [[1, 1, 2, "long"], [1, 5, 6, "long"], [2, 2, 3, "b"]]), "long + long\n\u{1F600}b");
});

test("a difference is the one span that changed", () => {
  for (const [from, to] of [["abc", "abXc"], ["aaa", "aa"], ["", "x"], ["same", "same"], ["abab", "ab"]]) {
    const [start, end, put] = difference(from, to);
    assert.equal(from.slice(0, start) + put + from.slice(end), to);
  }
});

test("a key press is at most one command, with exactly its modifiers", () => {
  const press = (key, held = {}, code = "") => ({ key, code, shiftKey: false, altKey: false, ctrlKey: false, metaKey: false, ...held });
  const of = (e) => commands.filter((c) => c.keys.some((keys) => matches(keys, e))).map((c) => c.id);
  assert.deepEqual(of(press("F12")), ["definition"]);
  assert.deepEqual(of(press("F12", { shiftKey: true })), ["references"]);
  assert.deepEqual(of(press("F12", { altKey: true })), []);
  assert.deepEqual(of(press("\u00cf", { shiftKey: true, altKey: true }, "KeyF")), ["format"]);
  assert.deepEqual(of(press(" ", { ctrlKey: true }, "Space")), ["complete"]);
  // A layout that holds Shift to type the sign.
  assert.deepEqual(of(press("/", { ctrlKey: true, shiftKey: true })), ["comment"]);
});

test("every command has an action, and the page renders a palette row for it", async () => {
  const ide = (await read("site/public/play-ide.js")) + (await read("site/public/play-find.js"));
  const page = await read("out/play.html");
  for (const { id, keys, at } of commands) {
    assert.match(ide, new RegExp(`\\b${id}\\b`), id);
    const row = page.match(new RegExp(`<button[^>]*data-command="${id}"[^>]*>`))?.[0];
    assert.ok(row?.includes(`data-keys="${keys.join(" ")}"`) && row.includes(`data-at="${at}"`), `${id}: ${row}`);
  }
});
