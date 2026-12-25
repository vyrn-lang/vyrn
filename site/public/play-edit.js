// Edits a textarea keeps its undo history over, and the editor's commands. The table is the one list of them: the
// keys, the toolbar buttons and the help all read it.
import { cellAt, lineCol, pointOf } from "./play-intel.js";

export const COMMANDS = [
  { id: "run", keys: "Shift+F10", label: "Run" },
  { id: "test", keys: "Shift+F9", label: "Run the file's tests" },
  { id: "format", keys: "Shift+Alt+F", label: "Format" },
  { id: "definition", keys: "F12", label: "Go to definition, also Ctrl+click" },
  { id: "rename", keys: "F2", label: "Rename a function or type in every file" },
  { id: "complete", keys: "Ctrl+Space", label: "Complete" },
];

export function matches(keys, e) {
  const parts = keys.split("+");
  const key = parts.pop();
  const held = { Shift: e.shiftKey, Alt: e.altKey, Ctrl: e.ctrlKey || e.metaKey };
  // Alt changes the character a letter key types, so a letter and the space are matched by their key.
  const same = e.key === key || e.code === key || e.code === "Key" + key;
  return same && Object.entries(held).every(([mod, on]) => on === parts.includes(mod));
}

// The index of the 1-based line and code-point column in `text`, clamped to the line.
export function indexOf(text, line, col) {
  const lines = text.split("\n");
  const row = lines[Math.min(line, lines.length) - 1];
  const before = lines.slice(0, Math.min(line, lines.length) - 1).reduce((n, l) => n + l.length + 1, 0);
  return before + [...row].slice(0, col - 1).join("").length;
}

// `text` with each `[line, col, endCol, new]` replaced.
export function edited(text, edits) {
  const at = edits.map(([line, col, end, name]) => [indexOf(text, line, col), indexOf(text, line, end), name]);
  at.sort((a, b) => b[0] - a[0]);
  return at.reduce((out, [from, to, name]) => out.slice(0, from) + name + out.slice(to), text);
}

// The one span where `from` and `to` differ: [start, end in `from`, what replaces it].
export function difference(from, to) {
  let start = 0;
  while (start < from.length && start < to.length && from[start] === to[start]) start++;
  let tail = 0;
  while (tail < from.length - start && tail < to.length - start && from.at(-1 - tail) === to.at(-1 - tail)) tail++;
  return [start, from.length - tail, to.slice(start, to.length - tail)];
}

// Makes `text` the content of `t` as one step of its undo history, with the caret on its line and column.
export function setText(t, text) {
  if (t.value === text) return;
  const { line, col } = lineCol(t.value, t.selectionStart);
  const top = t.scrollTop;
  const [from, to, put] = difference(t.value, text);
  t.focus();
  t.setSelectionRange(from, to);
  if (!document.execCommand || !document.execCommand(put ? "insertText" : "delete", false, put)) {
    t.setRangeText(put, from, to, "end");
    t.dispatchEvent(new Event("input", { bubbles: true }));
  }
  const at = indexOf(text, line, col);
  t.setSelectionRange(at, at);
  t.scrollTop = top;
}

// Selects the columns [col, end) of `line` in `t`, scrolled into view.
export function reveal(t, line, col, end) {
  t.focus();
  t.setSelectionRange(indexOf(t.value, line, col), indexOf(t.value, line, end));
  const top = (line - 1) * parseFloat(getComputedStyle(t).lineHeight);
  if (top < t.scrollTop || top > t.scrollTop + t.clientHeight * 0.8) t.scrollTop = top - t.clientHeight / 3;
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
    const p = pointOf(t, line, col);
    askName(p.x, p.y + p.lh, target.name, async (name) => {
      t.focus();
      if (!name || name === target.name) return;
      const answer = await ask("rename", line, col, name);
      if (!answer) return;
      if (answer.error) ide.say(answer.error);
      else ide.say(`Renamed in ${ide.edit(answer.edits)}`);
    });
  }

  t.addEventListener("click", (e) => {
    if (e.ctrlKey || e.metaKey) definition(cellAt(t, e.clientX, e.clientY));
  });
  return { definition: () => definition(), format, rename };
}

// A one-line field at (x, y) of the window. `done` hears the name, or null when it was left.
function askName(x, y, name, done) {
  const field = document.createElement("input");
  field.className = "newname intel";
  field.setAttribute("aria-label", "New name");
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
