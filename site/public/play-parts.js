// What `site/playparts.vyrn` draws in the playground: the tree of files, the changes, the preview, and the colours of a
// file the compiler does not read.
import { $$ } from "./dom.js";
import { runVyrn } from "./wasi-min.js";
import { filterTree, holds } from "./vyrn-ui.js";

let opened = null;

// The functions `site/playparts.vyrn` exports, once parts.wasm is here. The sheet of the components comes with them.
export function openParts() {
  opened ??= load().catch((err) => {
    opened = null;
    throw err;
  });
  return opened;
}

async function load() {
  const got = await fetch(new URL("parts.wasm", import.meta.url));
  if (!got.ok) throw new Error(`parts.wasm: ${got.status} ${got.statusText}`);
  const { exports: parts } = await runVyrn(await got.arrayBuffer());
  document.head.append(Object.assign(document.createElement("style"), { textContent: parts.sheet() }));
  return parts;
}

// The rows a filter shows, of a project with more files than it can list.
const FOUND = 500;
export const parentsOf = (path) => path.split("/").slice(0, -1).map((_, i, parts) => parts.slice(0, i + 1).join("/"));

// Draws the tree in `box`. `ide` holds the files and what a row does.
export function bindTree(box, parts, ide) {
  const shut = new Set();
  // The shut folders that were drawn without all they hold. A repository has thousands of files.
  let bare = new Set();
  let shown = null;
  const field = () => box.querySelector('[type="search"]');
  const rowOf = (path) => $$("[data-path]", box).find((row) => row.dataset.path === path);
  const entryOf = (row) => ({ path: row.dataset.path, dir: row.matches("summary") });

  function draw() {
    // A name being typed stands in the tree. What it becomes draws the tree again.
    if (!parts() || box.querySelector(".newname")) return;
    const current = ide.active() ?? "";
    const moved = current !== shown;
    if (moved) {
      shown = current;
      for (const dir of parentsOf(current)) shut.delete(dir);
    }
    const asked = field()?.value ?? "";
    const had = document.activeElement;
    const focus = had === field() ? "" : box.contains(had) ? had.closest("[data-path]")?.dataset.path : undefined;
    const caret = had === field() ? had.selectionStart : 0;
    const changes = ide.changes();
    bare = new Set();
    let files = ide.files();
    if (asked.trim()) files = files.filter((path) => holds(path, asked)).slice(0, FOUND);
    else
      files = files.filter((path) => {
        const top = path in changes ? undefined : parentsOf(path).find((dir) => shut.has(dir));
        if (top) bare.add(top);
        return !top;
      });
    box.innerHTML = parts().treeHtml(JSON.stringify({ files, folders: [...new Set([...ide.folders(), ...bare])], shut: asked.trim() ? [] : [...shut], changes, icons: ide.icons(files), current }));
    field().value = asked;
    if (had && !had.isConnected) field().setSelectionRange(caret, caret);
    filterTree(field().parentElement, asked);
    if (asked.trim() && !files.length) field().after(Object.assign(document.createElement("p"), { className: "cap", role: "status", textContent: "No file has this in its path." }));
    if (focus !== undefined) (focus === "" ? field() : (rowOf(focus) ?? rowOf(current)))?.focus();
    if (moved) rowOf(current)?.scrollIntoView({ block: "nearest" });
  }

  // A toggle event does not bubble. A folder the filter opened is not one the reader did.
  box.addEventListener(
    "toggle",
    (e) => {
      if (e.target.dataset.was) return;
      const { path } = entryOf(e.target.querySelector("summary"));
      if (e.target.open) shut.delete(path);
      else shut.add(path);
      if (e.target.open && bare.has(path)) draw();
    },
    true,
  );
  box.addEventListener("input", (e) => e.target === field() && draw());
  // The filter's own Escape empties it without an input event.
  box.addEventListener("keydown", (e) => e.key === "Escape" && e.target === field() && field().value && setTimeout(draw));
  const on = (event, act) =>
    box.addEventListener(event, (e) => {
      const row = e.target.closest("[data-path]");
      if (row) act(e, row, entryOf(row));
    });
  on("click", (e, row, { path, dir }) => {
    if (dir) return;
    if (field().value) {
      field().value = "";
      filterTree(field().parentElement, "");
    }
    ide.open(path);
  });
  on("pointerdown", (e, row, { path, dir }) => !dir && ide.drag(e, path));
  on("contextmenu", (e, row, entry) => ide.menu(e, row, entry));
  on("keydown", (e, row, { path, dir }) => {
    if (e.key !== "F2") return;
    e.preventDefault();
    ide.rename(row, path, dir);
  });

  return {
    draw,
    focus: () => (rowOf(shown) ?? box.querySelector("[data-path]"))?.focus(),
    shut(folders) {
      shut.clear();
      for (const dir of folders) shut.add(dir);
      shown = null;
    },
    openFolder(path) {
      for (const dir of [...parentsOf(path), path]) shut.delete(dir);
      draw();
    },
  };
}

// Shows the changes of each of `files`, `{name, was, now}`, in `pane`. `ide.icon(name)` is the svg of its own icon, or "".
// `ide.go(name, line)` opens a line, and
// `ide.restore(name, text)` gives a file another text. Those that are not `live` are a commit's, which nothing takes back.
export function bindChanges(pane, parts, ide) {
  let files = [];
  let live = false;
  const list = pane.appendChild(Object.assign(document.createElement("div"), { className: "changes" }));
  const fileOf = (el) => files.find(({ name }) => name === el.closest("[data-name]")?.dataset.name);
  pane.addEventListener("click", (e) => {
    const button = e.target.closest("button");
    const file = button && fileOf(button);
    if (!file) return;
    const { name, was = "", now = "" } = file;
    if (button.dataset.undo) ide.restore(name, parts().restored(was, now, BigInt(button.dataset.undo)));
    else if (button.dataset.act === "open") ide.go(name, 1);
    else if (button.dataset.act === "restore") ide.restore(name, was);
  });
  pane.addEventListener("dblclick", (e) => {
    const line = live && [...(e.target.closest(".row")?.querySelectorAll("[data-n]") ?? [])].at(-1)?.dataset.n;
    if (line) ide.go(fileOf(e.target).name, Number(line));
  });
  return (changed, split, current) => {
    [files, live] = [changed, current];
    list.textContent = "";
    for (const { name, was = "", now = "" } of files) {
      const box = document.createElement("div");
      box.dataset.name = name;
      box.innerHTML = parts().changesHtml(name, was, now, split, live, ide.icon(name));
      list.append(box);
    }
    if (!files.length) list.innerHTML = '<p class="cap dim">Nothing has changed here.</p>';
  };
}
