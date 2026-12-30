import { test } from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { instantiatePlay } from "../public/play-wasm.js";

const out = (name) => fileURLToPath(new URL(`../../out/${name}`, import.meta.url));
const ENTITIES = { "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'", "&amp;": "&" };
const unescape = (s) => s.replace(/&(?:lt|gt|quot|#39|amp);/g, (e) => ENTITIES[e]);

test("the playground compiles every example it offers, and the first ones are on its page", async () => {
  const page = await readFile(out("play.html"), "utf8");
  const play = await instantiatePlay(await readFile(out("play.wasm")));
  const examples = JSON.parse(await readFile(out("play-examples.json"), "utf8"));
  const rows = JSON.parse(await readFile(fileURLToPath(new URL("../play/templates.json", import.meta.url)), "utf8"));
  assert.ok(examples.length > 0);
  for (const { id, files } of examples) {
    const project = { path: "main.vyrn", files: Object.fromEntries(files.map((f) => [f.name, f.text])) };
    const answer = play.compile(project.files["main.vyrn"], project);
    assert.ok(answer.module, `${id}: ${JSON.stringify(answer.diagnostics)}`);
    assert.ok(page.includes(`data-play-tpl="${id}"`), id);
  }
  const first = rows.filter((r) => r.group === rows[0].group).map((r) => r.id);
  const cards = [...page.matchAll(/<button[^>]*class="tpl[ "][^>]*>/g)].map(([tag]) => tag.match(/data-play-tpl="([^"]+)"/)[1]);
  assert.deepEqual(cards, first);
});

test("the playground compiles every program a page can run", async () => {
  const play = await instantiatePlay(await readFile(out("play.wasm")));
  const refused = [];
  let programs = 0;
  for (const name of await readdir(out(""), { recursive: true })) {
    // The playground's own box holds a template, which the test above compiles whole.
    if (!name.endsWith(".html") || name === "play.html") continue;
    const page = await readFile(join(out(""), name), "utf8");
    for (const [, text] of page.matchAll(/<textarea data-play-src[^>]*>([\s\S]*?)<\/textarea>/g)) {
      programs += 1;
      const source = unescape(text);
      const answer = play.compile(source, { path: "main.vyrn", files: { "main.vyrn": source } });
      if (!answer.module) refused.push(`${name}: ${JSON.stringify(answer.diagnostics)}`);
    }
  }
  assert.ok(programs > 0);
  assert.deepEqual(refused, []);
});
