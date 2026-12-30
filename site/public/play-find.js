// Find and replace in one editor. The bar is markup of the page, and moves to the editor that asks for it.
import { $, $$ } from "./dom.js";

const MOST = 5000;

// The pattern of a search, or null for an empty one. Throws what is wrong with a regular expression.
export function patternOf({ query, matchCase, regex }) {
  if (!query) return null;
  return new RegExp(regex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gmu" + (matchCase ? "" : "i"));
}

// Every match in order. An empty match is none.
function* hits(text, pattern) {
  for (const m of text.matchAll(pattern)) if (m[0]) yield m;
}

// The [from, to) of every match, the first `MOST` of them.
export function matchesIn(text, pattern) {
  const found = [];
  for (const m of hits(text, pattern)) {
    if (found.push([m.index, m.index + m[0].length]) === MOST) break;
  }
  return found;
}

// `put` with the names `String.replace` reads in it: `$1`, `$<name>`, `$&`, `` $` ``, `$'` and `$$`.
function filled(put, m) {
  const end = m.index + m[0].length;
  const signs = { $: () => "$", "&": () => m[0], "`": () => m.input.slice(0, m.index), "'": () => m.input.slice(end) };
  return put.replace(/\$(?:([$&`'])|(\d\d?)|<([^>]*)>)/g, (all, sign, n, name) => {
    if (sign) return signs[sign]();
    if (name !== undefined) return m.groups ? (m.groups[name] ?? "") : all;
    // `$12` is group 12 if there is one, otherwise group 1 and a `2`.
    const digits = [n, n[0]].find((d) => +d > 0 && +d < m.length);
    return digits ? (m[digits] ?? "") + n.slice(digits.length) : all;
  });
}

// `{from, to, put}` for each match, worked out against the whole text. In a search by regular expression, `put` may name
// the match's groups.
export const replacements = (text, pattern, put, regex) =>
  Array.from(hits(text, pattern), (m) => ({ from: m.index, to: m.index + m[0].length, put: regex ? filled(put, m) : put }));

// `show(from, to)` brings a match into view, and `editor()` is the editor with the focus and the box it stands in.
export function bindFind(bar, editor, show) {
  const query = $("[data-find-query]", bar);
  const put = $("[data-find-put]", bar);
  const count = $("[data-find-count]", bar);
  const toggles = $$("[aria-pressed]", bar);
  let t = null;
  let found = [];
  let pattern = null;
  const on = (name) => toggles.some((b) => b.dataset.findToggle === name && b.getAttribute("aria-pressed") === "true");
  const here = () => found.findIndex(([from, to]) => from === t.selectionStart && to === t.selectionEnd);

  function draw() {
    if (bar.hidden) return;
    const at = here();
    t.mark("found", found.map(([from, to], i) => [from, to, i === at ? "hit on" : "hit"]));
    if (pattern) count.textContent = found.length ? `${at < 0 ? "–" : at + 1} of ${found.length}${found.length === MOST ? "+" : ""}` : "No match";
  }
  function search() {
    if (bar.hidden) return;
    found = [];
    count.textContent = "";
    try {
      pattern = patternOf({ query: query.value, matchCase: on("case"), regex: on("regex") });
      if (pattern) found = matchesIn(t.value, pattern);
      query.removeAttribute("aria-invalid");
    } catch (err) {
      pattern = null;
      query.setAttribute("aria-invalid", "true");
      count.textContent = "Not a pattern";
    }
    draw();
  }
  // The match after the caret, or before it, around the ends of the text.
  function step(by) {
    if (!found.length) return;
    const next = by > 0 ? found.find(([from]) => from >= t.selectionEnd) ?? found[0] : found.findLast(([, to]) => to <= t.selectionStart) ?? found.at(-1);
    show(...next);
    draw();
  }
  function replaceOne() {
    if (t.readOnly || !pattern) return;
    const at = here();
    if (at < 0) return step(1);
    const edit = replacements(t.value, pattern, put.value, on("regex")).find((r) => r.from === found[at][0]);
    const caret = edit.from + edit.put.length;
    t.edit([edit], [{ anchor: caret, head: caret }]);
    search();
    step(1);
  }
  function replaceAll() {
    if (t.readOnly || !found.length) return;
    t.edit(replacements(t.value, pattern, put.value, on("regex")));
    search();
  }
  function close() {
    bar.hidden = true;
    t.mark("found", []);
    t.focus();
  }
  function open(replacing) {
    const at = editor();
    if (t && t !== at.input) t.mark("found", []);
    t = at.input;
    at.box.append(bar);
    bar.hidden = false;
    $("[data-find-replace]", bar).hidden = !replacing || t.readOnly;
    const picked = t.value.slice(t.selectionStart, t.selectionEnd);
    if (picked && !picked.includes("\n")) query.value = picked;
    query.focus();
    query.select();
    search();
  }

  query.addEventListener("input", () => {
    search();
    const at = found.find(([from]) => from >= t.selectionStart) ?? found[0];
    if (at) {
      show(...at, true);
      draw();
    }
  });
  bar.addEventListener("submit", (e) => e.preventDefault());
  bar.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    if (e.key === "Escape") close();
    else if (e.key === "Enter" && e.target === query) step(e.shiftKey ? -1 : 1);
    else if (e.key === "Enter" && e.target === put) replaceOne();
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  for (const b of toggles) {
    b.addEventListener("click", () => {
      b.setAttribute("aria-pressed", String(b.getAttribute("aria-pressed") !== "true"));
      search();
    });
  }
  const acts = { next: () => step(1), previous: () => step(-1), one: replaceOne, all: replaceAll, close };
  for (const b of $$("[data-find-act]", bar)) b.addEventListener("click", acts[b.dataset.findAct]);

  // `edited(input)` follows a text that changed or was changed for another.
  const edited = (input) => input === t && search();
  const again = (by) => () => {
    if (bar.hidden) open(false);
    step(by);
  };
  return { find: () => open(false), replace: () => open(true), findNext: again(1), findPrevious: again(-1), edited };
}
