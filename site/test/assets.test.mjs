// A page and what it loads are of one version of the site, in the export and in a browser that kept a page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";
import { ASSETS, OUT, serveOut } from "./out.mjs";

const files = readdirSync(OUT, { recursive: true, withFileTypes: true })
  .filter((f) => f.isFile())
  .map((f) => `${f.parentPath}/${f.name}`.replaceAll("\\", "/").slice(OUT.length).replace(/^\/+/, ""));
const text = (name) => readFileSync(OUT + name, "utf8");
const uncommented = (src) => src.replace(/^\s*\/\/.*$/gm, "");

test("what a page loads is in the directory of one version", () => {
  const loaded = files.filter((f) => /\.(js|css|wasm|woff2|svg)$/.test(f) && !f.startsWith(ASSETS));
  assert.deepEqual(loaded, []);
  let named = 0;
  for (const page of files.filter((f) => /\.(html|data\.json)$/.test(f))) {
    for (const [, at] of text(page).matchAll(/ (?:href|src)=\\?"([^"\\#]*\.(?:js|css|wasm|woff2|svg))\\?"/g)) {
      if (/^[a-z]+:/.test(at)) continue;
      assert.equal(at.replace(/^(\.\.\/)*/, "").slice(0, ASSETS.length), ASSETS, `${page} names ${at}`);
      named += 1;
    }
  }
  assert.ok(named > 1000, `${named} addresses`);
});

test("a script and a style find what they load beside them", () => {
  let found = 0;
  for (const name of files.filter((f) => f.startsWith(ASSETS) && /\.(js|css)$/.test(f))) {
    for (const [, at] of uncommented(text(name)).matchAll(/(?:from |import\(|import |new URL\(|url\()\s*"?(\.{0,2}\/?[\w./-]+\.(?:json|js|css|wasm|woff2))"?/g)) {
      const target = new URL(at, `http://x/${name}`).pathname.slice(1);
      assert.ok(files.includes(target), `${name} loads ${at}`);
      found += 1;
    }
  }
  assert.ok(found > 60, `${found} files`);
});

const skip = mayLackChrome();
if (skip) test("an old page in Chrome", { skip });
else {
  const PAGE = "guide/protocols.html";
  const OLD = "assets/0123456789abcdef/";
  const old = (body) => Buffer.from(body.toString("utf8").replaceAll(ASSETS, OLD));
  // The answer for each page, by its name and the number of times it was asked for.
  let pages = () => false;
  let asked = {};
  const { server, root } = await serveOut((name, body) => {
    if (!name.endsWith(".html") || !body) return body;
    asked[name] = (asked[name] ?? 0) + 1;
    return pages(name, asked[name]) ? old(body) : body;
  });
  await withPage(async ({ goto, run }) => {
    const wait = (ms) => new Promise((done) => setTimeout(done, ms));
    const look = () => run(`(() => {
      const code = document.querySelector(".plate.block .code, .plate.block code-editor");
      return { own: document.head.innerHTML.includes(${JSON.stringify(ASSETS)}), font: getComputedStyle(code).fontFamily, path: location.pathname.slice(1) };
    })()`);

    pages = (name, n) => n === 1;
    await goto(root + PAGE);
    await wait(1500);
    const again = { ...(await look()), asked: asked[PAGE] };

    asked = {};
    pages = () => true;
    await goto(root + PAGE);
    await wait(1500);
    const stays = asked[PAGE];

    asked = {};
    pages = () => false;
    await goto(root + PAGE);
    // The script of soft navigations loads when a link has the focus.
    await run("document.querySelector('a[href]').dispatchEvent(new Event('focusin', { bubbles: true })); new Promise((done) => { const wait = () => (window.vyrnNav ? done() : setTimeout(wait, 20)); wait(); })");
    await run("void (window.same = true)");
    const go = (to) => run(`document.querySelector('a[href$="${to}"]').click()`);
    await go("docs.html");
    await wait(800);
    const soft = await run("[location.pathname, window.same === true]");
    // The site gets another version: the next page is of it, and the one on the screen is not.
    pages = (name) => name !== PAGE && name !== "docs.html";
    await go("vyx.html");
    await wait(1500);
    const hard = await run("[location.pathname, window.same === true]");

    test("a kept page whose assets are gone loads the new version, once", () => {
      assert.ok(again.own && again.font.includes("JetBrains Mono"), JSON.stringify(again));
      assert.equal(again.asked, 3, "the kept page, the question and the new page");
    });
    test("a page that is of the site's version does not load again when a file is missing", () => assert.equal(stays, 2));
    test("a link to a page of another version loads that page whole", () => {
      assert.deepEqual(soft, ["/docs.html", true]);
      assert.deepEqual(hard, ["/vyx.html", false]);
    });
  });
  server.close();
}
