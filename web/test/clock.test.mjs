// The clock a page gives a program. Needs the release `vyrn`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { runVyrn } from "../wasi-min.js";

const scratch = await mkdtemp(join(tmpdir(), "vyrn-clock-"));
const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
await writeFile(join(scratch, "clock.vyrn"), `import { print } from "std/io"
import { now } from "std/time"
fn main() -> Int64 {
    print(now())
    return 0
}
`);
execFileSync(fileURLToPath(new URL(`../../compiler/target/release/${exe}`, import.meta.url)), [
  "build", join(scratch, "clock.vyrn"), "-o", join(scratch, "clock.wasm"), "--target", "wasm",
]);
const wasm = await readFile(join(scratch, "clock.wasm"));
await rm(scratch, { recursive: true });

test("now() is the millisecond that Date.now() gives", async (t) => {
  for (let ms = 1798869721491; ms < 1798869721507; ms++) {
    t.mock.method(Date, "now", () => ms);
    assert.equal((await runVyrn(wasm)).stdout.trim(), String(ms));
  }
});
