// "Vyrn: associate project languages" writes one association per `languages`
// glob that names a module, spelled so VS Code matches it where the server does.
//
// Run: node --test editor/vscode/test/*.test.mjs   (no install needed)
import { test } from "node:test";
import assert from "node:assert/strict";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { languageAssociations } = require(fileURLToPath(new URL("../extension.js", import.meta.url)));

test("a root glob is a file-name pattern, a nested one a path under **", () => {
  const got = languageAssociations([
    { dir: "", languages: [{ files: "*.calc", read: true }, { files: "data/*.q", read: true }] },
    { dir: path.join("examples", "dsl"), languages: [{ files: "*.orders", read: true }] },
  ]);
  assert.deepEqual(got, {
    "*.calc": "vyrn-dsl",
    "**/data/*.q": "vyrn-dsl",
    "**/examples/dsl/*.orders": "vyrn-dsl",
  });
});

test("an entry no module reads and a project with no languages add nothing", () => {
  const got = languageAssociations([
    { dir: "", languages: [{ files: "*.txt", read: false }] },
    { dir: "a", languages: [] },
  ]);
  assert.deepEqual(got, {});
});
