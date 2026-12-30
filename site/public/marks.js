const size = (s) => [...s].length;
const colsOf = (text) => Math.max(...text.split("\n").map(size));

// Makes the box `editor` of a program as large as `text`.
export function fitText(editor, text) {
  editor.style.setProperty("--rows", text.split("\n").length);
  editor.style.setProperty("--cols", colsOf(text));
}

// Keeps the layer `marks` of a program's notes on its lines while the text is edited. `was` is the text the page came
// with. A line that is gone, or that no longer has the quoted piece, loses its mark until the text is as it was.
export function placeMarks(marks, was, now) {
  const [before, after] = [was.split("\n"), now.split("\n")];
  const most = Math.min(before.length, after.length);
  let head = 0;
  while (head < most && before[head] === after[head]) head += 1;
  let tail = 0;
  while (tail < most - head && before.at(-1 - tail) === after.at(-1 - tail)) tail += 1;
  // Where line `at` is now. Between the first and the last change it is the line that still has `piece`.
  const moved = (at, piece) => {
    if (at < head) return at;
    if (at >= before.length - tail) return at + after.length - before.length;
    if (before.length === after.length) return at;
    const near = after.slice(head, after.length - tail).findIndex((line) => line.includes(piece));
    return near < 0 ? -1 : head + near;
  };
  marks.style.setProperty("--cols", colsOf(now));
  const numbers = new Map();
  // The line of the last quoted piece, or -1. The number of a note follows its piece in the layer.
  let quoted = -1;
  for (const el of marks.children) {
    el.dataset.home ??= ["--at", "--ch", "--len"].map((p) => el.style.getPropertyValue(p) || 0).join();
    const [at, ch, len] = el.dataset.home.split(",").map(Number);
    let to = quoted;
    let column = 0;
    if (el.className === "said") {
      const piece = [...before[at]].slice(ch, ch + len).join("");
      to = moved(at, piece);
      const from = (after[to] ?? "").indexOf(piece);
      quoted = to = from < 0 ? -1 : to;
      column = size((after[to] ?? "").slice(0, Math.max(from, 0)));
    } else if (el.className === "mark" && to >= 0) {
      const others = numbers.get(to) ?? 0;
      column = size(after[to]) + 1 + 3 * others;
      numbers.set(to, others + 1);
    } else if (el.className === "add") {
      to = moved(at, before[at]);
    }
    el.hidden = to < 0;
    el.style.setProperty("--at", to);
    el.style.setProperty("--ch", column);
  }
}
