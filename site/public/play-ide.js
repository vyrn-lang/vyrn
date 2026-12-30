// The playground: the projects, the tabs and the editors, and what the views beside them show.
import { $, $$ } from "./dom.js";
import { editorIn } from "./play-editor.js";
import { lineHtml, paintLines } from "./play-paint.js";
import { encodeSource, projectFromHash } from "./play-share.js";
import { zipOf } from "./play-zip.js";
import { EDITS, pairAt } from "./play-keys.js";
import { openMenu } from "./play-menu.js";
import { askName, edited, editorCommands, indexOf, lineCol, pick, reveal, setText } from "./play-edit.js";
import { bindPalette, commandsIn, matches } from "./play-commands.js";
import { bindFind } from "./play-find.js";
import { bindChanges, bindTree, openParts, parentsOf } from "./play-parts.js";
import { bindGit, bindSearch, drawOutline } from "./play-views.js";
import { arrive, begin, changesOf, commit, projectOf as newProjectOf, Store, treeOf, uncommit } from "./play-projects.js";
import { linkOf, Packages, Repo, RepoError } from "./play-repo.js";

const KEY_LAYOUT = "vyrn.play.layout.v1";
// A tab that is no file: the start page, a file's changes, or a commit.
const PAGE = "page:";
const WELCOME = PAGE + "welcome";
const DIFF = PAGE + "diff:";
const COMMIT = PAGE + "commit:";
const isPage = (name) => name.startsWith(PAGE);
// The width of the bar of views.
const RAIL = 48;
const SAVE_DELAY_MS = 300;
// A folder of a repository with no more files than this is loaded whole. Of a larger one, only what is opened, and what
// that imports.
const WHOLE = 200;

const makeGroup = (els) => Object.assign({ tabs: [], active: null, docs: new Map(), symbols: [] }, els);
// A name typed without an extension gets this one.
const NEW_EXT = ".vyrn";
const withExt = (name) => (/\.[^.]+$/.test(name) ? name : name + NEW_EXT);
const isManifest = (name) => /(^|\/)vyrn\.json$/.test(name);
const isMain = (name) => /(^|\/)main\.[^/]+$/.test(name);

function readLayout() {
  try {
    return JSON.parse(localStorage.getItem(KEY_LAYOUT)) ?? {};
  } catch (err) {
    return {};
  }
}

function bindProblems(root, diagPane) {
  const ptabs = $$("[data-play-ptab]", root);
  const panes = $$("[data-play-pane]", root);
  const badge = $("[data-play-badge]", root);
  const errsEl = $("[data-play-errs]", root);
  const noprob = $("[data-play-noprob]", root);
  const showPane = (k) => {
    for (const t of ptabs) t.setAttribute("aria-selected", String(t.dataset.playPtab === k));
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
    const onProblems = ptabs.some((t) => t.dataset.playPtab === "problems" && t.getAttribute("aria-selected") === "true");
    if (!n && onProblems) showPane("output");
  };
  new MutationObserver(syncProblems).observe(diagPane, { childList: true, attributes: true, attributeFilter: ["hidden"] });
  syncProblems();
  return showPane;
}

