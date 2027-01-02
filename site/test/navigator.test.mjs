// The site loads `vyrn-nav.js` with the first link a reader comes near. A reload of a page that the navigator opened
// loads it at once: without it, Back changed the address and left the page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { withPage } from "../../scripts/chrome.mjs";
import { serveOut } from "./out.mjs";

test("Back works after a reload, before a link is touched", async () => {
  const { server, root } = await serveOut();
  try {
    await withPage(async ({ goto, reload, run }) => {
      const until = (expression) => run(`new Promise((done, fail) => {
        const end = Date.now() + 5000;
        const look = () => (${expression}) ? done() : Date.now() > end ? fail(new Error(location.pathname + " shows " + document.querySelector("h1").textContent)) : setTimeout(look, 20);
        look();
      })`);
      const shows = (path, title) => until(`location.pathname === "${path}" && document.querySelector("h1").textContent === "${title}"`);
      await goto(`${root}guide/getting-started.html`);
      await run(`document.querySelector("main a[href]").dispatchEvent(new PointerEvent("pointerover", { bubbles: true }))`);
      await until("window.vyrnNav");
      await run(`document.querySelector('a[href$="/guide/collections.html"]').click()`);
      await shows("/guide/collections.html", "Arrays and maps");
      await reload();
      await until("window.vyrnNav");
      await run("history.back()");
      await shows("/guide/getting-started.html", "Getting started");
    });
  } finally {
    server.closeAllConnections();
    server.close();
  }
});
