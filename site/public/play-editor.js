// The code editor of the site: `<code-editor>`, a list of lines the browser lays out, over the text and the edits of
// play-text.js. It has the members of a textarea that a reader of one uses (`value`, `selectionStart`,
// `setSelectionRange`, `readOnly`, the `input` event), several carets, and labels inside a line that are no text.
//
// The page never edits the lines: each edit changes the text, and the lines that differ are drawn again. The one
// exception is an input method, which writes into its line until it is done.
import { carry, lineHtml, overlay } from "./play-paint.js";
import { EDITS, typed } from "./play-keys.js";
import { after, apply, before, editEach, highOf, History, lineAt, lowOf, merged, MOVES, moved, shifted, withAll, withLine, withNext, wordAt } from "./play-text.js";

const MAC = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "");
const KEYS = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down", Home: "home", End: "end", PageUp: "pageUp", PageDown: "pageDown" };
const WORDS = { left: "wordLeft", right: "wordRight", home: "top", end: "bottom" };
const EDGES = { left: "home", right: "end", up: "top", down: "bottom" };
const NONE = { spans: [], names: [], hints: [], lenses: [] };

const fresh = (text) => ({ text, selections: [{ anchor: 0, head: 0 }], history: new History(), found: NONE, top: 0, left: 0 });

// How many lines are drawn on each side of those in sight. A shorter text is drawn whole.
const BESIDE = 100;

const div = (cls) => Object.assign(document.createElement("div"), { className: cls });

// What an edit does to the text: each is a function from `{text, from, to, language}` to an edit, or null.
const insertion = (put) => ({ from, to }) => ({ from, to, put, select: [from + put.length, from + put.length] });
const removal = (find) => (at) => {
  if (at.from !== at.to) return insertion("")(at);
  const [from, to] = find(at.text, at.from);
  return from === to ? null : { from, to, put: "", select: [from, from] };
};
const REMOVE = {
  // In the indentation a step back is one level.
  deleteContentBackward: (at) =>
    EDITS.unpair(at) ??
    removal((text, i) => {
      const [start] = lineAt(text, i);
      const lead = text.slice(start, i);
      return lead && !lead.trim() && !lead.includes("\t") ? [i - (((lead.length - 1) % 4) + 1), i] : [before(text, i), i];
    })(at),
  deleteContentForward: removal((text, i) => [i, after(text, i)]),
  deleteWordBackward: removal((text, i) => [MOVES.wordLeft(text, { head: i }).at, i]),
  deleteWordForward: removal((text, i) => [i, MOVES.wordRight(text, { head: i }).at]),
  deleteSoftLineBackward: removal((text, i) => [lineAt(text, i)[0], i]),
  deleteSoftLineForward: removal((text, i) => [i, MOVES.end(text, { head: i }).at]),
};
REMOVE.deleteHardLineBackward = REMOVE.deleteSoftLineBackward;
REMOVE.deleteHardLineForward = REMOVE.deleteSoftLineForward;

const within = (spans, at) => spans.some(([start, len, cls]) => (cls === "s" && at > start && at < start + len) || (cls === "c" && at > start && at <= start + len));

class CodeEditor extends (globalThis.HTMLElement ?? Object) {
  #doc = fresh("");
  #starts = [0];
  // The markup of the lines that are drawn, of which the first is line `#first`.
  #drawn = [];
  #first = 0;
  #lineMarks = {};
  #marks = {};
  #language = () => null;
  #without = new Set();
  #gutter = div("ed-gutter");
  #view = div("ed-lines");
  #under = div("ed-marks");
  #over = div("ed-lenses");
  // The 0-based lines that have a row above them for their lenses, in order, and what those rows hold.
  #tall = [];
  #overKey = "";
  #composing = false;
  #touch = false;
  #shown = [];
  // Whether the next Tab leaves the editor.
  #leaving = false;
  #queued = false;
  #stops = null;

