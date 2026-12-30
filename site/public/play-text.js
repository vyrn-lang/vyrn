// The text of an editor, its edits and its carets, as plain values: no DOM, so Node tests it.
//
// An edit is `{from, to, put}` and replaces [from, to) of the text it was made for. A list of edits is sorted and its
// ranges do not overlap. A selection is `{anchor, head}`, and an empty one is a caret; `goal` is the column a caret
// keeps while it moves over shorter lines.

export const WORD = /[\p{L}\p{N}_]/u;

export function apply(text, edits) {
  let out = "";
  let at = 0;
  for (const { from, to, put } of edits) {
    out += text.slice(at, from) + put;
    at = to;
  }
  return out + text.slice(at);
}

// Where the position `at` stands after `edits`. One that an edit replaced goes to the end of what it put.
export function shifted(at, edits) {
  let by = 0;
  for (const { from, to, put } of edits) {
    if (from > at || (from === at && to > from)) break;
    if (to >= at) return from + by + put.length;
    by += put.length - (to - from);
  }
  return at + by;
}

// The edits that take `apply(text, edits)` back to `text`.
export function inverse(text, edits) {
  let by = 0;
  return edits.map(({ from, to, put }) => {
    const back = { from: from + by, to: from + by + put.length, put: text.slice(from, to) };
    by += put.length - (to - from);
    return back;
  });
}

// `edits` in order, without those that overlap one before them.
export function ordered(edits) {
  const out = [];
  for (const e of [...edits].sort((a, b) => a.from - b.from || a.to - b.to)) {
    const last = out.at(-1);
    if (last && (e.from < last.to || (e.from === last.from && e.to === last.to))) continue;
    out.push(e);
  }
  return out;
}

export const lowOf = (s) => Math.min(s.anchor, s.head);
export const highOf = (s) => Math.max(s.anchor, s.head);

// `selections` with those that touch as one. The last is the main one, and the answer keeps it last.
export function merged(selections) {
  const main = selections.at(-1);
  const out = [];
  for (const s of [...selections].sort((a, b) => lowOf(a) - lowOf(b) || highOf(a) - highOf(b))) {
    const last = out.at(-1);
    const touches = last && (lowOf(s) < highOf(last.s) || (lowOf(s) === highOf(last.s) && (s.anchor === s.head || last.s.anchor === last.s.head)));
    if (!touches) {
      out.push({ s, main: s === main });
      continue;
    }
    const [from, to] = [lowOf(last.s), Math.max(highOf(last.s), highOf(s))];
    const back = s.head < s.anchor || (s.head === s.anchor && last.s.head < last.s.anchor);
    last.s = back ? { anchor: to, head: from } : { anchor: from, head: to };
    last.main ||= s === main;
  }
  return [...out.filter((o) => !o.main), ...out.filter((o) => o.main)].map((o) => o.s);
}

// Runs `f`, a function from `{text, from, to, language}` to an edit with `select` or null, for each selection. Answers
// the edits together and where the selections stand after them, or null when no selection has an edit.
export function editEach(text, selections, language, f) {
  const made = selections.map((s) => f({ text, from: lowOf(s), to: highOf(s), language }));
  const edits = ordered(made.filter(Boolean));
  if (!edits.length) return null;
  const next = selections.map((s, i) => {
    const e = made[i];
    if (!edits.includes(e)) return { anchor: shifted(s.anchor, edits), head: shifted(s.head, edits) };
    const by = edits.slice(0, edits.indexOf(e)).reduce((n, b) => n + b.put.length - (b.to - b.from), 0);
    return { anchor: e.select[0] + by, head: e.select[1] + by };
  });
  return { edits: edits.map(({ from, to, put }) => ({ from, to, put })), selections: merged(next) };
}

const lineStart = (text, at) => text.lastIndexOf("\n", at - 1) + 1;
const lineEnd = (text, at) => {
  const end = text.indexOf("\n", at);
  return end < 0 ? text.length : end;
};

// The start of the character before `at` and the end of the one after it. A pair of surrogates is one character, and
// so is a letter with the marks that follow it.
const MARK = /[\p{M}\u200d\ufe0f]/u;
export function before(text, at) {
  if (at <= 0) return 0;
  let i = at - 1;
  while (i > 0 && (MARK.test(text[i]) || (text.charCodeAt(i) & 0xfc00) === 0xdc00)) i--;
  return i;
}
export function after(text, at) {
  if (at >= text.length) return text.length;
  let i = at + ((text.charCodeAt(at) & 0xfc00) === 0xd800 ? 2 : 1);
  while (i < text.length && MARK.test(text[i])) i++;
  return i;
}

// A word, a run of signs, or a line's end is one step.
const classOf = (c) => (c === "\n" ? "line" : /\s/.test(c) ? "space" : WORD.test(c) ? "word" : "sign");
function wordLeft(text, at) {
  if (text[at - 1] === "\n") return at - 1;
  let i = at;
  while (i > 0 && classOf(text[i - 1]) === "space") i--;
  if (i === 0 || text[i - 1] === "\n") return i;
  const kind = classOf(text[i - 1]);
  while (i > 0 && classOf(text[i - 1]) === kind) i--;
  return i;
}
function wordRight(text, at) {
  if (text[at] === "\n") return at + 1;
  let i = at;
  while (i < text.length && classOf(text[i]) === "space") i++;
  if (i >= text.length || text[i] === "\n") return i;
  const kind = classOf(text[i]);
  while (i < text.length && classOf(text[i]) === kind) i++;
  return i;
}

