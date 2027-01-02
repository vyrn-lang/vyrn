// The speakers and the microphone of a page in headless Chrome: `steps.vyrn`, `places.vyrn` and `rooms.vyrn` of `compiler/vyrn-cli/tests/sound`, with
// the worker that mixes and without it. The worklet sends each block it plays to the page too, which is what a user hears.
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
const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
async function built(name) {
  const wasm = join(scratch, `${name}.wasm`);
  execFileSync(fileURLToPath(new URL(`../compiler/target/release/${exe}`, web)), [
    "build", fileURLToPath(new URL(`../compiler/vyrn-cli/tests/sound/${name}.vyrn`, web)), "-o", wasm, "--target", "wasm",
  ]);
  return ["application/wasm", await readFile(wasm)];
}
const script = async (name) => ["text/javascript", await readFile(new URL(name, web))];
const served = {
  "/": ["text/html", "<!doctype html><body>"],
  "/wasi-min.js": await script("wasi-min.js"),
  "/vyrn-sound.js": await script("vyrn-sound.js"),
  "/steps.wasm": await built("steps"),
  "/places.wasm": await built("places"),
  "/rooms.wasm": await built("rooms"),
  "/vyrn-microphone.js": await script("vyrn-microphone.js"),
  "/record.wasm": await built("record"),
};
await rm(scratch, { recursive: true });

// What the program `name` prints, the frames of each level that was heard (how many, and from the first to the last),
// and how strong each side was in each sound.
async function play(worker, name) {
  if (!worker) globalThis.Worker = undefined;
  const addModule = AudioWorklet.prototype.addModule;
  AudioWorklet.prototype.addModule = async function (url) {
    const text = (await (await fetch(url)).text()).replace("return true;", "this.port.postMessage([currentFrame, left.slice(), right.slice()]); return true;");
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
  const { stdout } = await runVyrn(await (await fetch(`/${name}.wasm`)).arrayBuffer());
  const levels = [0.25, 0.5].map((level) => {
    const at = blocks.flatMap(([from, left]) => [...left].flatMap((x, i) => (x === level ? [from + i] : [])));
    return { frames: at.length, span: at.at(-1) - at[0] + 1 };
  });
  const sounds = [];
  let silent = Infinity;
  for (const [, left, right] of blocks) {
    const [l, r] = [left, right].map((side) => side.reduce((sum, x) => sum + x * x, 0));
    if (l + r === 0) { silent += left.length; continue; }
    if (silent > 1000) sounds.push([0, 0]);
    silent = 0;
    sounds.at(-1)[0] += l;
    sounds.at(-1)[1] += r;
  }
  // How long each sound is louder than a hundredth.
  const lengths = [];
  let last = -Infinity, first = 0;
  for (const [from, left] of blocks) left.forEach((x, i) => {
    if (Math.abs(x) <= 0.01) return;
    if (from + i - last > 4800) { first = from + i; lengths.push(0); }
    last = from + i;
    lengths[lengths.length - 1] = last - first;
  });
  return { stdout, levels, sounds, lengths };
}

// What the program `name` prints.
const printed = (name) => `import("/wasi-min.js").then(async ({ runVyrn }) =>
  (await runVyrn(await (await fetch("/${name}.wasm")).arrayBuffer())).stdout)`;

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
      for (const name of ["steps", "places", "rooms"]) {
        await goto(`http://127.0.0.1:${server.address().port}/`);
        results[`${name} ${worker}`] = await run(`(${play})(${worker}, "${name}")`);
      }
    }
    delete served["/vyrn-sound.js"];
    await goto(`http://127.0.0.1:${server.address().port}/`);
    results.alone = await run(printed("steps"));
  }, ["--autoplay-policy=no-user-gesture-required"]);
  // Chrome's own stand-in for a microphone beeps once a second.
  for (const answer of ["--use-fake-ui-for-media-stream", "--deny-permission-prompts"]) {
    await withPage(async ({ goto, run }) => {
      await goto(`http://127.0.0.1:${server.address().port}/`);
      results[answer] = await run(printed("record"));
    }, ["--autoplay-policy=no-user-gesture-required", "--use-fake-device-for-media-stream", answer]);
  }
  server.close();
  server.closeAllConnections();
}

// The browser plays in real time, so a busy machine may miss a block: a tenth is allowed for.
const whole = ({ frames }, n) => assert.ok(frames > n * 0.9 && frames <= n, `${frames} of ${n} frames were heard`);

test("the sound goes on in a page that does something else", { skip }, () => {
  const { stdout, levels: [long, short] } = results["steps true"];
  assert.equal(stdout, "1\n0\nthe program has the speakers open already\n");
  whole(long, 9600);
  whole(short, 2400);
  assert.ok(long.span < 9600 * 1.2, `9600 frames took ${long.span}`);
});

test("a page whose browser starts no worker mixes its sound itself", { skip }, () => {
  const { stdout, levels: [long, short] } = results["steps false"];
  assert.equal(stdout, "1\n0\nthe program has the speakers open already\n");
  whole(short, 2400);
  // It mixes 100 ms ahead and stands still for 150, so the sound pauses, and fades before and after.
  assert.ok(long.frames > 9600 * 0.8, `${long.frames} of 9600 frames were heard`);
});

test("a sound at a place is heard from there, by recorded ears if a worker mixes", { skip }, () => {
  for (const worker of [true, false]) {
    const { stdout, sounds } = results[`places ${worker}`];
    assert.equal(stdout, "");
    assert.equal(sounds.length, 3, JSON.stringify(sounds));
    const [left, ahead, behind] = sounds;
    assert.ok(left[0] > left[1] * 2, `${left}`);
    const more = ahead[0] / behind[0];
    assert.ok(worker ? more > 1.1 : more > 0.9 && more < 1.1, `${more}`);
  }
});

test("a closed room echoes and the open air does not, with and without a worker", { skip }, () => {
  for (const worker of [true, false]) {
    const { stdout, lengths } = results[`rooms ${worker}`];
    assert.equal(stdout, "");
    assert.equal(lengths.length, 2, `${lengths}`);
    assert.ok(lengths[0] < 9600 * 1.3, `${lengths}`);
    assert.ok(lengths[1] > 14400, `${lengths}`);
  }
});

test("a page that does not serve vyrn-sound.js is told that there is no sound", { skip }, () => {
  assert.equal(results.alone, "SDL 3 is not installed and not beside the program\n");
});

test("a page records once its user allows it, and hears of a refusal", { skip }, () => {
  const [used, loud] = results["--use-fake-ui-for-media-stream"].split("\n");
  assert.equal(used, "the program has the microphone open already");
  assert.equal(loud, "true");
  assert.equal(results["--deny-permission-prompts"], "there is no microphone: Permission denied\n");
});
