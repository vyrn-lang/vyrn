// What a key does to the text of an editor. Each edit is a function from the text, the selection and the language to
// `{from, to, put, select}`: `put` replaces [from, to), then [a, b) is selected. The language is the configuration
// play.wasm gives for the tab (`brackets`, `autoClosingPairs`, `surroundingPairs`, `comments`), or null.

// One level, as `vyrn fmt` writes it.
export const INDENT = "    ";
const WORD = /[\p{L}\p{N}_]/u;

// The whole lines the selection touches: [from, to), without the last newline.
function linesOf(text, from, to) {
  if (to > from && text[to - 1] === "\n") to--;
  const end = text.indexOf("\n", to);
  return [text.lastIndexOf("\n", from - 1) + 1, end < 0 ? text.length : end];
}

// Rewrites each touched line with `f`. A caret stays on its character, and a selection grows to the lines.
function eachLine({ text, from, to }, f) {
  const [a, b] = linesOf(text, from, to);
  const old = text.slice(a, b).split("\n");
  const put = old.map(f).join("\n");
  const caret = Math.max(a, from + put.length - (b - a));
  return { from: a, to: b, put, select: from === to ? [caret, caret] : [a, a + put.length] };
}

function move({ text, from, to }, by) {
  const [a, b] = linesOf(text, from, to);
  if (by < 0 ? a === 0 : b === text.length) return null;
  const [c, d] = by < 0 ? linesOf(text, a - 1, a - 1) : linesOf(text, b + 1, b + 1);
  const mine = text.slice(a, b);
  const other = text.slice(c, d);
  const shift = by < 0 ? c - a : other.length + 1;
  return { from: Math.min(a, c), to: Math.max(b, d), put: by < 0 ? mine + "\n" + other : other + "\n" + mine, select: [from + shift, to + shift] };
}

export const EDITS = {
  indent(at) {
    if (at.from === at.to) return { ...at, put: INDENT, select: [at.from + INDENT.length, at.from + INDENT.length] };
    return eachLine(at, (line) => (line ? INDENT + line : line));
  },
  outdent: (at) => eachLine(at, (line) => line.replace(new RegExp(`^ {1,${INDENT.length}}`), "")),
  comment(at) {
    const mark = at.language?.comments?.lineComment;
    if (!mark) return null;
    const [a, b] = linesOf(at.text, at.from, at.to);
    const full = at.text.slice(a, b).split("\n").filter((line) => line.trim());
    const on = full.length > 0 && full.every((line) => line.trimStart().startsWith(mark));
    const margin = Math.min(...full.map((line) => line.length - line.trimStart().length));
    return eachLine(at, (line) => {
      if (!line.trim()) return line;
      if (!on) return line.slice(0, margin) + mark + " " + line.slice(margin);
      const start = line.indexOf(mark);
      const rest = line.slice(start + mark.length);
      return line.slice(0, start) + (rest.startsWith(" ") ? rest.slice(1) : rest);
    });
  },
  duplicate({ text, from, to }) {
    const [a, b] = linesOf(text, from, to);
    const put = "\n" + text.slice(a, b);
    return { from: b, to: b, put, select: [from + put.length, to + put.length] };
  },
  deleteLines({ text, from, to }) {
    const [a, b] = linesOf(text, from, to);
    if (b < text.length) return { from: a, to: b + 1, put: "", select: [a, a] };
    const start = Math.max(0, a - 1);
    return { from: start, to: b, put: "", select: [start, start] };
  },
  moveUp: (at) => move(at, -1),
  moveDown: (at) => move(at, 1),
  // The next line keeps the indentation, one level deeper after an open bracket.
  newline({ text, from, to, language }) {
    const line = text.slice(text.lastIndexOf("\n", from - 1) + 1, from);
    const margin = line.match(/^ */)[0];
    const pair = (language?.brackets ?? []).find(([open]) => line.trimEnd().endsWith(open));
    const inner = "\n" + margin + (pair ? INDENT : "");
    const put = inner + (pair && text.startsWith(pair[1], to) ? "\n" + margin : "");
    return { from, to, put, select: [from + inner.length, from + inner.length] };
  },
  // Backspace between the two halves of a pair takes both.
  unpair({ text, from, to, language }) {
    const pair = from === to && (language?.autoClosingPairs ?? []).some(([open, close]) => text[from - 1] === open && text[from] === close);
    return pair ? { from: from - 1, to: from + 1, put: "", select: [from - 1, from - 1] } : null;
  },
};

