// The places that `std/desktop/layout` holds its views to, asked of headless Chrome. The module's own test
// compares them with what it computes. `PLACES=write` writes Chrome's answers into the module.
//
// Needs Chrome, at `$CHROME` or its usual place.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const home = new URL("../../std/desktop/layout.vyrn", import.meta.url);
const source = await readFile(home, "utf8");
const [before, table, after] = source.split(/(?<=fn cases\(\) -> String \{\n {4}return """\n)([^]*?)(?=\n""")/);
const rows = table.split("\n\n").map((one) => one.split("\n"));
const font = [...source.split("let packed =")[1].split("let Some")[0].matchAll(/"([^"]*)"/g)].map((m) => m[1]).join("");

// As `places` of the module sets a page up. The root is as high as the window and scrolls, and a field is 12 em
// wide, which are 24 characters. A window cuts a word that is wider than its line.
const usual = `@font-face { font-family: half; src: url(data:font/ttf;base64,${font}) }
  body, p { margin: 0 } main { display: block; height: 600px; overflow: auto }
  * { font-family: half; line-height: 1; font-size: 20px; scrollbar-width: none; overflow-wrap: break-word }
  input { box-sizing: content-box; padding: 0; border: 0 }`;

test("Chrome puts the elements where the table says", { skip: mayLackChrome() }, () =>
  withPage(async ({ send, run }) => {
    await send("Emulation.setDeviceMetricsOverride", { width: 400, height: 600, deviceScaleFactor: 1, mobile: false });
    const asked = await run(`(async () => {
      const out = [];
      for (const page of ${JSON.stringify(rows.map(([css, view]) => `<!doctype html><style>${usual} ${css}</style><main>${view.replaceAll("<input", "<input size=24")}</main>`))}) {
        document.open();
        document.write(page);
        document.close();
        await document.fonts.load("20px half");
        const places = [...document.querySelectorAll("main *")].map((e) => e.getBoundingClientRect());
        const short = (x) => String(Math.round(x * 10) / 10);
        out.push(places.map((a) => [a.x, a.y, a.width, a.height].map(short).join(" ")).join(", "));
      }
      return out;
    })()`);
    if (process.env.PLACES === "write") {
      const written = rows.map(([css, view], i) => [css, view, asked[i]].join("\n")).join("\n\n");
      await writeFile(home, before + written + after);
      return;
    }
    assert.deepEqual(rows.map((r) => r[2]), asked);
  }));
