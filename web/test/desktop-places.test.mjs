// The places that `std/desktop/layout` holds its views to, and the styles that `std/desktop/style` holds its rules
// to, asked of headless Chrome. The module's own test compares them with what it computes. `PLACES=write` writes
// Chrome's answers into the module.
//
// Needs Chrome, at `$CHROME` or its usual place.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

// The cases of a module, each as its lines, and how to write them back.
const casesOf = async (module) => {
  const home = new URL(`../../std/desktop/${module}.vyrn`, import.meta.url);
  const source = await readFile(home, "utf8");
  const [before, table, after] = source.split(/(?<=fn cases\(\) -> String \{\n {4}return """\n)([^]*?)(?=\n""")/);
  const write = (rows) => writeFile(home, before + rows.map((lines) => lines.join("\n")).join("\n\n") + after);
  return { source, rows: table.split("\n\n").map((one) => one.split("\n")), write };
};
const { source, rows, write } = await casesOf("layout");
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
      await write(rows.map(([css, view], i) => [css, view, asked[i]]));
      return;
    }
    assert.deepEqual(rows.map((r) => r[2]), asked);
  }));

const styles = await casesOf("style");

// As `looks` of the module says a style. The element has no box, so its sizes are as the rules give them.
const looks = (css) => {
  document.head.innerHTML = `<style>p { display: none } ${css}</style>`;
  const s = getComputedStyle(document.querySelector("p"));
  const n = (x) => (Number.isInteger(x) ? `${x}.0` : `${x}`);
  const tint = (c) => c.match(/\d+/g).slice(0, 3).join(" ");
  const size = parseFloat(s.fontSize);
  const out = [];
  for (const name of ["width", "height"]) {
    if (s[name] !== "auto") out.push(`${name} ${n(parseFloat(s[name]) * (s[name].endsWith("%") ? 10 : 1))}`);
  }
  for (const side of ["Top", "Right", "Bottom", "Left"]) {
    const wide = parseFloat(s[`border${side}Width`]);
    if (wide > 0 && s[`border${side}Style`] !== "none") out.push(`${side.toLowerCase()} ${n(wide)} ${tint(s[`border${side}Color`])}`);
  }
  if (s.backgroundColor !== "rgba(0, 0, 0, 0)") out.push(`background ${tint(s.backgroundColor)}`);
  const said = (family) => family.split(",")[0].replaceAll('"', "");
  if (s.fontFamily !== getComputedStyle(document.documentElement).fontFamily) out.push(`family ${said(s.fontFamily)}`);
  const line = s.lineHeight === "normal" ? 1.25 * size : parseFloat(s.lineHeight);
  for (const [name, x, usual] of [
    ["padding", parseFloat(s.paddingLeft), 0],
    ["opacity", Number(s.opacity), 1],
    ["weight", Number(s.fontWeight), 400],
    ["size", size, 16],
    ["line", line, 1.25 * size],
  ]) {
    if (x !== usual) out.push(`${name} ${n(x)}`);
  }
  return out.join(", ");
};

test("Chrome makes of a rule what the table says", { skip: mayLackChrome() }, () =>
  withPage(async ({ send, run }) => {
    await send("Emulation.setDeviceMetricsOverride", { width: 800, height: 600, deviceScaleFactor: 1, mobile: false });
    const inWindow = async (value) => {
      await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value }] });
      return run(`(() => {
        document.body.innerHTML = '<main><p class="a" title="a > b"></p></main>';
        return ${JSON.stringify(styles.rows.map(([css]) => css))}.map(${looks});
      })()`);
    };
    const [light, dark] = [await inWindow("light"), await inWindow("dark")];
    const asked = styles.rows.map(([css], i) => (css.startsWith("/* dark */") ? dark[i] : light[i]));
    if (process.env.PLACES === "write") return styles.write(styles.rows.map(([css], i) => [css, asked[i]]));
    assert.deepEqual(styles.rows.map((r) => r[1]), asked);
  }));
