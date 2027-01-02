// Compares std/text/encodings with the Encoding Standard:
//
//     node scripts/encodings-check.mjs compiler/target/release/vyrn <folder>
//
// The folder holds encodings.json and indexes.json of https://encoding.spec.whatwg.org.
// Every byte and 2,000 random texts of each encoding are read and written back, and every
// alias is looked up. The reference for UTF-8 and UTF-16 is this Node's `TextDecoder`.
// For the others it is the standard's index, because Node swaps three control characters
// of ibm866. Each difference is printed, and the exit code is 1 if there is one.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const vyrn = resolve(process.argv[2]);
const standard = (file) => JSON.parse(readFileSync(join(process.argv[3], file), "utf8"));
const indexes = standard("indexes.json");
const source = join(dirname(fileURLToPath(import.meta.url)), "../std/text/encodings.vyrn");
const names = [...readFileSync(source, "utf8").match(/type Encoding =([^/]*)/)[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);

let seed = 7;
const random = (n) => (seed = (seed * 48271) % 2147483647) % n;
const units = [0x61, 0x457, 0x20ac, 0xfeff, 0xd83d, 0xde00, 0xd800, 0xdfff, 0xffff, 0];
function bytesFor(name) {
  const length = random(9);
  if (!name.startsWith("utf-16")) return Array.from({ length }, () => random(256));
  const b = Array.from({ length }, () => units[random(units.length)]).flatMap((u) => (name.endsWith("le") ? [u & 255, u >> 8] : [u >> 8, u & 255]));
  return random(5) ? b : b.slice(0, -1);
}

const cases = names.flatMap((name) => [
  ...Array.from({ length: 256 }, (_, b) => [name, [b]]),
  ...Array.from({ length: 2000 }, () => [name, bytesFor(name)]),
]);
const hex = (b) => Buffer.from(b).toString("hex");
function expected([name, b]) {
  const index = indexes[name.replace("8-i", "8")];
  if (index) {
    const codes = b.map((c) => (c < 128 ? c : index[c - 128]));
    return codes.includes(null) ? "no text" : hex(Buffer.from(String.fromCodePoint(...codes)));
  }
  const utf16 = name.startsWith("utf-16");
  // `decodeText` follows the mark of either order, and a `TextDecoder` only its own.
  const mark = utf16 && { fffe: "utf-16le", feff: "utf-16be" }[hex(b.slice(0, 2))];
  try {
    return hex(Buffer.from(new TextDecoder(mark || name, { fatal: true, ignoreBOM: !utf16 }).decode(Uint8Array.from(b))));
  } catch {
    return "no text";
  }
}

const program = `import { print, readLine } from "std/io"
import { hexDecodeBytes, hexEncode } from "std/encoding"
import { decodeText, encodeText, encodingNamed } from "std/text/encodings"

fn main() -> Int64 {
    while let Some(line) = readLine() {
        let parts = line.split(" ")
        let Some(encoding) = encodingNamed(parts[0]) else {
            print("unknown")
            continue
        }
        if parts.length == 1 {
            print(encoding)
            continue
        }
        let b = hexDecodeBytes(parts[1]) ?? []
        match decodeText(b, encoding) {
            Ok(text) => {
                match encodeText(text, encoding) {
                    Ok(back) => { print("\\{hexEncode(text)} \\{hexEncode(back)}") }
                    Err(why) => { print("\\{why}") }
                }
            }
            Err(_) => { print("no text") }
        }
    }
    return 0
}
`;
const labels = standard("encodings.json").flatMap((g) => g.encodings).flatMap((e) => e.labels.map((l) => [l, e.name.toLowerCase()]));
const dir = mkdtempSync(join(tmpdir(), "encodings-"));
writeFileSync(join(dir, "main.vyrn"), program);
const input = [...cases.map(([name, b]) => `${name} ${hex(b)}`), ...labels.map(([l]) => l)].join("\n") + "\n";
const said = execFileSync(vyrn, ["run", join(dir, "main.vyrn")], { input, maxBuffer: 1 << 28 }).toString().split("\n");
rmSync(dir, { recursive: true });

let wrong = 0;
const differ = (what, got, want) => {
  if (wrong++ < 20) console.log(`${what}: ${got}, and the reference has ${want}`);
};
cases.forEach(([name, b], i) => {
  const want = expected([name, b]);
  const [text, back] = said[i].split(" ");
  if (want === "no text" ? said[i] !== want : text !== want) differ(`${name} ${hex(b)}`, said[i], want);
  const marked = name.startsWith("utf-16") && ["fffe", "feff"].includes(hex(b.slice(0, 2)));
  if (want !== "no text" && !marked && back !== hex(b)) differ(`${name} ${hex(b)} written back`, back, hex(b));
});
labels.forEach(([label, name], i) => {
  const got = said[cases.length + i];
  if (got !== (names.includes(name) ? name : "unknown")) differ(label, got, name);
});
console.log(`${names.length} encodings, ${cases.length} texts, ${labels.length} names: ${wrong} differences`);
process.exit(wrong ? 1 : 0);
