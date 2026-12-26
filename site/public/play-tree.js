// The playground's file tree: which rows it has, and how the keyboard moves through them.
import { $, $$ } from "./dom.js";
import { holds, moveBy } from "./vyrn-ui.js";

const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);

// The rows of the tree over the paths `files` and the empty or named `folders`, in order. A folder in `shut` hides what
// it holds. A folder that holds one folder and nothing else is one row with it, as "app/routes". With `asked`, only the
// files whose path holds every word of it stay, and no folder is shut.
export function treeRows(files, folders, shut, asked = "") {
  const kept = asked.trim() ? files.filter((path) => holds(path, asked)) : files;
  const root = { dirs: new Map(), files: [] };
  const dirAt = (parts) =>
    parts.reduce((dir, part, i) => {
      if (!dir.dirs.has(part)) dir.dirs.set(part, { path: parts.slice(0, i + 1).join("/"), dirs: new Map(), files: [] });
      return dir.dirs.get(part);
    }, root);
  for (const path of kept) dirAt(path.split("/").slice(0, -1)).files.push(path);
  if (!asked.trim()) for (const path of folders) dirAt(path.split("/"));

  const rows = [];
  const emit = (dir, level) => {
    const names = [...dir.dirs.keys()].sort((a, b) => a.localeCompare(b));
    const own = [...dir.files].sort((a, b) => a.localeCompare(b));
    const of = names.length + own.length;
    names.forEach((name, i) => {
      let at = dir.dirs.get(name);
      let label = name;
      while (at.files.length === 0 && at.dirs.size === 1) {
        at = [...at.dirs.values()][0];
        label += "/" + nameOf(at.path);
      }
      const open = Boolean(asked.trim()) || !shut.has(at.path);
      rows.push({ path: at.path, dir: true, label, level, open, at: i + 1, of });
      if (open) emit(at, level + 1);
    });
    own.forEach((path, i) => rows.push({ path, dir: false, label: nameOf(path), level, at: names.length + i + 1, of }));
  };
  emit(root, 1);
  return rows;
}

// Which row the key moves to from row `at`, or what it does to the folder there: `{to}`, `{open}`, or null.
export function treeKey(key, at, rows) {
  const row = rows[at];
  if (key === "ArrowRight" && row.dir) return row.open ? (rows[at + 1]?.level > row.level ? { to: at + 1 } : null) : { open: true };
  if (key === "ArrowLeft") {
    if (row.dir && row.open) return { open: false };
    const parent = rows.findLastIndex((r, i) => i < at && r.level < row.level);
    return parent < 0 ? null : { to: parent };
  }
  if (key === "ArrowUp" && at === 0) return null;
  if (key === "ArrowDown" && at === rows.length - 1) return null;
  const to = moveBy(key, at, rows.length, { vertical: true });
  return to < 0 ? null : { to };
}

// Draws the tree in `box`, with `field` as its filter. `ide` holds the files and what a row does.
export function bindTree(box, field, ide) {
  const shut = new Set();
  let rows = [];
  let shown = null;
  // The path of the one row the Tab key stops at.
  let stop = null;
  const rowEl = (path) => $$('[role="treeitem"]', box).find((el) => el.dataset.path === path);
  const parents = (path) => path.split("/").slice(0, -1).map((_, i, parts) => parts.slice(0, i + 1).join("/"));

  function draw() {
    const active = ide.active();
    if (active !== shown) {
      shown = active;
      for (const dir of parents(active ?? "")) shut.delete(dir);
      stop = active;
    }
    rows = treeRows(ide.files(), ide.folders(), shut, field.value);
    if (!rows.some((r) => r.path === stop)) stop = rows[0]?.path;
    const had = document.activeElement?.closest?.('[role="treeitem"]')?.dataset.path;
    box.textContent = "";
    for (const row of rows) box.append(rowOf(row, active));
    if (!rows.length) {
      const none = document.createElement("p");
      none.className = "cap dim";
      none.textContent = field.value ? "No file has that name." : "No files yet.";
      box.append(none);
    }
    if (had !== undefined) rowEl(rows.some((r) => r.path === had) ? had : stop)?.focus();
    rowEl(active)?.scrollIntoView({ block: "nearest" });
  }

  function rowOf(row, active) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = "idefile" + (row.dir ? " dir" : "");
    el.dataset.path = row.path;
    el.dataset.ico = row.dir ? (row.open ? "folder-open" : "folder") : "file";
    el.style.setProperty("--depth", row.level - 1);
    el.tabIndex = row.path === stop ? 0 : -1;
    const says = { role: "treeitem", "aria-level": row.level, "aria-posinset": row.at, "aria-setsize": row.of, "aria-selected": !row.dir && row.path === active };
    if (row.dir) says["aria-expanded"] = row.open;
    for (const [name, value] of Object.entries(says)) el.setAttribute(name, String(value));
    el.append(Object.assign(document.createElement("span"), { className: "fl", textContent: row.label }));
    const change = ide.change(row);
    if (change) {
      const mark = document.createElement("span");
      mark.className = "chg";
      mark.textContent = change.mark;
      mark.title = change.label;
      el.append(mark);
    }
    if (!row.dir) ide.icon(el, row.path);
    el.addEventListener("click", () => {
      stop = row.path;
      if (row.dir) fold(row, !row.open);
      else ide.open(row.path);
    });
    el.addEventListener("focus", () => {
      const last = rowEl(stop);
      if (last) last.tabIndex = -1;
      stop = row.path;
      el.tabIndex = 0;
    });
    ide.bindRow(el, row);
    return el;
  }

  function fold(row, open) {
    if (open) shut.delete(row.path);
    else shut.add(row.path);
    draw();
  }

  function filterBy(text) {
    field.hidden = false;
    field.value = text;
    field.focus();
    draw();
  }
  function endFilter() {
    field.hidden = true;
    field.value = "";
    draw();
    rowEl(stop)?.focus();
  }

  box.addEventListener("keydown", (e) => {
    const el = e.target.closest?.('[role="treeitem"]');
    if (!el || e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    const at = rows.findIndex((r) => r.path === el.dataset.path);
    const row = rows[at];
    if (e.key === "F2") ide.rename(el, row);
    else if (e.shiftKey && e.key.length > 1) return;
    else if (/^[^\s]$/u.test(e.key)) filterBy(e.key);
    else {
      const does = treeKey(e.key, at, rows);
      if (does?.to !== undefined) rowEl(rows[does.to].path).focus();
      else if (does) fold(row, does.open);
      else if (!e.key.startsWith("Arrow")) return;
    }
    e.preventDefault();
  });
  field.addEventListener("input", draw);
  field.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    const files = rows.filter((r) => !r.dir);
    if (e.key === "Escape") endFilter();
    else if (e.key === "ArrowDown" && rows.length) rowEl(rows[0].path).focus();
    else if (e.key === "Enter" && files.length) {
      ide.open(files[0].path);
      endFilter();
    } else return;
    e.preventDefault();
  });

  return { draw, focus: () => rowEl(stop)?.focus(), openFolder: (path) => [...parents(path), path].forEach((dir) => shut.delete(dir)) };
}
