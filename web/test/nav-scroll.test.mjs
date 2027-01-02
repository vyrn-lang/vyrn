// A page's scroll position outlives a soft navigation and a reload, and scrolling writes nothing to the history: a
// browser refuses every change of the history after about 200 of them in 10 seconds, those of a clicked link included.
//
// Needs Chrome, at `$CHROME` or its usual place.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const web = new URL("../", import.meta.url);
const page = (name, other) => `<!doctype html><title>${name}</title><script type="module" src="/vyrn-nav.js"></script>
<main><a href="/${other}">${other}</a><a href="#end">end</a><p style="height:9000px"></p><p id="end">end</p></main>`;
const pages = { "/one": page("one", "two"), "/two": page("two", "one") };

async function withSite(run) {
  const server = createServer(async (req, res) => {
    const { pathname } = new URL(req.url, "http://x");
    if (pages[pathname]) return res.writeHead(200, { "content-type": "text/html" }).end(pages[pathname]);
    const file = await readFile(new URL(`.${pathname}`, web)).catch(() => null);
    res.writeHead(file ? 200 : 404, { "content-type": "text/javascript" }).end(file);
  });
  await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
  try {
    await run(`http://127.0.0.1:${server.address().port}`);
  } finally {
    server.closeAllConnections();
    server.close();
  }
}

// Waits until `expression` holds in the page, which another document may replace meanwhile.
async function until({ run }, expression) {
  for (let left = 60; left > 0; left -= 1) {
    if (await run(expression).catch(() => false)) return;
    await new Promise((done) => setTimeout(done, 50));
  }
  assert.fail(`never so: ${expression}; the page is ${await run("`${location.href} at ${scrollY}`")}`);
}
const shown = (name, at) => `document.title === "${name}" && location.pathname === "/${name}" && Math.abs(scrollY - ${at}) < 2`;
const scroll = ({ run }, to) => run(`new Promise((done) => { scrollTo(0, ${to}); requestAnimationFrame(() => requestAnimationFrame(done)); })`);
const click = ({ run }, selector) => run(`document.querySelector('${selector}').click()`);

test("scrolling", { skip: mayLackChrome() }, async (t) => {
  await withSite((site) => withPage(async (page) => {
    await t.test("a link works after any amount of scrolling", async () => {
      await page.goto(`${site}/one`);
      await page.run(`new Promise((done) => { let n = 0; const step = () => { scrollTo(0, n += 1); n < 300 ? requestAnimationFrame(step) : done(); }; step(); })`);
      await click(page, "main a");
      await until(page, shown("two", 0));
    });

    await t.test("Back and Forward restore each page's position", async () => {
      await page.goto(`${site}/one`);
      await scroll(page, 700);
      await click(page, "main a");
      await until(page, shown("two", 0));
      await scroll(page, 400);
      await page.run("history.back()");
      await until(page, shown("one", 700));
      await page.run("history.forward()");
      await until(page, shown("two", 400));
    });

    await t.test("Back from a fragment restores the position before it", async () => {
      await page.goto(`${site}/one`);
      await scroll(page, 300);
      await click(page, '[href="#end"]');
      await until(page, "location.hash === '#end' && scrollY > 5000");
      await scroll(page, 600);
      await page.run("history.back()");
      await until(page, `location.hash === "" && ${shown("one", 300)}`);
      await page.run("history.forward()");
      await until(page, `location.hash === "#end" && ${shown("one", 600)}`);
    });

    await t.test("a position outlives the document it was read in", async () => {
      await page.goto(`${site}/one`);
      await scroll(page, 500);
      await click(page, "main a");
      await until(page, shown("two", 0));
      await scroll(page, 200);
      await page.reload();
      await until(page, shown("two", 200));
      await page.run("history.back()");
      await until(page, shown("one", 500));
    });
  }));
});
