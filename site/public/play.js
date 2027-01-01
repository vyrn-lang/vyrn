import { $, $$ } from "./dom.js";
import { writeClipboard } from "./copy.js";
import { openCompiler } from "./play-compiler.js";
import { editorIn } from "./play-editor.js";
import { painter, showDiagnostics } from "./play-paint.js";
import { runInWorker, runTests, say, showRun, stopWorker } from "./play-run.js";
import { encodeSource, sourceFromHash } from "./play-share.js";
import { mountIde } from "./play-ide.js";
import { bindIntel, docHtml } from "./play-intel.js";
import { indexOf, lineCol, reveal } from "./play-edit.js";
import { openParts } from "./play-parts.js";
import { notesIn, placeNotes } from "./marks.js";
import { showGoals, showRows, showTests, showWhy } from "./play-why.js";

const CHECK_DELAY_MS = 350;

function setLabel(btn, text, state) {
  if (btn.dataset.ico !== undefined) {
    btn.setAttribute("aria-label", text);
    btn.title = text;
    btn.dataset.state = state;
  } else {
    btn.textContent = text;
  }
}

export function mountPlay(root, opts = {}) {
  const editor = $("[data-play-editor]", root);
  const source = $("[data-play-src]", root);
  const layer = $("[data-play-hl]", root);
  // The notes over the program, and where they are in the text as it is.
  const notes = $(".marks", root) && notesIn($(".marks", root));
  let numbers = [];
  const stdin = $("[data-play-stdin]", root);
  const outPane = $("[data-play-out]", root);
  const diagPane = $("[data-play-diags]", root);
  const status = $("[data-play-status]", root);
  const runBtn = $("[data-play-run]", root);
  const shareBtn = $("[data-play-share]", root);
  const resetBtn = $("[data-play-reset]", root);
  if (!source || !layer || !runBtn) return;
  const input = editorIn(source, layer);
  const idleText = outPane.textContent.trim() || "Not run yet.";

  stopWorker();

  let play = null;
  let checkTimer = null;
  let ide = null;
  const kindOf = async (textarea) => (ide ? ide.kindOf(textarea) : "vyrn");

  // What colours an editor. A text that does not lex has no spans, and keeps the ones it carries.
  const painterOf = (ed) =>
    painter(ed, async (src) => {
      const kind = play && (await kindOf(ed));
      if (!kind) return play && (ide?.inksOf(ed, src) ?? []);
      return play.tokens(src, kind).then((answer) => answer.spans || null, () => null);
    });
  const paint = painterOf(input);

  // What a file can import from `std/`, and the snippets: they never change, so one answer serves.
  let offered = null;
  const fromStd = () =>
    (offered ??= play.stdExports().then(({ items, snippets }) => [
      ...items,
      ...Object.values(snippets).map((s) => ({ label: s.prefix, kind: "snippet", detail: s.description, doc: null, body: s.body })),
    ]));
  // The components that draw Markdown, once an editor needs them.
  let parts = null;
  const markdown = () => openParts().then((found) => (parts = found), () => {});
  const prose = (doc) => {
    if (!parts) markdown();
    return parts ? parts.previewHtml("doc.md", doc, false) : docHtml(doc);
  };
  const intelOf = (ed, vyrn, project) =>
    bindIntel(ed, {
      api: () => play,
      vyrn,
      project,
      prose,
      markdown,
      reveal: caretToLine,
      explain: whyPane && explain,
      others: async (api) => [...(await api.exports(project())).items, ...(await fromStd())],
    });

  // The diagnostics of the tab `path`, those of the tab in sight without a file: only they are marked in its text.
  const here = () => project().path || "play.vyrn";
  const from = (diags, path) => diags?.map((d) => ({ ...d, file: (d.file ?? path) === here() ? null : (d.file ?? path) }));
  function showDiags(diags, path = here()) {
    diags = from(diags, path);
    showDiagnostics(diagPane, diags, goTo);
    (ide ? ide.intelAt(srcHost()) : intel).problems((diags ?? []).filter((d) => !d.file));
  }

  const caretToLine = (line) => reveal(srcHost(), line, 1, 1);
  function goTo(d) {
    if (ide && d.file) ide.open(d);
    else if (d.line > 0) caretToLine(d.line);
  }

  let checking = false;
  let checkAgain = false;

  // One check at a time: an edit made during one asks for another when it ends, and its own answer is dropped.
  async function recheck() {
    if (!play) return;
    if (checking) {
      checkAgain = true;
      return;
    }
    const host = srcHost();
    const src = host.value;
    checking = true;
    let diags = null;
    try {
      const kind = await kindOf(host);
      if (src.trim() && kind && !host.readOnly) diags = (await play.check(src, kind, project())).diagnostics;
    } catch (err) {
      const message = err.deep ? "this program is nested too deep for the browser to check" : err.message;
      diags = [{ line: 0, col: 0, severity: "error", message }];
    }
    checking = false;
    if (checkAgain) {
      checkAgain = false;
      recheck();
    } else if (srcHost() === host && host.value === src) {
      showDiags(diags);
      nameColours(host, src);
      if (ide) ide.showChanges();
      refreshTests();
      refreshWhy();
    } else {
      scheduleCheck();
    }
  }

  // What each name resolves to, and what the text leaves unsaid: a type, where a value goes, what it costs. A text
  // the compiler cannot read keeps what it carries.
  async function nameColours(host, src) {
    if ((await kindOf(host)) !== "vyrn" || host.readOnly) return;
    const { spans, hints, symbols } = await play.names(src, project()).catch(() => ({}));
    if (!spans) return;
    const hint = (cls) => ([line, col, label]) => ({ at: indexOf(src, line, col), label, cls });
    const types = hints.map(hint("type"));
    if (ide) ide.outline(host, symbols);
    host.show(src, { names: spans, hints: inOrder([...types, ...host.hints.filter((h) => h.cls !== "type" && h.cls !== "note")]) });
    if (ide) {
      const { lenses = [] } = await play.lenses(src, project()).catch(() => ({}));
      host.show(src, { lenses: lenses.map(([line, title, act, name, to, why]) => ({ at: indexOf(src, line, 1), title, why, act, name, to: indexOf(src, ...to) })) });
    }
    const said = host.value === src ? await whyOf(src) : null;
    if (!said) return;
    const costs = said.marks.map(([line, col, label, tip, more]) => ({ at: indexOf(src, line, col), label, tip, more, cls: "cost" }));
    host.show(src, { hints: inOrder([...types, ...said.moves.map(hint("move")), ...costs]) });
  }

  const testPane = $('[data-play-pane="tests"]', root);
  const whyPane = $('[data-play-pane="why"]', root);
  const testBtn = $('[data-play-cmd="test"]', root);
  // The tests of the text `src`, and what each did when that text last ran them.
  let tested = { src: null, tests: [], states: [] };
  // What `vyrn why` says of the text `src`.
  let why = { src: null, answer: null };
  async function whyOf(src) {
    if (why.src !== src) {
      const answer = await play.why(src, project()).catch(() => null);
      if (srcHost().value !== src) return null;
      why = { src, answer };
    }
    return why.answer;
  }
  // The text the pane shows.
  let explained = null;

  async function refreshTests() {
    if (!play || !testPane) return;
    const host = srcHost();
    const src = host.value;
    if (tested.src === src) return;
    const kind = await kindOf(host);
    const tests = kind === "vyrn" && !host.readOnly ? (await play.tests(src).catch(() => ({ tests: [] }))).tests : [];
    if (srcHost().value !== src) return;
    tested = { src, tests, states: [] };
    testBtn.hidden = !tests.length;
    showTests(testPane, tests, tested.states, caretToLine);
  }

  async function refreshWhy() {
    if (!play || !whyPane || whyPane.hidden) return;
    const host = srcHost();
    const src = host.value;
    const answer = (await kindOf(host)) === "vyrn" && !host.readOnly ? await whyOf(src) : null;
    if (srcHost().value !== src) return;
    if (explained !== src) showWhy($("[data-play-why]", whyPane), answer, caretToLine);
    explained = src;
    const { line, col } = lineCol(src, host.selectionStart);
    showGoals($("[data-play-goals]", whyPane), answer, line, col);
  }
  // Shows the rows of `line` in the pane.
  async function explain(line) {
    $('[data-play-ptab="why"]', root).click();
    await refreshWhy();
    showRows($("[data-play-why]", whyPane), line);
  }
  if (whyPane) for (const ev of ["click", "keyup"]) root.addEventListener(ev, refreshWhy);

  function scheduleCheck() {
    clearTimeout(checkTimer);
    checkTimer = setTimeout(recheck, CHECK_DELAY_MS);
  }

  const inOrder = (hints) => [...hints, ...numbers].sort((a, b) => a.at - b.at);
  function showNotes() {
    if (!notes) return;
    const placed = placeNotes(notes, source.defaultValue, input.value);
    numbers = placed.numbers.map(({ at, n }) => ({ at, label: n, cls: "note" }));
    input.show(input.value, { hints: inOrder(input.hints.filter((h) => h.cls !== "note")) });
    for (const layer of ["said", "added"]) input.mark(layer, placed[layer].map(([from, to]) => [from, to, layer]));
  }

  function edited() {
    showNotes();
    paint();
    scheduleCheck();
  }

  function finish(label) {
    runBtn.disabled = false;
    setLabel(runBtn, "Run", "idle");
    status.textContent = label;
  }

  async function starts() {
    if (!play || srcHost().readOnly || (await kindOf(srcHost())) !== "vyrn") return false;
    showDiags(null);
    runBtn.disabled = true;
    setLabel(runBtn, "Running", "busy");
    status.textContent = "Running…";
    return true;
  }

  // Runs the tests of the file, or with `only`, the one of that name.
  async function test(only) {
    if (!(await starts())) return;
    const src = srcHost().value;
    await refreshTests();
    const { tests } = tested;
    const states = [];
    const one = tests.findIndex((t) => t.name === only);
    const show = () => {
      if (tested.src !== src) return;
      tested.states = states;
      showTests(testPane, tests, states, caretToLine);
    };
    ide.showPane("tests");
    show();
    runTests(src, project(), play, one < 0 ? null : one, {
      tested: (k, failed) => {
        states[k] = failed;
        show();
      },
      done: (r) => {
        if (r.exitCode === undefined && srcHost().value === src) showDiags(r.diagnostics);
        else recheck();
        finish(r.exitCode === undefined ? "Did not compile" : "Tests ran");
      },
      fail: (error, label) => {
        states[states.length] = error;
        show();
        finish(label);
      },
    });
  }

  async function run() {
    if (!(await starts())) return;
    if (ide) ide.showPane("output");
    say(outPane, "…", "dim");
    const src = srcHost().value;
    const own = here();
    const { path } = await play.main(src, project()).catch(() => ({ path: own }));
    if (!path) {
      say(outPane, "No file of this project declares a main function, so there is nothing to run.", "dim");
      finish("Nothing to run");
      return;
    }
    const text = path === own ? src : ide.contentOf(path);
    runInWorker(text, stdin ? stdin.value : "", { ...project(), path }, play, {
      done: (r) => {
        if (r.exitCode === undefined) {
          say(outPane, (path === own ? "This program" : path) + " did not compile.", "dim");
          const list = document.createElement("div");
          list.className = "diags";
          outPane.append(list);
          showDiagnostics(list, from(r.diagnostics, path), goTo);
          // The diagnostics describe the text that ran; a newer edit gets a check of its own.
          if (srcHost().value === src) showDiags(r.diagnostics, path);
          else recheck();
          finish("Did not compile");
          return;
        }
        showRun(outPane, r);
        recheck();
        finish(path === own ? "Ran" : `Ran ${path}`);
      },
      fail: (error, label) => {
        say(outPane, error, "stderr");
        finish(label);
      },
    });
  }

  let original = input.value;

  input.addEventListener("input", edited);

  runBtn.addEventListener("click", run);

  if (resetBtn) {
    resetBtn.addEventListener("click", () => {
      stopWorker();
      input.value = original;
      input.focus();
      edited();
      say(outPane, idleText, "dim");
      if (play) {
        runBtn.disabled = false;
        status.textContent = "Ready";
      }
    });
  }

  ide = mountIde(root, { input, editor, intelOf, runBtn, stdin, diagPane, paint, painterOf, scheduleCheck, ready: () => play !== null, startCompiler, api: () => play, test, say: (text) => (status.textContent = text) });
  // The keys of an editor that stands alone in a page. The playground's own are its commands.
  if (!ide) input.without = new Set(["cost"]);
  const intel = ide ? null : intelOf(input, () => true, () => ({}));
  if (!ide) {
    input.addEventListener("keydown", (e) => {
      const ctrl = e.ctrlKey || e.metaKey;
      const act = ctrl && e.key === "Enter" ? run : ctrl && e.code === "Space" ? intel.commands.complete : ctrl && e.key === "." ? intel.commands.quickFix : null;
      if (!act) return;
      e.preventDefault();
      act();
    });
  }
  const srcHost = ide ? ide.srcHost : () => input;
  // The tab being read and every tab's text: a relative import or a generator's
  // read resolves to a tab.
  const project = () => (ide ? ide.project() : {});

  if (shareBtn) {
    shareBtn.addEventListener("click", async () => {
      const url = location.origin + location.pathname + "#" + (ide ? ide.shareHash() : "c=" + encodeSource(srcHost().value));
      history.replaceState(null, "", url);
      setLabel(shareBtn, (await writeClipboard(url)) ? "Copied" : "In the URL", "done");
      setTimeout(() => setLabel(shareBtn, "Copy link", "idle"), 1600);
    });
  }

  const fromLink = sourceFromHash();
  if (fromLink !== null) {
    input.value = fromLink;
    original = fromLink;
  }
  showNotes();
  paint();

  let starting = false;
  function startCompiler() {
    if (play || starting) return;
    starting = true;
    openCompiler().then(
      (api) => {
        starting = false;
        play = api;
        runBtn.disabled = false;
        status.textContent = "Ready";
        paint();
        scheduleCheck();
        if (ide) ide.onPlayReady();
        if (opts.onReady) opts.onReady();
      },
      (err) => {
        starting = false;
        status.textContent = "The compiler did not load";
        say(outPane, "play.wasm did not load, so nothing here can run: " + err.message, "stderr");
      }
    );
  }
  startCompiler();
}
