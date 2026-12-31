// The written Vyrn grammar names a function whose type arguments stand before its `(`.
// JavaScript has no atomic group, so each `(?>` reads as `(?:`, which changes no answer here.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const file = new URL("../vyrn.tmLanguage.json", import.meta.url);
const grammar = JSON.parse(await readFile(file, "utf8"));
const names = grammar.patterns
  .filter((p) => p.name === "entity.name.function.vyrn")
  .map((p) => new RegExp(p.match.replaceAll("(?>", "(?:"), "g"));
const functions = (line) => names.flatMap((re) => [...line.matchAll(re)].map((m) => m[0]));

test("a name with type arguments is a function where it is declared and called", () => {
  assert.ok(functions("fn move<T>(a: T) -> T {").includes("move"));
  for (const call of ["g<T>(1)", "g(1)", "g<Map<K, Array<T>>>(1)", "g<fn(Array<T>) -> U>(1)", "g<(A, B) -> C, N + 1>(1)"]) {
    assert.ok(functions(`x = ${call}`).includes("g"), call);
  }
});

test("a name that is compared is no function", () => {
  for (const line of ["g < b", "g < b && c > (d)", "h(g < b) > (c)", "g << 2"]) {
    assert.ok(!functions(line).includes("g"), line);
  }
});
