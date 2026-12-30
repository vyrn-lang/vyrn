import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile, readdir, access } from "node:fs/promises";
import { createServer } from "node:http";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { ASSETS, OUT, TYPES } from "./out.mjs";
import { linkOf } from "../public/play-repo.js";

const hosts = JSON.parse(await readFile(new URL("../play/hosts.json", import.meta.url), "utf8"));
const PUBLIC = fileURLToPath(new URL("../public/", import.meta.url));

const PREFIXES = ["", "/vyrn", "/a/b"];

async function tree(dir, base = "") {
  const out = [];
  for (const e of await readdir(dir, { withFileTypes: true })) {
    const rel = base + e.name;
    if (e.isDirectory()) out.push(...(await tree(path.join(dir, e.name), rel + "/")));
    else out.push(rel);
  }
  return out;
}

const files = await tree(OUT).catch(() => []);
const pages = files.filter((f) => f.endsWith(".html"));

test("the export is there to check", () => {
  assert.ok(pages.length >= 70, `expected the exported tree in out/, found ${pages.length} page(s) — run: vyrn run site/export.vyrn out`);
  assert.ok(!pages.includes("backstage.html"), "the backstage was removed and should not be exported");
  for (const f of ["style.css", "widgets.js", "vyrn-nav.js", "favicon.svg", "play.wasm", "play-worker.js", "play-runner.js"])
    assert.ok(files.includes(ASSETS + f), `out/${ASSETS}${f} is missing`);
});

const attr = (html, name) => [...html.matchAll(new RegExp(` ${name}="([^"]*)"`, "g"))].map((m) => m[1]);

const source = new Map(await Promise.all(pages.map(async (p) => [p, await readFile(path.join(OUT, p), "utf8")])));
const idsOf = new Map([...source].map(([p, html]) => [p, new Set(attr(html, "id"))]));

function serve(prefix) {
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (!url.pathname.startsWith(prefix + "/")) return res.writeHead(404).end();
    const rel = decodeURIComponent(url.pathname.slice(prefix.length + 1)) || "index.html";
    try {
      const body = await readFile(path.join(OUT, rel));
      res.writeHead(200, { "content-type": TYPES[path.extname(rel)] || "application/octet-stream" }).end(body);
    } catch {
      res.writeHead(404).end();
    }
  });
  return new Promise((ok) => server.listen(0, "127.0.0.1", () => ok({ server, base: `http://127.0.0.1:${server.address().port}${prefix}` })));
}

for (const prefix of PREFIXES) {
  test(`every page, asset and fragment resolves under ${prefix || "the root"}`, async () => {
    const { server, base } = await serve(prefix);
    try {
      const wanted = new Map(); // resolved URL -> the page that named it
      let links = 0;
      let fragments = 0;

      for (const page of pages) {
        const at = `${base}/${page}`;
        const res = await fetch(at);
        assert.equal(res.status, 200, `${page} itself did not load at ${at}`);
        const html = await res.text();

        const payload = await fetch(`${base}/${page.slice(0, -5)}.data.json`);
        // An address that moved sends its reader on by itself, so only a page has a payload.
        const moved = html.includes('http-equiv="refresh"');
        assert.equal(payload.status, moved ? 404 : 200, `${page}: ${moved ? "a payload" : "no payload"} beside it`);
        if (!moved) assert.doesNotMatch(await payload.text(), / (?:href|src)=\\"\//, `${page}: its payload names a root`);

        for (const name of ["href", "src"]) {
          for (const value of attr(html, name)) {
            const url = new URL(value, at);
            if (url.protocol !== "http:" && url.protocol !== "https:") continue;
            if (url.origin !== new URL(base).origin) continue; // github.com and friends
            links++;
            assert.ok(url.pathname.startsWith(prefix + "/"), `${page}: ${name}="${value}" escapes the mount point (${url.pathname})`);
            const target = url.pathname.slice(prefix.length + 1);
            wanted.set(url.origin + url.pathname, page);
            if (url.hash) {
              fragments++;
              const frag = decodeURIComponent(url.hash.slice(1));
              const ids = idsOf.get(target || "index.html");
              assert.ok(ids, `${page}: ${name}="${value}" names a page this export did not write`);
              if (target === "play.html" && frag.startsWith("c=")) assert.match(frag, /^c=[A-Za-z0-9_-]+$/, `${page}: a playground link that is not base64url`);
              else if (target === "play.html" && frag.startsWith("open=")) assert.ok(linkOf(hosts, frag.slice(5))?.host, `${page}: the playground opens no repository at ${frag}`);
              else assert.ok(ids.has(frag), `${page}: ${name}="${value}" points at an element that is not there`);
            }
          }
        }
      }

      for (const asset of ["play.wasm", "play-worker.js", "play-runner.js"]) wanted.set(`${base}/${ASSETS}${asset}`, "the site's scripts");

      for (const [url, named] of wanted) {
        const res = await fetch(url);
        assert.equal(res.status, 200, `${url} is a 404, named by ${named}`);
      }

      assert.ok(links > 2000, `only ${links} internal links checked`);
      assert.ok(fragments > 800, `only ${fragments} fragments checked`);
      assert.ok(wanted.size > 60, `only ${wanted.size} distinct URLs fetched`);
    } finally {
      server.close();
    }
  });
}

test("a page opened from disk finds everything it names", async () => {
  let checked = 0;
  for (const page of pages) {
    const at = pathToFileURL(path.join(OUT, page));
    for (const name of ["href", "src"]) {
      for (const value of attr(source.get(page), name)) {
        if (/^[a-z]+:/i.test(value) || value.startsWith("#")) continue;
        const url = new URL(value, at);
        await access(fileURLToPath(url.href.split("#")[0]));
        checked++;
      }
    }
  }
  assert.ok(checked > 1300, `only ${checked} links checked on disk`);
});

test("no browser module names a root", async () => {
  for (const name of await readdir(PUBLIC)) {
    if (!name.endsWith(".js")) continue;
    const src = await readFile(path.join(PUBLIC, name), "utf8");
    const bad = [...src.matchAll(/(?:from|import|fetch|Worker|loadPlay)\s*\(?\s*"(\/[^/][^"]*)"/g)].map((m) => m[1]);
    assert.deepEqual(bad, [], `site/public/${name} names ${bad.join(", ")} from the root`);
  }
});