export function mountIde(root, core) {
  let parts = null;
  const { input, intelOf, editor, runBtn, stdin, diagPane, paint, painterOf, scheduleCheck, ready, startCompiler, api, test, say } = core;
  const showPane = bindProblems(root, diagPane);
  const tabsBox = $("[data-play-tabs]", root);
  const filesBox = $("[data-play-files]", root);
  const wrapEl = $(".idewrap", root);
  if (!tabsBox || !filesBox || !wrapEl) return null;
  const lncol = $("[data-play-lncol]", root);
  const crumbs = $("[data-play-crumbs]", root);
  const kindEl = $("[data-play-kind]", root);
  const welcomeEl = $("[data-play-welcome]", root);
  const homeBtn = $('.railbtn[data-play-cmd="start"]', root);
  const diffEl = $("[data-play-diff]", root);
  const uploadInput = $("[data-play-uploadinput]", root);
  const projectBtn = $("[data-play-project]", root);
  const narrow = matchMedia("(max-width: 900px)");

  // The project that is open. One that came from an example or a link is stored once the reader changes it.
  const store = new Store(localStorage);
  let project = newProjectOf("");
  let stored = false;
  let head = new Map();
  let saveTimer = 0;
  // The files of `std/` a jump opened, by name: read-only tabs, in no project.
  const library = new Map();
  const layout = Object.assign({ side: 248, panel: 200, split: 0.5, beside: false, palette: "", view: "files", sideOff: false, panelOff: false, hints: true, lenses: true, glyphs: true }, readLayout());

  // The repository of each project that is one.
  const repos = new WeakMap();
  const repo = () => repos.get(project);
  // The files of the repository that are not loaded.
  const unread = () => repo()?.files.filter((name) => !project.commits[0].files.has(name)) ?? [];
  // Those in the folder that was opened.
  const unreadHere = () => unread().filter((name) => name.startsWith(repo().folder));
  const taken = (name) => project.files.has(name) || Boolean(repo()?.known.has(name) && !project.commits[0].files.has(name));

  // Loads files of the repository. Answers why the last of those that did not come did not, or "".
  async function bring(names, p = project) {
    const from = repos.get(p);
    let why = "";
    const missing = names.filter((name) => from?.known.has(name) && !p.commits[0].files.has(name));
    if (!missing.length) return why;
    await Promise.all(
      missing.map(async (name) => {
        try {
          const text = await from.text(name);
          if (text === null) why = `${name} is not text.`;
          else if (!p.commits[0].files.has(name)) arrive(p, name, text);
        } catch (err) {
          if (!(err instanceof RepoError)) throw err;
          why = err.message;
        }
      }),
    );
    if (p !== project) return why;
    head = treeOf(project);
    syncChrome();
    return why;
  }
  // Does `act` once the file `name`, or what the folder holds, is loaded.
  async function withFile(name, act, isDir) {
    const p = project;
    const names = isDir ? unread().filter((f) => f.startsWith(name + "/")) : [name];
    if (names.length > WHOLE) return say(`${name} holds ${names.length} files that are not loaded, too many to change here.`);
    const why = await bring(names);
    if (p !== project) return;
    if (why) say(why);
    if (isDir ? !why : project.files.has(name) || isPage(name)) act();
  }
  // What a search or a zip leaves out, or "".
  const leftOut = () => {
    const n = unreadHere().length;
    return n ? ` ${n} more files are not loaded.` : "";
  };

  // The reader changed the project.
  function touch() {
    if (!stored) {
      stored = true;
      showAddress();
    }
    persist();
  }
  function persist() {
    if (!stored) return;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(save, SAVE_DELAY_MS);
  }
  function save() {
    clearTimeout(saveTimer);
    if (!stored) return;
    project.session = { a: { tabs: gA.tabs, active: gA.active }, b: gB ? { tabs: gB.tabs, active: gB.active } : null, focused: focusedG === gB ? "b" : "a" };
    if (!store.save(project)) say("Not saved: this browser has no room left for the project.");
    else if (store.list.current !== project.id) store.open(project.id);
  }
  addEventListener("pagehide", save);

  function applyLayout() {
    wrapEl.style.setProperty("--side-w", (layout.sideOff ? 0 : layout.side) + "px");
    wrapEl.style.setProperty("--panel-h", layout.panel + "px");
    wrapEl.style.setProperty("--split-a", layout.split + "fr");
    wrapEl.style.setProperty("--split-b", 1 - layout.split + "fr");
    wrapEl.classList.toggle("noside", layout.sideOff);
    wrapEl.classList.toggle("nopanel", layout.panelOff);
    pressRail();
    try {
      localStorage.setItem(KEY_LAYOUT, JSON.stringify(layout));
    } catch (err) {}
  }

  function freshName(base) {
    if (!taken(base)) return base;
    const m = base.match(/^(.*?)(\.[^./]*)?$/);
    const stem = m[1];
    const ext = m[2] || "";
    for (let i = 2; ; i++) {
      const name = stem + "-" + i + ext;
      if (!taken(name)) return name;
    }
  }

  const groupOf = (main) => ({
    editorEl: $(".editor", main),
    minimap: $(".minimap", main),
    mmtext: $(".mmtext", main),
    mmview: $(".mmview", main),
    main,
  });
  const gA = makeGroup({ ...groupOf($(".idemain", root)), paint, strip: tabsBox, input, runBtn });
  let gB = null;
  let focusedG = gA;

  // What the compiler says of each file, by path: the kind it reads it as, its language's name and its icon. The names
  // and the manifests decide it, so only a change to those asks again.
  let rows = {};
  let asked = { key: null, answer: null };
  function askRows() {
    if (!api()) return Promise.resolve(rows);
    const request = () => ({ files: Object.fromEntries([...unreadHere().map((name) => [name, ""]), ...library, ...project.files].map(([name, text]) => [name, isManifest(name) ? text : ""])) });
    const key = JSON.stringify(request());
    if (asked.key === key) return asked.answer;
    const mine = { key, answer: null };
    mine.answer = api()
      .files(asking(request))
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
  // The compiler names its own languages and those of a project, and the components the rest.
  const languageOf = (name) => (!rows[name] ? "" : (rows[name].name ?? parts?.languageName(name) ?? ""));
  const editingOf = (name) => rows[name]?.editing ?? null;

  function updateRunState() {
    const busy = runBtn.dataset.state === "busy";
    for (const g of groups()) {
      if (!g.runBtn) continue;
      const want = !ready() || busy || !g.active || isPage(g.active) || kindOf(g.active) !== "vyrn" || g.input.readOnly;
      // Only on change: the observer below watches this button, so every write re-enters here.
      if (g.runBtn.disabled !== want) g.runBtn.disabled = want;
    }
  }
  new MutationObserver(updateRunState).observe(runBtn, { attributes: true, attributeFilter: ["disabled", "data-state"] });
  // The tab `name` and every file, as play.wasm reads a project.
  const projectOf = (name) => asking(() => ({ path: !name || isPage(name) ? "" : name, files: Object.fromEntries(project.files) }));
  const packages = new Packages();
  // The packages each project has read, by their hash.
  const packagesOf = new WeakMap();
  // What `request` makes, with the packages, the files that are not loaded, and how to load those a call reads. `lost`
  // did not come.
  function asking(request, lost = new Set(), read = packagesOf.get(project) ?? {}) {
    const p = project;
    return {
      ...request(),
      packages: read,
      absent: unread().filter((name) => !lost.has(name)),
      async bring({ needs: names, packages: wanted }) {
        const why = await bring(names, p);
        const came = wanted.length ? await hosts().then((all) => Promise.all(wanted.map(async (one) => [one.sha256, await packages.get(one, all)]))) : [];
        // One that did not come is asked for again by the next call.
        packagesOf.set(p, { ...packagesOf.get(p), ...Object.fromEntries(came.filter(([, one]) => !one.error)) });
        if (p !== project) throw new Error("Another project is open.");
        if (why) say(why);
        return asking(request, new Set([...lost, ...names.filter((name) => !p.files.has(name))]), { ...read, ...Object.fromEntries(came) });
      },
    };
  }
  const contentOf = (name) => project.files.get(name) ?? library.get(name) ?? "";
  const isLibrary = (name) => !project.files.has(name) && library.has(name);
  const groups = () => (gB ? [gA, gB] : [gA]);

  // The way to a file, of its changes too. The start page and a commit have only the name on their tab.
  const crumbsOf = (name) => (isPage(fileOf(name)) ? [] : [project.name, ...fileOf(name).split("/")]);
  const fileOf = (name) => (name.startsWith(DIFF) ? name.slice(DIFF.length) : name);
  function labelOf(name) {
    if (name === WELCOME) return "Welcome";
    if (name.startsWith(DIFF)) return labelOf(name.slice(DIFF.length)) + " (changes)";
    if (name.startsWith(COMMIT)) return commitOf(name) ? `${commitOf(name).id} ${commitOf(name).message}` : "Commit";
    return name.slice(name.lastIndexOf("/") + 1);
  }
  const commitOf = (page) => project.commits.find((c) => COMMIT + c.id === page);

  // What follows the text and the carets of an editor.
  function syncG(g) {
    const ed = g.input;
    const { value: text, selections } = ed;
    const brackets = editingOf(g.active)?.brackets ?? [];
    const pair = ed.selectionStart === ed.selectionEnd ? pairAt(text, ed.selectionStart, brackets, ed.spans) : null;
    ed.mark("pair", (pair ?? []).map((at) => [at, at + 1, "pair"]));
    if (g === focusedG && lncol) {
      const { line, col } = lineCol(text, selections.at(-1).head);
      const picked = ed.selectionEnd - ed.selectionStart;
      lncol.textContent = selections.length > 1 ? `${selections.length} cursors` : `Ln ${line}, Col ${col}${picked ? ` (${picked} selected)` : ""}`;
    }
  }
  function syncMap(g) {
    if (g.mapped !== g.input.spans) paintLines(g.mmtext, lineHtml(g.input.value, (g.mapped = g.input.spans)));
    const [all, seen, map] = [g.input.scrollHeight, g.input.clientHeight, g.mmtext.scrollHeight];
    // The map of a long text slides as the text scrolls.
    const slide = Math.max(0, map - g.minimap.clientHeight) * (g.input.scrollTop / Math.max(1, all - seen));
    g.mmtext.style.transform = `translateY(${-slide}px)`;
    g.mmview.style.top = (g.input.scrollTop / all) * map - slide + "px";
    g.mmview.style.height = Math.max(12, (seen / all) * map) + "px";
  }

  function syncChrome() {
    projectBtn.querySelector("span").textContent = project.name;
    showPageLink();
    showAddress();
    projectBtn.title = stored ? "Stored in this browser" : "Stored in this browser once you change it";
    drawCrumbs(crumbs, focusedG.active);
    if (kindEl) named(kindEl, focusedG.active, languageOf(focusedG.active));
    drawSymbols();
    renderFiles();
    persist();
  }

  // The link to the file in sight on the repository's host, or to the repository.
  const pageLink = $("[data-play-page]", root);
  function showPageLink() {
    const from = repo();
    pageLink.hidden = !from;
    if (!from) return;
    pageLink.href = from.page(focusedG.active);
    pageLink.lastElementChild.textContent = `Open on ${from.host.name}`;
    pageLink.title = pageLink.href;
  }

  const bare = (url) => url.replace("https://", "");
  // Puts `hash` in the page's address. `copy` is the stored project it stands for, which a reload opens. Another tab
  // opens what the address says.
  const setAddress = (hash, copy) => history.replaceState({ ...history.state, copy }, "", hash ? "#" + hash : location.pathname);
  // The address of the page is the link to the repository's file in sight.
  function showAddress() {
    const from = repo();
    if (!from) return stored && setAddress("");
    // Only this link holds the edits of a shared copy that the reader has not changed.
    if (!stored && location.hash.startsWith("#p=")) return;
    const name = focusedG.active;
    const own = !from.known.has(name) && project.files.has(name);
    const url = from.known.has(name) && name !== from.first ? from.address(name) : project.from;
    setAddress(own ? "" : "open=" + bare(url), stored ? project.id : undefined);
  }

  // Shows `name` in the group: a file's text in its editor, or a page in its place.
  function display(g, name) {
    const page = isPage(name);
    if (g === gA) {
      welcomeEl.hidden = name !== WELCOME;
      homeBtn.toggleAttribute("aria-current", name === WELCOME);
      diffEl.hidden = !page || name === WELCOME;
      g.editorEl.hidden = page;
      if (name === WELCOME) drawRecent();
    }
    if (page) return drawPage();
    const kept = g.docs.get(name);
    if (kept?.text === contentOf(name)) g.input.state = kept;
    else g.input.value = contentOf(name);
    g.input.readOnly = isLibrary(name);
    g.paint();
    scheduleCheck();
  }

  const pageShown = () => isPage(gA.active ?? WELCOME);
  runBtn.addEventListener(
    "click",
    (e) => {
      if (focusedG === gA && pageShown()) e.stopImmediatePropagation();
    },
    { capture: true },
  );

  function activateIn(g, name) {
    if (isPage(name)) g = gA;
    else if (!project.files.has(name) && !library.has(name)) return;
    if (g.active && !isPage(g.active)) g.docs.set(g.active, g.input.state);
    if (!g.tabs.includes(name)) g.tabs.push(name);
    g.active = name;
    focusedG = g;
    g.symbols = [];
    display(g, name);
    for (const grp of groups()) renderTabsG(grp);
    $(".itab.on", g.strip)?.scrollIntoView({ block: "nearest", inline: "nearest" });
    syncG(g);
    find.edited(g.input);
    syncChrome();
    updateRunState();
    showEdits(g);
    git.draw();
  }

  // ----- What changed since the last commit.

  let marks = new Map();
  const changes = () => changesOf(head, project.files);

  // The bars beside the lines a file added or changed.
  function showEdits(g) {
    const base = head.get(g.active);
    const on = parts && base !== undefined && base !== g.input.value;
    g.input.gutterMarks("edited", new Set(on ? parts.newLines(base, g.input.value).split(",").filter(Boolean).map(Number) : []));
  }

  const drawDiff = bindChanges(diffEl, () => parts, {
    icon: (name) => ownIcon(name),
    go(name, line) {
      activateIn(gA, name);
      reveal(gA.input, line, 1, 1);
    },
    restore(name, text) {
      replaceText(name, text);
      say(`Restored ${name}`);
      listChanges();
    },
  });
  let drawn = null;
  function drawPage() {
    const name = gA.active;
    if (!parts || !name || !isPage(name) || name === WELCOME) return;
    const made = commitOf(name);
    const before = made && project.commits[project.commits.indexOf(made) - 1];
    const rows = made ? changesOf(before ? treeOf(project, before) : new Map(), treeOf(project, made)) : changes().filter((c) => DIFF + c.name === name);
    const state = JSON.stringify([name, layout.beside, rows]);
    if (state === drawn) return;
    drawn = state;
    drawDiff(rows, layout.beside, !made);
  }

  // Counts what changed, and marks it in the gutters, the tabs, the tree and source control.
  function listChanges() {
    const rows = changes();
    const badge = $("[data-play-changed]", root);
    badge.textContent = rows.length;
    badge.hidden = !rows.length;
    for (const g of groups()) showEdits(g);
    const next = new Map(rows.map(({ name, change }) => [name, change]));
    if (JSON.stringify([...next]) !== JSON.stringify([...marks])) {
      marks = next;
      for (const g of groups()) renderTabsG(g);
      renderFiles();
      git.draw();
    }
    drawPage();
    showPreview();
  }

  const git = bindGit($('[data-play-view="git"]', root), {
    changes,
    icon: fileIcon,
    commits: () => project.commits,
    shown: () => (gA.active?.startsWith(DIFF) ? gA.active.slice(DIFF.length) : commitOf(gA.active ?? "")?.id),
    diff: (name) => (activateIn(gA, DIFF + name), drawer(false)),
    show: (c) => (activateIn(gA, COMMIT + c.id), drawer(false)),
    open: (name) => (activateIn(focusedG, name), drawer(false)),
    commit(message) {
      const names = changes().map((c) => c.name);
      const made = commit(project, message || (names.length === 1 ? `Change ${names[0]}` : `Change ${names.length} files`), names);
      headMoved();
      say(`Committed ${made.id}`);
    },
    discard(name) {
      const was = head.get(name);
      if (was !== undefined) return project.files.has(name) ? (replaceText(name, was), listChanges()) : (project.files.set(name, was), touch(), listChanges());
      const at = document.activeElement.getBoundingClientRect();
      openMenu(at.left, at.bottom, [{ label: `Delete ${name}, which no commit holds`, act: () => removeEntry(name, false) }, { label: "Keep it", act: () => {} }]);
    },
    menu(e, c) {
      e.preventDefault();
      const items = [{ label: "Show its changes", act: () => activateIn(gA, COMMIT + c.id) }, { label: "Bring its files back", act: () => bringBack(c) }];
      if (c === project.commits.at(-1) && !(project.repo && c === project.commits[0])) items.push({ label: "Undo this commit, keep its changes", act: () => (uncommit(project), headMoved()) });
      openMenu(e.clientX, e.clientY, items);
    },
  });
  function headMoved() {
    head = treeOf(project);
    touch();
    // A change or a commit that is gone has no page.
    for (const name of [...gA.tabs]) if ((name.startsWith(DIFF) && !changes().some((c) => DIFF + c.name === name)) || (name.startsWith(COMMIT) && !commitOf(name))) closeIn(gA, name);
    listChanges();
    git.draw();
  }
  // The files as the commit `c` had them, as a change that is not committed yet.
  function bringBack(c) {
    const tree = treeOf(project, c);
    for (const name of [...project.files.keys()]) if (!tree.has(name)) removeEntry(name, false);
    for (const [name, text] of tree) replaceText(name, text);
    listChanges();
    say(`The files are as in ${c.id}`);
  }

  // The page a Markdown file writes, or the files of a patch, for the file that is open.
  const previewTab = $('[data-play-ptab="preview"]', root);
  const previewPane = $('[data-play-pane="preview"]', root);
  let previewed = null;
  function showPreview() {
    if (!parts || !previewTab) return;
    const name = focusedG.active ?? "";
    const has = !isPage(name) && parts.previewHtml(name, "", false) !== "";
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
      applyLayout();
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
    applyLayout();
  });

  function closeIn(g, name) {
    const at = g.tabs.indexOf(name);
    if (at < 0) return;
    g.docs.delete(name);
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
      '<button type="button" class="btn ib primary" data-ico="play" disabled="disabled" aria-label="Run (Ctrl+Enter)" title="Run (Ctrl+Enter)"></button></div>' +
      '<div class="idecrumbs" aria-hidden="true"></div>' +
      '<div class="editor"><pre hidden><code></code></pre><textarea aria-label="Vyrn source, second editor group"></textarea>' +
      '<div class="minimap" aria-hidden="true"><pre class="mmtext"></pre><div class="mmview"></div></div></div>';
    gA.main.after(sash, wrap);
    wrapEl.classList.add("splitview");
    const second = editorIn($("textarea", wrap), $("code", wrap));
    gB = makeGroup({ ...groupOf(wrap), paint: painterOf(second), strip: $(".idetabs", wrap), input: second, crumbs: $(".idecrumbs", wrap), sash, runBtn: $(".btn.ib", wrap) });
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
    gB.intel.commands.close();
    gB = null;
    focusedG = gA;
    if (!gA.active) activateIn(gA, WELCOME);
    else syncChrome();
  }

  // Puts the caret on a step of a proof, whose goal the pane lists.
  function goStep(ed, at) {
    ed.focus();
    pick(ed, at, at);
    layout.panelOff = false;
    applyLayout();
    $('[data-play-ptab="why"]', root).click();
  }

  function bindGroup(g) {
    const ed = g.input;
    g.intel = intelOf(ed, () => !isPage(g.active ?? WELCOME) && kindOf(g.active) === "vyrn", () => projectOf(g.active));
    const language = editorCommands(ed, api, () => kindOf(g.active) === "vyrn", () => projectOf(g.active), { open, edit, say, listPlaces });
    g.commands = { ...language, ...g.intel.commands };
    ed.language = () => editingOf(g.active);
    applyHints(ed);
    ed.addEventListener("lens", ({ detail: { act, name, to } }) => {
      focusedG = g;
      if (act === "run") runBtn.click();
      else if (act === "tests") test();
      else if (act === "test") test(name);
      else if (act === "theorem") goStep(ed, to);
      else language.references(to);
    });
    ed.addEventListener("focus", () => {
      focusedG = g;
      syncG(g);
      syncChrome();
      scheduleCheck();
    });
    ed.addEventListener("input", () => {
      if (g.active && !isPage(g.active) && project.files.get(g.active) !== ed.value) {
        project.files.set(g.active, ed.value);
        touch();
        if (isManifest(g.active)) askRows();
        // The other editor may show the same file.
        for (const other of groups()) if (other !== g && other.active === g.active) setText(other.input, ed.value);
      }
      if (g !== gA) {
        g.paint();
        scheduleCheck();
      }
      syncG(g);
      find.edited(ed);
    });
    ed.addEventListener("select", () => syncG(g));
    ed.addEventListener("draw", () => syncMap(g));
  }

  // Shows a declaration the compiler placed: a tab's, or one of `std/`, whose text comes with it.
  function open({ file, line, col, endCol, text }) {
    if (text !== undefined && !project.files.has(file)) library.set(file, text);
    if (focusedG.active !== file) activateIn(focusedG, file);
    reveal(focusedG.input, line, col, endCol);
  }

  // Gives the file `name` the text `text`, in the editors that show it too.
  function replaceText(name, text) {
    for (const g of groups()) if (g.active === name) setText(g.input, text);
    project.files.set(name, text);
    touch();
    scheduleCheck();
  }

  // Applies `{name: [[line, col, endCol, new]]}` to the project, and answers the names it edited.
  function edit(edits) {
    for (const [name, spans] of Object.entries(edits)) replaceText(name, edited(contentOf(name), spans));
    listChanges();
    return Object.keys(edits).join(", ") + (leftOut() && "." + leftOut());
  }

  const find = bindFind($("[data-play-find]", root), () => ({ input: focusedG.input, box: focusedG.editorEl }), (from, to) => pick(focusedG.input, from, to));

  // ----- The views of the side bar.

  const goPlace = (name, from, to) => {
    activateIn(focusedG, name);
    pick(focusedG.input, from, to);
    focusedG.input.focus();
    drawer(false);
  };
  const search = bindSearch($('[data-play-view="search"]', root), { files: () => project.files, leftOut, go: goPlace, icon: fileIcon });
  // Lists `{file: [[line, col, endCol]]}` where a search lists what it found.
  function listPlaces(files) {
    showView("search");
    search.list(Object.entries(files).map(([name, rows]) => {
      const text = contentOf(name);
      return { name, text, spans: rows.map(([line, col, end]) => [indexOf(text, line, col), indexOf(text, line, end)]) };
    }));
  }
  const symbolsBox = $("[data-play-symbols]", root);
  const goSymbol = (line, col) => (reveal(focusedG.input, line, col, col), drawer(false));
  function drawSymbols() {
    drawOutline(symbolsBox, focusedG.symbols, goSymbol);
  }

  const sideShown = () => (narrow.matches ? wrapEl.classList.contains("drawer") : !layout.sideOff);
  // The icon of the view in sight looks pressed.
  function pressRail() {
    for (const b of $$("[data-play-rail]", root)) b.setAttribute("aria-pressed", String(sideShown() && b.dataset.playRail === layout.view));
  }
  narrow.addEventListener("change", pressRail);
  function drawer(on) {
    wrapEl.classList.toggle("drawer", on && narrow.matches);
    pressRail();
  }
  function showView(id) {
    layout.view = id;
    layout.sideOff = false;
    for (const v of $$("[data-play-view]", root)) v.hidden = v.dataset.playView !== id;
    drawer(true);
    applyLayout();
    if (id === "git") git.draw();
  }
  function toggleSide(id) {
    if (!sideShown() || layout.view !== id) return showView(id);
    drawer(false);
    layout.sideOff = !narrow.matches;
    applyLayout();
  }
  for (const b of $$("[data-play-rail]", root)) b.addEventListener("click", () => toggleSide(b.dataset.playRail));

  const goTab = (by) => {
    const { tabs, active } = focusedG;
    if (tabs.length > 1) activateIn(focusedG, tabs[(tabs.indexOf(active) + by + tabs.length) % tabs.length]);
  };
  function applyHints(ed) {
    ed.without = new Set([...(layout.hints ? [] : ["type", "move"]), ...(layout.lenses ? [] : ["lens"]), ...(layout.glyphs ? [] : ["cost"])]);
  }
  function toggleHints(which) {
    layout[which] = !layout[which];
    applyLayout();
    for (const g of groups()) applyHints(g.input);
  }
  const press = (sel) => () => $(sel, root)?.click();
  // The next problem of the file after the caret, around its end.
  function nextProblem() {
    const at = lineCol(focusedG.input.value, focusedG.input.selectionStart);
    const list = focusedG.intel.list();
    const next = list.find((d) => d.line > at.line || (d.line === at.line && d.col > at.col)) ?? list[0];
    if (!next) return say("No problems in this file");
    reveal(focusedG.input, next.line, Math.max(1, next.col), Math.max(1, next.col));
    focusedG.commands.hover();
  }
  const run = {
    run: () => runBtn.click(),
    test,
    git: () => (showView("git"), git.focus()),
    search: () => {
      const { value, selectionStart: a, selectionEnd: b } = focusedG.input;
      showView("search");
      search.focus(focusedG.input.focused && a < b && !value.slice(a, b).includes("\n") ? value.slice(a, b) : "");
    },
    files: () => (showView("files"), tree.focus()),
    start: () => {
      drawer(false);
      activateIn(gA, WELCOME);
      // A touch keyboard would cover the examples.
      if (!narrow.matches) exampleField.focus();
    },
    sidebar: () => toggleSide(layout.view),
    panel: () => {
      layout.panelOff = !layout.panelOff;
      applyLayout();
    },
    hints: () => toggleHints("hints"),
    lenses: () => toggleHints("lenses"),
    glyphs: () => toggleHints("glyphs"),
    palette: () => palette(),
    symbols: () => palette(focusedG.symbols.map(([name, , line, col]) => [name, () => goSymbol(line, col)])),
    nextProblem,
    ...find,
    newFile: () => newEntryInline("file", ""),
    newFolder: () => newEntryInline("folder", ""),
    renameFile: () => project.files.has(focusedG.active) && renameInline(null, focusedG.active),
    newProject: () => openNew(),
    openRepository: () => {
      drawer(false);
      activateIn(gA, WELCOME);
      addressField.focus();
    },
    openProject: () => palette(store.rows().map((r) => [r.name, () => openStored(r.id)])),
    upload: press("[data-play-uploadinput]"),
    download: () => downloadZip(),
    share: press("[data-play-share]"),
    closeTab: () => focusedG.active && closeIn(focusedG, focusedG.active),
    nextTab: () => goTab(1),
    previousTab: () => goTab(-1),
  };
  // What the compiler answers for the editor with the focus, then what edits its text.
  for (const id of ["format", "definition", "references", "rename", "complete", "signature", "hover", "quickFix", "line"]) run[id] = () => {
    focusedG.input.focus();
    focusedG.commands[id]();
  };
  for (const id of ["comment", "copyUp", "copyDown", "deleteLines", "moveUp", "moveDown"]) run[id] = () => (focusedG.input.focus(), focusedG.input.each(EDITS[id]));
  for (const id of ["undo", "redo", "addNext", "addAll", "addAbove", "addBelow", "selectLine"]) run[id] = () => (focusedG.input.focus(), focusedG.input[id]());
  const commands = commandsIn(root);
  const goTo = (name) =>
    withFile(name, () => {
      activateIn(focusedG, name);
      focusedG.input.focus();
    });
  // A command of the editor has nothing to act on while a page is shown.
  for (const { id, at } of commands) {
    const act = run[id];
    if (at === "editor") run[id] = () => (focusedG === gA && pageShown() ? undefined : act());
  }
  const palette = bindPalette(root, run, () => [...project.files.keys(), ...unreadHere()].map((name) => [name, () => goTo(name)]), (el, name) => project.files.has(name) && fileIcon(el, name));
  for (const b of $$("[data-play-cmd]", root)) {
    const { id, label, keys } = commands.find((c) => c.id === b.dataset.playCmd);
    b.title = label + (keys.length ? ` (${keys[0].replace("Arrow", "")})` : "");
    b.setAttribute("aria-label", b.title);
    b.addEventListener("click", () => run[id]());
  }

  addEventListener("keydown", (e) => {
    if (!root.isConnected || e.defaultPrevented) return;
    const command = commands.find((c) => c.keys.some((keys) => matches(keys, e)));
    if (!command) return;
    // F3 and the rest go on from the find bar as from the text.
    const inEditor = focusedG.input.contains(e.target) || e.target.closest?.("[data-play-find]");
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
        drag.split = !gB && g === gA && !isPage(name) && ev.clientX > er.left + er.width * 0.6 && ev.clientY > er.top && ev.clientY < er.bottom;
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
        const [dir, { split, target, index }] = [dropDir, drag];
        withFile(name, () => {
          if (dir !== null && !isPage(name)) moveInto(name, dir);
          else if (split) sendTo(name, ensureSplit(), fromG);
          else if (target) sendTo(name, target, fromG, index);
          else if (fromG) activateIn(fromG, name);
        });
      }
      dropDir = null;
      // Late, so the click that follows this pointerup still sees drag.moved.
      setTimeout(() => (drag = null));
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  }
  function sendTo(name, to, from, index) {
    if (isPage(name) && to !== gA) return;
    if (from && from !== to) {
      const at = from.tabs.indexOf(name);
      if (at >= 0) from.tabs.splice(at, 1);
      if (from.active === name) from.active = from.tabs[at] || from.tabs[at - 1] || null;
      if (from === gA && !gA.active) {
        gA.active = WELCOME;
        gA.tabs.push(WELCOME);
        display(gA, WELCOME);
      }
      if (from === gB && !gB.tabs.length) unsplit();
      else if (from.active) {
        display(from, from.active);
      }
    }
    if (!to.tabs.includes(name)) {
      if (index === undefined || index < 0 || index > to.tabs.length) to.tabs.push(name);
      else to.tabs.splice(index, 0, name);
    }
    activateIn(to, name);
  }
  const sendRight = (name) => sendTo(name, ensureSplit(), groups().find((g) => g.tabs.includes(name)) || null);

  // The svg that the project gives the file `name` for an icon, or "".
  const ownIcon = (name) => project.files.get(rows[name]?.icon) ?? "";
  const icons = new Map();
  // The icon of the file `name` at the start of `el`.
  function paintIcon(el, name) {
    if (!parts) return;
    const own = ownIcon(name);
    const key = JSON.stringify([name, own]);
    if (!icons.has(key)) icons.set(key, parts.iconHtml(name, own));
    delete el.dataset.ico;
    el.querySelector(":scope > .icon")?.remove();
    el.insertAdjacentHTML("afterbegin", icons.get(key));
  }
  // Puts the icon of the file `name` before what `el` says.
  function fileIcon(el, name) {
    el.classList.add("fileico");
    paintIcon(el, name);
  }
  function named(el, name, text) {
    el.textContent = text;
    delete el.dataset.ico;
    if (text && name && !isPage(name)) fileIcon(el, name);
  }
  // The icon stands before the file's own name, which is last.
  function drawCrumbs(el, name) {
    if (!el) return;
    const path = crumbsOf(name ?? WELCOME);
    el.hidden = !path.length;
    if (el.hidden) return;
    const last = document.createElement("span");
    named(last, name, path.pop());
    el.replaceChildren(path.map((dir) => dir + " \u203a ").join(""), last);
  }
  function renderTabsG(g) {
    g.strip.textContent = "";
    for (const name of g.tabs) {
      const box = document.createElement("span");
      box.className = "itab" + (name === g.active ? " on" : "");
      box.dataset.name = name;
      const change = marks.get(name);
      if (change) box.dataset.change = change;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "tname";
      const file = fileOf(name);
      btn.dataset.ico = name === WELCOME ? "home" : isPage(file) ? "git" : "file";
      if (!isPage(file)) fileIcon(btn, file);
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
        if (!isPage(name)) {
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
    drawCrumbs(g.crumbs, g.active);
  }

  // Loading a file draws the tree again.
  const rowOf = (path) => $$("[data-path]", filesBox).find((row) => row.dataset.path === path);
  const tree = bindTree(filesBox, () => parts, {
    files: () => [...project.files.keys(), ...unreadHere()],
    folders: () => [...project.folders],
    active: () => (project.files.has(focusedG.active) ? focusedG.active : null),
    changes: () => Object.fromEntries(marks),
    icons: (names) => Object.fromEntries(names.map((name) => [name, ownIcon(name)]).filter(([, svg]) => svg)),
    open: (name) => {
      if (drag && drag.moved) return;
      withFile(name, () => {
        activateIn(focusedG, name);
        drawer(false);
      });
    },
    rename: (row, path, dir) => withFile(path, () => renameInline(rowOf(path) ?? row, path, dir), dir),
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
            { label: "Open", act: () => withFile(path, () => activateIn(gA, path)) },
            { label: "Open to the side", act: () => withFile(path, () => sendRight(path)) },
            "-",
          ];
      items.push(
        { label: "Rename", keys: "F2", act: () => withFile(path, () => renameInline(rowOf(path) ?? row, path, dir), dir) },
        { label: "Delete", act: () => withFile(path, () => removeEntry(path, dir), dir) },
      );
      if (!dir) items.push("-", { label: "Move to new window", act: () => withFile(path, () => openElsewhere(path)) });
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
        g.paint();
      }
      renderFiles();
      syncChrome();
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
      { label: "Upload files", act: () => uploadInput.click() },
      { label: "Download project (zip)", act: downloadZip },
    ]);
  });

  function removeEntry(name, isDir) {
    if (isDir) {
      for (const f of [...project.files.keys()]) if (f.startsWith(name + "/")) removeEntry(f, false);
      for (const d of [...project.folders]) if (d === name || d.startsWith(name + "/")) project.folders.delete(d);
    } else {
      project.files.delete(name);
      for (const g of groups()) if (g.tabs.includes(name)) closeIn(g, name);
    }
    touch();
    listChanges();
  }
  function renamePath(from, to, isDir) {
    const next = (name) => (name === from || (isDir && name.startsWith(from + "/")) ? to + name.slice(from.length) : name);
    project.files = new Map([...project.files].map(([name, text]) => [next(name), text]));
    project.folders = new Set([...project.folders].map(next));
    for (const g of groups()) {
      g.tabs = g.tabs.map(next);
      g.active = next(g.active);
      g.docs = new Map([...g.docs].map(([name, doc]) => [next(name), doc]));
    }
    touch();
    for (const g of groups()) {
      renderTabsG(g);
      g.paint();
    }
    scheduleCheck();
    updateRunState();
    syncChrome();
    listChanges();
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
        project.folders.add(prefix + v);
        touch();
        renderFiles();
        return;
      }
      const name = freshName(withExt(prefix + v));
      project.files.set(name, "");
      touch();
      const g = focusedG === gB ? gB : gA;
      activateIn(g, name);
      g.input.focus();
      listChanges();
    });
    field.placeholder = kind === "file" ? withExt("name") : "folder";
    showView("files");
    if (prefix) tree.openFolder(prefix.slice(0, -1));
    filesBox.append(field);
  }
  uploadInput.addEventListener("change", async () => {
    await takeFiles(uploadInput.files, "");
    uploadInput.value = "";
  });

  function downloadZip() {
    const entries = [...project.files];
    if (!entries.length) return;
    const url = URL.createObjectURL(zipOf(entries));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${project.name.replace(/[^\p{L}\p{N}]+/gu, "-").toLowerCase() || "vyrn-project"}.zip`;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 2000);
    if (leftOut()) say(`The zip holds ${entries.length} files.${leftOut()}`);
  }

  // ----- Projects.

  // Opens `next` in the place of the project that is open. `name` is the file to show, for one with no session.
  function openProject(next, isStored, name) {
    save();
    opening++;
    if (gB) unsplit();
    Object.assign(gA, { tabs: [], active: null, docs: new Map() });
    [project, stored] = [next, isStored];
    head = treeOf(project);
    library.clear();
    marks = new Map();
    drawn = null;
    if (stdin) stdin.value = project.stdin ?? "";
    const from = repo();
    if (from) tree.shut(new Set(from.files.flatMap(parentsOf).filter((dir) => !(from.folder + "/").startsWith(dir + "/"))));
    noticeEl.hidden = true;
    if (isStored) store.open(project.id);
    const keep = (t) => t === WELCOME || project.files.has(t);
    const session = project.session;
    if (session?.b?.tabs.some(keep)) {
      ensureSplit().tabs = session.b.tabs.filter(keep);
      activateIn(gB, gB.tabs.includes(session.b.active) ? session.b.active : gB.tabs[0]);
    }
    gA.tabs = (session?.a?.tabs ?? []).filter(keep);
    const first = name ?? session?.a?.active;
    activateIn(gA, first && keep(first) ? first : gA.tabs[0] ?? [...project.files.keys()].find(isMain) ?? project.files.keys().next().value ?? WELCOME);
    if (session?.focused === "b" && gB) focusedG = gB;
    listChanges();
    git.draw();
    drawer(false);
  }
  async function openStored(id) {
    const p = store.load(id);
    if (!p) return say("That project is not in this browser any more.");
    const mine = ++opening;
    let why = "";
    if (p.repo) {
      try {
        const host = (await hosts()).find((h) => h.name === p.repo.host);
        repos.set(p, await Repo.again(host, p.repo));
        why = await bring([p.session?.a, p.session?.b].flatMap((g) => g?.tabs ?? []), p);
      } catch (err) {
        why = `Only the files you changed are here. ${err.message}`;
      }
      if (mine !== opening) return;
    }
    openProject(p, true);
    if (why) say(why);
    bringFolder();
  }

  // ----- Repositories.

  // Counts what was asked to be opened, so that a slow answer does not take the place of a later one.
  let opening = 0;
  let known = null;
  const hosts = () => (known ??= fetch(new URL("play-hosts.json", import.meta.url)).then((r) => r.json()).catch((err) => ((known = null), Promise.reject(err))));
  const noticeEl = $("[data-play-notice]", root);
  // Says `text` on the start page, with a link to `url` if there is one.
  function notice(text, url) {
    activateIn(gA, WELCOME);
    noticeEl.replaceChildren(text);
    if (url) noticeEl.append(" ", Object.assign(document.createElement("a"), { href: url, target: "_blank", rel: "noopener noreferrer", textContent: "Open its web page" }));
    noticeEl.hidden = false;
    noticeEl.scrollIntoView({ block: "nearest" });
  }
  const addressField = $("[data-play-address]", root);
  $("[data-play-openform]", root).addEventListener("submit", (e) => {
    e.preventDefault();
    if (addressField.value.trim()) openRepository(addressField.value.trim());
  });

  // Opens the repository, the folder or the file at `address` as a project, or the copy of it the reader changed. `edits`
  // are what a link to a changed copy holds: its `files`, and the names that are `gone`.
  async function openRepository(address, { again = false, edits = null } = {}) {
    const mine = ++opening;
    let found;
    let link = null;
    try {
      const all = await hosts();
      link = linkOf(all, address);
      if (!link) return notice(`${address} is not the address of a repository.`);
      if (!link.host) return notice(`The playground reads public repositories of ${all.map((h) => h.name).join(", ")}, by the address of a repository, a folder or a file.`, link.url);
      const own = !again && !edits && store.rows().find((r) => r.from === link.url);
      if (own) {
        await openStored(own.id);
        return say(`Your copy of ${own.name}. Its first commit is the repository.`);
      }
      notice(`Opening ${link.repo} from ${link.host.name}\u2026`, link.url);
      found = await Repo.open(link);
    } catch (err) {
      if (mine === opening) link ? notice(err.message, link.url) : say("The hosts did not load.");
      return;
    }
    if (mine !== opening) return;
    const p = newProjectOf(link.repo, [], { from: link.url, repo: found.at });
    commit(p, `${link.repo} at ${found.at.commit.slice(0, 7)}`, []);
    repos.set(p, found);
    const names = edits ? [...edits.files.map(([name]) => name), ...edits.gone] : [];
    const why = await bring([found.first, ...names].filter(Boolean), p);
    if (mine !== opening) return;
    for (const [name, text] of edits?.files ?? []) p.files.set(name, text);
    for (const name of edits?.gone ?? []) p.files.delete(name);
    openProject(p, false, edits?.open ?? found.first ?? undefined);
    if (link.line && gA.active === found.at.path) reveal(gA.input, link.line, 1, 1);
    if (gA.active === WELCOME) run.files();
    if (!edits) setAddress("open=" + bare(link.url));
    if (found.cut) say(`${found.host.name} did not list every file, so some may be missing here.`);
    else if (why) say(why);
    bringFolder();
  }
  // Loads the rest of a small folder, so that a search and the uses of a name cover all of it.
  function bringFolder() {
    const names = unreadHere();
    if (names.length && names.length <= WHOLE) bring(names);
  }

  // The examples' files, which the page fetches with the first one that is opened.
  let examples = null;
  const exampleOf = async (id) => {
    examples ??= fetch(new URL("play-examples.json", import.meta.url)).then((r) => r.json());
    return (await examples.catch((err) => ((examples = null), Promise.reject(err)))).find((e) => e.id === id);
  };
  // Opens an example as a project of its own, or the copy of it the reader changed.
  async function openExample(id, again) {
    const own = !again && store.rows().find((r) => r.from === id);
    if (own) {
      await openStored(own.id);
      return say(`Your copy of ${own.name}. Its first commit is the example.`);
    }
    const e = await exampleOf(id).catch(() => null);
    if (!e) return say("The examples did not load.");
    const p = newProjectOf(e.title, e.files.map((f) => [f.name, f.text]), { from: id, stdin: e.stdin });
    begin(p);
    openProject(p, false);
    setAddress("example=" + id);
  }
  async function openNew() {
    const taken = new Set(store.rows().map((r) => r.name));
    let n = 1;
    while (taken.has(`Project ${n}`)) n++;
    const e = await exampleOf($("[data-play-starter]", root).dataset.playStarter).catch(() => null);
    openProject(newProjectOf(`Project ${n}`, e?.files.map((f) => [f.name, f.text]) ?? [["main.vyrn", ""]]), false);
    touch();
    syncChrome();
    if (!pageShown()) gA.input.focus();
  }
  root.addEventListener("click", (e) => {
    const b = e.target.closest("[data-play-tpl]");
    if (b) openExample(b.dataset.playTpl);
  });
  const exampleField = $("[data-play-examplefilter]", root);
  exampleField.addEventListener("input", () => {
    const words = exampleField.value.toLowerCase().split(/\s+/).filter(Boolean);
    let found = false;
    for (const group of $$("[data-play-examplegroup]", root)) {
      let any = false;
      for (const b of $$("[data-play-tpl]", group)) {
        b.hidden = !words.every((w) => b.textContent.toLowerCase().includes(w));
        any ||= !b.hidden;
      }
      group.hidden = !any;
      found ||= any;
    }
    $("[data-play-noexample]", root).hidden = found;
  });

  function drawRecent() {
    const box = $("[data-play-recent]", root);
    const rows = store.rows().slice(0, 6);
    box.parentElement.hidden = !rows.length;
    box.textContent = "";
    for (const r of rows) {
      const b = Object.assign(document.createElement("button"), { type: "button", className: "recent", textContent: r.name });
      b.addEventListener("click", () => (r.id === project.id ? run.files() : openStored(r.id)));
      box.append(b);
    }
  }

  function projectMenu() {
    const at = projectBtn.getBoundingClientRect();
    const others = store.rows().filter((r) => r.id !== project.id).slice(0, 12);
    const items = others.map((r) => ({ label: r.name, act: () => openStored(r.id) }));
    if (items.length) items.push("-");
    items.push(
      { label: "New project", act: openNew },
      { label: "Open a repository", act: run.openRepository },
      { label: "Start page and examples", act: run.start },
      "-",
      {
        label: "Rename the project",
        act: () =>
          askName(at.left, at.bottom, project.name, "Name of the project", (name) => {
            if (!name || name === project.name) return;
            project.name = name;
            touch();
            syncChrome();
          }),
      },
    );
    if (project.from && stored) items.push(project.repo ? { label: "Open the repository again, unchanged", act: () => openRepository(project.from, { again: true }) } : { label: "Open the example again, unchanged", act: () => openExample(project.from, true) });
    items.push({ label: "Copy a link to it", act: press("[data-play-share]") }, { label: "Download it (zip)", act: downloadZip });
    if (stored) items.push("-", { label: "Delete the project", act: () => openMenu(at.left, at.bottom, [{ label: `Delete ${project.name} and its ${project.commits.length} commits`, act: removeProject }, { label: "Keep it", act: () => {} }]) });
    openMenu(at.left, at.bottom + 2, items);
  }
  projectBtn.addEventListener("click", projectMenu);
  function removeProject() {
    stored = false;
    clearTimeout(saveTimer);
    store.remove(project.id);
    const next = store.rows()[0];
    if (next) openStored(next.id);
    else openProject(newProjectOf("No project"), false, WELCOME);
  }
  stdin?.addEventListener("input", () => {
    project.stdin = stdin.value;
    touch();
  });

  function bindSash(el) {
    el.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      const kind = el.dataset.playSash;
      const wr = wrapEl.getBoundingClientRect();
      const move = (ev) => {
        if (kind === "side") layout.side = Math.max(160, Math.min(520, ev.clientX - wr.left - RAIL));
        else if (kind === "panel") layout.panel = Math.max(80, Math.min(wr.height - 200, wr.bottom - ev.clientY - 28));
        else if (kind === "split" && gB) {
          const a = gA.main.getBoundingClientRect();
          const b = gB.main.getBoundingClientRect();
          layout.split = Math.max(0.2, Math.min(0.8, (ev.clientX - a.left) / (b.right - a.left)));
        }
        applyLayout();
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
  showView(layout.view);
  if (readLayout().sideOff) toggleSide(layout.view);
  drawer(false);
  root.addEventListener("click", (e) => {
    if (!e.target.closest(".paneltabs .ptab[data-play-ptab]")) return;
    layout.panelOff = false;
    applyLayout();
    listChanges();
  });

  const shareHash = () => {
    const from = repo();
    const open = isPage(focusedG.active) ? null : focusedG.active;
    if (from) {
      const edits = changesOf(treeOf(project, project.commits[0]), project.files);
      if (!edits.length) return "open=" + bare(from.place(open ?? from.at.path));
      const [kept, gone] = [edits.filter((e) => e.now !== undefined), edits.filter((e) => e.now === undefined)];
      return "p=" + encodeSource(JSON.stringify({ v: 1, repo: from.place(from.at.path), files: kept.map((e) => [e.name, e.now]), gone: gone.map((e) => e.name), open }));
    }
    const payload = { v: 1, name: project.name, files: [...project.files], open };
    return "p=" + encodeSource(JSON.stringify(payload));
  };

  function moveInto(name, dir) {
    if (!project.files.has(name)) return;
    const base = labelOf(name);
    const to = freshName((dir ? dir + "/" : "") + base);
    if (to !== name) renamePath(name, to, false);
  }
  let dropDir = null;
  async function takeFiles(list, dir) {
    let last = null;
    for (const f of list) {
      if (!f.name) continue;
      const name = freshName((dir ? dir + "/" : "") + f.name);
      project.files.set(name, await f.text());
      last = name;
    }
    touch();
    listChanges();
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
      g.paint();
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
    const linked = projectFromHash();
    const address = linked ? linked.repo : /^#open=(.+)$/.exec(location.hash)?.[1];
    if (address) {
      openProject(newProjectOf("No project"), false, WELCOME);
      const copy = history.state?.copy;
      if (!linked && copy && store.has(copy)) return openStored(copy);
      return openRepository(address, linked ? { edits: { files: linked.files, gone: linked.gone ?? [], open: linked.open } } : {});
    }
    const example = /^#example=([\w-]+)$/.exec(location.hash)?.[1];
    const given = linked ? newProjectOf(linked.name || "Shared project", linked.files) : location.hash.startsWith("#c=") && input.value ? newProjectOf("Shared program", [[withExt("shared"), input.value]]) : null;
    if (given) {
      begin(given);
      return openProject(given, false, linked?.open);
    }
    const last = store.has(store.list.current);
    if (!last || store.load(store.list.current)?.repo) openProject(newProjectOf("No project"), false, WELCOME);
    if (last) openStored(store.list.current);
    if (example) openExample(example);
  }
  queueMicrotask(firstLight);
  // Another link of the playground, opened over this page.
  addEventListener("hashchange", () => {
    if (!root.isConnected) return;
    const [, what, name] = /^#(open|example)=(.+)$/.exec(location.hash) ?? [];
    if (what === "open") openRepository(name);
    else if (what) openExample(name);
  });

  addEventListener("pageshow", (e) => {
    // A mount that soft navigation detached keeps this listener; only the live one wakes.
    if (!e.persisted || !root.isConnected) return;
    startCompiler();
  });

  const groupIn = (ed) => groups().find((g) => g.input === ed);
  return {
    // The colours of a file the compiler does not read, or null while they cannot be known.
    inksOf(ed, text) {
      const name = groupIn(ed)?.active;
      return parts && name ? JSON.parse(parts.inksJson(name, text)) : null;
    },
    srcHost: () => focusedG.input,
    open,
    contentOf,
    intelAt: (ed) => groupIn(ed).intel,
    outline(ed, symbols) {
      groupIn(ed).symbols = symbols;
      drawSymbols();
    },
    project: () => projectOf(focusedG.active),
    // A page is of no kind, so nothing checks the text behind it.
    async kindOf(ed) {
      const name = groupIn(ed)?.active;
      return !name || isPage(name) ? "" : ((await askRows())[name]?.kind ?? "");
    },
    onPlayReady,
    shareHash,
    showPane,
    showChanges: listChanges,
  };
}
