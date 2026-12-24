// Photographs every card of the page `site/export.vyrn` writes, one picture per page of the site:
//
//   node scripts/site-cards.mjs out
//
// It drives Chrome over its debugging pipe, so it needs no package. CHROME names the browser when it is not on PATH.
import { spawn } from "node:child_process";
import { access, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const out = path.resolve(process.argv[2] ?? "out");
const sheet = path.join(out, "cards.html");
await access(sheet);
const profile = await mkdtemp(path.join(tmpdir(), "site-cards-"));
const chrome = spawn(
  process.env.CHROME ?? "google-chrome",
  ["--headless", "--no-sandbox", "--disable-gpu", "--hide-scrollbars", "--force-color-profile=srgb", "--allow-file-access-from-files", `--user-data-dir=${profile}`, "--remote-debugging-pipe"],
  { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] },
);

const waiting = new Map();
let loaded = () => {};
const gone = (why) => {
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
  for (const { id, method, result, error } of messages.map((m) => JSON.parse(m))) {
    if (method === "Page.loadEventFired") loaded();
    const call = waiting.get(id);
    if (!call) continue;
    waiting.delete(id);
    if (error) call.reject(new Error(error.message));
    else call.resolve(result);
  }
});
const send = (method, params = {}, sessionId) =>
  new Promise((resolve, reject) => {
    last += 1;
    waiting.set(last, { resolve, reject });
    chrome.stdio[3].write(`${JSON.stringify({ id: last, method, params, sessionId })}\0`);
  });

try {
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const load = new Promise((done) => (loaded = done));
  await send("Page.enable", {}, sessionId);
  await send("Page.navigate", { url: pathToFileURL(sheet).href }, sessionId);
  await load;
  const run = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, sessionId);
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  let count = 0;
  let bytes = 0;
  for (let name; (name = await run(`show(${count})`)); count += 1) {
    const { width, height } = await run('(({ width, height }) => ({ width, height }))(document.querySelector(".shown").getBoundingClientRect())');
    await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false }, sessionId);
    const { data } = await send("Page.captureScreenshot", { format: "jpeg", quality: 88 }, sessionId);
    const picture = Buffer.from(data, "base64");
    await mkdir(path.dirname(path.join(out, name)), { recursive: true });
    await writeFile(path.join(out, name), picture);
    bytes += picture.length;
  }
  if (count === 0) throw new Error(`${sheet} holds no card`);
  await rm(sheet);
  console.log(`${count} cards, ${Math.round(bytes / count / 1024)} KB each on average`);
} finally {
  const closed = new Promise((done) => chrome.once("close", done));
  chrome.kill();
  await closed;
  await rm(profile, { recursive: true, force: true, maxRetries: 5 });
}
