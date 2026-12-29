import { $, $$ } from "./dom.js";
import { lineHtml, paintLines, scrollLayer } from "./play-paint.js";
import { encodeSource, projectFromHash } from "./play-share.js";
import { zipOf } from "./play-zip.js";
import { applyEdit, bindTyping, EDITS, pairAt, selectionOf } from "./play-keys.js";
import { openMenu } from "./play-menu.js";
import { bindIntel, markText } from "./play-intel.js";
import { edited, editorCommands, pick, reveal, setText } from "./play-edit.js";
import { bindPalette, commandsIn, matches } from "./play-commands.js";
import { bindFind } from "./play-find.js";
import { bindChanges, bindTree, changeOf, openParts } from "./play-parts.js";

const KEY_FILES = "vyrn.play.files.v1";
const KEY_BASES = "vyrn.play.bases.v1";
const KEY_FOLDERS = "vyrn.play.folders.v1";
const KEY_LAYOUT = "vyrn.play.layout.v1";
const KEY_SESSION = "vyrn.play.session.v1";
const WELCOME = "__welcome";

const makeGroup = (els) => Object.assign({ tabs: [], active: null }, els);
// A name typed without an extension gets this one.
const NEW_EXT = ".vyrn";
const withExt = (name) => (/\.[^.]+$/.test(name) ? name : name + NEW_EXT);
const isManifest = (name) => /(^|\/)vyrn\.json$/.test(name);
const labelOf = (name) => (name === WELCOME ? "Welcome" : name.slice(name.lastIndexOf("/") + 1));

function read(k, fallback) {
  try {
    const v = JSON.parse(localStorage.getItem(k));
    return v === null || v === undefined ? fallback : v;
  } catch (err) {
    return fallback;
  }
}

function write(k, v) {
  try {
    localStorage.setItem(k, JSON.stringify(v));
  } catch (err) {}
}

function bindProblems(root, diagPane) {
  const ptabs = $$("[data-play-ptab]", root);
  const panes = $$("[data-play-pane]", root);
  const badge = $("[data-play-badge]", root);
  const errsEl = $("[data-play-errs]", root);
  const noprob = $("[data-play-noprob]", root);
  const showPane = (k) => {
    for (const t of ptabs) t.classList.toggle("on", t.dataset.playPtab === k);
    for (const p of panes) p.hidden = p.dataset.playPane !== k;
  };
  for (const t of ptabs) t.addEventListener("click", () => showPane(t.dataset.playPtab));
  if (!ptabs.length || !diagPane) return showPane;
  const syncProblems = () => {
    const n = diagPane.hidden ? 0 : diagPane.children.length;
    if (badge) {
      badge.textContent = n;
      badge.hidden = n === 0;
    }
    if (errsEl) errsEl.textContent = n;
    if (noprob) noprob.hidden = n > 0;
    const onProblems = ptabs.some((t) => t.dataset.playPtab === "problems" && t.classList.contains("on"));
    if (n > 0) showPane("problems");
    else if (onProblems) showPane("output");
  };
  new MutationObserver(syncProblems).observe(diagPane, { childList: true, attributes: true, attributeFilter: ["hidden"] });
  syncProblems();
  return showPane;
}

