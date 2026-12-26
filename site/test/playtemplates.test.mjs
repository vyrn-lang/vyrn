import { test } from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { instantiatePlay } from "../public/play-wasm.js";

const out = (name) => fileURLToPath(new URL(`../../out/${name}`, import.meta.url));
const ENTITIES = { "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'", "&amp;": "&" };
const unescape = (s) => s.replace(/&(?:lt|gt|quot|#39|amp);/g, (e) => ENTITIES[e]);

test("the playground compiles every template it offers", async () => {
  const page = await readFile(out("play.html"), "utf8");
  const play = await instantiatePlay(await readFile(out("play.wasm")));
  const templates = [...page.matchAll(/<div[^>]*\sdata-play-example="([^"]+)"[^>]*>([\s\S]*?)<\/div>/g)];
  assert.ok(templates.length > 0);
  for (const [, id, box] of templates) {
    const files = [...box.matchAll(/<pre[^>]*\sdata-play-file="([^"]+)"[^>]*>([\s\S]*?)<\/pre>/g)].map(([, name, text]) => [name, unescape(text)]);
    const project = { path: "main.vyrn", files: Object.fromEntries(files) };
    const answer = play.compile(project.files["main.vyrn"], project);
    assert.ok(answer.module, `${id}: ${JSON.stringify(answer.diagnostics)}`);
  }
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
