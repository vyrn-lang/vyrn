const escapeHtml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");

// The markup of each line of `src`, painted with `spans`. A span that crosses lines is closed and opened again. A hint
// `{at, label, cls}` is a label that stands before the character `at` and is no text of the line.
export function lineHtml(src, spans, hints = []) {
  const lines = [""];
  let next = 0;
  let at = 0;
  const add = (html) => (lines[lines.length - 1] += html);
  const put = (to, cls) => {
    while (at < to) {
      const stop = Math.min(to, hints[next]?.at ?? to);
      src.slice(at, stop).split("\n").forEach((part, i) => {
        if (i) lines.push("");
        if (part) add(cls ? `<span class="${cls}">${escapeHtml(part)}</span>` : escapeHtml(part));
      });
      at = stop;
      label();
    }
  };
  const label = () => {
    for (; hints[next]?.at <= at; next++) add(`<span class="hint ${hints[next].cls}" data-h="${escapeHtml(hints[next].label)}"></span>`);
  };
  label();
  for (const [start, len, cls] of spans) {
    if (start < at) continue;
    put(start);
    put(start + len, cls);
  }
  put(src.length);
  return lines;
}

export const highlight = (src, spans) => lineHtml(src, spans).join("\n");

// The spans of `from` moved to `to`, the text after one edit: those before the edit stay, those after it shift, and
// one the edit touches stretches over it. They colour a keystroke until the compiler answers for `to`.
export function carry(from, to, spans) {
  const most = Math.min(from.length, to.length);
  let head = 0;
  while (head < most && from[head] === to[head]) head++;
  let tail = 0;
  while (tail < most - head && from[from.length - 1 - tail] === to[to.length - 1 - tail]) tail++;
  const cut = from.length - tail;
  const by = to.length - from.length;
  const out = [];
  for (const [start, len, cls] of spans) {
    const end = start + len;
    if (end < head) out.push([start, len, cls]);
    else if (start >= cut) out.push([start + by, len, cls]);
    else if (start <= head && end >= cut) out.push([start, len + by, cls]);
    else if (start < head) out.push([start, head - start, cls]);
    else if (end > cut) out.push([cut + by, end - cut, cls]);
  }
  return out.filter((s) => s[1] > 0);
}

// `runs` with each of `names` painted over the run of the same text, or in the gap between two. A name that only
// partly covers a run was read from an older text and is left out.
export function overlay(runs, names) {
  const out = [];
  let i = 0;
  let end = 0;
  for (const name of names) {
    const [start, len] = name;
    while (i < runs.length && runs[i][0] + runs[i][1] <= start) out.push(runs[i++]);
    const run = runs[i];
    if (start < end) continue;
    if (run && run[0] < start + len) {
      if (run[0] !== start || run[1] !== len) continue;
      i++;
    }
    out.push(name);
    end = start + len;
  }
  return out.concat(runs.slice(i));
}

const painted = new WeakMap();

// Makes `el` hold one block per line and rebuilds only the lines that changed, because a browser lays out the whole
// of a text it is given again. Each block ends in its newline, so an empty line keeps its height.
export function paintLines(el, lines) {
  const old = painted.get(el);
  painted.set(el, lines);
  const most = old ? Math.min(old.length, lines.length) : 0;
  let head = 0;
  while (head < most && old[head] === lines[head]) head++;
  let tail = 0;
  while (tail < most - head && old[old.length - 1 - tail] === lines[lines.length - 1 - tail]) tail++;
  if (!old) el.textContent = "";
  for (let n = (old ? old.length : 0) - head - tail; n > 0; n--) el.children[head].remove();
  const fresh = document.createElement("template");
  fresh.innerHTML = lines.slice(head, lines.length - tail).map((l) => `<div>${l}\n</div>`).join("");
  el.insertBefore(fresh.content, el.children[head] || null);
}

// Colours the text of the editor `ed`. `read(src)` promises the text's spans, or null when it has none to give: the text
// then keeps those that an edit carried over it.
export const painter = (ed, read) => async () => {
  const text = ed.value;
  const spans = await read(text);
  if (spans) ed.show(text, { spans });
};

// Lists `diags` in `pane`, and `go` hears the one that is pressed.
export function showDiagnostics(pane, diags, go) {
  pane.textContent = "";
  if (!diags || !diags.length) {
    pane.hidden = true;
    return;
  }
  for (const d of diags) {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "diag " + d.severity;
    const where = document.createElement("span");
    where.className = "at";
    where.textContent = (d.file ? d.file + ":" : "") + (d.col > 0 ? `${d.line}:${d.col}` : String(d.line));
    if (d.line > 0) row.append(where);
    row.append(document.createTextNode(d.message));
    if (d.note) {
      const note = document.createElement("span");
      note.className = "note";
      note.textContent = d.note;
      row.append(note);
    }
    row.addEventListener("click", () => go(d));
    pane.append(row);
  }
  pane.hidden = false;
}
