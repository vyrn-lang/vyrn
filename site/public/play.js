import { $, $$ } from "./dom.js";
import { writeClipboard } from "./copy.js";
import { openCompiler } from "./play-compiler.js";
import { painter, scrollLayer, showDiagnostics } from "./play-paint.js";
import { runInWorker, runTests, say, showRun, stopWorker } from "./play-run.js";
import { encodeSource, sourceFromHash } from "./play-share.js";
import { mountIde } from "./play-ide.js";
import { lineCol, squiggle } from "./play-intel.js";
import { reveal } from "./play-edit.js";
import { INDENT } from "./play-keys.js";
import { showGoals, showTests, showWhy } from "./play-why.js";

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
  const input = $("[data-play-src]", root);
  const layer = $("[data-play-hl]", root);
  const stdin = $("[data-play-stdin]", root);
  const outPane = $("[data-play-out]", root);
  const diagPane = $("[data-play-diags]", root);
  const status = $("[data-play-status]", root);
  const runBtn = $("[data-play-run]", root);
  const shareBtn = $("[data-play-share]", root);
  const resetBtn = $("[data-play-reset]", root);
  if (!input || !layer || !runBtn) return;
  const idleText = outPane.textContent.trim() || "Not run yet.";

  stopWorker();

  const examples = new Map();
  for (const box of $$("[data-play-example]", root)) {
    const files = $$("[data-play-file]", box).map((pre) => [pre.dataset.playFile, pre.textContent]);
    examples.set(box.dataset.playExample, { files, stdin: $("[data-play-example-stdin]", box).textContent });
  }

  let play = null;
  let checkTimer = null;
  let ide = null;
  const kindOf = async (textarea) => (ide ? ide.kindOf(textarea) : "vyrn");

  // The painter of a textarea and its layer. A text that does not lex has no spans, and keeps the ones it carries.
  const painterOf = (t, code) =>
    painter(t, code, async (src) => {
      if (!play) return null;
      const kind = await kindOf(t);
      if (!kind) return null;
      return play.tokens(src, kind).then((answer) => answer.spans || null, () => null);
    });
  const paint = painterOf(input, layer);

  function showDiags(diags) {
    // A diagnostic in another tab is listed with its place, unanchored here.
    const here = project().path || "play.vyrn";
    diags = diags && diags.map((d) => (d.file && d.file !== here ? { ...d, line: 0, col: 0, message: `${d.file}:${d.line}:${d.col}: ${d.message}` } : d));
    showDiagnostics(diagPane, diags, caretToLine);
    squiggle(srcHost(), diags);
  }

  const caretToLine = (line) => reveal(srcHost(), line, 1, 1);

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
      refreshTests();
      refreshWhy();
    } else {
      scheduleCheck();
    }
  }

  // What each name resolves to. A text the compiler cannot read keeps the names it carries.
  async function nameColours(host, src) {
    if ((await kindOf(host)) !== "vyrn" || host.readOnly) return;
    const { spans } = await play.names(src, project()).catch(() => ({}));
    if (spans) (ide ? ide.painterAt(host) : paint)?.names(src, spans);
  }

  const testPane = $('[data-play-pane="tests"]', root);
  const whyPane = $('[data-play-pane="why"]', root);
  const testBtn = $('[data-play-cmd="test"]', root);
  // The tests of the text `src`, and what each did when that text last ran them.
  let tested = { src: null, tests: [], states: [] };
  // What `vyrn why` says of the text `src`.
  let why = { src: null, answer: null };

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

  // A second analysis with the proofs traced, so only a pane that shows it asks.
  async function refreshWhy() {
    if (!play || !whyPane || whyPane.hidden) return;
    const host = srcHost();
    const src = host.value;
    if (why.src !== src) {
      const kind = await kindOf(host);
      const answer = kind === "vyrn" && !host.readOnly ? await play.why(src, project()).catch(() => null) : null;
      if (srcHost().value !== src) return;
      why = { src, answer };
      showWhy($("[data-play-why]", whyPane), answer, caretToLine);
    }
    const { line, col } = lineCol(src, host.selectionStart);
    showGoals($("[data-play-goals]", whyPane), why.answer, line, col);
  }
  if (whyPane) for (const ev of ["click", "keyup"]) root.addEventListener(ev, refreshWhy);

  function scheduleCheck() {
    clearTimeout(checkTimer);
    checkTimer = setTimeout(recheck, CHECK_DELAY_MS);
  }

  function edited() {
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

  async function test() {
    if (!(await starts())) return;
    const src = srcHost().value;
    await refreshTests();
    const { tests } = tested;
    const states = [];
    const show = () => {
      if (tested.src !== src) return;
      tested.states = states;
      showTests(testPane, tests, states, caretToLine);
    };
    ide.showPane("tests");
    show();
    runTests(src, project(), play, {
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
    say(outPane, "…", "dim");
    const src = srcHost().value;
    runInWorker(src, stdin ? stdin.value : "", project(), play, {
      done: (r) => {
        if (r.exitCode === undefined) {
          say(outPane, "This program did not compile.", "dim");
          // The diagnostics describe the text that ran; a newer edit gets a check of its own.
          if (srcHost().value === src) showDiags(r.diagnostics);
          else recheck();
          finish("Did not compile");
          return;
        }
        showRun(outPane, r);
        recheck();
        finish("Ran");
      },
      fail: (error, label) => {
        say(outPane, error, "stderr");
        finish(label);
      },
    });
  }

  let original = input.value;

  input.addEventListener("input", edited);
  input.addEventListener("scroll", () => scrollLayer(input, layer));

  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      run();
      return;
    }
    if (e.key === "Tab" && !e.shiftKey && !input.readOnly) {
      e.preventDefault();
      // insertText keeps the browser's undo stack; the splice below loses undo but not the text.
      if (!document.execCommand || !document.execCommand("insertText", false, INDENT)) {
        const at = input.selectionStart;
        input.value = input.value.slice(0, at) + INDENT + input.value.slice(input.selectionEnd);
        input.setSelectionRange(at + INDENT.length, at + INDENT.length);
      }
      edited();
    }
  });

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

  ide = mountIde(root, { input, layer, editor, runBtn, stdin, examples, diagPane, paint, painterOf, scheduleCheck, ready: () => play !== null, startCompiler, api: () => play, test, say: (text) => (status.textContent = text) });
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
  paint(true);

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
        paint(true);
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
