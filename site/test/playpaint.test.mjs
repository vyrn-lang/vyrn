import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { asset } from "./out.mjs";
import { instantiatePlay } from "../public/play-wasm.js";
import { highlight, overlay } from "../public/play-paint.js";

const root = new URL("../../", import.meta.url);
const read = (p) => readFile(fileURLToPath(new URL(p, root)));
const play = await instantiatePlay(await readFile(asset("play.wasm")));
const index = (await read("out/index.html")).toString("utf8");

const unescape = (s) => s.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&");

// What an editor adds to a program is not a part of it.
const added = /<span class="lens">.*?<\/span>\n|<span class="hint">.*?<\/span>|<button.*?<\/button>/g;

// Each program of the main page, as site/app/hl.vyrn coloured it at export.
const files = [...index.matchAll(/<div class="plate-head"><span class="eyebrow">([^<]*)<.*?<pre class="code"[^>]*>(.*?)<\/pre>/gs)];
const programs = files.filter(([, name]) => name.endsWith(".vyrn")).map((m) => m[2].replace(added, ""));

test("the main page's programs are coloured by the highlighter", () => {
  assert.ok(programs.length >= 4, `found ${programs.length} programs`);
  for (const p of programs) assert.ok(p.includes('<span class="f">'), "no function name is marked");
  for (const [, name, html] of files) assert.ok(html.includes("<span class="), `${name} has no colours`);
});

test("the playground colours every program as the main page does", () => {
  for (const html of programs) {
    const src = unescape(html.replace(/<[^>]*>/g, ""));
    assert.equal(highlight(src, play.tokens(src, "vyrn").spans).replace(/\n$/, ""), html, src);
  }
});

test("a grammar tab is coloured and checked as a grammar, and a tab of no known kind is neither", async () => {
  const grammar = (await read("examples/syntaxjson.syntax")).toString("utf8");
  assert.deepEqual(play.check(grammar, "syntax").diagnostics, []);
  const html = highlight(grammar, play.tokens(grammar, "syntax").spans);
  assert.ok(html.includes('<span class="f">Obj</span>') && html.includes('<span class="t">Member</span>'), html);
  const [refused] = play.check(grammar.replace("'true'", "'true"), "syntax").diagnostics;
  assert.equal(refused.stage, "syntax");
  assert.deepEqual(play.tokens(grammar, "text"), {});
});

test("a name takes the place of the run it resolves, and one that only partly covers a run is left out", () => {
  const runs = [[0, 2, "k"], [3, 4, "f"], [10, 5, "s"]];
  const names = [[3, 4, "vp"], [8, 1, "vd"], [12, 1, "vp"], [16, 1, "vm"]];
  assert.deepEqual(overlay(runs, names), [[0, 2, "k"], [3, 4, "vp"], [8, 1, "vd"], [10, 5, "s"], [16, 1, "vm"]]);
});

test("a parameter, a field and a function have colours of their own", () => {
  const src = "type P = { x: Int64 }\nfn go(p: P) -> Int64 {\n    return p.x\n}\n";
  const html = highlight(src, overlay(play.tokens(src, "vyrn").spans, play.names(src, {}).spans));
  for (const part of ['<span class="f">go</span>', '<span class="vp">p</span>', '<span class="vd">x</span>']) assert.ok(html.includes(part), html);
});