// The word around `at`, or the run of signs or space there: [from, to).
export function wordAt(text, at) {
  const own = WORD.test(text[at] ?? "") || !WORD.test(text[at - 1] ?? "") ? at : at - 1;
  const kind = classOf(text[own] ?? "\n");
  if (kind === "line") return [at, at];
  let [from, to] = [own, own];
  while (from > 0 && classOf(text[from - 1]) === kind) from--;
  while (to < text.length && classOf(text[to]) === kind) to++;
  return [from, to];
}

export const lineAt = (text, at) => [lineStart(text, at), Math.min(text.length, lineEnd(text, at) + 1)];

function vertical(text, { head, goal }, lines) {
  const column = goal ?? head - lineStart(text, head);
  let start = lineStart(text, head);
  for (let n = lines; n < 0; n++) {
    if (start === 0) return { at: 0, goal: column };
    start = lineStart(text, start - 1);
  }
  for (let n = lines; n > 0; n--) {
    const end = lineEnd(text, start);
    if (end === text.length) return { at: end, goal: column };
    start = end + 1;
  }
  return { at: Math.min(start + column, lineEnd(text, start)), goal: column };
}

// Where a caret goes: from the text, the selection and the lines of a page, to `{at, goal}`.
export const MOVES = {
  left: (text, s) => ({ at: before(text, s.head) }),
  right: (text, s) => ({ at: after(text, s.head) }),
  wordLeft: (text, s) => ({ at: wordLeft(text, s.head) }),
  wordRight: (text, s) => ({ at: wordRight(text, s.head) }),
  up: (text, s) => vertical(text, s, -1),
  down: (text, s) => vertical(text, s, 1),
  pageUp: (text, s, page) => vertical(text, s, -page),
  pageDown: (text, s, page) => vertical(text, s, page),
  // The first character of the line that is no space, then the line's start.
  home(text, s) {
    const start = lineStart(text, s.head);
    const first = start + text.slice(start, lineEnd(text, s.head)).match(/^\s*/)[0].length;
    return { at: s.head === first ? start : first };
  },
  end: (text, s) => ({ at: lineEnd(text, s.head) }),
  top: () => ({ at: 0 }),
  bottom: (text) => ({ at: text.length }),
};

// The selections after the move `name`. Without `extend`, left and right leave a selection at its near end.
export function moved(text, selections, name, extend, page) {
  return merged(
    selections.map((s) => {
      if (!extend && s.anchor !== s.head && (name === "left" || name === "right")) {
        const at = name === "left" ? lowOf(s) : highOf(s);
        return { anchor: at, head: at };
      }
      const { at, goal } = MOVES[name](text, s, page);
      return { anchor: extend ? s.anchor : at, head: at, goal };
    }),
  );
}

// The selections with the next place that has the text of the main one, or with the word at a caret first selected.
export function withNext(text, selections) {
  const main = selections.at(-1);
  if (main.anchor === main.head) {
    const [anchor, head] = wordAt(text, main.head);
    return merged([...selections.slice(0, -1), { anchor, head }]);
  }
  const wanted = text.slice(lowOf(main), highOf(main));
  const taken = new Set(selections.map(lowOf));
  const from = highOf(main);
  for (let i = text.indexOf(wanted, from), wrapped = false; ; i = text.indexOf(wanted, i + 1)) {
    if (i < 0) {
      if (wrapped) return selections;
      wrapped = true;
      i = text.indexOf(wanted);
    }
    if (wrapped && i >= from) return selections;
    if (!taken.has(i)) return merged([...selections, { anchor: i, head: i + wanted.length }]);
  }
}

export function withAll(text, selections) {
  const [first] = selections.at(-1).anchor === selections.at(-1).head ? withNext(text, [selections.at(-1)]) : [selections.at(-1)];
  const wanted = text.slice(lowOf(first), highOf(first));
  if (!wanted) return selections;
  const out = [];
  for (let i = text.indexOf(wanted); i >= 0; i = text.indexOf(wanted, i + wanted.length)) out.push({ anchor: i, head: i + wanted.length });
  return merged(out);
}

// The selections with a caret on the line above or below the outermost one, at its column.
export function withLine(text, selections, name) {
  const heads = [...selections].sort((a, b) => a.head - b.head);
  const edge = name === "up" ? heads[0] : heads.at(-1);
  const { at, goal } = MOVES[name](text, edge, 1);
  return lineStart(text, at) === lineStart(text, edge.head) ? selections : merged([...selections, { anchor: at, head: at, goal }]);
}

const TYPING_MS = 1000;

// The steps of an editor's past. Characters typed without a pause or a space between are one step.
export class History {
  past = [];
  future = [];

  add({ text, edits, before, after, kind, now }) {
    const step = { undo: inverse(text, edits), redo: edits };
    const last = this.past.at(-1);
    const joins = kind === "type" && last?.kind === "type" && now - last.now < TYPING_MS && !edits.some((e) => /\s/.test(e.put)) && !this.future.length;
    if (joins) {
      last.steps.push(step);
      Object.assign(last, { after, now });
    } else {
      this.past.push({ steps: [step], before, after, kind, now });
    }
    this.future = [];
  }

  // Answers `{edits, selections}` for the caller to apply in order: each member of `edits` is one list.
  back() {
    const entry = this.past.pop();
    if (!entry) return null;
    this.future.push(entry);
    return { edits: entry.steps.map((s) => s.undo).reverse(), selections: entry.before };
  }

  forth() {
    const entry = this.future.pop();
    if (!entry) return null;
    this.past.push(entry);
    entry.kind = "done";
    return { edits: entry.steps.map((s) => s.redo), selections: entry.after };
  }
}
