// A second click while a soft navigation reads its body must take the hard
// navigation, never start a second painter: `inflight` is cleared only once the
// body is in. The first test reads that rule from the source.
//
// Run: node --test web/test/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const src = await readFile(new URL("../vyrn-nav.js", import.meta.url), "utf8");

test("the in-flight guard holds from the fetch until the body is read", () => {
  const answered = [...src.matchAll(/clearTimeout\(timer\);\n\s*if \(!res\.ok\)/g)];
  assert.equal(answered.length, 2, "both fetching paths keep the guard past the headers");
  for (const m of answered) {
    const read = src.indexOf("await res.text()", m.index);
    assert.ok(read > m.index, "a body read follows the headers");
    assert.ok(!src.slice(m.index, read).includes("inflight = null"), "the guard is cleared before the body");
  }
});

test("after a link to a download, the next click is a soft navigation again", async () => {
  const asked = [];
  const loaded = [];
  const aborted = [];
  globalThis.location = { href: "http://localhost/" };
  globalThis.document = { dispatchEvent() {} };
  globalThis.CustomEvent ??= class {};
  globalThis.fetch = async (url, { signal }) => {
    const path = new URL(url).pathname;
    asked.push(path);
    signal.addEventListener("abort", () => aborted.push(path));
    return new Response("zip", { headers: { "content-type": "application/zip" } });
  };
  // The module starts by itself where it finds a window, and this test drives it.
  const { vyrnNav } = await import("../vyrn-nav.js");
  globalThis.window = { location: { assign: (url) => loaded.push(new URL(url).pathname) } };
  await vyrnNav.navigate("http://localhost/file");
  await vyrnNav.navigate("http://localhost/next");
  assert.deepEqual(loaded, ["/file", "/next"], "the browser takes what the navigator cannot show");
  assert.deepEqual(asked, ["/file", "/next"], "the second click asks softly too");
  assert.deepEqual(aborted, ["/file", "/next"], "no body arrives twice");
});
