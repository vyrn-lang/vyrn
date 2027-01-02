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
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";
import { cases } from "./dom/cases.mjs";

const web = new URL("../", import.meta.url);
const scratch = await mkdtemp(join(tmpdir(), "vyrn-dom-"));
const wasm = join(scratch, "app.wasm");
const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
execFileSync(fileURLToPath(new URL(`../compiler/target/release/${exe}`, web)), [
  "build", fileURLToPath(new URL("test/dom/app.vyrn", web)), "-o", wasm, "--target", "wasm",
]);

const served = {
  "/": ["text/html", "<!doctype html><body>"],
  "/vyrn-dom.js": ["text/javascript", await readFile(new URL("vyrn-dom.js", web))],
  "/wasi-min.js": ["text/javascript", await readFile(new URL("wasi-min.js", web))],
  "/vyrn-ui.js": ["text/javascript", await readFile(new URL("vyrn-ui.js", web))],
  "/cases.mjs": ["text/javascript", await readFile(new URL("test/dom/cases.mjs", web))],
  "/app.wasm": ["application/wasm", await readFile(wasm)],
};

await rm(scratch, { recursive: true });

const skip = mayLackChrome();
const results = {};
if (!skip) {
  const server = createServer((req, res) => {
    const [type, body] = served[req.url] ?? ["text/plain", ""];
    res.writeHead(served[req.url] ? 200 : 404, { "content-type": type }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  await withPage(async ({ goto, run }) => {
    await goto(`http://127.0.0.1:${server.address().port}/`);
    Object.assign(results, await run('import("/cases.mjs").then((m) => m.drive())'));
  });
  server.close();
  server.closeAllConnections();
}

for (const name of Object.keys(cases)) {
  test(name, { skip }, () => {
    for (const [what, [got, want]] of Object.entries(results[name])) assert.deepEqual(got, want, what);
  });
}
