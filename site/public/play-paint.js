const escapeHtml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");

// The markup of each line of `src`, painted with `spans`. A span that crosses lines is closed and opened again.
export function lineHtml(src, spans) {
  const lines = [""];
  const put = (text, cls) => {
    text.split("\n").forEach((part, i) => {
      if (i) lines.push("");
      if (part) lines[lines.length - 1] += cls ? `<span class="${cls}">${escapeHtml(part)}</span>` : escapeHtml(part);
    });
  };
  let at = 0;
  for (const [start, len, cls] of spans) {
    if (start < at) continue;
    put(src.slice(at, start));
    put(src.slice(start, start + len), cls);
    at = start + len;
  }
  put(src.slice(at));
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

const HOLD_MS = 60;

// Paints textarea `t` into its layer `code`. `read(src)` promises the text's spans, or null when it has none to give.
// A keystroke is painted at once with the carried spans. `fresh` says `t` shows another file, whose colours are worth
// a short wait: painting it plain first would flash. `paint.names(src, spans)` lays what the names of `src` resolve to
// over them, and an edit carries those too. `paint.runs()` are the spans last read.
export function painter(t, code, read) {
  let src = "";
  let spans = [];
  let names = [];
  let latest = 0;
  const draw = (text, found, named) => {
    src = text;
    spans = found;
    names = named;
    paintLines(code, lineHtml(src, overlay(spans, names)));
    scrollLayer(t, code);
  };
  const paint = async (fresh) => {
    const mine = ++latest;
    const text = t.value;
    if (!fresh) draw(text, carry(src, text, spans), carry(src, text, names));
    const hold = fresh ? setTimeout(() => mine === latest && draw(text, [], []), HOLD_MS) : 0;
    const found = await read(text);
    clearTimeout(hold);
    if (mine === latest && (found || fresh)) draw(text, found || [], fresh && src !== text ? [] : names);
  };
  paint.names = (text, found) => {
    if (src === text && t.value === text) draw(src, spans, found);
  };
  paint.runs = () => spans;
  return paint;
}

export function scrollLayer(textarea, code) {
  const pre = code.parentElement;
  pre.scrollTop = textarea.scrollTop;
  pre.scrollLeft = textarea.scrollLeft;
}

export function showDiagnostics(pane, diags, pickLine) {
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
    where.textContent = d.col > 0 ? `${d.line}:${d.col}` : String(d.line);
    row.append(where, document.createTextNode(d.message));
    if (d.note) {
      const note = document.createElement("span");
      note.className = "note";
      note.textContent = d.note;
      row.append(note);
    }
    row.addEventListener("click", () => pickLine(d.line));
    pane.append(row);
  }
  pane.hidden = false;
}