// What typing the character `key` does besides writing it: a selection is wrapped in the pair, an opener brings its
// closer, and a closer steps over the one that is there. `quoted` says the caret is in a string or a comment.
export function typed({ text, from, to, language }, key, quoted) {
  if (!language) return null;
  if (from !== to) {
    const pair = language.surroundingPairs.find(([open]) => open === key);
    return pair ? { from, to, put: pair[0] + text.slice(from, to) + pair[1], select: [from + 1, to + 1] } : null;
  }
  const next = text[from] ?? "";
  const pairs = language.autoClosingPairs;
  if (next === key && pairs.some(([, close]) => close === key)) return { from, to, put: "", select: [from + 1, from + 1] };
  const pair = pairs.find(([open]) => open === key);
  if (!pair || quoted) return null;
  if (next.trim() && !pairs.some(([open, close]) => close === next && open !== close)) return null;
  if (pair[0] === pair[1] && WORD.test(text[from - 1] ?? "")) return null;
  return { from, to, put: pair[0] + pair[1], select: [from + 1, from + 1] };
}

const inside = (runs, at) => runs.some(([start, len, cls]) => (cls === "s" || cls === "c") && at > start && at < start + len);
const covered = (runs, at) => runs.some(([start, len, cls]) => (cls === "s" || cls === "c") && at >= start && at < start + len);

// The two brackets of the pair beside the caret, as [open, close], or null. A bracket in a string or a comment is text.
export function pairAt(text, at, brackets, runs) {
  for (const i of [at - 1, at]) {
    const pair = brackets.find((p) => p.includes(text[i]));
    if (!pair || covered(runs, i)) continue;
    const by = text[i] === pair[0] ? 1 : -1;
    let depth = 0;
    for (let j = i; j >= 0 && j < text.length; j += by) {
      if (!pair.includes(text[j]) || covered(runs, j)) continue;
      depth += text[j] === text[i] ? 1 : -1;
      if (depth === 0) return by > 0 ? [i, j] : [j, i];
    }
    return null;
  }
  return null;
}

// Applies an edit to `t` as one step of its undo history.
export function applyEdit(t, edit) {
  if (!edit) return false;
  const { from, to, put, select } = edit;
  if (put || from !== to) {
    t.setSelectionRange(from, to);
    if (!document.execCommand || !document.execCommand(put ? "insertText" : "delete", false, put)) {
      t.setRangeText(put, from, to, "end");
      t.dispatchEvent(new Event("input", { bubbles: true }));
    }
  }
  t.setSelectionRange(...select);
  return true;
}

export const selectionOf = (t, language) => ({ text: t.value, from: t.selectionStart, to: t.selectionEnd, language });

// The keys every editor of the site has. `language()` and `runs()` are the tab's configuration and coloured spans.
// Escape gives the next Tab back to the browser, so the keyboard can leave the editor.
export function bindTyping(t, language, runs) {
  let leaving = false;
  t.setAttribute("aria-description", "Tab indents. Press Escape, then Tab, to leave the editor.");
  t.addEventListener("blur", () => (leaving = false));
  t.addEventListener("keydown", (e) => {
    if (e.key === "Shift" || (e.key === "Tab" && leaving)) return;
    leaving = e.key === "Escape" && !e.defaultPrevented;
    if (e.defaultPrevented || t.readOnly || e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    const at = selectionOf(t, language());
    const plain = { Tab: e.shiftKey ? "outdent" : "indent", Enter: "newline", Backspace: "unpair" }[e.key];
    const edit = plain ? EDITS[plain](at) : e.key.length === 1 ? typed(at, e.key, inside(runs(), at.from)) : null;
    if (!edit) return;
    e.preventDefault();
    applyEdit(t, edit);
    // The caret now stands after what was typed, which completion and signature help read.
    if (!plain && edit.put) t.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: e.key }));
  });
}
