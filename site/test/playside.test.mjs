// The side bar and the address of the playground in headless Chrome, with a repository open whose host is a stand-in.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const OUT = fileURLToPath(new URL("../../out/", import.meta.url));
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json" };
const FILES = ["app/main.vyrn", "app/other.vyrn", "readme.md"];

// Answers for GitHub in the page, before its own scripts run.
const HOST = `{
  const real = window.fetch;
  window.fetch = async (url, ...rest) => {
    const at = String(url);
    if (at.startsWith("https://api.github.com/")) return new Response(JSON.stringify({ sha: "c0ffee1234", truncated: false, tree: ${JSON.stringify(FILES.map((name) => ({ path: name, type: "blob" })))} }));
    if (at.startsWith("https://raw.githubusercontent.com/")) return new Response("fn main() -> Int64 { return 0 }\\n");
    return real(url, ...rest);
  };
}`;
const LINK = "#open=github.com/o/r/blob/main/app/main.vyrn";
const FIELD = `document.querySelector('.filetree [type="search"]')`;

const skip = mayLackChrome();
if (skip) test("the side bar of the playground in Chrome", { skip });
else {
  const server = createServer(async (req, res) => {
    const name = new URL(req.url, "http://x").pathname;
    const body = await readFile(path.join(OUT, name)).catch(() => null);
    res.writeHead(body ? 200 : 404, { "content-type": TYPES[path.extname(name)] ?? "application/octet-stream" }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const seen = await withPage(async ({ send, goto, reload, run }) => {
    const until = (what) => run(`new Promise((done, fail) => { const end = Date.now() + 20000; const wait = () => ((${what}) ? setTimeout(() => done(true), 100) : Date.now() > end ? fail(new Error(${JSON.stringify(what)})) : setTimeout(wait, 20)); wait(); })`);
    // The tree is written again after the search field's text changes, so a row may come later.
    const open = async (name) => {
      await until(`document.querySelector('.filetree [data-path="${name}"]')`);
      await run(`document.querySelector('.filetree [data-path="${name}"]').click()`);
    };
    const type = (text) => send("Input.insertText", { text });
    const hash = () => run("location.hash");
    await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
    await send("Page.addScriptToEvaluateOnNewDocument", { source: HOST });
    await goto(`http://127.0.0.1:${server.address().port}/play.html${LINK}`);
    await until(`document.querySelector('.filetree [data-path="app/other.vyrn"]')`);
    const seen = { opened: await hash() };

    seen.fits = await run(`(() => { const [box, tree] = [${FIELD}, document.querySelector(".filetree")]; return box.getBoundingClientRect().right <= tree.getBoundingClientRect().right && tree.scrollWidth <= tree.clientWidth; })()`);
    await run(`${FIELD}.focus()`);
    await type("nowhere");
    seen.none = await run(`[${FIELD}.offsetHeight > 0, document.activeElement === ${FIELD}, document.querySelector(".filetree [role=status]")?.textContent]`);
    await run(`${FIELD}.select()`);
    await type("other");
    seen.found = await run(`[...document.querySelectorAll(".filetree [data-path]:not(summary)")].filter((row) => row.offsetParent).map((row) => row.dataset.path)`);

    await open("app/other.vyrn");
    await until(`document.querySelector(".itab.on")?.textContent.includes("other")`);
    seen.other = await hash();
    await open("app/main.vyrn");
    await until(`document.querySelector(".itab.on")?.textContent.includes("main")`);
    seen.back = await hash();

    const side = () => run(`(() => { const left = (sel) => Math.round(document.querySelector(sel).getBoundingClientRect().left); return [left(".idemain"), left(".idepanel"), document.querySelector('[data-play-rail="files"]').getAttribute("aria-pressed")]; })()`);
    const press = () => run(`document.querySelector('[data-play-rail="files"]').click()`);
    const wide = await side();
    await press();
    seen.shut = await side();
    await press();
    seen.again = [await side(), wide];

    // An edited copy: its address is the file's link, and a reload opens the copy.
    await open("app/other.vyrn");
    await until(`document.querySelector(".itab.on")?.textContent.includes("other")`);
    await run(`document.querySelector("code-editor").focus()`);
    await type("// mine\n");
    seen.edited = await hash();
    await reload();
    await until(`document.querySelector(".itab.on")?.textContent.includes("other")`);
    seen.reloaded = [await hash(), await run(`document.querySelector("code-editor").value.includes("// mine")`)];
    return seen;
  });
  server.close();

  test("the file filter fits the side bar", () => assert.equal(seen.fits, true));
  test("a filter that no file matches keeps its field and says so", () => {
    assert.deepEqual(seen.none, [true, true, "No file has this in its path."]);
    assert.deepEqual(seen.found, ["app/other.vyrn"]);
  });
  test("the address follows the repository's file in sight", () => {
    const other = LINK.replace("main.vyrn", "other.vyrn");
    assert.deepEqual([seen.opened, seen.other, seen.back], [LINK, other, LINK]);
    assert.deepEqual([seen.edited, seen.reloaded], [other, [other, true]]);
  });
  test("a second press of the icon gives the side bar's width away", () => {
    const [main, panel, pressed] = seen.shut;
    assert.ok(main < 60 && panel < 60, `the editor starts at ${main} and the panel at ${panel}`);
    assert.equal(pressed, "false");
    assert.deepEqual(...seen.again);
    assert.equal(seen.again[0][2], "true");
  });
}
