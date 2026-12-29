// What `site/playparts.vyrn` draws in the playground: the tree of files, the changes, the preview, and the colours of a
// file the compiler does not read.
import { $$ } from "./dom.js";
import { runVyrn } from "./wasi-min.js";
import { filterTree } from "./vyrn-ui.js";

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

// What became of a file whose text was `base`: "added", "modified", or null. A file older than this record has no base.
export const changeOf = (base, text) => (base === undefined || base === text ? null : base === "" ? "added" : "modified");

const parentsOf = (path) => path.split("/").slice(0, -1).map((_, i, parts) => parts.slice(0, i + 1).join("/"));

// Draws the tree in `box`. `ide` holds the files and what a row does.
export function bindTree(box, parts, ide) {
  const shut = new Set();
  let shown = null;
  const field = () => box.querySelector('[type="search"]');
  const rowOf = (path) => $$("[data-path]", box).find((row) => row.dataset.path === path);
  const entryOf = (row) => ({ path: row.dataset.path, dir: row.matches("summary") });

  function draw() {
    // A name being typed stands in the tree. What it becomes draws the tree again.
    if (!parts() || box.querySelector(".newname")) return;
    const current = ide.active() ?? "";
    if (current !== shown) {
      shown = current;
      for (const dir of parentsOf(current)) shut.delete(dir);
    }
    const asked = field()?.value ?? "";
    const had = document.activeElement;
    const focus = had === field() ? "" : box.contains(had) ? had.closest("[data-path]")?.dataset.path : undefined;
    box.innerHTML = parts().treeHtml(JSON.stringify({ files: ide.files(), folders: ide.folders(), shut: [...shut], changes: ide.changes(), current }));
    for (const row of $$("button[data-path]", box)) ide.icon(row, row.dataset.path);
    field().value = asked;
    filterTree(field().parentElement, asked);
    if (focus !== undefined) (focus === "" ? field() : (rowOf(focus) ?? rowOf(current)))?.focus();
    rowOf(current)?.scrollIntoView({ block: "nearest" });
  }

  // A toggle event does not bubble. A folder the filter opened is not one the reader did.
  box.addEventListener(
    "toggle",
    (e) => {
      if (e.target.dataset.was) return;
      const { path } = entryOf(e.target.querySelector("summary"));
      if (e.target.open) shut.delete(path);
      else shut.add(path);
    },
    true,
  );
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
    openFolder(path) {
      for (const dir of [...parentsOf(path), path]) shut.delete(dir);
      draw();
    },
  };
}

// Shows the changes of each of `files`, `[name, base, text]`, in `pane`. `ide.go(name, line)` opens a line, and
// `ide.restore(name, text)` gives a file another text.
export function bindChanges(pane, parts, ide) {
  let files = [];
  const list = pane.appendChild(Object.assign(document.createElement("div"), { className: "changes" }));
  const fileOf = (el) => files.find(([name]) => name === el.closest("[data-name]")?.dataset.name);
  pane.addEventListener("click", (e) => {
    const button = e.target.closest("button");
    const [name, base, text] = (button && fileOf(button)) ?? [];
    if (name === undefined) return;
    if (button.dataset.undo) ide.restore(name, parts().restored(base, text, BigInt(button.dataset.undo)));
    else if (button.dataset.act === "open") ide.go(name, 1);
    else if (button.dataset.act === "restore") ide.restore(name, base);
  });
  pane.addEventListener("dblclick", (e) => {
    const line = [...(e.target.closest(".row")?.querySelectorAll("[data-n]") ?? [])].at(-1)?.dataset.n;
    if (line) ide.go(fileOf(e.target)[0], Number(line));
  });
  return (changed, split) => {
    files = changed;
    list.textContent = "";
    for (const [name, base, text] of files) {
      const box = document.createElement("div");
      box.dataset.name = name;
      box.innerHTML = parts().changesHtml(name, base, text, split);
      list.append(box);
    }
    if (!files.length) list.innerHTML = '<p class="cap dim">Nothing has changed since these files were opened.</p>';
  };
}
