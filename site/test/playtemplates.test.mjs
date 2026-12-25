import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { instantiatePlay } from "../public/play-wasm.js";

const out = (name) => fileURLToPath(new URL(`../../out/${name}`, import.meta.url));
const ENTITIES = { "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'", "&amp;": "&" };
const unescape = (s) => s.replace(/&(?:lt|gt|quot|#39|amp);/g, (e) => ENTITIES[e]);

test("the playground compiles every template it offers", async () => {
  const page = await readFile(out("play.html"), "utf8");
  const play = await instantiatePlay(await readFile(out("play.wasm")));
  const templates = [...page.matchAll(/<pre[^>]*\sdata-play-example="([^"]+)"[^>]*>([\s\S]*?)<\/pre>/g)];
  assert.ok(templates.length > 0);
  for (const [, id, text] of templates) {
    const answer = play.compile(unescape(text), {});
    assert.ok(answer.module, `${id}: ${JSON.stringify(answer.diagnostics)}`);
  }
});
