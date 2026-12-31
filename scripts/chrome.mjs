// Headless Chrome over its debugging pipe, for the scripts and tests that need a real browser and no package.
// CHROME names the browser when it is not at a usual place.
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

const PLACES = [
  "/usr/bin/google-chrome",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
];

const found = () => process.env.CHROME ?? PLACES.find((p) => existsSync(p));

// Why a test may skip its browser here, or false where it may not: GitHub's Linux arm64 image is the one CI host
// without Chrome. Anywhere else a missing browser is a failure, and so is a wrong CHROME.
export const mayLackChrome = () =>
  process.platform === "linux" && process.arch === "arm64" && !found() && "no Chrome on this Linux arm64 host";

// Runs `use` with a page of a new browser, which `flags` start, and closes the browser after it. The page has
// `send(method, params)` for a protocol call, `on(method, handler)` for its events, `goto(url)` and `reload()`, which
// wait for the load, and `run(expression)`, which answers the value the page computes.
export async function withPage(use, flags = []) {
  const profile = await mkdtemp(path.join(tmpdir(), "vyrn-chrome-"));
  const chrome = spawn(
    found() ?? "google-chrome",
    ["--headless", "--no-sandbox", "--disable-gpu", "--no-first-run", "--hide-scrollbars", `--user-data-dir=${profile}`, "--remote-debugging-pipe", ...flags],
    { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] },
  );

  const waiting = new Map();
  const heard = new Map();
  let why = null;
  const gone = (error) => {
    why ??= error;
    for (const { reject } of waiting.values()) reject(why);
    waiting.clear();
  };
  let last = 0;
  let pending = "";
  chrome.on("error", gone);
  chrome.on("exit", (code) => gone(new Error(`the browser exited with ${code}`)));
  // A write to a browser that did not start fails too; the browser's own error says why.
  chrome.stdio[3].on("error", () => {});
  chrome.stdio[4].setEncoding("utf8").on("data", (chunk) => {
    const messages = (pending + chunk).split("\0");
    pending = messages.pop();
    for (const { id, method, params, result, error } of messages.map((m) => JSON.parse(m))) {
      if (method) heard.get(method)?.(params);
      const call = waiting.get(id);
      if (!call) continue;
      waiting.delete(id);
      if (error) call.reject(new Error(error.message));
      else call.resolve(result);
    }
  });
  const call = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      if (why) return reject(why);
      last += 1;
      waiting.set(last, { resolve, reject });
      chrome.stdio[3].write(`${JSON.stringify({ id: last, method, params, sessionId })}\0`);
    });

  try {
    const { targetId } = await call("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
    const send = (method, params) => call(method, params, sessionId);
    const on = (method, handler) => heard.set(method, handler);
    await send("Page.enable");
    const loaded = async (method, params) => {
      const load = new Promise((done) => on("Page.loadEventFired", done));
      await send(method, params);
      await load;
    };
    return await use({
      send,
      on,
      goto: (url) => loaded("Page.navigate", { url }),
      reload: () => loaded("Page.reload"),
      async run(expression) {
        const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
        if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
        return result.value;
      },
    });
  } finally {
    const closed = new Promise((done) => chrome.once("close", done));
    if (chrome.kill()) await closed;
    // Chrome's children may hold the profile for a moment after it exits.
    await rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}
