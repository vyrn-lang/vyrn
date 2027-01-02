// A page's module that calls a library: one whose functions the page gives by their names, and Rust
// crates, which the module holds. Those need Cargo and the target `wasm32-wasip1`.
//
// Run: node --test web/test/, with a release `vyrn`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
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

const project = fileURLToPath(new URL("../../compiler/vyrn-cli/tests/rustlib/", import.meta.url));

test("a module holds its crates, and they do what they do in a native program", async () => {
  const dir = await mkdtemp(join(tmpdir(), "vyrn-crates-"));
  try {
    const wasm = join(dir, "main.wasm");
    const run = (...args) => execFileSync(vyrn, args, { cwd: project, encoding: "utf8" });
    run("build", "main.vyrn", "-o", wasm, "--target", "wasm");
    const bytes = await readFile(wasm);
    const asks = WebAssembly.Module.imports(await WebAssembly.compile(bytes));
    assert.deepEqual(asks.filter((i) => i.module !== "wasi_snapshot_preview1"), []);
    const ran = await runVyrn(bytes);
    assert.equal(ran.stderr, "");
    assert.equal(ran.stdout, run("run", "main.vyrn"));
  } finally {
    await rm(dir, { recursive: true });
  }
});

const CRATE = `
pub fn nth(items: &[i64], k: i64) -> i64 { items[k as usize] }
pub fn read(path: &str) -> std::io::Result<String> { std::fs::read_to_string(path) }
pub fn each(n: i64, f: impl Fn(i64) -> i64) -> i64 { (0..n).map(f).sum() }
pub fn twice(text: &str) -> String { text.repeat(2) }
#[repr(align(64))] struct Wide(i64);
pub fn aligned(n: i64) -> bool {
    (0..n).map(|k| Box::new(Wide(k))).all(|b| (&raw const *b).addr() % 64 == 0 && b.0 < n)
}
`;

const USES = `import { print } from "std/io"

extern "tools" fn nth(items: Array<Int64>, k: Int64) -> Int64
extern "tools" fn read(path: String) -> Result<String, String>
extern "tools" fn each(n: Int64, f: fn(Int64) -> Int64) -> Int64
extern "tools" fn twice(text: String) -> String
extern "tools" fn aligned(n: Int64) -> Bool

export extern fn nthOf(k: Int64) -> Int64 { return nth([4, 5, 6], k) }

export extern fn divided(by: Int64) -> Int64 { return each(3, k -> 12 / (k - by)) }

/// The bytes of \`n\` texts, each made and released.
export extern fn texts(n: Int64) -> Int64 {
    let mut bytes = 0
    for i in 0..n { bytes += twice("text \\{i}").byteLength }
    return bytes
}

fn main() -> Int64 {
    print(match read("/etc/hosts") {
        Ok(text) => text,
        Err(why) => why,
    })
    print(aligned(100))
    return 0
}
`;

test("a page's crate has the page's memory, and its panic ends the program", async () => {
  const dir = await mkdtemp(join(tmpdir(), "vyrn-crate-"));
  try {
    const at = (name) => join(dir, name);
    await mkdir(at("tools/src"), { recursive: true });
    await writeFile(at("tools/Cargo.toml"), '[package]\nname = "tools"\nversion = "0.1.0"\nedition = "2024"\n');
    await writeFile(at("tools/src/lib.rs"), CRATE);
    await writeFile(
      at("vyrn.von"),
      `import type { Project } from "std/project"
import type { RustLibrary } from "std/foreign/rust"
Project { libraries: ["tools": RustLibrary { crates: ["tools@./tools"], page: true }] }
`,
    );
    await writeFile(at("main.vyrn"), USES);
    execFileSync(vyrn, ["build", "main.vyrn", "-o", "main.wasm", "--target", "wasm"], { cwd: dir });
    const bytes = await readFile(at("main.wasm"));
    const { stdout, stderr, exports, memory } = await runVyrn(bytes);
    assert.equal(stderr, "");
    assert.equal(stdout, "No such file or directory (os error 44)\ntrue\n");
    assert.equal(exports.nthOf(2n), 6n);
    exports.texts(1000n);
    const before = memory.buffer.byteLength;
    assert.equal(exports.texts(200000n), 2n * 2088890n);
    assert.equal(memory.buffer.byteLength, before);

    let said = "";
    const other = await runVyrn(bytes, { onStderr: (line) => (said += line) });
    assert.throws(() => other.exports.nthOf(3n));
    assert.match(said, /^error: the Rust function nth panicked at tools[\\/]src[\\/]lib.rs:2: index out of bounds: the len is 3 but the index is 3 \(main.vyrn:3\)$/m);
  } finally {
    await rm(dir, { recursive: true });
  }
});
