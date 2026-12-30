// The suggestions of an editor: what play.wasm completes the caret to, what the other modules export, and the
// snippets, filtered while the reader types, with the documentation of the picked one beside the list.
import { lineCol, editsOf } from "./play-edit.js";
import { WORD } from "./play-text.js";

const MOST = 80;
// A name no module of the file has is offered once this much of it is typed.
const MIN_IMPORT = 2;

export function prefixAt(text, at) {
  let start = at;
  while (start > 0 && WORD.test(text[start - 1])) start--;
  return { start, prefix: text.slice(start, at) };
}

// How well `label` answers `query`, and the characters of it that do: `{score, at}`, or null. Better is a prefix, then
// a run that starts a word of the name, then any run, then letters in order whose first starts a word.
export function matchOf(label, query) {
  if (!query) return { score: 0, at: [] };
  const [low, q] = [label.toLowerCase(), query.toLowerCase()];
  const starts = (i) => i === 0 || label[i - 1] === "_" || label[i - 1] === " " || (label[i] !== low[i] && label[i - 1] === low[i - 1]);
  const run = (i) => Array.from(q, (_, k) => i + k);
  if (low.startsWith(q)) return { score: 400 + (label.startsWith(query) ? 50 : 0) - Math.min(label.length - q.length, 40), at: run(0) };
  let first = -1;
  for (let i = low.indexOf(q); i >= 0; i = low.indexOf(q, i + 1)) {
    if (starts(i)) return { score: 300 - Math.min(i, 40), at: run(i) };
    if (first < 0) first = i;
  }
  if (first >= 0 && q.length > 1) return { score: 200 - Math.min(first, 40), at: run(first) };
  const at = [];
  let i = 0;
  for (const c of q) {
    // The next place that starts a word of the name, otherwise the next one after a run.
    let to = -1;
    if (low[i] === c && at.length) to = i;
    for (let k = i; to < 0 && k < low.length; k++) if (low[k] === c && starts(k)) to = k;
    if (to < 0) to = at.length ? low.indexOf(c, i) : -1;
    if (to < 0) return null;
    at.push(to);
    i = to + 1;
  }
  return { score: 100 - Math.min(at.at(-1) - at.length, 60), at };
}

// The items that answer `query`, best first, one for each label and module. Those of equal worth keep their order.
export function ranked(items, query) {
  const seen = new Set();
  const out = [];
  for (const item of items) {
    const key = `${item.label} ${item.module ?? ""}`;
    if (seen.has(key)) continue;
    const m = item.module && query.length < MIN_IMPORT ? null : matchOf(item.label, query);
    if (!m) continue;
    seen.add(key);
    out.push({ item, at: m.at, score: m.score - (item.module ? 120 : 0) });
  }
  return out.sort((a, b) => b.score - a.score).slice(0, MOST);
}

// The text a snippet's body puts in and its places in order, `$0` last. Each place is a list of [from, to), one for
// each time the body names it.
export function snippetOf(body, margin = "") {
  const text = body.join("\n" + margin);
  const stops = new Map();
  let out = "";
  const words = new Map();
  const read = (src) => {
    let i = 0;
    while (i < src.length) {
      const m = /^\$(?:(\d+)|\{(\d+)(?::((?:[^{}$]|\$\d+)*))?\})/.exec(src.slice(i));
      if (!m) {
        out += src[i++];
        continue;
      }
      const n = Number(m[1] ?? m[2]);
      const from = out.length;
      if (m[3] !== undefined) read(m[3]);
      else out += words.get(n) ?? "";
      words.set(n, words.get(n) ?? out.slice(from));
      stops.set(n, [...(stops.get(n) ?? []), [from, out.length]]);
      i += m[0].length;
    }
  };
  read(text);
  const order = [...stops.keys()].sort((a, b) => (a || Infinity) - (b || Infinity));
  if (!stops.has(0)) stops.set(0, [[out.length, out.length]]), order.push(0);
  return { text: out, stops: order.map((n) => stops.get(n)) };
}

// The declaration and the prose of an item. A built-in's detail holds both.
export function told(item) {
  const [head, ...rest] = item.detail.split(" \u2014 ");
  return { sig: head, doc: [rest.join(" \u2014 "), item.doc].filter(Boolean).join("\n\n") };
}

// What follows the name in its declaration: the parameters and the type.
function shapeOf(item) {
  const [line] = told(item).sig.split("\n");
  const at = item.body ? -1 : line.indexOf(item.label);
  return at < 0 ? "" : line.slice(at + item.label.length);
}

export function floating(cls) {
  const el = document.createElement("div");
  el.className = "intel " + cls;
  el.hidden = true;
  document.body.append(el);
  return el;
}

