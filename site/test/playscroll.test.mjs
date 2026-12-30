// Every pane of the playground in headless Chrome, with more in it than fits: the wheel, the keyboard and a finger
// scroll the pane and never the page, at a low and at a high panel, and in a low window.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const OUT = fileURLToPath(new URL("../../out/", import.meta.url));
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json" };
const PANES = ["problems", "output", "input", "tests", "why", "preview"].map((id) => [id, `[data-play-pane="${id}"]`]);
const VIEWS = [["files", "[data-play-files]"], ...["search", "git"].map((id) => [id, `[data-play-view="${id}"]`])];

// Shows only the pane `sel` of its kind, puts a tall block in it, and answers its middle.
const show = (sel, kind) => `(async () => {
  const pane = document.querySelector(${JSON.stringify(sel)});
  for (const other of document.querySelectorAll(${JSON.stringify(kind)})) other.hidden = !other.contains(pane);
  pane.hidden = false;
  document.querySelector(".tall-block")?.remove();
  const tall = document.createElement("div");
  tall.className = "tall-block";
  tall.style.cssText = "flex: none; height: 3000px";
  pane.append(tall);
  pane.scrollTop = 0;
  // A wheel goes to what the last frame drew.
  for (let i = 0; i < 2; i += 1) await new Promise(requestAnimationFrame);
  const { left, top, width, height } = pane.getBoundingClientRect();
  return { x: left + width / 2, y: top + height / 2, height };
})()`;
const at = (sel) => `new Promise((done) => setTimeout(() => done([document.querySelector(${JSON.stringify(sel)}).scrollTop > 0, scrollY]), 120))`;

const skip = mayLackChrome();
if (skip) test("the panes of the playground in Chrome", { skip });
else {
  const server = createServer(async (req, res) => {
    const name = new URL(req.url, "http://x").pathname;
    const body = await readFile(path.join(OUT, name)).catch(() => null);
    res.writeHead(body ? 200 : 404, { "content-type": TYPES[path.extname(name)] ?? "application/octet-stream" }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  await withPage(async ({ send, goto, run }) => {
    const wrong = [];
    const check = async (what, sel) => {
      const [moved, page] = await run(at(sel));
      if (!moved || page) wrong.push(`${what}: ${moved ? "" : "it does not scroll"}${page ? ` the page scrolls by ${page}` : ""}`);
    };
    const open = async (width, height, mobile) => {
      await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile });
      await send("Emulation.setTouchEmulationEnabled", { enabled: mobile });
      await goto(`http://127.0.0.1:${server.address().port}/play.html`);
      await run(`new Promise((done) => { const wait = () => (document.querySelector('code-editor') ? setTimeout(done, 200) : setTimeout(wait, 20)); wait(); })`);
    };
    for (const [width, height, panel] of [[1280, 800, 120], [1280, 800, 420], [1280, 420, 120]]) {
      await open(width, height, false);
      await run(`document.querySelector(".idewrap").style.setProperty("--panel-h", "${panel}px")`);
      for (const [kind, all] of [["[data-play-pane]", PANES], ["[data-play-view]", VIEWS], [".welcome", [["start page", ".welcome"]]]]) {
        for (const [name, sel] of all) {
          const what = `${name}, ${width}x${height}, panel ${panel}`;
          const { x, y } = await run(show(sel, kind));
          // Farther than the pane is tall, so that what is left would reach the page.
          for (let i = 0; i < 2; i += 1) await send("Input.dispatchMouseEvent", { type: "mouseWheel", x, y, deltaX: 0, deltaY: 4000 });
          await check(`wheel in ${what}`, sel);
          if (kind !== "[data-play-pane]" || name === "input") continue;
          await run(`(() => { const p = document.querySelector('${sel}'); p.scrollTop = 0; p.focus(); })()`);
          for (const type of ["rawKeyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key: "PageDown", code: "PageDown", windowsVirtualKeyCode: 34 });
          await check(`keyboard in ${what}`, sel);
        }
      }
    }
    await open(390, 664, true);
    for (const [name, sel] of PANES) {
      const { x, y, height } = await run(show(sel, "[data-play-pane]"));
      await send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y: y + height / 3 }] });
      for (let i = 1; i <= 8; i += 1) await send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: y + height / 3 - i * 12 }] });
      await send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await check(`finger in ${name}`, sel);
    }
    test("each pane of the playground scrolls, and the page stays", () => assert.deepEqual(wrong, []));
  });
  server.close();
}
