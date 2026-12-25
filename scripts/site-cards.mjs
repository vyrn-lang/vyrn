// Photographs every card of the page `site/export.vyrn` writes, one picture per page of the site:
//
//   node scripts/site-cards.mjs out
//
// CHROME names the browser when it is not at a usual place.
import { access, mkdir, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { withPage } from "./chrome.mjs";

const out = path.resolve(process.argv[2] ?? "out");
const sheet = path.join(out, "cards.html");
await access(sheet);

await withPage(async ({ send, goto, run }) => {
  await goto(pathToFileURL(sheet).href);
  let count = 0;
  let bytes = 0;
  for (let name; (name = await run(`show(${count})`)); count += 1) {
    const { width, height } = await run('(({ width, height }) => ({ width, height }))(document.querySelector(".shown").getBoundingClientRect())');
    await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    const { data } = await send("Page.captureScreenshot", { format: "jpeg", quality: 88 });
    const picture = Buffer.from(data, "base64");
    await mkdir(path.dirname(path.join(out, name)), { recursive: true });
    await writeFile(path.join(out, name), picture);
    bytes += picture.length;
  }
  if (count === 0) throw new Error(`${sheet} holds no card`);
  await rm(sheet);
  console.log(`${count} cards, ${Math.round(bytes / count / 1024)} KB each on average`);
}, ["--force-color-profile=srgb", "--allow-file-access-from-files"]);
