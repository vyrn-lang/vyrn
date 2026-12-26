// Find and replace in one editor. The bar is markup of the page, and moves to the editor that asks for it.
import { $, $$ } from "./dom.js";
import { markText } from "./play-intel.js";
import { applyEdit } from "./play-keys.js";

const MOST = 5000;

// The pattern of a search, or null for an empty one. Throws what is wrong with a regular expression.
export function patternOf({ query, matchCase, regex }) {
  if (!query) return null;
  return new RegExp(regex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gmu" + (matchCase ? "" : "i"));
}

// The [from, to) of every match, the first `MOST` of them. An empty match is none.
export function matchesIn(text, pattern) {
  const found = [];
  for (const m of text.matchAll(pattern)) {
    if (m[0]) found.push([m.index, m.index + m[0].length]);
    if (found.length === MOST) break;
  }
  return found;
}

// `text` with every match replaced. In a search by regular expression, `put` may name its groups, as `$1`.
export const replaced = (text, pattern, put, regex) => text.replace(pattern, regex ? put : () => put);

// `show(from, to)` brings a match into view, and `editor()` is the textarea with the focus and the box it stands in.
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
    markText(t, "found", found.map(([from, to], i) => [from, to, i === at ? "hit on" : "hit"]));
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
    const [from, to] = found[at];
    const next = replaced(t.value.slice(from, to), pattern, put.value, on("regex"));
    applyEdit(focused(), { from, to, put: next, select: [from + next.length, from + next.length] });
    search();
    step(1);
  }
  function replaceAll() {
    if (t.readOnly || !found.length) return;
    const next = replaced(t.value, pattern, put.value, on("regex"));
    applyEdit(focused(), { from: 0, to: t.value.length, put: next, select: [0, 0] });
    search();
  }
  // An edit of the browser's undo history goes to the element with the focus, which the bar then takes back.
  function focused() {
    const back = document.activeElement;
    t.focus();
    if (bar.contains(back)) queueMicrotask(() => back.focus());
    return t;
  }
  function close() {
    bar.hidden = true;
    markText(t, "found", []);
    t.focus();
  }
  function open(replacing) {
    const at = editor();
    if (t && t !== at.input) markText(t, "found", []);
    t = at.input;
    at.box.before(bar);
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
