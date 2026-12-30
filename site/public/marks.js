// The notes of the layer `marks` of a program: each piece of a line that one quotes, the number of one, and each added
// line, at the 0-based `line` and at `col`, in code points.
export const notesIn = (marks) =>
  [...marks.children].map((el) => {
    const [line, col, len] = ["--at", "--ch", "--len"].map((p) => Number(el.style.getPropertyValue(p)) || 0);
    return { kind: el.className, line, col, len, n: el.dataset.n };
  });

// Where `notes` of the text `was` are in `now`: the numbers, `[{at, n}]`, each at the end of its line, and the spans
// [from, to) of `said` and of `added`. A line that is gone, or that no longer has the quoted piece, has no note until
// the text is as it was.
export function placeNotes(notes, was, now) {
  const [before, after] = [was.split("\n"), now.split("\n")];
  const most = Math.min(before.length, after.length);
  let head = 0;
  while (head < most && before[head] === after[head]) head += 1;
  let tail = 0;
  while (tail < most - head && before.at(-1 - tail) === after.at(-1 - tail)) tail += 1;
  // Where `line` is now. Between the first and the last change it is the line that still has `piece`.
  const moved = (line, piece) => {
    if (line < head) return line;
    if (line >= before.length - tail) return line + after.length - before.length;
    if (before.length === after.length) return line;
    const near = after.slice(head, after.length - tail).findIndex((l) => l.includes(piece));
    return near < 0 ? -1 : head + near;
  };
  const starts = [0];
  for (const line of after) starts.push(starts.at(-1) + line.length + 1);
  const out = { numbers: [], said: [], added: [] };
  // The line of the last quoted piece, or -1. The number of a note follows its piece in the layer.
  let quoted = -1;
  for (const { kind, line, col, len, n } of notes) {
    if (kind === "said") {
      const piece = [...before[line]].slice(col, col + len).join("");
      const to = moved(line, piece);
      const from = (after[to] ?? "").indexOf(piece);
      quoted = from < 0 ? -1 : to;
      if (from >= 0) out.said.push([starts[to] + from, starts[to] + from + piece.length]);
    } else if (kind === "mark" && quoted >= 0) {
      out.numbers.push({ at: starts[quoted] + after[quoted].length, n });
    } else if (kind === "add") {
      const to = moved(line, before[line]);
      if (to >= 0) out.added.push([starts[to], starts[to] + after[to].length]);
    }
  }
  return out;
}
