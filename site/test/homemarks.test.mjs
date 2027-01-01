// The marks in a program of the main page are those the compiler gives the editor. Each
// `site/home/<program>.marks.json` records them, and `VYRN_PIN=write` writes it again.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile, writeFile } from "node:fs/promises";
import { asset } from "./out.mjs";
import { instantiatePlay } from "../public/play-wasm.js";

const home = new URL("../home/", import.meta.url);
const play = await instantiatePlay(await readFile(asset("play.wasm")));

function marksOf(src) {
  return {
    lenses: play.lenses(src).lenses.map(([line, text]) => ({ line, text })),
    hints: play.names(src).hints.map(([line, col, text]) => ({ line, col, text })),
    marks: play.why(src).marks.map(([line, col, sign, text]) => {
      const [title, ...rest] = text.split("\n\n");
      return { line, col, sign, title: title.replaceAll("**", "").replace(`${sign} `, ""), text: rest.join(" ") };
    }),
  };
}

test("the main page shows the marks that the editor shows", async () => {
  const files = (await readdir(home)).filter((f) => f.endsWith(".marks.json"));
  assert.ok(files.length > 0);
  for (const f of files) {
    const src = await readFile(new URL(f.replace(".marks.json", ".vyrn"), home), "utf8");
    const now = `${JSON.stringify(marksOf(src), null, 2)}\n`;
    if (process.env.VYRN_PIN === "write") await writeFile(new URL(f, home), now);
    assert.equal(await readFile(new URL(f, home), "utf8"), now, f);
  }
});
