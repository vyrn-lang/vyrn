import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { instantiatePlay } from "../public/play-wasm.js";
import { EDITS, pairAt, typed } from "../public/play-keys.js";
import { matchesIn, patternOf, replaced, replacements } from "../public/play-find.js";
import { lineMarks } from "../public/play-intel.js";

const play = await instantiatePlay(await readFile(fileURLToPath(new URL("../../out/play.wasm", import.meta.url))));
const language = play.files({ files: { "a.vyrn": "" } }).files["a.vyrn"].editing;

// `|` is the caret, and two of them hold the selection.
function at(marked) {
  const [a, b, c] = marked.split("|");
  return { text: a + b + (c ?? ""), from: a.length, to: a.length + (c === undefined ? 0 : b.length), language };
}
function after(state, edit) {
  if (!edit) return null;
  const text = state.text.slice(0, edit.from) + edit.put + state.text.slice(edit.to);
  const [a, b] = edit.select;
  return a === b ? text.slice(0, a) + "|" + text.slice(a) : text.slice(0, a) + "|" + text.slice(a, b) + "|" + text.slice(b);
}
const edit = (id, marked) => after(at(marked), EDITS[id](at(marked)));
const type = (key, marked, quoted = false) => after(at(marked), typed(at(marked), key, quoted));

test("the extension's configuration says what a tab's brackets, pairs and comment are", () => {
  assert.equal(language.comments.lineComment, "//");
  assert.ok(language.brackets.some(([open]) => open === "{"));
  assert.equal(play.files({ files: { "a.txt": "" } }).files["a.txt"].editing, null);
});

test("an edit of lines takes every line the selection touches", () => {
  assert.equal(edit("comment", "a\n    b|\n"), "a\n    // b|\n");
  assert.equal(edit("comment", "a\n    // b|\n"), "a\n    b|\n");
  assert.equal(edit("comment", "|  a\n\n    b|"), "|  // a\n\n  //   b|");
  assert.equal(edit("comment", "|  // a\n\n  //   b|"), "|  a\n\n    b|");
  assert.equal(edit("indent", "|a\nb\n|c"), "|    a\n    b|\nc");
  assert.equal(edit("outdent", "      a|"), "  a|");
  assert.equal(edit("duplicate", "a\nb|b\nc"), "a\nbb\nb|b\nc");
  assert.equal(edit("deleteLines", "a\nb|\nc"), "a\n|c");
  assert.equal(edit("deleteLines", "a\nb|"), "a|");
  assert.equal(edit("moveUp", "a\nb|b\nc"), "b|b\na\nc");
  assert.equal(edit("moveDown", "a|\nbb\nc"), "bb\na|\nc");
  assert.equal(edit("moveUp", "a|\nb"), null);
  assert.equal(edit("moveDown", "a\nb|"), null);
});

test("a new line keeps the indentation, and goes one level deeper in a bracket", () => {
  assert.equal(edit("newline", "  a|"), "  a\n  |");
  assert.equal(edit("newline", "  f {|}"), "  f {\n      |\n  }");
  assert.equal(edit("newline", "[|"), "[\n    |");
});

test("a bracket brings its closer, wraps a selection, and is stepped over", () => {
  assert.equal(type("(", "f|"), "f(|)");
  assert.equal(type("(", "f|x"), null);
  assert.equal(type(")", "f(|)"), "f()|");
  assert.equal(type("(", "f |x + y|"), "f (|x + y|)");
  assert.equal(type('"', "= |"), '= "|"');
  assert.equal(type('"', "a|"), null);
  assert.equal(type("(", "// f|", true), null);
  assert.equal(edit("unpair", "f(|)"), "f|");
  assert.equal(edit("unpair", "f(|x)"), null);
});

test("the pair of a bracket is found past the brackets of strings and comments", () => {
  const src = 'fn f() { g(")") } // }';
  const { spans } = play.tokens(src, "vyrn");
  assert.deepEqual(pairAt(src, src.indexOf("g(") + 2, language.brackets, spans), [src.indexOf("g(") + 1, src.indexOf(") }")]);
  assert.deepEqual(pairAt(src, src.indexOf("{"), language.brackets, spans), [src.indexOf("{"), src.indexOf("} //")]);
  assert.equal(pairAt(src, src.length, language.brackets, spans), null);
  assert.equal(pairAt("((a)", 1, language.brackets, []), null);
});

test("a search is plain text unless it is asked to be a pattern", () => {
  const find = (text, query, more = {}) => matchesIn(text, patternOf({ query, ...more }));
  assert.deepEqual(find("a.b AxB", "a.b"), [[0, 3]]);
  assert.deepEqual(find("a.b AxB", "a.b", { regex: true }), [[0, 3], [4, 7]]);
  assert.deepEqual(find("a.b AxB", "a.b", { regex: true, matchCase: true }), [[0, 3]]);
  assert.deepEqual(find("abc", "x*", { regex: true }), []);
  assert.equal(patternOf({ query: "" }), null);
  assert.throws(() => patternOf({ query: "(", regex: true }));
  assert.equal(replaced("ab ab", patternOf({ query: "ab" }), "$&", false), "$& $&");
  assert.equal(replaced("ab", patternOf({ query: "(a)(b)", regex: true }), "$2$1", true), "ba");
});

test("a replacement is of the matches the bar shows, in the whole text", () => {
  const all = (text, query, put) => replaced(text, patternOf({ query, regex: true }), put, true);
  assert.equal(all("xax", "a*", "b"), "xbx");
  assert.equal(all("foobar foo", "foo(?=bar)", "x"), "xbar foo");
  assert.deepEqual(replacements("foobar", patternOf({ query: "foo(?=bar)", regex: true }), "x", true), [{ from: 0, to: 3, put: "x" }]);
  assert.deepEqual(replacements("foobar", patternOf({ query: "(?<=(foo))bar", regex: true }), "$1", true), [{ from: 3, to: 6, put: "foo" }]);
  assert.equal(all("a".repeat(6000), "a", "b"), "b".repeat(6000));
  for (const put of ["$1$2", "$12", "$10", "$0", "$3", "$&$&", "$$1", "$`|$'", "$<n>", "$<no>", "$<n", "$", "$x"]) {
    for (const query of ["(b)(c)?", "(?<n>b)", "b"]) {
      assert.equal(all("abcab", query, put), "abcab".replace(patternOf({ query, regex: true }), put), `${query} ${put}`);
    }
  }
});

test("a mark over several lines is one on each, in columns of code points", () => {
  assert.deepEqual(lineMarks("\u{1F600}ab\n\ncd", [[3, 7, "hit"]]), [
    { line: 1, from: 3, to: 4, cls: "hit" },
    { line: 3, from: 1, to: 2, cls: "hit" },
  ]);
});
