// The client runtime against a real DOM: headless Chrome runs every case of
// `web/test/dom/cases.mjs` on `web/test/dom/app.vyrn`, compiled here. A stub
// DOM cannot hold these cases, because what they check is what the browser
// keeps on an element: focus, typed text, an open dialog.
//
// Needs the release `vyrn` (`cargo build --release -p vyrn-cli`) and Chrome, at
// `$CHROME` or its usual place.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { execFileSync, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { cases } from "./dom/cases.mjs";

function chrome() {
  const places = [
    process.env.CHROME,
    "/usr/bin/google-chrome",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
  ];
  const at = places.find((p) => p && existsSync(p));
  assert.ok(at, "no Chrome found: set CHROME to its path");
  return at;
}

const web = new URL("../", import.meta.url);
const scratch = await mkdtemp(join(tmpdir(), "vyrn-dom-"));
const wasm = join(scratch, "app.wasm");
const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
execFileSync(fileURLToPath(new URL(`../compiler/target/release/${exe}`, web)), [
  "build", fileURLToPath(new URL("test/dom/app.vyrn", web)), "-o", wasm, "--target", "wasm",
]);

const served = {
  "/": ["text/html", `<!doctype html><body><script type="module" src="/cases.mjs"></script>`],
  "/vyrn-dom.js": ["text/javascript", await readFile(new URL("vyrn-dom.js", web))],
  "/wasi-min.js": ["text/javascript", await readFile(new URL("wasi-min.js", web))],
  "/cases.mjs": ["text/javascript", await readFile(new URL("test/dom/cases.mjs", web))],
  "/app.wasm": ["application/wasm", await readFile(wasm)],
};

const results = await new Promise((resolve, reject) => {
  const server = createServer(async (req, res) => {
    if (req.url === "/results") {
      let body = "";
      for await (const chunk of req) body += chunk;
      res.end();
      finish(resolve, JSON.parse(body));
      return;
    }
    const [type, body] = served[req.url] ?? ["text/plain", ""];
    res.writeHead(served[req.url] ? 200 : 404, { "content-type": type }).end(body);
  });
  let browser;
  const late = setTimeout(() => finish(reject, new Error("Chrome sent no results in 60 s")), 60_000);
  function finish(settle, value) {
    clearTimeout(late);
    browser?.once("exit", () => settle(value));
    if (!browser?.kill()) settle(value);
    server.close();
    server.closeAllConnections();
  }
  server.listen(0, "127.0.0.1", () => {
    browser = spawn(chrome(), [
      "--headless=new", "--no-sandbox", "--disable-gpu", "--no-first-run",
      `--user-data-dir=${join(scratch, "profile")}`,
      `http://127.0.0.1:${server.address().port}/`,
    ], { stdio: "ignore" });
    browser.once("error", (e) => finish(reject, e));
  });
});
// Chrome's children may hold the profile for a moment after it exits.
await rm(scratch, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });

for (const name of Object.keys(cases)) {
  test(name, () => {
    for (const [what, [got, want]] of Object.entries(results[name])) assert.deepEqual(got, want, what);
  });
}
