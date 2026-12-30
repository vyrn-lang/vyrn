// The glyphs in the text of the playground, in headless Chrome: each stands after the code it is about, and
// the pointer on it shows what it says.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const OUT = fileURLToPath(new URL("../../out/", import.meta.url));
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json" };

const skip = mayLackChrome();
if (skip) test("the glyphs in Chrome", { skip });
else {
  const server = createServer(async (req, res) => {
    const name = new URL(req.url, "http://x").pathname;
    const body = await readFile(path.join(OUT, name)).catch(() => null);
    res.writeHead(body ? 200 : 404, { "content-type": TYPES[path.extname(name)] ?? "application/octet-stream" }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  await withPage(async ({ send, goto, run }) => {
    await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
    await goto(`http://127.0.0.1:${server.address().port}/play.html#example=life`);
    // The line of the text that holds `code`, its glyphs, and the middle of the last one.
    const line = (code) => run(`new Promise((done) => {
      const wait = () => {
        const row = [...document.querySelectorAll(".ed-lines > div")].find((d) => d.textContent.includes(${JSON.stringify(code)}));
        const glyphs = row ? [...row.querySelectorAll(".hint.cost")] : [];
        if (!glyphs.length) return setTimeout(wait, 50);
        const box = glyphs.at(-1).getBoundingClientRect();
        done({ glyphs: glyphs.map((g) => [g.previousSibling.textContent.at(-1), g.dataset.h]), x: box.left + box.width / 2, y: box.top + box.height / 2 });
      };
      wait();
    })`);
    const said = () => run(`new Promise((done) => {
      const end = Date.now() + 5000;
      const wait = () => {
        const tip = [...document.querySelectorAll(".tip")].find((t) => !t.hidden);
        if (tip || Date.now() > end) done(tip ? tip.querySelector("strong")?.textContent ?? tip.textContent : null);
        else setTimeout(wait, 50);
      };
      wait();
    })`);
    const point = (x, y) => send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    const kept = await line("return b.cells[");
    await point(kept.x, kept.y);
    const keptSays = await said();
    // The link at the end of a hover opens the pane at the rows of its line.
    const opened = await run(`new Promise((done) => {
      const end = Date.now() + 8000;
      document.querySelector(".tip .more").click();
      const wait = () => {
        const rows = [...document.querySelectorAll(".whyrow.on")];
        if (rows.length || Date.now() > end) done(rows.map((r) => r.textContent));
        else setTimeout(wait, 50);
      };
      wait();
    })`);
    const proved = await line("height: rows.length");
    test("a glyph stands after its expression and says what it is about", () => {
      assert.deepEqual(kept.glyphs, [["]", "?"]]);
      assert.match(keptSays, /^\? Checked when this runs/);
      assert.deepEqual(proved.glyphs.map(([, glyph]) => glyph), ["\u21d2", "\u229e"]);
    });
    test("a glyph's link shows the full reason in the pane", () => {
      assert.ok(opened.some((row) => row.includes("check kept")), JSON.stringify(opened));
    });
  });
  server.close();
}