// Puts `el` under the point, or over it when `above` or when the window ends before it would.
export function place(el, { x, y, lh }, above) {
  el.hidden = false;
  const r = el.getBoundingClientRect();
  el.style.left = Math.max(4, Math.min(x, innerWidth - r.width - 4)) + "px";
  const below = y + lh + 2;
  const over = above ? y - r.height - 2 >= 4 : below + r.height > innerHeight && y > r.height;
  el.style.top = (over ? y - r.height - 2 : below) + "px";
}

const span = (cls, text) => Object.assign(document.createElement("span"), { className: cls, textContent: text });

// `ctx` answers for the tab: `play()` the compiler or null, `project()`, `code(sig)` and `prose(doc)` as markup, `quoted(at)`
// whether a place is in a string or a comment, `report(err)`, and `called()` after a function was put in.
export function bindSuggest(ed, ctx) {
  const menu = floating("picks");
  const docs = floating("picksdoc");
  menu.setAttribute("role", "listbox");
  menu.id = `picks-${Math.random().toString(36).slice(2)}`;
  let all = [];
  let shown = [];
  let sel = 0;
  let start = -1;
  // The question the list waits on. A later one, or closing the list, makes an earlier answer stale.
  let asking = 0;
  let pending = false;
  // Where the reader closed the list, until another word.
  let left = -1;
  let ours = false;

  function close() {
    asking++;
    pending = false;
    menu.hidden = docs.hidden = true;
    shown = [];
    ed.removeAttribute("data-picks");
  }

  function draw() {
    menu.textContent = "";
    shown.forEach(({ item, at }, i) => {
      const row = document.createElement("div");
      row.className = "it" + (i === sel ? " on" : "");
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(i === sel));
      const icon = span("ik", "");
      icon.dataset.kind = item.kind;
      const label = span("il", "");
      const hit = new Set(at);
      let text = "";
      let on = false;
      const flush = () => text && label.append(on ? Object.assign(document.createElement("b"), { textContent: text }) : text);
      [...item.label].forEach((c, k) => {
        if (hit.has(k) !== on) {
          flush();
          text = "";
          on = !on;
        }
        text += c;
      });
      flush();
      row.append(icon, label, span("sg", shapeOf(item)), span("id", item.module ?? (item.body || item.kind === "keyword" || item.kind === "module" ? item.kind : "")));
      row.addEventListener("pointerdown", (e) => e.preventDefault());
      row.addEventListener("click", () => {
        sel = i;
        accept();
      });
      row.addEventListener("pointermove", () => sel !== i && pick(i));
      menu.append(row);
    });
    pick(sel);
  }

  let asked = 0;
  async function pick(i) {
    menu.children[sel]?.classList.remove("on");
    menu.children[sel]?.setAttribute("aria-selected", "false");
    sel = i;
    const row = menu.children[i];
    row.classList.add("on");
    row.setAttribute("aria-selected", "true");
    row.scrollIntoView({ block: "nearest" });
    const { item } = shown[i];
    const mine = ++asked;
    const { sig, doc } = told(item);
    const head = item.kind === "keyword" || item.kind === "module" ? "" : await ctx.code(item.body ? snippetOf(item.body).text : sig);
    if (mine !== asked || menu.hidden) return;
    docs.innerHTML = (head && `<pre class="sig">${head}</pre>`) + (doc ? `<div class="doc">${ctx.prose(doc)}</div>` : "");
    if (item.module) docs.append(span("from", `Adds the import from "${item.module}"`));
    docs.hidden = !docs.childNodes.length;
    if (docs.hidden) return;
    const r = menu.getBoundingClientRect();
    const d = docs.getBoundingClientRect();
    const right = r.right + 2 + d.width <= innerWidth - 4;
    const leftward = !right && r.left - 2 - d.width >= 4;
    docs.hidden = !right && !leftward;
    docs.style.left = (right ? r.right + 2 : r.left - 2 - d.width) + "px";
    docs.style.top = Math.max(4, Math.min(r.top, innerHeight - d.height - 4)) + "px";
  }

  function filter() {
    const { prefix } = prefixAt(ed.value, ed.selectionStart);
    shown = ranked(all, prefix);
    sel = 0;
    // One that is typed out in full has nothing left to offer, unless it brings an import.
    const whole = shown.length === 1 && shown[0].item.label === prefix && !shown[0].item.module && !shown[0].item.body;
    if (!shown.length || whole) return close();
    menu.hidden = false;
    ed.dataset.picks = "";
    draw();
    const at = ed.pointAt(start);
    place(menu, { ...at, x: at.x - 30 });
    pick(sel);
  }

  async function open() {
    const play = ctx.play();
    if (!play || ed.readOnly) return;
    const mine = ++asking;
    const { value: text, selectionStart: at } = ed;
    pending = true;
    start = prefixAt(text, at).start;
    const { line, col } = lineCol(text, at);
    const [head, tail] = [text.slice(text.lastIndexOf("\n", at - 1) + 1, at), text.slice(at).split("\n")[0]];
    const member = text[start - 1] === ".";
    // The names in the braces of an import are the module's.
    const from = /^\s*import\b/.test(head) && /^[^"]*\bfrom\s+"([^"]+)"/.exec(tail)?.[1];
    try {
      const others = member || ctx.quoted(at) ? [] : await ctx.others(play);
      const items = from ? others.filter((i) => i.module === from).map((i) => ({ ...i, module: undefined })) : (await play.complete(text, ctx.project(), line, col)).items;
      if (mine !== asking) return;
      const has = new Set(items.map((i) => i.label));
      all = from ? items : [...items, ...others.filter((i) => !has.has(i.label))];
      // After a dot, the fields come first.
      if (member) all.sort((a, b) => (b.kind === "field") - (a.kind === "field") || a.label.localeCompare(b.label));
      if (from || /^\s*import\b/.test(head)) all = all.map((i) => ({ ...i, module: undefined, plain: true }));
    } catch (err) {
      ctx.report(err);
      all = [];
    }
    if (mine !== asking) return;
    pending = false;
    filter();
  }

  async function accept() {
    const { item } = shown[sel];
    const from = start;
    close();
    left = -1;
    const text = ed.value;
    const to = ed.selectionStart;
    if (item.body) {
      const margin = text.slice(text.lastIndexOf("\n", from - 1) + 1).match(/^ */)[0];
      const { text: put, stops } = snippetOf(item.body, margin);
      ours = true;
      ed.insertSnippet(from, to, put, stops);
      ours = false;
      return;
    }
    let more = [];
    if (item.module) {
      const e = await ctx.play().importEdit(text, item.label, item.module);
      if (ed.value !== text) return;
      if (e.text) more = editsOf(text, [[e.line, e.col, e.col, e.text]]);
    }
    const { sig } = told(item);
    const call = !item.plain && (item.kind === "function" || item.kind === "method") && !/^\s*[(]/.test(text.slice(to));
    const takes = call && !/^[^(]*\((\s*(read|modify|consume)?\s*self(:[^,)]*)?)?\s*\)/.test(sig);
    const put = item.label + (call ? "()" : "");
    ours = true;
    const caret = item.label.length + (call ? 1 : 0);
    ed.insertSnippet(from, to, put, takes ? [[[caret, caret]], [[put.length, put.length]]] : [[[put.length, put.length]]], more);
    ours = false;
    if (takes) ctx.called();
  }

  ed.addEventListener("input", (e) => {
    if (ours) return;
    const at = ed.selectionStart;
    const ch = ed.value[at - 1] ?? "";
    const { prefix, start: from } = prefixAt(ed.value, at);
    const typed = e.inputType === "insertText" && ed.selections.length === 1;
    const deleted = e.inputType.startsWith("delete");
    if (from !== left) left = -1;
    if ((!menu.hidden || pending) && from === start && ((typed && WORD.test(ch)) || (deleted && prefix))) return pending ? undefined : filter();
    close();
    if (!typed || left === from) return;
    const module = /\bfrom\s+"[^"\s]*$/.test(ed.value.slice(ed.value.lastIndexOf("\n", at - 1) + 1, at));
    if (module ? /[\w/".]/.test(ch) : !ctx.quoted(at) && (ch === "." || (WORD.test(ch) && !/^\d/.test(prefix)))) open();
  });

  ed.addEventListener(
    "keydown",
    (e) => {
      if (menu.hidden || e.isComposing) return;
      const page = Math.max(1, Math.floor(menu.clientHeight / menu.children[0].offsetHeight) - 1);
      const step = { ArrowDown: 1, ArrowUp: -1, PageDown: page, PageUp: -page }[e.key];
      const plain = !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey;
      if (e.key === "Escape") {
        left = start;
        close();
      } else if (step && plain) {
        const to = sel + step;
        pick(Math.abs(step) === 1 ? (to + shown.length) % shown.length : Math.max(0, Math.min(to, shown.length - 1)));
      } else if ((e.key === "Enter" || e.key === "Tab") && plain) {
        accept();
      } else {
        return;
      }
      e.preventDefault();
      e.stopImmediatePropagation();
    },
    true,
  );
  ed.addEventListener("select", () => !menu.hidden && prefixAt(ed.value, ed.selectionStart).start !== start && close());
  ed.addEventListener("blur", close);
  ed.addEventListener("scroll", close);

  return { open: () => ((left = -1), open()), close, get shown() { return !menu.hidden; } };
}
