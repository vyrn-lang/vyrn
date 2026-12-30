// The notes of every program in the built pages, in headless Chrome at the width of a phone: a number stands right
// after the last character of its line, scrolls with it, can be scrolled into sight, and stays there
// under an edit. The colour of an added line is as wide as the code.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const OUT = fileURLToPath(new URL("../../out/", import.meta.url));
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json" };

// Runs in the page. Answers what is wrong with the marks of its programs, at both ends of a scroll.
const LOOK = `(() => {
  const NUMBERS = ".marks .mark, .hint.note";
  const wrong = [];
  let marks = 0;
  for (const block of document.querySelectorAll(".plate.block:has(.marks)")) {
    const name = block.querySelector(".src").textContent;
    const code = block.querySelector(".ed-lines") ?? block.querySelector("[data-play-hl]") ?? block.querySelector("pre.code");
    const view = block.querySelector("code-editor") ?? block.querySelector(".editor") ?? code;
    const texts = [];
    const walk = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) texts.push(walk.currentNode);
    // The box of each line of the text, without the space at its end.
    const boxes = () => {
      const at = [];
      for (const node of texts) {
        for (const part of node.data.matchAll(/\\S+/g)) {
          const range = document.createRange();
          range.setStart(node, part.index);
          range.setEnd(node, part.index + part[0].length);
          at.push(...range.getClientRects());
        }
      }
      return at;
    };
    const field = block.querySelector("textarea");
    if (field && (field.scrollWidth > field.clientWidth || field.scrollHeight > field.clientHeight)) wrong.push(name + ": its text scrolls inside the box");
    for (const end of [0, 1]) {
      view.scrollLeft = end * view.scrollWidth;
      const seen = view.getBoundingClientRect();
      const words = boxes();
      for (const add of block.querySelectorAll(".marks .add, .ed-marks .added")) {
        const a = add.getBoundingClientRect();
        if (a.left > seen.left + 2 || a.right < seen.right - 2) wrong.push(name + ": an added line is coloured from " + a.left + " to " + a.right + ", scrolled to " + end);
      }
      for (const mark of block.querySelectorAll(NUMBERS)) {
        marks += 1;
        const m = mark.getBoundingClientRect();
        const middle = m.top + m.height / 2;
        const line = words.filter((w) => w.top < middle && w.bottom > middle);
        const right = Math.max(...line.map((w) => w.right));
        const others = [...block.querySelectorAll(NUMBERS)].filter((o) => o !== mark && Math.abs(o.getBoundingClientRect().top - m.top) < 2 && o.getBoundingClientRect().left < m.left).length;
        const gap = m.left - right;
        if (gap < 1 || gap > 14 + 30 * others) wrong.push(name + " " + (mark.dataset.n ?? mark.dataset.h) + ": " + gap.toFixed(1) + "px after its line, scrolled to " + end);
        if (end && m.right > seen.right + 0.5) wrong.push(name + " " + (mark.dataset.n ?? mark.dataset.h) + ": cannot be scrolled into sight");
      }
    }
  }
  return { wrong, marks };
})()`;

const skip = mayLackChrome();
if (skip) test("the notes in Chrome", { skip });
else {
  const pages = [];
  for (const name of await readdir(OUT, { recursive: true })) {
    if (name.endsWith(".html") && (await readFile(path.join(OUT, name), "utf8")).includes('class="marks"')) pages.push(name.replaceAll("\\", "/"));
  }
  const server = createServer(async (req, res) => {
    const name = new URL(req.url, "http://x").pathname;
    const body = await readFile(path.join(OUT, name)).catch(() => null);
    res.writeHead(body ? 200 : 404, { "content-type": TYPES[path.extname(name)] ?? "application/octet-stream" }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const root = `http://127.0.0.1:${server.address().port}/`;
  await withPage(async ({ send, goto, run }) => {
    await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 2, mobile: true });
    await send("Emulation.setTouchEmulationEnabled", { enabled: true });
    const wrong = [];
    let marks = 0;
    for (const page of pages) {
      await goto(root + page);
      const found = await run(LOOK);
      marks += found.marks;
      wrong.push(...found.wrong.map((w) => `${page}: ${w}`));
    }
    test("a number stands after its line and scrolls with it, on every page", () => {
      assert.ok(marks > 400, `${marks} marks on ${pages.length} pages`);
      assert.deepEqual(wrong, []);
    });

    await goto(`${root}guide/gpu.html`);
    const edit = (change) => run(`(async () => {
      const editor = document.querySelector("code-editor");
      window.asCame ??= editor.value;
      editor.edit([{ from: 0, to: editor.value.length, put: (${change})(asCame) }]);
      await new Promise((done) => setTimeout(done, 400));
      return [...editor.querySelectorAll(".hint.note")].map((m) => m.dataset.h);
    })()`);
    // The first focus loads the script of the editor.
    await run(`new Promise((done) => {
      const block = document.querySelector(".plate.block.play:has(.marks)");
      block.querySelector("textarea").focus();
      const wait = () => (block.querySelector("[data-play-status]").textContent === "Ready" ? done() : setTimeout(wait, 20));
      wait();
    })`);
    const first = await edit(`(s) => "// A line more.\\n" + s.replace("Cpu.threads()", "Cpu.threads() // longer")`);
    const after = await run(LOOK);
    const gone = await edit(`(s) => s.split("\\n").filter((l) => !l.includes("Gpu.open")).join("\\n")`);
    const back = await edit(`(s) => s`);
    const end = await run(LOOK);
    test("an edit moves the numbers with their lines, and one whose line is gone is not shown", () => {
      assert.deepEqual(first, ["1", "2"]);
      assert.deepEqual(after.wrong, []);
      assert.deepEqual(gone, ["2"]);
      assert.deepEqual(back, ["1", "2"]);
      assert.deepEqual(end.wrong, []);
    });
  });
  server.close();
}
