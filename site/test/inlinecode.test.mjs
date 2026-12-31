// The inline code of every built page, in headless Chrome at the width of a phone: a line breaks
// at a blank, so `->` and `--flag` stay whole. A word longer than 30 characters may break.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";
import { OUT, serveOut } from "./out.mjs";

// Runs in the page. Answers how many words with a mark it read, and those on two lines.
const LOOK = `(() => {
  const wrong = [];
  let words = 0;
  for (const code of document.querySelectorAll("code:not(pre code, .cmd code)")) {
    const walk = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      for (const word of walk.currentNode.data.matchAll(/\\S+/g)) {
        if (word[0].length > 30 || !/[^A-Za-z0-9]/.test(word[0])) continue;
        words += 1;
        const range = document.createRange();
        range.setStart(walk.currentNode, word.index);
        range.setEnd(walk.currentNode, word.index + word[0].length);
        if (new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size > 1) wrong.push(word[0]);
      }
    }
  }
  return { wrong, words, wide: document.documentElement.scrollWidth - innerWidth };
})()`;

const skip = mayLackChrome();
if (skip) test("inline code in Chrome", { skip });
else {
  const { server, root } = await serveOut();
  await withPage(async ({ send, goto, run }) => {
    await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
    const wrong = [];
    let words = 0;
    for (const name of await readdir(OUT, { recursive: true })) {
      // A moved page only leads to its new address.
      if (!name.endsWith(".html") || !/<code[ >]/.test(await readFile(path.join(OUT, name), "utf8"))) continue;
      const page = name.replaceAll("\\", "/");
      await goto(root + page);
      const found = await run(LOOK);
      words += found.words;
      wrong.push(...found.wrong.map((w) => `${page}: ${w}`));
      if (found.wide > 0) wrong.push(`${page}: ${found.wide}px wider than the screen`);
    }
    test("a line does not break inside a word of inline code, on every page", () => {
      assert.ok(words > 1000, `${words} words`);
      assert.deepEqual(wrong, []);
    });
  });
  server.close();
}
