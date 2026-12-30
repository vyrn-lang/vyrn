import { apply } from "./play-text.js";

// Places in a text by line and column, and what an editor asks the compiler to do.

// The 1-based line and code-point column of the index `at`, as the compiler counts them.
export function lineCol(text, at) {
  const before = text.slice(0, at);
  const start = before.lastIndexOf("\n") + 1;
  return { line: before.split("\n").length, col: [...before.slice(start)].length + 1 };
}

// The index of the 1-based line and code-point column in `text`, clamped to the line.
export function indexOf(text, line, col) {
  const lines = text.split("\n");
  const row = lines[Math.min(line, lines.length) - 1];
  const before = lines.slice(0, Math.min(line, lines.length) - 1).reduce((n, l) => n + l.length + 1, 0);
  return before + [...row].slice(0, col - 1).join("").length;
}

// The edits of `text` that `[line, col, endCol, new]` are, in order.
export const editsOf = (text, rows) =>
  rows.map(([line, col, end, put]) => ({ from: indexOf(text, line, col), to: indexOf(text, line, end), put })).sort((a, b) => a.from - b.from);

export const edited = (text, rows) => apply(text, editsOf(text, rows));

// The one span where `from` and `to` differ: [start, end in `from`, what replaces it].
export function difference(from, to) {
  let start = 0;
  while (start < from.length && start < to.length && from[start] === to[start]) start++;
  let tail = 0;
  while (tail < from.length - start && tail < to.length - start && from.at(-1 - tail) === to.at(-1 - tail)) tail++;
  return [start, from.length - tail, to.slice(start, to.length - tail)];
}

// Makes `text` the content of `t` as one step of its past, with the caret on its line and column.
export function setText(t, text) {
  if (t.value === text) return;
  const { line, col } = lineCol(t.value, t.selectionStart);
  const top = t.scrollTop;
  const [from, to, put] = difference(t.value, text);
  const at = indexOf(text, line, col);
  t.edit([{ from, to, put }], [{ anchor: at, head: at }]);
  t.scrollTop = top;
}

// Selects the columns [col, end) of `line` in `t`, scrolled into view.
export function reveal(t, line, col, end) {
  t.focus();
  pick(t, indexOf(t.value, line, col), indexOf(t.value, line, end));
}

// Selects [from, to) of `t` and scrolls it into view. The focus stays where it is.
export function pick(t, from, to) {
  t.select([{ anchor: from, head: to }], true);
  t.reveal(true);
}

// The commands of one editor over `ide`, which opens files and edits the project's texts.
export function editorCommands(t, api, vyrn, project, ide) {
  const at = () => lineCol(t.value, t.selectionStart);
  // Drops an answer about a text that has changed since.
  const ask = async (call, ...args) => {
    if (!vyrn()) return null;
    const src = t.value;
    try {
      const answer = await api()[call](src, project(), ...args);
      return t.value === src ? answer : null;
    } catch (err) {
      ide.say(err.message);
      return null;
    }
  };

  async function definition(place = at()) {
    const found = await ask("definition", place.line, place.col);
    if (found && found.file) ide.open(found);
    else if (found) ide.say("No source declares the name here.");
  }

  async function format() {
    if (t.readOnly) return;
    const answer = await ask("format");
    if (!answer) return;
    if (answer.error) ide.say(`Not formatted: ${answer.line ? `line ${answer.line}: ` : ""}${answer.error}`);
    else if (answer.text === undefined) ide.say("Only .vyrn and .von files have a format.");
    else {
      setText(t, answer.text);
      ide.say("Formatted");
    }
  }

  async function rename() {
    const { line, col } = at();
    const target = await ask("rename", line, col, "");
    if (!target) return;
    if (target.error) {
      ide.say(target.error);
      return;
    }
    const p = t.pointAt(t.selectionStart);
    askName(p.x, p.y + p.lh, target.name, "New name", async (name) => {
      t.focus();
      if (!name || name === target.name) return;
      const answer = await ask("rename", line, col, name);
      if (!answer) return;
      if (answer.error) ide.say(answer.error);
      else ide.say(`Renamed in ${ide.edit(answer.edits)}`);
    });
  }

  // A field for the number of a line, and of a column after a colon.
  function line() {
    const here = at();
    const p = t.pointAt(t.selectionStart);
    askName(p.x, p.y + p.lh, String(here.line), "Line, or line:column", (typed) => {
      t.focus();
      const [, line, col] = /^(\d+)(?::(\d+))?$/.exec(typed ?? "") ?? [];
      const last = t.value.split("\n").length;
      if (line) reveal(t, Math.max(1, Math.min(Number(line), last)), Number(col ?? 1), Number(col ?? 1));
    });
  }

  t.addEventListener("click", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const under = t.positionAt(e.clientX, e.clientY, true);
    if (under !== null) definition(lineCol(t.value, under));
  });

  // Every place that names what is at the offset `on`, or what the caret is on, in all the tabs.
  async function references(on = t.selectionStart) {
    const { line, col } = lineCol(t.value, on);
    const answer = await ask("references", line, col);
    if (answer) ide.listPlaces(answer.files ?? {});
  }
  return { definition: () => definition(), references, format, rename, line };
}

// A one-line field at (x, y) of the window, named `label`. `done` hears the name, or null when it was left.
export function askName(x, y, name, label, done) {
  const field = document.createElement("input");
  field.className = "newname intel";
  field.setAttribute("aria-label", label);
  field.value = name;
  field.style.left = x + "px";
  field.style.top = y + "px";
  let settled = false;
  const settle = (value) => {
    if (settled) return;
    settled = true;
    field.remove();
    done(value);
  };
  field.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key !== "Enter" && e.key !== "Escape") return;
    // The editor has the focus once this settles, and would take the same key press.
    e.preventDefault();
    settle(e.key === "Enter" ? field.value.trim() : null);
  });
  field.addEventListener("blur", () => settle(null));
  document.body.append(field);
  field.select();
}