  connectedCallback() {
    if (this.#view.isConnected) return;
    const [view, gutter] = [this.#view, this.#gutter];
    gutter.ariaHidden = this.#under.ariaHidden = "true";
    for (const [name, value] of Object.entries({ contenteditable: "true", role: "textbox", "aria-multiline": "true", spellcheck: "false", autocapitalize: "off", autocorrect: "off", translate: "no" })) view.setAttribute(name, value);
    view.setAttribute("aria-label", this.getAttribute("aria-label") ?? "");
    view.setAttribute("aria-description", "Tab indents. Press Escape, then Tab, to leave the editor.");
    const body = div("ed-body");
    body.append(this.#under, view, this.#over);
    this.#over.addEventListener("click", (e) => {
      const lens = this.#doc.found.lenses[e.target.closest("button")?.dataset.lens];
      if (lens) this.dispatchEvent(new CustomEvent("lens", { detail: lens }));
    });
    this.append(gutter, body);
    view.addEventListener("beforeinput", (e) => this.#beforeInput(e));
    view.addEventListener("input", () => this.#takeBack());
    view.addEventListener("compositionstart", () => {
      this.reveal();
      this.#composing = true;
      this.#doc.selections = this.#doc.selections.slice(-1);
    });
    view.addEventListener("compositionend", () => {
      this.#takeBack();
      this.#composing = false;
      this.#draw();
    });
    // The focus is in the lines, and whoever reads the editor asks the editor.
    for (const name of ["focus", "blur"]) {
      view.addEventListener(name, () => {
        this.#leaving = false;
        // A finger puts the caret where it is, and a key where it was.
        if (name === "focus" && !this.#touch) this.#showSelection();
        this.dispatchEvent(new FocusEvent(name));
        this.redraw();
      });
    }
    for (const name of ["copy", "cut", "paste"]) view.addEventListener(name, (e) => this.#clip(e));
    view.addEventListener("drop", (e) => e.preventDefault());
    document.addEventListener("selectionchange", () => this.isConnected && this.#readSelection());
    this.addEventListener("pointerdown", (e) => (this.#touch = e.pointerType !== "mouse"));
    this.addEventListener("mousedown", (e) => this.#press(e));
    this.addEventListener("keydown", (e) => this.#key(e));
    this.addEventListener("scroll", () => this.redraw(), { passive: true });
    new ResizeObserver(() => this.redraw()).observe(this);
    this.#draw();
  }

  // ----- What a textarea has.

  get value() {
    return this.#doc.text;
  }
  // Another text, with no past.
  set value(text) {
    this.state = fresh(text.replace(/\r\n?/g, "\n"));
  }
  get selectionStart() {
    return lowOf(this.#main);
  }
  get selectionEnd() {
    return highOf(this.#main);
  }
  setSelectionRange(from, to) {
    this.select([{ anchor: this.#clamp(from), head: this.#clamp(to) }]);
  }
  get readOnly() {
    return this.hasAttribute("readonly");
  }
  set readOnly(on) {
    this.toggleAttribute("readonly", on);
    this.#view.setAttribute("aria-readonly", String(on));
  }
  focus() {
    this.#view.focus({ preventScroll: true });
    this.#showSelection();
  }
  get focused() {
    return document.activeElement === this.#view;
  }

  // ----- The text and its selections.

  // Everything about the text that is open: what it says, where the carets are, its past, and where it is scrolled to.
  get state() {
    return Object.assign(this.#doc, { top: this.scrollTop, left: this.scrollLeft });
  }
  set state(doc) {
    this.#doc = doc;
    this.#marks = {};
    this.#stops = null;
    this.toggleAttribute("data-plain", doc.text !== "" && !doc.found.spans.length);
    this.#measure();
    this.#draw();
    this.scrollTo(doc.left, doc.top);
  }

  // The main selection is the last.
  get selections() {
    return this.#doc.selections;
  }
  get #main() {
    return this.#doc.selections.at(-1);
  }
  #clamp(at) {
    return Math.max(0, Math.min(at, this.#doc.text.length));
  }

  // `quiet` keeps the scroll where it is.
  select(selections, quiet) {
    this.#doc.selections = selections;
    if (this.#stops && !this.#stops[0].some(([from, to]) => this.#main.head >= from && this.#main.head <= to)) this.#stops = null;
    this.#showSelection();
    this.redraw();
    if (!quiet) this.reveal();
    this.dispatchEvent(new Event("select"));
  }

  set language(ask) {
    this.#language = ask;
  }

  // Applies `edits` as one step of the past. `input` events say what was typed, as a textarea's do.
  edit(edits, selections, { kind = "edit", inputType = "", data = null } = {}) {
    if (this.readOnly) return;
    const doc = this.#doc;
    const before = doc.selections;
    const next = selections ?? before.map((s) => ({ anchor: shifted(s.anchor, edits), head: shifted(s.head, edits) }));
    if (edits.length) {
      doc.history.add({ text: doc.text, edits, before, after: next, kind, now: Date.now() });
      this.#change(edits);
    }
    this.#settle(next, inputType, data);
  }

  #change(edits) {
    const doc = this.#doc;
    const text = apply(doc.text, edits);
    const spans = (list) => carry(doc.text, text, list);
    const hints = doc.found.hints
      .filter(({ at }) => !edits.some((e) => e.from < at && at < e.to))
      .map((h) => ({ ...h, at: shifted(h.at, edits.filter((e) => e.from < h.at || e.to > e.from)) }));
    const lenses = doc.found.lenses.map((l) => ({ ...l, at: shifted(l.at, edits), to: shifted(l.to, edits) }));
    doc.found = { spans: spans(doc.found.spans), names: spans(doc.found.names), hints, lenses };
    doc.text = text;
    // What is typed at the start of the place being filled is in it, and any other place moves on.
    if (this.#stops) this.#stops = this.#stops.map((stop, i) => stop.map(([from, to]) => [shifted(from, i ? edits : edits.filter((e) => e.from < from)), shifted(to, edits)]));
    for (const [layer, marks] of Object.entries(this.#marks)) this.#marks[layer] = marks.map(([from, to, cls]) => [shifted(from, edits), shifted(to, edits), cls]);
    this.#measure();
  }

  #settle(selections, inputType, data) {
    this.#doc.selections = selections;
    this.#draw();
    this.reveal();
    this.dispatchEvent(new InputEvent("input", { bubbles: true, inputType, data }));
  }

  // Runs `f` at each selection, as `editEach` does, as one step.
  each(f, how) {
    const done = editEach(this.#doc.text, this.#doc.selections, this.#language(), f);
    if (done) this.edit(done.edits, done.selections, how);
    return done !== null;
  }

  undo() {
    this.#travel("back", "historyUndo");
  }
  redo() {
    this.#travel("forth", "historyRedo");
  }
  #travel(way, inputType) {
    const step = this.readOnly ? null : this.#doc.history[way]();
    if (!step) return;
    for (const edits of step.edits) this.#change(edits);
    this.#settle(step.selections, inputType, null);
  }

  // Inserts `text` in place of [from, to), with the places `stops`, lists of [from, to) in `text`, that Tab goes through.
  insertSnippet(from, to, text, stops, more = []) {
    const edits = [...more, { from, to, put: text }].sort((a, b) => a.from - b.from);
    const base = shifted(to, edits) - text.length;
    const placed = stops.map((stop) => stop.map(([a, b]) => [base + a, base + b]));
    const [first] = placed;
    this.edit(edits, first ? first.map(([anchor, head]) => ({ anchor, head })) : [{ anchor: base + text.length, head: base + text.length }]);
    this.#stops = placed.length > 1 ? placed : null;
  }
  // Goes to the next place of the snippet. False when there is none.
  nextStop() {
    if (!this.#stops) return false;
    const [, next, ...rest] = this.#stops;
    this.#stops = rest.length ? [next, ...rest] : null;
    this.select(next.map(([anchor, head]) => ({ anchor, head })));
    return true;
  }

  addNext() {
    this.select(withNext(this.#doc.text, this.#doc.selections));
  }
  addAll() {
    this.select(withAll(this.#doc.text, this.#doc.selections), true);
  }
  addAbove() {
    this.select(withLine(this.#doc.text, this.#doc.selections, "up"));
  }
  addBelow() {
    this.select(withLine(this.#doc.text, this.#doc.selections, "down"));
  }
  selectLine() {
    this.select(merged(this.#doc.selections.map((s) => ({ anchor: lineAt(this.#doc.text, lowOf(s))[0], head: lineAt(this.#doc.text, highOf(s))[1] }))));
  }

  // ----- What the compiler says of the text.

  // Shows `found`, some of `spans`, `names`, `hints` and `lenses`, unless the text is another by now. A hint is
  // `{at, label, cls}`. A lens is `{at, title, why, ...}`, a button above the line of `at`
  // whose press is a `lens` event and whose tooltip is `why`.
  show(text, found) {
    if (text !== this.#doc.text) return;
    this.#doc.found = { ...this.#doc.found, ...found };
    this.removeAttribute("data-plain");
    this.#keepTop(() => this.#measure());
    this.#draw();
  }
  // Runs `change`, which may give lines a row more or less, with the line at the top staying there.
  #keepTop(change) {
    const height = this.scrollTop > 0 ? this.lineHeight : 0;
    const line = height && this.#lineAtRow(Math.floor(this.scrollTop / height));
    const was = height && this.#rowOf(line);
    change();
    if (height) this.scrollTop += (this.#rowOf(line) - was) * height;
  }
  get hints() {
    return this.#doc.found.hints;
  }
  // The kinds of hint, the first class of each, that are not drawn.
  set without(kinds) {
    this.#without = kinds;
    this.#keepTop(() => this.#measure());
    this.#draw();
  }
  get spans() {
    return this.#doc.found.spans;
  }

  // Draws the spans [from, to, class] of `layer` under the text, in the place of those it had.
  mark(layer, spans) {
    if (!spans.length && !this.#marks[layer]?.length) return;
    this.#marks[layer] = spans;
    this.redraw();
  }

  // The classes of each line's number, by the 0-based line.
  gutterMarks(name, lines) {
    this.#lineMarks[name] = lines;
    this.redraw();
  }

  // ----- Drawing.

  #measure() {
    const starts = [0];
    const { text } = this.#doc;
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) starts.push(i + 1);
    this.#starts = starts;
    let longest = 0;
    for (let i = 1; i < starts.length; i++) longest = Math.max(longest, starts[i] - starts[i - 1]);
    this.#tall = this.#without.has("lens") ? [] : [...new Set(this.#doc.found.lenses.map((l) => this.lineOf(l.at)))].sort((a, b) => a - b);
    this.style.setProperty("--ed-rows", starts.length + this.#tall.length);
    this.style.setProperty("--ed-long", longest);
  }

  // What the lenses say of the name that stands at `at`.
  lensOf(at) {
    return this.#doc.found.lenses.find((l) => l.why && l.to === at)?.why;
  }

  // The row of the text of the 0-based `line`: a line with lenses has them in the row above.
  #rowOf(line) {
    let n = 0;
    while (n < this.#tall.length && this.#tall[n] <= line) n++;
    return line + n;
  }
  // The line that has the row, its lenses' row included.
  #lineAtRow(row) {
    let n = 0;
    while (n < this.#tall.length && this.#tall[n] + n <= row) n++;
    // The row of the last of those lenses is above its own line.
    return n && this.#tall[n - 1] + n - 1 === row ? this.#tall[n - 1] : row - n;
  }

  // The 0-based line that holds `at`.
  lineOf(at) {
    let [low, high] = [0, this.#starts.length - 1];
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (this.#starts[mid] <= at) low = mid;
      else high = mid - 1;
    }
    return low;
  }

  // The lines to draw, as [first, end): those drawn now while they still hold the ones in sight and some more.
  #window() {
    const count = this.#starts.length;
    const height = this.lineHeight;
    const top = this.#lineAtRow(Math.floor(this.scrollTop / height));
    const bottom = top + Math.ceil(this.clientHeight / height);
    const [first, end] = [this.#first, this.#first + this.#drawn.length];
    const near = BESIDE / 4;
    if (end <= count && end > first && first <= Math.max(0, top - near) && end >= Math.min(count, bottom + near)) return [first, end - first < 2 * BESIDE ? Math.min(count, first + 2 * BESIDE) : end];
    return [Math.max(0, Math.min(top, count) - BESIDE), Math.min(count, bottom + BESIDE)];
  }

  // Draws again each line whose markup differs. A browser lays out the whole of a text it is given again.
  #draw() {
    if (this.#composing || !this.#view.isConnected) return;
    const { text, found } = this.#doc;
    const [first, end] = this.#window();
    const [from, to] = [this.#starts[first], end < this.#starts.length ? this.#starts[end] - 1 : text.length];
    const inside = (spans) => spans.flatMap(([at, len, cls]) => (at + len <= from || at >= to ? [] : [[Math.max(at, from) - from, Math.min(at + len, to) - Math.max(at, from), cls]]));
    const hints = found.hints.filter((h) => h.at >= from && h.at <= to && !this.#without.has(h.cls.split(" ")[0])).map((h) => ({ ...h, at: h.at - from }));
    const lines = lineHtml(text.slice(from, to), overlay(inside(found.spans), inside(found.names)), hints).map((l, i) => `<div${this.#tall.includes(first + i) ? ' class="tall"' : ""}>${l || "<br>"}</div>`);
    const [view, old] = [this.#view, this.#drawn];
    // A window that moved keeps the lines it shares with the one before.
    for (let n = Math.min(old.length, first - this.#first); n > 0; n--) old.shift(), view.firstChild.remove();
    const most = Math.min(old.length, lines.length);
    let head = 0;
    while (head < most && old[head] === lines[head]) head++;
    let tail = 0;
    while (tail < most - head && old.at(-1 - tail) === lines.at(-1 - tail)) tail++;
    for (let n = old.length - head - tail; n > 0; n--) view.children[head].remove();
    const next = document.createElement("template");
    next.innerHTML = lines.slice(head, lines.length - tail).join("");
    view.insertBefore(next.content, view.children[head] ?? null);
    this.#drawn = lines;
    this.#first = first;
    this.style.setProperty("--ed-first", first ? this.#rowOf(first - 1) + 1 : 0);
    this.#drawLenses(first, first + lines.length);
    const gutter = this.#gutter;
    while (gutter.childElementCount > lines.length) gutter.lastElementChild.remove();
    while (gutter.childElementCount < lines.length) gutter.append(document.createElement("span"));
    [...gutter.children].forEach((el, i) => {
      const number = String(first + i + 1);
      if (el.textContent !== number) el.textContent = number;
      el.classList.toggle("tall", this.#tall.includes(first + i));
    });
    this.#showSelection();
    this.redraw();
  }

  // Draws the lenses of the lines [first, end) again if they differ, since a press is over once its button is another.
  #drawLenses(first, end) {
    const rows = this.#tall.filter((line) => line >= first && line < end).map((line) => {
      const [start, stop] = lineAt(this.#doc.text, this.#starts[line]);
      const own = this.#doc.found.lenses.flatMap((l, i) => (this.lineOf(l.at) === line ? [[i, l.title, l.why]] : []));
      return [this.#rowOf(line) - 1, this.#doc.text.slice(start, stop).search(/\S|$/), own];
    });
    const key = JSON.stringify(rows);
    if (key === this.#overKey) return;
    this.#overKey = key;
    this.#over.replaceChildren(
      ...rows.map(([row, lead, own]) => {
        const el = document.createElement("div");
        el.style.cssText = `top:${row}lh;left:${lead}ch`;
        // A command does each of these too, so none is a stop of Tab between the editor and what follows it.
        for (const [, text, why] of own) el.append(Object.assign(document.createElement("button"), { type: "button", tabIndex: -1, textContent: text, title: why ?? "" }));
        own.forEach(([i], n) => (el.children[n].dataset.lens = i));
        return el;
      }),
    );
  }

  // Draws the lines that a scroll brought near.
  #follow() {
    const [first, end] = this.#window();
    if (first !== this.#first || end !== first + this.#drawn.length) this.#draw();
  }

  // Draws the marks, the carets and the current line in the next frame.
  redraw() {
    if (this.#queued) return;
    this.#queued = true;
    requestAnimationFrame(() => {
      this.#queued = false;
      if (this.isConnected) this.#drawMarks();
    });
  }

  #drawMarks() {
    this.#follow();
    const under = this.#under;
    under.textContent = "";
    const height = this.lineHeight;
    const top = this.#lineAtRow(Math.floor(this.scrollTop / height)) - 1;
    const bottom = top + Math.ceil(this.clientHeight / height) + 2;
    const put = (cls, x, line, width) => {
      const el = document.createElement("i");
      el.className = cls;
      el.style.cssText = `left:${x}px;top:${this.#rowOf(line) * height}px;height:${height}px`;
      if (width !== undefined) el.style.width = `${width}px`;
      under.append(el);
    };
    const origin = this.#view.getBoundingClientRect().left;
    const spread = ([from, to, cls]) => {
      const last = Math.min(this.lineOf(to), bottom);
      for (let line = Math.max(this.lineOf(from), top); line <= last; line++) {
        const start = this.#starts[line];
        const end = (this.#starts[line + 1] ?? this.#doc.text.length + 1) - 1;
        const [a, b] = [Math.max(from, start), Math.min(to, end)];
        if (a >= b && from !== to) continue;
        const left = this.#rectOf(a, true).left - origin;
        put(cls, left, line, Math.max(a < b ? this.#rectOf(b).left - origin - left : 0, 6));
      }
    };
    const { selections } = this.#doc;
    const alone = selections.length === 1 && selections[0].anchor === selections[0].head;
    const here = this.lineOf(this.#main.head);
    if (alone) put("line", 0, here);
    [...this.#gutter.children].forEach((el, i) => {
      el.classList.toggle("on", this.#first + i === here);
      for (const [name, lines] of Object.entries(this.#lineMarks)) el.classList.toggle(name, lines.has(this.#first + i));
    });
    for (const spans of Object.values(this.#marks)) spans.forEach(spread);
    if (selections.length > 1) {
      for (const s of selections) {
        if (s !== this.#main && s.anchor !== s.head) spread([lowOf(s), highOf(s), "sel"]);
        const line = this.lineOf(s.head);
        if (line >= top && line <= bottom) put("caret", this.#rectOf(s.head).left - origin, line, 2);
      }
    }
    this.toggleAttribute("data-many", selections.length > 1);
    this.dispatchEvent(new Event("draw"));
  }

  get lineHeight() {
    return parseFloat(getComputedStyle(this.#view).lineHeight);
  }

  // The text node and offset of the position `at`: before a hint that stands there, or with `past`, after it. A position
  // whose line is not drawn is at the edge of those that are.
  #nodeAt(at, past) {
    const line = this.lineOf(at);
    if (line < this.#first) return [this.#view.firstChild, 0];
    if (line >= this.#first + this.#drawn.length) return [this.#view.lastChild, this.#view.lastChild.childNodes.length];
    const row = this.#view.children[line - this.#first];
    let left = at - this.#starts[line];
    const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
    let last = null;
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (left < node.length || (left === node.length && !past)) return [node, left];
      left -= node.length;
      last = node;
    }
    return last ? [last, last.length] : [row, 0];
  }

  #rectOf(at, past) {
    const [node, offset] = this.#nodeAt(at, past);
    if (node.nodeType !== Node.TEXT_NODE) return node.getBoundingClientRect();
    const range = document.createRange();
    range.setStart(node, offset);
    const rect = range.getBoundingClientRect();
    if (rect.height) return rect;
    // An engine gives an empty range no box in some places, and the character beside it has one.
    if (offset > 0) range.setStart(node, offset - 1);
    else range.setEnd(node, 1);
    const near = range.getBoundingClientRect();
    return offset > 0 ? new DOMRect(near.right, near.top, 0, near.height) : near;
  }

  // The window's point at the top left of the position `at`.
  pointAt(at) {
    const { left } = this.#rectOf(this.#clamp(at));
    return { x: left, y: this.#view.getBoundingClientRect().top + this.#rowOf(this.lineOf(at)) * this.lineHeight, lh: this.lineHeight };
  }

  // The position nearest the window's point (x, y). `over` answers null where no character is under the point.
  positionAt(x, y, over) {
    const box = this.#view.getBoundingClientRect();
    const row = Math.floor((y - box.top) / this.lineHeight);
    const line = Math.max(0, Math.min(this.#lineAtRow(Math.max(row, 0)), this.#starts.length - 1));
    if (over && row !== this.#rowOf(line)) return null;
    let low = this.#starts[line];
    const end = (this.#starts[line + 1] ?? this.#doc.text.length + 1) - 1;
    let high = end;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (this.#rectOf(mid, true).left <= x) low = mid;
      else high = mid - 1;
    }
    if (over) return low < end && x < this.#rectOf(low + 1).left && x >= this.#rectOf(low, true).left ? low : null;
    if (low === end) return low;
    const [a, b] = [this.#rectOf(low, true).left, this.#rectOf(low + 1).left];
    return x > (a + b) / 2 ? after(this.#doc.text, low) : low;
  }

  // The hint that the element `el` in the text draws.
  hintOf(el) {
    const line = [...this.#view.children].findIndex((row) => row.contains(el));
    if (line < 0) return undefined;
    const drawn = [...this.#view.children[line].querySelectorAll(".hint")];
    const [from, to] = [this.#starts[this.#first + line], (this.#starts[this.#first + line + 1] ?? this.#doc.text.length + 1) - 1];
    return this.#doc.found.hints.filter((h) => h.at >= from && h.at <= to && !this.#without.has(h.cls.split(" ")[0]))[drawn.indexOf(el)];
  }

  // Scrolls until the main caret is in sight. `middle` puts a line that was out of sight in the middle.
  reveal(middle) {
    if (!this.#view.isConnected) return;
    const height = this.lineHeight;
    const top = this.#rowOf(this.lineOf(this.#main.head)) * height;
    const [from, to] = [this.scrollTop, this.scrollTop + this.clientHeight - 2 * height];
    if (top < from || top > to) this.scrollTop = middle ? top - this.clientHeight / 2 : top < from ? top : top - this.clientHeight + 2 * height;
    this.#follow();
    const x = this.#rectOf(this.#main.head).left;
    const edge = this.#gutter.getBoundingClientRect().right;
    const right = this.getBoundingClientRect().left + this.clientWidth - 40;
    if (x < edge + 8) this.scrollLeft += x - edge - 40;
    else if (x > right) this.scrollLeft += x - right;
  }

  // ----- The browser's selection, which paints the main one and which a finger moves.

  #showSelection() {
    if (this.#composing || !this.focused) return;
    const { anchor, head } = this.#main;
    const [a, b] = [this.#nodeAt(anchor), this.#nodeAt(head)];
    const now = getSelection();
    if (now.anchorNode !== a[0] || now.anchorOffset !== a[1] || now.focusNode !== b[0] || now.focusOffset !== b[1]) now.setBaseAndExtent(...a, ...b);
    this.#shown = [...a, ...b];
  }

  #readSelection() {
    if (!this.focused || !this.#shown) return;
    const now = getSelection();
    const nodes = [now.anchorNode, now.anchorOffset, now.focusNode, now.focusOffset];
    if (nodes.every((n, i) => n === this.#shown[i]) || !this.#view.contains(now.anchorNode) || !this.#view.contains(now.focusNode)) return;
    this.#shown = nodes;
    const [anchor, head] = [this.#offsetOf(nodes[0], nodes[1]), this.#offsetOf(nodes[2], nodes[3])];
    this.#doc.selections = [{ anchor, head }];
    this.redraw();
    this.dispatchEvent(new Event("select"));
  }

  #offsetOf(node, offset) {
    if (node === this.#view) return this.#starts[this.#first + offset] ?? this.#doc.text.length;
    let row = node;
    while (row.parentNode !== this.#view) row = row.parentNode;
    const range = document.createRange();
    range.setStart(row, 0);
    range.setEnd(node, offset);
    return this.#clamp(this.#starts[this.#first + [...this.#view.children].indexOf(row)] + range.toString().length);
  }

  // ----- Keys, the mouse and the clipboard.

  #beforeInput(e) {
    if (e.inputType === "insertCompositionText") return;
    e.preventDefault();
    if (this.readOnly) return;
    this.#readSelection();
    const { inputType } = e;
    if (inputType === "historyUndo") return this.undo();
    if (inputType === "historyRedo") return this.redo();
    if (inputType === "insertLineBreak" || inputType === "insertParagraph") return void this.each(EDITS.newline, { inputType });
    if (REMOVE[inputType]) return void this.each(REMOVE[inputType], { inputType, kind: "delete" });
    const data = e.data ?? e.dataTransfer?.getData("text/plain");
    if (data) this.type(data.replace(/\r\n?/g, "\n"));
  }

  type(data) {
    const quoted = (at) => within(this.#doc.found.spans, at.from);
    const one = (at) => (data.length === 1 && typed(at, data, quoted(at))) || insertion(data)(at);
    this.each(one, { inputType: "insertText", data, kind: data.length === 1 ? "type" : "edit" });
  }

  // Reads what an input method wrote into the lines.
  #takeBack() {
    const old = this.#doc.text;
    const end = this.#first + this.#drawn.length;
    const rest = end < this.#starts.length ? old.slice(this.#starts[end] - 1) : "";
    const text = old.slice(0, this.#starts[this.#first]) + [...this.#view.children].map((row) => row.textContent).join("\n") + rest;
    if (text === old) return;
    let from = 0;
    while (from < old.length && from < text.length && old[from] === text[from]) from++;
    let tail = 0;
    while (tail < old.length - from && tail < text.length - from && old.at(-1 - tail) === text.at(-1 - tail)) tail++;
    const now = getSelection();
    this.#drawn = Array(this.#view.childElementCount).fill(null);
    const edits = [{ from, to: old.length - tail, put: text.slice(from, text.length - tail) }];
    const caret = Math.min(this.#caretIn(now), text.length);
    this.edit(edits, [{ anchor: caret, head: caret }], { inputType: "insertText", data: edits[0].put, kind: "type" });
  }
  #caretIn(now) {
    if (!this.#view.contains(now.focusNode) || now.focusNode === this.#view) return this.#main.head;
    let row = now.focusNode;
    while (row.parentNode !== this.#view) row = row.parentNode;
    const range = document.createRange();
    range.setStart(this.#view, 0);
    range.setEnd(now.focusNode, now.focusOffset);
    return this.#starts[this.#first] + range.toString().length + [...this.#view.children].indexOf(row);
  }

  #key(e) {
    if (e.defaultPrevented || e.isComposing || !this.focused || e.key === "Shift") return;
    const leaving = this.#leaving;
    this.#leaving = false;
    if (e.key === "Tab" && leaving) return;
    const act = this.#actOf(e);
    if (!act) return;
    e.preventDefault();
    act();
  }

  #actOf(e) {
    const ctrl = e.ctrlKey || e.metaKey;
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    const code = e.code?.startsWith("Key") ? e.code.slice(3).toLowerCase() : key;
    if (ctrl && !e.altKey && code === "z") return () => (e.shiftKey ? this.redo() : this.undo());
    if (ctrl && !e.altKey && !e.shiftKey && code === "y") return () => this.redo();
    if (ctrl && !e.altKey && !e.shiftKey && code === "a") return () => this.select([{ anchor: 0, head: this.#doc.text.length }], true);
    if (key === "Escape" && (this.#stops || this.#doc.selections.length > 1)) {
      return () => {
        this.#stops = null;
        this.select([this.#main], true);
      };
    }
    if (key === "Escape") return () => (this.#leaving = true);
    if (key === "Tab" && !ctrl && !e.altKey && !this.readOnly) return () => (!e.shiftKey && this.nextStop()) || this.each(EDITS[e.shiftKey ? "outdent" : "indent"]);
    const way = KEYS[key];
    if (!way) return null;
    if (e.ctrlKey && !e.altKey && !e.shiftKey && (way === "up" || way === "down")) return () => this.scrollBy(0, (way === "up" ? -1 : 1) * this.lineHeight);
    const byWord = MAC ? e.altKey && !e.metaKey : e.ctrlKey && !e.altKey;
    const toEdge = MAC && e.metaKey && !e.altKey;
    if ((ctrl || e.altKey) && !byWord && !toEdge) return null;
    const name = byWord ? WORDS[way] : toEdge ? EDGES[way] : way;
    if (!name) return null;
    const page = Math.max(1, Math.floor(this.clientHeight / this.lineHeight) - 1);
    return () => this.select(moved(this.#doc.text, this.#doc.selections, name, e.shiftKey, page));
  }

  #press(e) {
    if (this.#touch || e.button !== 0 || this.#over.contains(e.target)) return;
    const box = this.getBoundingClientRect();
    // The scrollbars are the browser's.
    if (e.clientX - box.left > this.clientWidth || e.clientY - box.top > this.clientHeight) return;
    e.preventDefault();
    this.focus();
    const { text } = this.#doc;
    const at = this.positionAt(e.clientX, e.clientY);
    const inGutter = this.#gutter.contains(e.target);
    if (e.ctrlKey || e.metaKey) return;
    const unit = inGutter || e.detail >= 3 ? (i) => lineAt(text, i) : e.detail === 2 ? (i) => wordAt(text, i) : (i) => [i, i];
    const first = e.shiftKey && !e.altKey ? [this.#main.anchor, this.#main.anchor] : unit(at);
    const kept = e.altKey && !e.shiftKey ? this.#doc.selections : [];
    const columns = e.altKey && e.shiftKey;
    const span = (i) => {
      const [from, to] = unit(i);
      return from < first[0] ? { anchor: first[1], head: from } : { anchor: first[0], head: Math.max(to, first[1]) };
    };
    const show = (x, y) => {
      if (columns) return this.select(this.#block(e.clientX, e.clientY, x, y), true);
      this.select(merged([...kept, span(this.positionAt(x, y))]), true);
    };
    // A second press with Alt on a caret takes it away.
    const had = kept.length > 1 && kept.find((s) => s.anchor === s.head && s.head === at);
    if (had) this.select(kept.filter((s) => s !== had), true);
    else show(e.clientX, e.clientY);
    let [x, y] = [e.clientX, e.clientY];
    const pull = setInterval(() => {
      const [dx, dy] = [x < box.left ? -20 : x > box.right ? 20 : 0, y < box.top ? -20 : y > box.bottom ? 20 : 0];
      if (!dx && !dy) return;
      this.scrollBy(dx, dy);
      show(x, y);
    }, 40);
    const move = (m) => {
      if (!(m.buttons & 1)) return stop();
      [x, y] = [m.clientX, m.clientY];
      show(x, y);
    };
    const stop = () => {
      clearInterval(pull);
      removeEventListener("mousemove", move);
      removeEventListener("mouseup", stop);
    };
    addEventListener("mousemove", move);
    addEventListener("mouseup", stop);
  }

  // One selection on each line of the box between two points.
  #block(x, y, toX, toY) {
    const [from, to] = [this.lineOf(this.positionAt(x, y)), this.lineOf(this.positionAt(toX, toY))];
    const top = this.#view.getBoundingClientRect().top + this.lineHeight / 2;
    const out = [];
    for (let line = from; ; line += from < to ? 1 : -1) {
      const middle = top + line * this.lineHeight;
      out.push({ anchor: this.positionAt(x, middle), head: this.positionAt(toX, middle) });
      if (line === to) return out;
    }
  }

  // A caret copies and cuts its line.
  #clip(e) {
    e.preventDefault();
    const { text, selections } = this.#doc;
    if (e.type === "paste") {
      const put = e.clipboardData.getData("text/plain").replace(/\r\n?/g, "\n");
      if (!put) return;
      const lines = put.replace(/\n$/, "").split("\n");
      const own = selections.length > 1 && lines.length === selections.length;
      const order = [...selections].sort((a, b) => lowOf(a) - lowOf(b));
      this.each((at) => insertion(own ? lines[order.findIndex((s) => lowOf(s) === at.from)] : put)(at), { inputType: "insertFromPaste" });
      return;
    }
    const parts = [...selections].sort((a, b) => lowOf(a) - lowOf(b)).map((s) => (s.anchor === s.head ? lineAt(text, s.head) : [lowOf(s), highOf(s)]));
    e.clipboardData.setData("text/plain", parts.map(([a, b]) => text.slice(a, b)).join(parts.length > 1 ? "\n" : ""));
    if (e.type === "cut") {
      this.each((at) => {
        const [from, to] = at.from === at.to ? lineAt(at.text, at.from) : [at.from, at.to];
        return { from, to, put: "", select: [from, from] };
      }, { inputType: "deleteByCut" });
    }
  }
}

if (globalThis.customElements && !customElements.get("code-editor")) customElements.define("code-editor", CodeEditor);

// Puts an editor in the place of the textarea `t` and the coloured copy `layer` of its text that the page came with.
export function editorIn(t, layer) {
  const ed = document.createElement("code-editor");
  for (const { name, value } of t.attributes) if (name.startsWith("data-") || name.startsWith("aria-")) ed.setAttribute(name, value);
  const [from, to] = [t.selectionStart, t.selectionEnd];
  const had = document.activeElement === t;
  const pre = layer.closest("pre");
  t.replaceWith(ed);
  ed.value = t.value;
  ed.removeAttribute("data-plain");
  pre.remove();
  if (had) {
    ed.setSelectionRange(from, to);
    ed.focus();
  }
  return ed;
}
