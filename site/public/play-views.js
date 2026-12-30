// The views of the side bar beside the files: the search in every file, the outline, and source control.
import { $, $$ } from "./dom.js";
import { matchesIn, patternOf } from "./play-find.js";
import { lineCol } from "./play-edit.js";

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  if (tag === "button") e.type = "button";
  return e;
}

const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);
const dirOf = (path) => path.slice(0, Math.max(0, path.lastIndexOf("/")));

function act(ico, label, run) {
  const b = el("button", "sideact");
  b.dataset.ico = ico;
  b.title = label;
  b.setAttribute("aria-label", label);
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    run();
  });
  return b;
}

const AGES = [["year", 31536e6], ["month", 2592e6], ["week", 6048e5], ["day", 864e5], ["hour", 36e5], ["minute", 6e4]];
export function agoOf(time, now = Date.now()) {
  const [unit, ms] = AGES.find(([, size]) => now - time >= size) ?? [];
  return unit ? new Intl.RelativeTimeFormat("en", { numeric: "auto" }).format(-Math.floor((now - time) / ms), unit) : "just now";
}

// `places` are `{name, text, spans}`: spans [from, to) in the text of a file. Each line that holds one is a row.
function drawPlaces(box, places, { go, icon }) {
  box.textContent = "";
  for (const { name, text, spans } of places) {
    const group = el("details", "found");
    group.open = true;
    const head = el("summary");
    const named = el("span", "", nameOf(name));
    icon(named, name);
    head.append(named, el("span", "dir", dirOf(name)), el("span", "count", spans.length));
    group.append(head);
    for (const [from, to] of spans) {
      const start = text.lastIndexOf("\n", from - 1) + 1;
      const end = (text.indexOf("\n", from) + 1 || text.length + 1) - 1;
      const lead = text.slice(start, from).trimStart();
      const row = el("button", "place");
      row.append(lead.length > 40 ? "\u2026" + lead.slice(-30) : lead, el("mark", "", text.slice(from, Math.min(to, end))), text.slice(Math.min(to, end), end).slice(0, 120));
      const { line } = lineCol(text, from);
      row.title = `${name}:${line}`;
      row.addEventListener("click", () => go(name, from, to));
      group.append(row);
    }
    box.append(group);
  }
}

// The search in every file. `ide.files()` is the project's Map, and `ide.go(name, from, to)` shows a place, and
// `ide.icon(el, name)` puts a file's icon in.
export function bindSearch(view, ide) {
  const field = $("[data-search-query]", view);
  const said = $("[data-search-said]", view);
  const box = $("[data-search-found]", view);
  const toggles = $$("[data-search-toggle]", view);
  const on = (name) => toggles.some((b) => b.dataset.searchToggle === name && b.getAttribute("aria-pressed") === "true");

  function show(places, none) {
    const n = places.reduce((sum, p) => sum + p.spans.length, 0);
    said.textContent = (n ? `${n} ${n === 1 ? "result" : "results"} in ${places.length} ${places.length === 1 ? "file" : "files"}` : none) + (n || none ? ide.leftOut() && "." + ide.leftOut() : "");
    drawPlaces(box, places, ide);
  }
  function search() {
    let pattern;
    try {
      pattern = patternOf({ query: field.value, matchCase: on("case"), regex: on("regex") });
      field.removeAttribute("aria-invalid");
    } catch (err) {
      field.setAttribute("aria-invalid", "true");
      said.textContent = "Not a pattern";
      return;
    }
    if (!pattern) return show([], "");
    show([...ide.files()].map(([name, text]) => ({ name, text, spans: matchesIn(text, pattern) })).filter((p) => p.spans.length), "No results");
  }
  field.addEventListener("input", search);
  for (const b of toggles) {
    b.addEventListener("click", () => {
      b.setAttribute("aria-pressed", String(b.getAttribute("aria-pressed") !== "true"));
      search();
    });
  }
  return {
    focus(query) {
      if (query) field.value = query;
      field.focus();
      field.select();
      search();
    },
    // Lists places another question found.
    list(places) {
      field.value = "";
      show(places, "No references");
    },
  };
}

// The declarations of the open file, `[name, kind, line, col]`.
export function drawOutline(box, symbols, go) {
  box.textContent = "";
  for (const [name, kind, line, col] of symbols) {
    const row = el("button", "sym");
    const icon = el("span", "ik");
    icon.dataset.kind = kind;
    row.append(icon, name);
    row.addEventListener("click", () => go(line, col));
    box.append(row);
  }
  if (!symbols.length) box.append(el("p", "cap", "No declarations in this file."));
}

const LETTERS = { added: "A", modified: "M", deleted: "D" };

// Source control. `ide` has `changes()` and `commits()`, newest last, and what a row or a button does.
export function bindGit(view, ide) {
  const form = $("[data-git-form]", view);
  const message = $("[data-git-message]", view);
  const list = $("[data-git-changes]", view);
  const past = $("[data-git-history]", view);
  const send = $("[data-git-commit]", view);
  const count = $("[data-git-count]", view);
  const submit = () => {
    if (!ide.changes().length) return;
    ide.commit(message.value.trim());
    message.value = "";
    draw();
  };
  form.addEventListener("submit", (e) => (e.preventDefault(), submit()));
  message.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || !(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    e.stopPropagation();
    submit();
  });

  function draw() {
    const changes = ide.changes();
    count.textContent = changes.length;
    send.disabled = !changes.length;
    const active = ide.shown();
    list.textContent = "";
    for (const { name, change } of changes) {
      const row = el("div", "change " + change + (active === name ? " on" : ""));
      const open = el("button", "cname", nameOf(name));
      open.title = `${name}, ${change}`;
      ide.icon(open, name);
      open.append(el("span", "dir", dirOf(name)));
      open.addEventListener("click", () => ide.diff(name));
      row.append(open);
      if (change !== "deleted") row.append(act("file", `Open ${name}`, () => ide.open(name)));
      row.append(act("undo", `Discard the changes of ${name}`, () => ide.discard(name)), el("span", "letter", LETTERS[change]));
      list.append(row);
    }
    if (!changes.length) list.append(el("p", "cap", "Nothing has changed since the last commit."));
    past.textContent = "";
    for (const c of [...ide.commits()].reverse()) {
      const row = el("button", "commit" + (active === c.id ? " on" : ""));
      row.append(el("span", "msg", c.message), el("span", "when", `${agoOf(c.time)} \u00b7 ${c.id}`));
      row.title = `${c.message}\n${new Date(c.time).toLocaleString("en")}`;
      row.addEventListener("click", () => ide.show(c));
      row.addEventListener("contextmenu", (e) => ide.menu(e, c));
      past.append(row);
    }
    if (!ide.commits().length) past.append(el("p", "cap", "No commits yet."));
  }
  return { draw, focus: () => message.focus() };
}
