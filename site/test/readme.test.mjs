// The README opens with the program and the names of the main page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { OUT } from "./out.mjs";

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8").replaceAll("\r\n", "\n");
const readme = read("README.md");

test("the first program of the README is the main page's", () => {
  assert.equal(readme.match(/```vyrn\n([^]*?)```/)[1], read("site/home/bills.vyrn"));
});

test("the README has the main page's heading and the names beside its program", () => {
  const html = readFileSync(OUT + "index.html", "utf8");
  assert.ok(readme.includes(`### ${html.match(/<h1>(.*?)<\/h1>/)[1]}\n`));
  const names = [...html.matchAll(/<label for="claim-\d+">(.*?)<\/label>/g)].map((m) => m[1]);
  assert.deepEqual([...readme.matchAll(/^- \*\*(.*?)\.\*\*/gm)].slice(0, names.length).map((m) => m[1]), names);
  assert.ok(names.length > 0);
});