export function mountIde(root, core) {
  let parts = null;
  const { input, layer, editor, runBtn, stdin, examples, diagPane, paint, painterOf, scheduleCheck, ready, startCompiler, api, test, say } = core;
  const showPane = bindProblems(root, diagPane);
  root.addEventListener("click", (e) => e.target.closest('[data-play-ptab="changes"], [data-play-ptab="preview"]') && listChanges());
  const tabsBox = $("[data-play-tabs]", root);
  const filesBox = $("[data-play-files]", root);
  const wrapEl = $(".idewrap", root);
  if (!tabsBox || !filesBox || !wrapEl) return null;
  const gutter = $("[data-play-gutter]", root);
  const lncol = $("[data-play-lncol]", root);
  const crumbs = $("[data-play-crumbs]", root);
  const kindEl = $("[data-play-kind]", root);
  const curline = $("[data-play-curline]", root);
  const minimap = $("[data-play-minimap]", root);
  const mmtext = $("[data-play-mmtext]", root);
  const mmview = $("[data-play-mmview]", root);
  const welcomeEl = $("[data-play-welcome]", root);
  const uploadInput = $("[data-play-uploadinput]", root);

  const myFiles = new Map(read(KEY_FILES, []).map((f) => [f.name, f.text]));
  let userFiles = myFiles;
  // The text each file was opened with, from a template, a link or an upload, and "" for a new one.
  const myBases = new Map(read(KEY_BASES, []));
  let bases = myBases;
  const isShared = () => userFiles !== myFiles;
  const scopeEl = $("[data-play-scope]", root);
  function setFiles(map) {
    if (isShared()) sharedFiles = map;
    else myFiles.clear(), map.forEach((v, k) => myFiles.set(k, v));
    userFiles = isShared() ? sharedFiles : myFiles;
  }
  let sharedFiles = null;
  // The files of `std/` a jump opened, by name: read-only tabs, in no project.
  const library = new Map();
  const folders = new Set(read(KEY_FOLDERS, []));
  const layout = Object.assign({ side: 224, panel: 200, split: 0.5, beside: false, palette: "" }, read(KEY_LAYOUT, {}));
  let saveTimer = 0;
  function persistFiles() {
    if (isShared()) return;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      write(KEY_FILES, [...userFiles].map(([name, text]) => ({ name, text })));
      write(KEY_FOLDERS, [...folders]);
      write(KEY_BASES, [...myBases]);
    }, 150);
  }
  function persistSession() {
    if (isShared()) return;
    write(KEY_SESSION, {
      a: { tabs: gA.tabs, active: gA.active },
      b: gB ? { tabs: gB.tabs, active: gB.active } : null,
      focused: focusedG === gB ? "b" : "a",
    });
  }
  function applyLayout() {
    wrapEl.style.setProperty("--side-w", layout.side + "px");
    wrapEl.style.setProperty("--panel-h", layout.panel + "px");
    wrapEl.style.setProperty("--split-a", layout.split + "fr");
    wrapEl.style.setProperty("--split-b", 1 - layout.split + "fr");
    write(KEY_LAYOUT, layout);
  }

  function freshName(base, into) {
    const map = into || userFiles;
    if (!map.has(base)) return base;
    const m = base.match(/^(.*?)(\.[^./]*)?$/);
    const stem = m[1];
    const ext = m[2] || "";
    for (let i = 2; ; i++) {
      const name = stem + "-" + i + ext;
      if (!map.has(name)) return name;
    }
  }

  function freshFolder(base) {
    const taken = (dir) => folders.has(dir) || [...userFiles.keys()].some((name) => name.startsWith(dir + "/"));
    let dir = base;
    for (let i = 2; taken(dir); i++) dir = base + "-" + i;
    return dir;
  }

  const gA = makeGroup({ paint, strip: tabsBox, input, layer, gutter, curline, editorEl: editor, main: $(".idemain", root), runBtn, minimap, mmtext, mmview });
  let gB = null;
  let focusedG = gA;

  // What the compiler says of each file, by path: the kind it reads it as, its language's name and its icon. The names
  // and the manifests decide it, so only a change to those asks again.
  let rows = {};
  let asked = { key: null, answer: null };
  function askRows() {
    if (!api()) return Promise.resolve(rows);
    const files = Object.fromEntries([...library, ...userFiles].map(([name, text]) => [name, isManifest(name) ? text : ""]));
    const key = JSON.stringify(files);
    if (asked.key === key) return asked.answer;
    const mine = { key, answer: null };
    mine.answer = api()
      .files({ files })
      .then(
        (a) => {
          if (asked === mine) showRows(a.files);
          return a.files;
        },
        () => ({}),
      );
    asked = mine;
    return mine.answer;
  }
  function showRows(found) {
    rows = found;
    for (const g of groups()) renderTabsG(g);
    updateRunState();
    syncChrome();
  }
  const kindOf = (name) => rows[name]?.kind ?? "";
  const editingOf = (name) => rows[name]?.editing ?? null;

  function updateRunState() {
    const busy = runBtn.dataset.state === "busy";
    for (const g of groups()) {
      if (!g.runBtn) continue;
      const want = !ready() || busy || !g.active || kindOf(g.active) !== "vyrn" || g.input.readOnly;
      // Only on change: the observer below watches this button, so every write re-enters here.
      if (g.runBtn.disabled !== want) g.runBtn.disabled = want;
    }
  }
  new MutationObserver(updateRunState).observe(runBtn, { attributes: true, attributeFilter: ["disabled", "data-state"] });
  // The tab `name` and every file, as play.wasm reads a project.
  const projectOf = (name) => ({ path: name === WELCOME ? "" : name || "", files: Object.fromEntries(userFiles) });
  const contentOf = (name) => userFiles.get(name) ?? library.get(name) ?? "";
  const isLibrary = (name) => !userFiles.has(name) && library.has(name);
  const groups = () => (gB ? [gA, gB] : [gA]);

  function syncG(g) {
    if (g.gutter) {
      const n = g.input.value.split("\n").length;
      while (g.gutter.childElementCount > n) g.gutter.lastElementChild.remove();
      while (g.gutter.childElementCount < n) {
        const d = document.createElement("span");
        d.textContent = g.gutter.childElementCount + 1;
        g.gutter.append(d);
      }
      g.gutter.scrollTop = g.input.scrollTop;
    }
    const before = g.input.value.slice(0, g.input.selectionStart).split("\n");
    const line = before.length;
    if (g.gutter) {
      const on = g.gutter.children[line - 1];
      if (g.onLine !== on) {
        if (g.onLine) g.onLine.classList.remove("on");
        on.classList.add("on");
        g.onLine = on;
      }
    }
    if (g.curline) {
      const cs = getComputedStyle(g.input);
      const lh = parseFloat(cs.lineHeight);
      g.curline.style.top = parseFloat(cs.paddingTop) + (line - 1) * lh - g.input.scrollTop + "px";
      g.curline.style.height = lh + "px";
    }
    const brackets = editingOf(g.active)?.brackets ?? [];
    const pair = g.input.selectionStart === g.input.selectionEnd ? pairAt(g.input.value, g.input.selectionStart, brackets, g.paint.runs()) : null;
    markText(g.input, "pair", (pair ?? []).map((at) => [at, at + 1, "pair"]));
    if (g === focusedG && lncol) lncol.textContent = "Ln " + line + ", Col " + (before[before.length - 1].length + 1);
    if (g.mmtext) {
      if (g.mapped !== g.input.value) paintLines(g.mmtext, lineHtml((g.mapped = g.input.value), []));
      if (g.mmview) {
        const mapH = g.mmtext.scrollHeight;
        g.mmview.style.top = (g.input.scrollTop / g.input.scrollHeight) * mapH + "px";
        g.mmview.style.height = Math.max(12, (g.input.clientHeight / g.input.scrollHeight) * mapH) + "px";
      }
    }
  }

  function syncChrome() {
    if (scopeEl) scopeEl.textContent = isShared() ? "Shared project" : "Explorer";
    if (crumbs) crumbs.textContent = focusedG.active && focusedG.active !== WELCOME ? focusedG.active.split("/").join(" \u203a ") : "Welcome";
    if (kindEl) kindEl.textContent = rows[focusedG.active]?.name ?? "";
    renderFiles();
    persistSession();
  }

  const welcomeShown = () => gA.active === WELCOME;
  function applyWelcome() {
    const on = welcomeShown();
    if (welcomeEl) welcomeEl.hidden = !on;
    gA.editorEl.hidden = on;
  }
  runBtn.addEventListener(
    "click",
    (e) => {
      if (focusedG === gA && welcomeShown()) e.stopImmediatePropagation();
    },
    { capture: true },
  );

  function activateIn(g, name) {
    if (g === gB && name === WELCOME) return;
    if (!userFiles.has(name) && !library.has(name) && name !== WELCOME) return;
    if (!g.tabs.includes(name)) g.tabs.push(name);
    g.active = name;
    focusedG = g;
    g.input.readOnly = isLibrary(name);
    if (name !== WELCOME) {
      g.input.value = contentOf(name);
      g.paint(true);
      scheduleCheck();
    }
    if (g === gA) applyWelcome();
    for (const grp of groups()) renderTabsG(grp);
    syncG(g);
    find.edited(g.input);
    syncChrome();
    updateRunState();
    showEdits(g);
  }

  // The bars in the gutter beside the lines a file added or changed.
  function showEdits(g) {
    const base = bases.get(g.active);
    const lines = new Set(parts && changeOf(base, g.input.value) === "modified" ? parts.newLines(base, g.input.value).split(",").map(Number) : []);
    [...(g.gutter?.children ?? [])].forEach((el, i) => el.classList.toggle("edited", lines.has(i)));
  }

  const changedEl = $("[data-play-changed]", root);
  const changesPane = $('[data-play-pane="changes"]', root);
  const changed = () => [...userFiles].filter(([name, text]) => changeOf(bases.get(name), text));
  const drawChanges = changesPane && bindChanges(changesPane, () => parts, {
    go(name, line) {
      activateIn(focusedG, name);
      reveal(focusedG.input, line, 1, 1);
      syncG(focusedG);
    },
    restore(name, text) {
      replaceText(name, text);
      say(`Restored ${name}`);
      listChanges();
    },
  });
  // Counts what changed, marks it in the gutters and the tree, and lists it when its pane is open.
  function listChanges() {
    const files = changed().map(([name, text]) => [name, bases.get(name), text]);
    if (changedEl) {
      changedEl.textContent = files.length;
      changedEl.hidden = !files.length;
    }
    for (const g of groups()) showEdits(g);
    const marks = files.map(([name, base, text]) => name + changeOf(base, text)).join("\n");
    if (marks !== marked) {
      marked = marks;
      renderFiles();
    }
    showPreview();
    if (!parts || !changesPane || changesPane.hidden) return;
    const state = JSON.stringify([layout.beside, files]);
    if (state === listed) return;
    listed = state;
    drawChanges(files, layout.beside);
  }
  let marked = "";
  let listed = null;

  // The page a Markdown file writes, or the files of a patch, for the file that is open.
  const previewTab = $('[data-play-ptab="preview"]', root);
  const previewPane = $('[data-play-pane="preview"]', root);
  let previewed = null;
  function showPreview() {
    if (!parts || !previewTab) return;
    const name = focusedG.active ?? "";
    const has = name !== WELCOME && parts.previewHtml(name, "", false) !== "";
    previewTab.hidden = !has;
    if (!has && !previewPane.hidden) showPane("output");
    if (!has || previewPane.hidden) return;
    const html = parts.previewHtml(name, contentOf(name), layout.beside);
    if (html === previewed) return;
    previewed = html;
    const next = document.createElement("template");
    next.innerHTML = html;
    settle(previewPane, next.content);
  }

  // Makes `box` hold what `next` does, and leaves each part that is equal as it stands.
  function settle(box, next) {
    const [old, fresh] = [[...box.children], [...next.children]];
    if (old.length === 1 && fresh.length === 1 && old[0].cloneNode().isEqualNode(fresh[0].cloneNode()) && fresh[0].children.length) return settle(old[0], fresh[0]);
    fresh.forEach((el, i) => {
      if (!old[i]) box.append(el);
      else if (!old[i].isEqualNode(el)) old[i].replaceWith(el);
    });
    for (const el of old.slice(fresh.length)) el.remove();
  }

  for (const b of $$("[data-play-beside]", root)) {
    b.setAttribute("aria-pressed", String(layout.beside));
    b.addEventListener("click", () => {
      layout.beside = !layout.beside;
      for (const each of $$("[data-play-beside]", root)) each.setAttribute("aria-pressed", String(layout.beside));
      write(KEY_LAYOUT, layout);
      listChanges();
    });
  }
  const paletteBox = $("[data-play-palette-pick]", root);
  function pickPalette(name) {
    if (name) wrapEl.dataset.palette = name;
    else delete wrapEl.dataset.palette;
  }
  paletteBox?.addEventListener("change", () => {
    layout.palette = paletteBox.value;
    pickPalette(layout.palette);
    write(KEY_LAYOUT, layout);
  });

  function closeIn(g, name) {
    const at = g.tabs.indexOf(name);
    if (at < 0) return;
    g.tabs.splice(at, 1);
    if (g.active === name) {
      const next = g.tabs[at] || g.tabs[at - 1];
      if (next) activateIn(g, next);
      else if (g === gB) unsplit();
      else activateIn(gA, WELCOME);
    } else {
      renderTabsG(g);
      persistSession();
    }
    if (g === gB && gB && !gB.tabs.length) unsplit();
  }

  function ensureSplit() {
    if (gB) return gB;
    const sash = document.createElement("div");
    sash.className = "sash v";
    sash.dataset.playSash = "split";
    const wrap = document.createElement("div");
    wrap.className = "idemain second";
    wrap.innerHTML =
      '<div class="idebar"><span class="idetabs"></span><span class="spacer"></span>' +
      '<button type="button" class="btn ib primary" data-ico="play" disabled="disabled" aria-label="Run (Shift+F10)" title="Run (Shift+F10)"></button></div>' +
      '<div class="idecrumbs" aria-hidden="true"></div>' +
      '<div class="editor"><div class="curline" aria-hidden="true"></div><div class="gutter" aria-hidden="true"></div>' +
      '<pre class="code hl" aria-hidden="true"><code></code></pre>' +
      '<textarea spellcheck="false" autocapitalize="off" autocorrect="off" autocomplete="off" wrap="off" aria-label="Vyrn source, second editor group"></textarea>' +
      '<div class="minimap" aria-hidden="true"><pre class="mmtext"></pre><div class="mmview"></div></div></div>';
    gA.main.after(sash, wrap);
    wrapEl.classList.add("splitview");
    const second = { t: $("textarea", wrap), code: $("code", wrap) };
    gB = makeGroup({
      paint: painterOf(second.t, second.code),
      strip: $(".idetabs", wrap),
      input: second.t,
      layer: second.code,
      gutter: $(".gutter", wrap),
      curline: $(".curline", wrap),
      editorEl: $(".editor", wrap),
      crumbs: $(".idecrumbs", wrap),
      main: wrap,
      sash,
      runBtn: $(".btn.ib", wrap),
      minimap: $(".minimap", wrap),
      mmtext: $(".mmtext", wrap),
      mmview: $(".mmview", wrap),
    });
    bindGroup(gB);
    bindSash(sash);
    bindMinimap(gB);
    gB.runBtn.addEventListener("click", () => {
      focusedG = gB;
      runBtn.click();
    });
    updateRunState();
    return gB;
  }
  function unsplit() {
    if (!gB) return;
    gB.main.remove();
    gB.sash.remove();
    wrapEl.classList.remove("splitview");
    gB = null;
    focusedG = gA;
    if (!gA.active) activateIn(gA, WELCOME);
    else syncChrome();
  }

  function bindGroup(g) {
    const intel = bindIntel(g.input, g.editorEl, api, () => kindOf(g.active), () => projectOf(g.active));
    const language = editorCommands(g.input, api, () => kindOf(g.active) === "vyrn", () => projectOf(g.active), { open, edit, say });
    g.commands = { ...language, ...intel };
    g.input.addEventListener("focus", () => {
      focusedG = g;
      syncG(g);
      syncChrome();
    });
    g.input.addEventListener("input", () => {
      if (g.active && g.active !== WELCOME) {
        userFiles.set(g.active, g.input.value);
        persistFiles();
        if (isManifest(g.active)) askRows();
      }
      if (g !== gA) {
        g.paint();
        scheduleCheck();
      }
      syncG(g);
      find.edited(g.input);
    });
    ["keyup", "click"].forEach((ev) => g.input.addEventListener(ev, () => syncG(g)));
    g.input.addEventListener("scroll", () => {
      if (g.gutter) g.gutter.scrollTop = g.input.scrollTop;
      scrollLayer(g.input, g.layer);
      syncG(g);
    });
    bindTyping(g.input, () => editingOf(g.active), g.paint.runs);
  }

  // Shows a declaration the compiler placed: a tab's, or one of `std/`, whose text comes with it.
  function open({ file, line, col, endCol, text }) {
    if (text !== undefined && !userFiles.has(file)) library.set(file, text);
    if (focusedG.active !== file) activateIn(focusedG, file);
    reveal(focusedG.input, line, col, endCol);
    syncG(focusedG);
  }

  // Gives the file `name` the text `text`, in the editors that show it too.
  function replaceText(name, text) {
    const home = focusedG;
    for (const g of groups()) if (g.active === name) setText(g.input, text);
    userFiles.set(name, text);
    home.input.focus();
    persistFiles();
    scheduleCheck();
  }

  // Applies `{name: [[line, col, endCol, new]]}` to the project, and answers the names it edited.
  function edit(edits) {
    for (const [name, spans] of Object.entries(edits)) replaceText(name, edited(contentOf(name), spans));
    return Object.keys(edits).join(", ");
  }

  const find = bindFind(
    $("[data-play-find]", root),
    () => ({ input: focusedG.input, box: focusedG.editorEl }),
    (from, to) => {
      pick(focusedG.input, from, to);
      syncG(focusedG);
    },
  );
  const goTab = (by) => {
    const { tabs, active } = focusedG;
    if (tabs.length > 1) activateIn(focusedG, tabs[(tabs.indexOf(active) + by + tabs.length) % tabs.length]);
  };
  const press = (sel) => () => $(sel, root)?.click();
  const run = {
    run: () => runBtn.click(),
    test,
    changes: () => {
      showPane("changes");
      listChanges();
    },
    files: () => tree.focus(),
    palette: () => palette(),
    ...find,
    newFile: () => newEntryInline("file", ""),
    newFolder: () => newEntryInline("folder", ""),
    renameFile: () => userFiles.has(focusedG.active) && renameInline(null, focusedG.active),
    upload: press("[data-play-uploadinput]"),
    download: () => downloadZip(),
    share: press("[data-play-share]"),
    closeTab: () => focusedG.active && closeIn(focusedG, focusedG.active),
    nextTab: () => goTab(1),
    previousTab: () => goTab(-1),
  };
  // What the compiler answers for the editor with the focus, then what edits its text.
  for (const id of ["format", "definition", "rename", "complete", "line"]) run[id] = () => {
    focusedG.input.focus();
    focusedG.commands[id]();
  };
  for (const id of ["comment", "duplicate", "deleteLines", "moveUp", "moveDown"]) {
    run[id] = () => {
      const t = focusedG.input;
      if (t.readOnly) return;
      t.focus();
      applyEdit(t, EDITS[id](selectionOf(t, editingOf(focusedG.active))));
      syncG(focusedG);
    };
  }
  const commands = commandsIn(root);
  const goTo = (name) => {
    activateIn(focusedG, name);
    focusedG.input.focus();
  };
  // A command of the editor has nothing to act on while the Welcome page is shown.
  for (const { id, at } of commands) {
    const act = run[id];
    if (at === "editor") run[id] = () => (focusedG === gA && welcomeShown() ? undefined : act());
  }
  const palette = bindPalette(root, run, () => [...userFiles.keys()].map((name) => [name, () => goTo(name)]));
  for (const b of $$("[data-play-cmd]", root)) {
    const { id, label, keys } = commands.find((c) => c.id === b.dataset.playCmd);
    b.title = `${label} (${keys[0].replace("Arrow", "")})`;
    b.setAttribute("aria-label", b.title);
    b.addEventListener("click", run[id]);
  }

  addEventListener("keydown", (e) => {
    if (!root.isConnected || e.defaultPrevented) return;
    const command = commands.find((c) => c.keys.some((keys) => matches(keys, e)));
    if (!command) return;
    // F3 and the rest go on from the find bar as from the text.
    const inEditor = e.target === focusedG.input || e.target.closest?.("[data-play-find]");
    if (command.at === "editor" && !inEditor) return;
    e.preventDefault();
    run[command.id]();
  });
  bindGroup(gA);

  const openElsewhere = (name) => window.open(location.pathname + "#c=" + encodeSource(contentOf(name)), "_blank");

  let drag = null;
  function groupAt(x, y) {
    for (const g of groups()) {
      const r = g.main.getBoundingClientRect();
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) return g;
    }
    return null;
  }
  function beginDrag(e, name, fromG) {
    if (e.button !== 0) return;
    const sx = e.clientX;
    const sy = e.clientY;
    drag = { name, fromG, moved: false, ghost: null, target: null, index: -1, split: false };
    const move = (ev) => {
      if (!drag.moved && Math.hypot(ev.clientX - sx, ev.clientY - sy) < 5) return;
      if (!drag.moved) {
        drag.moved = true;
        drag.ghost = document.createElement("span");
        drag.ghost.className = "tabghost";
        drag.ghost.textContent = labelOf(name);
        document.body.append(drag.ghost);
        wrapEl.classList.add("dragging");
      }
      drag.ghost.style.left = ev.clientX + 8 + "px";
      drag.ghost.style.top = ev.clientY + 8 + "px";
      const over = document.elementFromPoint(ev.clientX, ev.clientY);
      const dirRow = over && over.closest ? over.closest("[data-play-files] summary") : null;
      const rootDrop = !dirRow && over && over.closest && over.closest(".ideside");
      dropDir = dirRow ? dirRow.dataset.path : rootDrop ? "" : null;
      for (const r of $$("[data-play-files] summary", root)) r.classList.toggle("dropinto", r === dirRow);
      if (dropDir !== null) {
        for (const grp of groups()) grp.main.classList.remove("dropzone");
        wrapEl.classList.remove("splitzone");
        drag.target = null;
        drag.split = false;
        return;
      }
      const g = groupAt(ev.clientX, ev.clientY);
      drag.target = g;
      drag.index = -1;
      drag.split = false;
      for (const grp of groups()) grp.main.classList.toggle("dropzone", grp === g);
      if (g) {
        const sr = g.strip.getBoundingClientRect();
        if (ev.clientY <= sr.bottom + 8) {
          drag.index = g.tabs.length;
          for (let i = 0; i < g.strip.children.length; i++) {
            const cr = g.strip.children[i].getBoundingClientRect();
            if (ev.clientX < cr.left + cr.width / 2) {
              drag.index = i;
              break;
            }
          }
        }
        if (fromG && g === fromG && drag.index >= 0) {
          const from = g.tabs.indexOf(name);
          const to = drag.index;
          if (from >= 0 && to !== from && to !== from + 1) {
            g.tabs.splice(from, 1);
            g.tabs.splice(to > from ? to - 1 : to, 0, name);
            renderTabsG(g);
          }
        }
        // The main box, not the editor: the Welcome view hides the editor, and its rectangle is empty.
        const er = g.main.getBoundingClientRect();
        drag.split = !gB && g === gA && name !== WELCOME && ev.clientX > er.left + er.width * 0.6 && ev.clientY > er.top && ev.clientY < er.bottom;
      }
      wrapEl.classList.toggle("splitzone", drag.split);
    };
    const up = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      wrapEl.classList.remove("dragging", "splitzone");
      for (const grp of groups()) grp.main.classList.remove("dropzone");
      if (drag && drag.ghost) drag.ghost.remove();
      for (const r of $$("[data-play-files] summary", root)) r.classList.remove("dropinto");
      if (drag && drag.moved) {
        if (dropDir !== null && name !== WELCOME) moveInto(name, dropDir);
        else if (drag.split) sendTo(name, ensureSplit(), fromG);
        else if (drag.target) sendTo(name, drag.target, fromG, drag.index);
        else if (fromG) activateIn(fromG, name);
      }
      dropDir = null;
      // Late, so the click that follows this pointerup still sees drag.moved.
      setTimeout(() => (drag = null));
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  }
  function sendTo(name, to, from, index) {
    if (name === WELCOME && to !== gA) return;
    if (from && from !== to) {
      const at = from.tabs.indexOf(name);
      if (at >= 0) from.tabs.splice(at, 1);
      if (from.active === name) from.active = from.tabs[at] || from.tabs[at - 1] || null;
      if (from === gA && !gA.active) {
        gA.active = WELCOME;
        gA.tabs.push(WELCOME);
        applyWelcome();
      }
      if (from === gB && !gB.tabs.length) unsplit();
      else if (from.active) {
        if (from === gA) {
          gA.input.value = contentOf(gA.active);
          if (gA.active !== WELCOME) gA.paint(true);
          applyWelcome();
        } else {
          gB.input.value = contentOf(gB.active);
          gB.paint(true);
        }
      }
    }
    if (!to.tabs.includes(name)) {
      if (index === undefined || index < 0 || index > to.tabs.length) to.tabs.push(name);
      else to.tabs.splice(index, 0, name);
    }
    activateIn(to, name);
  }
  const sendRight = (name) => sendTo(name, ensureSplit(), groups().find((g) => g.tabs.includes(name)) || null);

  // The icon of the file `name` at the start of `el`: the one its package gives it, or the one its name has.
  function paintIcon(el, name) {
    const svg = userFiles.get(rows[name]?.icon);
    if (svg) {
      el.dataset.ico = "file";
      el.style.setProperty("--ico", `url("data:image/svg+xml,${encodeURIComponent(svg)}")`);
      el.querySelector("svg")?.remove();
    } else if (parts && !el.querySelector("svg")) {
      delete el.dataset.ico;
      el.insertAdjacentHTML("afterbegin", parts.iconHtml(name));
    }
  }
  function renderTabsG(g) {
    g.strip.textContent = "";
    for (const name of g.tabs) {
      const box = document.createElement("span");
      box.className = "itab" + (name === g.active ? " on" : "");
      box.dataset.name = name;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "tname";
      btn.dataset.ico = name === WELCOME ? "home" : "file";
      if (name !== WELCOME) paintIcon(btn, name);
      btn.append(document.createTextNode(labelOf(name)));
      btn.addEventListener("pointerdown", (e) => beginDrag(e, name, g));
      btn.addEventListener("click", () => {
        if (!drag || !drag.moved) activateIn(g, name);
      });
      btn.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        const items = [
          { label: "Close", keys: "Ctrl+F4", act: () => closeIn(g, name) },
          { label: "Close others", act: () => { g.tabs = [name]; activateIn(g, name); } },
        ];
        if (name !== WELCOME) {
          items.push("-");
          if (g === gA) items.push({ label: "Split right", act: () => sendRight(name) });
          else items.push({ label: "Move left", act: () => sendTo(name, gA, gB) });
          items.push({ label: "Move to new window", act: () => openElsewhere(name) });
        }
        openMenu(e.clientX, e.clientY, items);
      });
      const close = document.createElement("button");
      close.type = "button";
      close.className = "tclose";
      close.setAttribute("aria-label", "Close " + labelOf(name));
      close.dataset.ico = "close";
      close.addEventListener("click", (e) => {
        e.stopPropagation();
        closeIn(g, name);
      });
      box.append(btn, close);
      g.strip.append(box);
    }
    if (g.crumbs) g.crumbs.textContent = g.active ? g.active.split("/").join(" \u203a ") : "";
  }

  const tree = bindTree(filesBox, () => parts, {
    files: () => [...userFiles.keys()],
    folders: () => [...folders],
    active: () => (userFiles.has(focusedG.active) ? focusedG.active : null),
    changes: () => Object.fromEntries(changed().map(([name, text]) => [name, changeOf(bases.get(name), text)])),
    icon: (row, name) => userFiles.has(rows[name]?.icon) && paintIcon(row, name),
    open: (name) => {
      if (!drag || !drag.moved) activateIn(focusedG, name);
    },
    rename: renameInline,
    drag: (e, path) => beginDrag(e, path, null),
    menu(e, row, { path, dir }) {
      e.preventDefault();
      const items = dir
        ? [
            { label: "New file", act: () => newEntryInline("file", path + "/") },
            { label: "New folder", act: () => newEntryInline("folder", path + "/") },
            "-",
          ]
        : [
            { label: "Open", act: () => activateIn(gA, path) },
            { label: "Open to the side", act: () => sendRight(path) },
            "-",
          ];
      items.push({ label: "Rename", keys: "F2", act: () => renameInline(row, path, dir) }, { label: "Delete", act: () => removeEntry(path, dir) });
      if (!dir) items.push("-", { label: "Move to new window", act: () => openElsewhere(path) });
      openMenu(e.clientX, e.clientY, items);
    },
  });
  openParts().then(
    (found) => {
      parts = found;
      const names = parts.paletteList().split("\n");
      paletteBox?.append(...names.map((name) => new Option(name[0].toUpperCase() + name.slice(1), name)));
      if (names.includes(layout.palette)) pickPalette((paletteBox.value = layout.palette));
      for (const g of groups()) {
        renderTabsG(g);
        g.paint(true);
      }
      renderFiles();
      listChanges();
    },
    () => say("The files cannot be shown: parts.wasm did not load."),
  );
  function renderFiles() {
    askRows();
    tree.draw();
  }
  filesBox.addEventListener("contextmenu", (e) => {
    if (e.target.closest("[data-path], input")) return;
    e.preventDefault();
    openMenu(e.clientX, e.clientY, [
      { label: "New file", keys: "Alt+Ins", act: () => newEntryInline("file", "") },
      { label: "New folder", act: () => newEntryInline("folder", "") },
      "-",
      { label: "Upload files", act: () => uploadInput && uploadInput.click() },
      { label: "Download project (zip)", act: downloadZip },
    ]);
  });

  function removeEntry(name, isDir) {
    if (isDir) {
      for (const f of [...userFiles.keys()]) if (f.startsWith(name + "/")) removeEntry(f, false);
      for (const d of [...folders]) if (d === name || d.startsWith(name + "/")) folders.delete(d);
    } else {
      userFiles.delete(name);
      bases.delete(name);
      for (const g of groups()) if (g.tabs.includes(name)) closeIn(g, name);
    }
    persistFiles();
    renderFiles();
  }
  function renamePath(from, to, isDir) {
    for (const [name, base] of [...bases]) {
      if (name !== from && !(isDir && name.startsWith(from + "/"))) continue;
      bases.delete(name);
      bases.set(to + name.slice(from.length), base);
    }
    if (isDir) {
      const rebuilt = new Map();
      for (const [k, v] of userFiles) rebuilt.set(k === from || k.startsWith(from + "/") ? to + k.slice(from.length) : k, v);
      setFiles(rebuilt);
      for (const d of [...folders]) if (d === from || d.startsWith(from + "/")) {
        folders.delete(d);
        folders.add(to + d.slice(from.length));
      }
      for (const g of groups()) {
        g.tabs = g.tabs.map((t) => (t.startsWith(from + "/") ? to + t.slice(from.length) : t));
        if (g.active && g.active.startsWith(from + "/")) g.active = to + g.active.slice(from.length);
      }
    } else {
      const text = userFiles.get(from);
      const rebuilt = new Map();
      for (const [k, v] of userFiles) rebuilt.set(k === from ? to : k, k === from ? text : v);
      setFiles(rebuilt);
      for (const g of groups()) {
        const i = g.tabs.indexOf(from);
        if (i >= 0) g.tabs[i] = to;
        if (g.active === from) g.active = to;
      }
    }
    persistFiles();
    for (const g of groups()) {
      renderTabsG(g);
      g.paint(true);
    }
    scheduleCheck();
    updateRunState();
    syncChrome();
  }
  function inlineField(initial, selectTo, onDone) {
    const field = document.createElement("input");
    field.className = "newname";
    field.value = initial;
    let settled = false;
    const done = (commit) => {
      if (settled) return;
      settled = true;
      const v = field.value.trim();
      field.remove();
      onDone(commit ? v : null);
    };
    field.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        // The editor has the focus next, and this key is not for it.
        e.preventDefault();
        done(true);
      }
      if (e.key === "Escape") done(false);
    });
    field.addEventListener("blur", () => done(true));
    queueMicrotask(() => {
      field.focus();
      field.setSelectionRange(0, selectTo);
    });
    return field;
  }
  function renameInline(row, name, isDir) {
    const base = labelOf(name);
    const dir = name.includes("/") ? name.slice(0, name.lastIndexOf("/") + 1) : "";
    const field = inlineField(base, isDir ? base.length : base.replace(/\.[^.]*$/, "").length, (v) => {
      if (v && v !== base && !v.includes("/")) {
        let to = dir + v;
        if (!isDir) to = freshName(withExt(to));
        renamePath(name, to, isDir);
      } else {
        renderFiles();
      }
    });
    if (row && row.isConnected) row.replaceWith(field);
    else filesBox.append(field);
  }
  function newEntryInline(kind, prefix) {
    const field = inlineField("", 0, (v) => {
      if (!v || v.includes("/")) {
        renderFiles();
        return;
      }
      if (kind === "folder") {
        folders.add(prefix + v);
        persistFiles();
        renderFiles();
        return;
      }
      const name = freshName(withExt(prefix + v));
      userFiles.set(name, "");
      bases.set(name, "");
      persistFiles();
      const g = focusedG === gB ? gB : gA;
      activateIn(g, name);
      g.input.focus();
    });
    field.placeholder = kind === "file" ? withExt("name") : "folder";
    if (prefix) tree.openFolder(prefix.slice(0, -1));
    filesBox.append(field);
  }
  for (const b of $$("[data-play-newfile]", root)) b.addEventListener("click", () => newEntryInline("file", ""));
  for (const b of $$("[data-play-newfolder]", root)) b.addEventListener("click", () => newEntryInline("folder", ""));
  for (const b of $$("[data-play-upload]", root)) b.addEventListener("click", () => uploadInput && uploadInput.click());
  for (const b of $$("[data-play-download]", root)) b.addEventListener("click", downloadZip);
  if (uploadInput) {
    uploadInput.addEventListener("change", async () => {
      let last = null;
      for (const f of uploadInput.files) {
        const name = freshName(f.name);
        addOpened(name, await f.text());
        last = name;
      }
      uploadInput.value = "";
      persistFiles();
      if (last) activateIn(focusedG === gB ? gB : gA, last);
      else renderFiles();
    });
  }

  // Adds a file whose text comes from elsewhere, which its changes are counted from.
  function addOpened(name, text) {
    userFiles.set(name, text);
    bases.set(name, text);
  }

  function downloadZip() {
    const entries = [...userFiles];
    if (!entries.length) return;
    const url = URL.createObjectURL(zipOf(entries));
    const a = document.createElement("a");
    a.href = url;
    a.download = "vyrn-project.zip";
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 2000);
  }

  for (const b of $$("[data-play-tpl]", root)) {
    b.addEventListener("click", () => {
      const id = b.dataset.playTpl;
      const e = examples.get(id);
      if (!e) return;
      // One file is named after its template; more are a folder of that name.
      const one = e.files.length === 1;
      const dir = one ? "" : freshFolder(id) + "/";
      const names = e.files.map(([file]) => (one ? freshName(withExt(id)) : dir + file));
      e.files.forEach(([, text], i) => addOpened(names[i], text));
      const name = names.find((n) => /(^|\/)main\.[^/]+$/.test(n)) || names[0];
      persistFiles();
      if (stdin && e.stdin) stdin.value = e.stdin;
      activateIn(gA, name);
    });
  }

  function bindSash(el) {
    el.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      const kind = el.dataset.playSash;
      const wr = wrapEl.getBoundingClientRect();
      const move = (ev) => {
        if (kind === "side") layout.side = Math.max(140, Math.min(480, ev.clientX - wr.left));
        else if (kind === "panel") layout.panel = Math.max(80, Math.min(wr.height - 200, wr.bottom - ev.clientY - 28));
        else if (kind === "split" && gB) {
          const a = gA.main.getBoundingClientRect();
          const b = gB.main.getBoundingClientRect();
          layout.split = Math.max(0.2, Math.min(0.8, (ev.clientX - a.left) / (b.right - a.left)));
        }
        applyLayout();
        for (const g of groups()) syncG(g);
      };
      const up = () => {
        removeEventListener("pointermove", move);
        removeEventListener("pointerup", up);
        wrapEl.classList.remove("resizing");
      };
      wrapEl.classList.add("resizing");
      addEventListener("pointermove", move);
      addEventListener("pointerup", up);
    });
  }
  for (const el of $$("[data-play-sash]", root)) bindSash(el);
  applyLayout();

  const shareHash = () => {
    const payload = { v: 1, files: [...userFiles], open: focusedG.active === WELCOME ? null : focusedG.active };
    return "p=" + encodeSource(JSON.stringify(payload));
  };

  function openShared(files, open) {
    sharedFiles = new Map(files);
    userFiles = sharedFiles;
    bases = new Map(files);
    for (const g of groups()) {
      g.tabs = [];
      g.active = null;
    }
    if (gB) unsplit();
    wrapEl.classList.add("shared");
    const first = open && sharedFiles.has(open) ? open : sharedFiles.keys().next().value;
    activateIn(gA, first || WELCOME);
  }
  function leaveShared(keep) {
    if (!isShared()) {
      wrapEl.classList.remove("shared");
      syncChrome();
      return;
    }
    const carried = keep ? [...sharedFiles] : [];
    let landed = null;
    const wasOpen = gA.active;
    const from = bases;
    sharedFiles = null;
    userFiles = myFiles;
    bases = myBases;
    for (const g of groups()) {
      g.tabs = [];
      g.active = null;
    }
    if (gB) unsplit();
    for (const [name, text] of carried) {
      const fresh = freshName(name, myFiles);
      myFiles.set(fresh, text);
      myBases.set(fresh, from.get(name) ?? "");
      if (name === wasOpen) landed = fresh;
    }
    if (carried.length) persistFiles();
    wrapEl.classList.remove("shared");
    history.replaceState(null, "", location.pathname);
    const fallback = myFiles.size ? myFiles.keys().next().value : WELCOME;
    activateIn(gA, landed || fallback);
  }
  for (const b of $$("[data-play-keep]", root)) b.addEventListener("click", () => leaveShared(true));
  for (const b of $$("[data-play-discard]", root)) b.addEventListener("click", () => leaveShared(false));

  function moveInto(name, dir) {
    if (!userFiles.has(name)) return;
    const base = labelOf(name);
    const to = freshName((dir ? dir + "/" : "") + base);
    if (to === name) return;
    renamePath(name, to, false);
    renderFiles();
  }
  let dropDir = null;
  async function takeFiles(list, dir) {
    let last = null;
    for (const f of list) {
      if (!f.name) continue;
      const name = freshName((dir ? dir + "/" : "") + f.name);
      addOpened(name, await f.text());
      last = name;
    }
    persistFiles();
    if (last) activateIn(focusedG === gB ? gB : gA, last);
    else renderFiles();
  }
  const sideEl = $(".ideside", root);
  if (sideEl) {
    sideEl.addEventListener("dragover", (e) => {
      if (!e.dataTransfer || ![...e.dataTransfer.types].includes("Files")) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
      const row = e.target.closest ? e.target.closest("[data-play-files] summary") : null;
      for (const r of $$("[data-play-files] summary", root)) r.classList.toggle("dropinto", r === row);
      sideEl.classList.add("dropping");
    });
    sideEl.addEventListener("dragleave", (e) => {
      if (e.target === sideEl) sideEl.classList.remove("dropping");
    });
    sideEl.addEventListener("drop", (e) => {
      if (!e.dataTransfer || !e.dataTransfer.files.length) return;
      e.preventDefault();
      sideEl.classList.remove("dropping");
      const row = e.target.closest ? e.target.closest("[data-play-files] summary") : null;
      for (const r of $$("[data-play-files] summary", root)) r.classList.remove("dropinto");
      takeFiles(e.dataTransfer.files, row ? row.dataset.path : "");
    });
  }

  const onPlayReady = () => {
    askRows();
    for (const g of groups()) {
      g.paint(true);
      syncG(g);
    }
    updateRunState();
  };

  function bindMinimap(g) {
    if (!g.minimap) return;
    const jump = (e) => {
      const rect = g.minimap.getBoundingClientRect();
      const mapH = Math.min(rect.height, g.mmtext ? g.mmtext.scrollHeight : rect.height);
      const frac = Math.max(0, Math.min(1, (e.clientY - rect.top) / mapH));
      g.input.scrollTop = frac * g.input.scrollHeight - g.input.clientHeight / 2;
      syncG(g);
    };
    g.minimap.addEventListener("pointerdown", (e) => {
      jump(e);
      e.preventDefault();
    });
    g.minimap.addEventListener("pointermove", (e) => {
      if (e.buttons & 1) jump(e);
    });
  }
  bindMinimap(gA);

  function firstLight() {
    const session = read(KEY_SESSION, null);
    const project = projectFromHash();
    if (project) {
      openShared(project.files, project.open);
      return;
    }
    if (location.hash.startsWith("#c=") && input.value) {
      openShared([[withExt("shared"), input.value]]);
      return;
    }
    if (session && session.a) {
      const keep = (t) => t === WELCOME || userFiles.has(t);
      gA.tabs = (session.a.tabs || []).filter(keep);
      if (session.b && session.b.tabs && session.b.tabs.some(keep)) {
        ensureSplit();
        gB.tabs = session.b.tabs.filter(keep);
        const bActive = keep(session.b.active) && gB.tabs.includes(session.b.active) ? session.b.active : gB.tabs[0];
        if (bActive) activateIn(gB, bActive);
        else unsplit();
      }
      const aActive = keep(session.a.active) && gA.tabs.includes(session.a.active) ? session.a.active : gA.tabs[0];
      activateIn(gA, aActive || WELCOME);
      if (session.focused === "b" && gB) {
        focusedG = gB;
        gB.input.focus();
      }
      return;
    }
    if (userFiles.size) activateIn(gA, userFiles.keys().next().value);
    else activateIn(gA, WELCOME);
  }
  queueMicrotask(firstLight);

  addEventListener("pageshow", (e) => {
    // A mount that soft navigation detached keeps this listener; only the live one wakes.
    if (!e.persisted || !root.isConnected) return;
    if (!focusedG.active) firstLight();
    startCompiler();
  });

  // The colours of a file the compiler does not read, or null while they cannot be known.
  const inksOf = (textarea, text) => {
    const name = groups().find((g) => g.input === textarea)?.active;
    return parts && name ? JSON.parse(parts.inksJson(name, text)) : null;
  };

  return { inksOf, srcHost: () => focusedG.input, painterAt: (textarea) => groups().find((g) => g.input === textarea)?.paint, project: () => projectOf(focusedG.active), kindOf: async (textarea) => (await askRows())[groups().find((g) => g.input === textarea)?.active]?.kind ?? "", onPlayReady, shareHash, showPane, showChanges: listChanges };
}
