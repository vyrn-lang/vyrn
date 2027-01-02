// A page's module that calls two functions of a library, which the page gives by their names.
//
// Run: node --test web/test/, with a release `vyrn`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { runVyrn } from "../wasi-min.js";

const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
const vyrn = fileURLToPath(new URL(`../../compiler/target/release/${exe}`, import.meta.url));

const PROJECT = `import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"
Project { libraries: ["sums": CLibrary { page: true }] }
`;
const PROGRAM = `import { print } from "std/io"

extern "sums" type pair = { a: Int64, b: Float64 }
extern "sums" fn total(items: Array<Int32>, more: Int32) -> Int64
extern "sums" fn half(x: Float64) -> Float64
extern "sums" fn second(p: pair) -> Float64

fn main() -> Int64 {
    print(total([1, 2, 39], 8))
    print(half(5.0))
    print(second(pair { a: 1, b: 7.5 }))
    return 0
}
`;

test("a page finds each function of its library", async () => {
  const dir = await mkdtemp(join(tmpdir(), "vyrn-library-"));
  try {
    const at = (name) => join(dir, name);
    await writeFile(at("vyrn.von"), PROJECT);
    await writeFile(at("main.vyrn"), PROGRAM);
    execFileSync(vyrn, ["build", "main.vyrn", "-o", "main.wasm", "--target", "wasm"], { cwd: dir });
    const sums = ({ memory }) => ({
      total: (from, count, more) =>
        new Int32Array(memory().buffer, Number(from), Number(count)).reduce((a, b) => a + BigInt(b), BigInt(more)),
      half: (x) => x / 2,
      second: (at) => new DataView(memory().buffer).getFloat64(Number(at) + 8, true),
    });
    const ran = await runVyrn(await readFile(at("main.wasm")), { libraries: { sums } });
    assert.equal(ran.stderr, "");
    assert.equal(ran.stdout, "50\n2.5\n7.5\n");
  } finally {
    await rm(dir, { recursive: true });
  }
});
