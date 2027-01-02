// The speakers of a page in headless Chrome: `compiler/vyrn-cli/tests/sound/steps.vyrn`, with the worker that mixes
// and without it. The worklet sends each block it plays to the page too, which is what a user hears.
//
// Needs the release `vyrn` (`cargo build --release -p vyrn-cli`) and Chrome, at `$CHROME` or its usual place.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const web = new URL("../", import.meta.url);
const scratch = await mkdtemp(join(tmpdir(), "vyrn-sound-"));
const wasm = join(scratch, "steps.wasm");
const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
execFileSync(fileURLToPath(new URL(`../compiler/target/release/${exe}`, web)), [
  "build", fileURLToPath(new URL("../compiler/vyrn-cli/tests/sound/steps.vyrn", web)), "-o", wasm, "--target", "wasm",
]);
const script = async (name) => ["text/javascript", await readFile(new URL(name, web))];
const served = {
  "/": ["text/html", "<!doctype html><body>"],
  "/wasi-min.js": await script("wasi-min.js"),
  "/vyrn-sound.js": await script("vyrn-sound.js"),
  "/steps.wasm": ["application/wasm", await readFile(wasm)],
};
await rm(scratch, { recursive: true });

// What the program prints, and the frames of each level that was heard: how many, and from the first to the last.
async function play(worker) {
  if (!worker) globalThis.Worker = undefined;
  const addModule = AudioWorklet.prototype.addModule;
  AudioWorklet.prototype.addModule = async function (url) {
    const text = (await (await fetch(url)).text()).replace("return true;", "this.port.postMessage([currentFrame, left.slice()]); return true;");
    return addModule.call(this, URL.createObjectURL(new Blob([text], { type: "text/javascript" })));
  };
  const blocks = [], Node = AudioWorkletNode;
  globalThis.AudioWorkletNode = class extends Node {
    constructor(...all) {
      super(...all);
      this.port.onmessage = ({ data }) => blocks.push(data);
    }
  };
  const { runVyrn } = await import("/wasi-min.js");
  const { stdout } = await runVyrn(await (await fetch("/steps.wasm")).arrayBuffer());
  const levels = [0.25, 0.5].map((level) => {
    const at = blocks.flatMap(([from, left]) => [...left].flatMap((x, i) => (x === level ? [from + i] : [])));
    return { frames: at.length, span: at.at(-1) - at[0] + 1 };
  });
  return { stdout, levels };
}

const skip = mayLackChrome();
const results = {};
if (!skip) {
  const server = createServer((req, res) => {
    const [type, body] = served[req.url] ?? ["text/plain", ""];
    res.writeHead(served[req.url] ? 200 : 404, { "content-type": type }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  await withPage(async ({ goto, run }) => {
    for (const worker of [true, false]) {
      await goto(`http://127.0.0.1:${server.address().port}/`);
      results[worker] = await run(`(${play})(${worker})`);
    }
  }, ["--autoplay-policy=no-user-gesture-required"]);
  server.close();
  server.closeAllConnections();
}

// The browser plays in real time, so a busy machine may miss a block: a tenth is allowed for.
const whole = ({ frames }, n) => assert.ok(frames > n * 0.9 && frames <= n, `${frames} of ${n} frames were heard`);

test("the sound goes on in a page that does something else", { skip }, () => {
  const { stdout, levels: [long, short] } = results[true];
  assert.equal(stdout, "1\n0\nthe program has the speakers open already\n");
  whole(long, 9600);
  whole(short, 2400);
  assert.ok(long.span < 9600 * 1.2, `9600 frames took ${long.span}`);
});

test("a page whose browser starts no worker mixes its sound itself", { skip }, () => {
  const { stdout, levels: [long, short] } = results[false];
  assert.equal(stdout, "1\n0\nthe program has the speakers open already\n");
  whole(short, 2400);
  // It mixes 100 ms ahead and stands still for 150, so the sound pauses, and fades before and after.
  assert.ok(long.frames > 9600 * 0.8, `${long.frames} of 9600 frames were heard`);
});
