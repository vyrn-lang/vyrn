// F5 with no launch.json, the Debug lens and a launch.json entry all start one launch, and
// package.json declares the debugger the extension registers.
//
// Run: node --test editor/vscode/test/debug.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import path from "node:path";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const at = (p) => fileURLToPath(new URL(`../${p}`, import.meta.url));
const { debugLaunch } = createRequire(import.meta.url)(at("extension.js"));
const manifest = JSON.parse(await readFile(at("package.json"), "utf8"));
const [debug] = manifest.contributes.debuggers;

test("an empty configuration debugs the open file in the folder", () => {
  const file = path.join("work", "app.vyrn");
  assert.deepEqual(debugLaunch({}, file, "work"), {
    type: "vyrn",
    request: "launch",
    name: "Debug app.vyrn",
    cwd: "work",
    program: file,
  });
});

test("a launch.json entry keeps what it says", () => {
  const entry = { type: "vyrn", request: "launch", name: "mine", program: "a.vyrn", cwd: "x" };
  assert.deepEqual(debugLaunch(entry, "b.vyrn", "work"), entry);
});

test("a file outside any folder runs beside itself", () => {
  assert.equal(debugLaunch({}, path.join("lone", "app.vyrn")).cwd, "lone");
});

test("no file is no launch", () => {
  assert.equal(debugLaunch({}, undefined, "work"), undefined);
});

test("package.json declares the type the extension registers, and its breakpoints", async () => {
  const source = await readFile(at("extension.js"), "utf8");
  for (const call of ["AdapterDescriptorFactory", "ConfigurationProvider"]) {
    const [, type] = source.match(new RegExp(`registerDebug${call}\\("(\\w+)"`));
    assert.equal(type, debug.type);
  }
  assert.deepEqual(manifest.contributes.breakpoints, [{ language: "vyrn" }]);
});

test("every attribute of a launch is one the adapter reads", async () => {
  const adapter = await readFile(at("../../compiler/vyrn-cli/src/debugger.rs"), "utf8");
  for (const name of Object.keys(debug.configurationAttributes.launch.properties)) {
    assert.ok(adapter.includes(`"${name}"`), `the adapter never reads ${name}`);
  }
});
