// What a project changed since its files were opened: from a template, a shared link or an upload.
import { lineHtml } from "./play-paint.js";
import { difference } from "./play-edit.js";

const AROUND = 3;
// Past so many changed lines the search is given up, and the whole middle is shown as replaced.
const MOST = 1500;

// The lines of `from` and `to` as one list of [sign, line of from, line of to], the fewest changes apart (Myers 1986).
// The sign is " ", "-" or "+", and a line is counted from 0.
export function lineDiff(from, to) {
  let head = 0;
  while (head < from.length && head < to.length && from[head] === to[head]) head++;
  let tail = 0;
  while (tail < from.length - head && tail < to.length - head && from.at(-1 - tail) === to.at(-1 - tail)) tail++;
  const n = from.length - head - tail;
  const m = to.length - head - tail;
  const most = n + m;
  const trail = [];
  let best = new Map([[1, 0]]);
  const same = (count, a, b) => Array.from({ length: count }, (_, i) => [" ", a + i, b + i]);
  const around = (middle) => [...same(head, 0, 0), ...middle, ...same(tail, from.length - tail, to.length - tail)];
  search: for (let d = 0; d <= most; d++) {
    if (d > MOST) return around([...same(n, head, head).map(([, a]) => ["-", a, head]), ...same(m, head, head).map(([, , b]) => ["+", head + n, b])]);
    trail.push(new Map(best));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && (best.get(k - 1) ?? -1) < (best.get(k + 1) ?? -1)) ? best.get(k + 1) : best.get(k - 1) + 1;
      while (x < n && x - k < m && from[head + x] === to[head + x - k]) x++;
      best.set(k, x);
      if (x >= n && x - k >= m) break search;
    }
  }
  const middle = [];
  let x = n;
  let y = m;
  for (let d = trail.length - 1; d >= 0; d--) {
    const row = trail[d];
    const k = x - y;
    const down = k === -d || (k !== d && (row.get(k - 1) ?? -1) < (row.get(k + 1) ?? -1));
    const px = d === 0 ? 0 : row.get(down ? k + 1 : k - 1);
    const py = d === 0 ? 0 : px - (down ? k + 1 : k - 1);
    while (x > px && y > py) middle.push([" ", head + --x, head + --y]);
    if (d > 0) middle.push(down ? ["+", head + x, head + --y] : ["-", head + --x, head + y]);
  }
  return around(middle.reverse());
}

// The changed parts of a diff, each with the lines around it. Two that touch are one.
export function hunksOf(diff) {
  const hunks = [];
  diff.forEach(([sign], i) => {
    if (sign === " ") return;
    const last = hunks.at(-1);
    if (last && i - AROUND <= last.to) last.to = Math.min(diff.length, i + AROUND + 1);
    else hunks.push({ from: Math.max(0, i - AROUND), to: Math.min(diff.length, i + AROUND + 1) });
  });
  return hunks.map(({ from, to }) => diff.slice(from, to));
}

// What became of a file whose text was `base`: "added", "modified", or null. A file older than this record has no base.
export const changeOf = (base, text) => (base === undefined || base === text ? null : base === "" ? "added" : "modified");

export const CHANGES = { added: { mark: "A", label: "Added" }, modified: { mark: "M", label: "Modified" } };

// The lines of the text, by index, that the diff added or changed.
export const newLines = (diff) => new Set(diff.filter(([sign]) => sign === "+").map(([, , line]) => line));

// `lines` of markup with the columns a one-line change touched marked, or unchanged when a hunk is not line for line.
function pairsIn(hunk, from, to) {
  const marks = new Map();
  for (let i = 0; i < hunk.length; ) {
    let gone = i;
    while (hunk[gone]?.[0] === "-") gone++;
    let come = gone;
    while (hunk[come]?.[0] === "+") come++;
    if (gone > i && come - gone === gone - i) {
      for (let j = i; j < gone; j++) {
        const [a, b, put] = difference(from[hunk[j][1]], to[hunk[j + gone - i][2]]);
        // A line that shares nothing is new, not edited.
        if (a === 0 && b === from[hunk[j][1]].length) continue;
        marks.set(hunk[j], [a, b]);
        marks.set(hunk[j + gone - i], [a, a + put.length]);
      }
    }
    i = Math.max(come, i + 1);
  }
  return marks;
}

const el = (tag, cls, text) => Object.assign(document.createElement(tag), { className: cls, textContent: text ?? "" });

function button(label, title, act) {
  const b = el("button", "btn mini", label);
  b.type = "button";
  b.setAttribute("aria-label", title);
  b.addEventListener("click", act);
  return b;
}

// Shows each of `files` in `pane`: {name, base, text, baseSpans, spans}. `ide.go(name, line)` opens a line, and
// `ide.restore(name, text)` gives a file another text.
export function showChanges(pane, files, ide) {
  pane.textContent = "";
  if (!files.length) {
    pane.append(el("p", "cap dim", "Nothing has changed since these files were opened."));
    return;
  }
  for (const { name, base, text, baseSpans, spans } of files) {
    const from = base.split("\n");
    const to = text.split("\n");
    const diff = base ? lineDiff(from, to) : to.map((_, i) => ["+", 0, i]);
    const box = el("section", "chgfile");
    const head = el("div", "chghead");
    const open = button(name, `Open ${name}`, () => ide.go(name, 1));
    const count = (sign) => diff.filter(([s]) => s === sign).length;
    head.append(open, el("span", "plus", "+" + count("+")), el("span", "minus", "\u2212" + count("-")));
    if (base) head.append(button("Restore", `Restore ${name} as it was opened`, () => ide.restore(name, base)));
    box.append(head);
    const html = { "-": lineHtml(base, baseSpans), "+": lineHtml(text, spans) };
    for (const hunk of hunksOf(diff)) {
      const marks = pairsIn(hunk, from, to);
      const part = el("div", "hunk");
      for (const row of hunk) {
        const [sign, a, b] = row;
        const line = el("div", "dl" + { "+": " plus", "-": " minus", " ": "" }[sign]);
        const code = el("span", "code");
        code.innerHTML = sign === "-" ? html["-"][a] : html["+"][b];
        const mark = marks.get(row);
        if (mark && mark[1] > mark[0]) {
          const at = el("i", "edit");
          at.style.setProperty("--from", mark[0]);
          at.style.setProperty("--len", mark[1] - mark[0]);
          code.prepend(at);
        }
        line.append(el("span", "ln", sign === "+" ? "" : a + 1), el("span", "ln", sign === "-" ? "" : b + 1), el("span", "sg", sign), code);
        if (sign !== "-") line.addEventListener("dblclick", () => ide.go(name, b + 1));
        part.append(line);
      }
      if (base) {
        const undo = button("Restore these lines", `Restore these lines of ${name}`, () => ide.restore(name, without(hunk, diff, from, to)));
        undo.classList.add("undo");
        part.append(undo);
      }
      box.append(part);
    }
    pane.append(box);
  }
}

// The new text with the changes of one hunk taken back.
export function without(hunk, diff, from, to) {
  const back = new Set(hunk);
  return diff
    .filter((row) => (back.has(row) ? row[0] !== "+" : row[0] !== "-"))
    .map((row) => (row[0] === "-" ? from[row[1]] : to[row[2]]))
    .join("\n");
}
