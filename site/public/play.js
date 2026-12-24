import { $, $$ } from "./dom.js";
import { writeClipboard } from "./copy.js";
import { openCompiler } from "./play-compiler.js";
import { painter, scrollLayer, showDiagnostics } from "./play-paint.js";
import { runInWorker, say, showRun, stopWorker } from "./play-run.js";
import { encodeSource, sourceFromHash } from "./play-share.js";
import { mountIde } from "./play-ide.js";
import { squiggle } from "./play-intel.js";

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
  const stdinBox = $("[data-play-stdin-box]", root);
  const outPane = $("[data-play-out]", root);
  const diagPane = $("[data-play-diags]", root);
  const status = $("[data-play-status]", root);
  const runBtn = $("[data-play-run]", root);
  const shareBtn = $("[data-play-share]", root);
  const resetBtn = $("[data-play-reset]", root);
  const picker = $("[data-play-pick]", root);
  if (!input || !layer || !runBtn) return;
  const idleText = outPane.textContent.trim() || "Not run yet.";

  stopWorker();

  const examples = new Map();
  for (const pre of $$("[data-play-example]", root)) {
    examples.set(pre.dataset.playExample, { src: pre.textContent, stdin: "" });
  }
  for (const pre of $$("[data-play-example-stdin]", root)) {
    const e = examples.get(pre.dataset.playExampleStdin);
    if (e) e.stdin = pre.textContent;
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

  function caretToLine(line) {
    const host = srcHost();
    const lines = host.value.split("\n");
    let at = 0;
    for (let i = 0; i < Math.min(line - 1, lines.length); i++) at += lines[i].length + 1;
    host.focus();
    host.setSelectionRange(at, at);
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
      if (src.trim() && kind) diags = (await play.check(src, kind, project())).diagnostics;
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
    } else {
      scheduleCheck();
    }
  }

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

  async function run() {
    if (!play || (await kindOf(srcHost())) !== "vyrn") return;
    showDiags(null);
    runBtn.disabled = true;
    setLabel(runBtn, "Running", "busy");
    status.textContent = "Running…";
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

  function load(id) {
    const e = examples.get(id);
    if (!e) return;
    input.value = e.src;
    original = e.src;
    if (stdin) stdin.value = e.stdin;
    if (stdinBox) stdinBox.open = e.stdin.length > 0;
    paint(true);
    scheduleCheck();
  }

  input.addEventListener("input", edited);
  input.addEventListener("scroll", () => scrollLayer(input, layer));

  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      run();
      return;
    }
    if (e.key === "Tab" && !e.shiftKey) {
      e.preventDefault();
      // insertText keeps the browser's undo stack; the splice below loses undo but not the text.
      if (!document.execCommand || !document.execCommand("insertText", false, "  ")) {
        const at = input.selectionStart;
        input.value = input.value.slice(0, at) + "  " + input.value.slice(input.selectionEnd);
        input.setSelectionRange(at + 2, at + 2);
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

  if (picker) {
    picker.addEventListener("change", () => {
      load(picker.value);
      history.replaceState(null, "", location.pathname);
    });
  }

  ide = mountIde(root, { input, layer, editor, runBtn, stdin, examples, diagPane, paint, painterOf, scheduleCheck, ready: () => play !== null, startCompiler, api: () => play });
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
    if (picker) picker.value = "";
  } else if (picker && picker.value) {
    load(picker.value);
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
