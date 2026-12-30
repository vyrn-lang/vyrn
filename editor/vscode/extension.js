// @ts-check
//
// Vyrn VS Code extension — a thin client for the `vyrn-lsp` language server.
//
// Deliberately plain JavaScript (no TypeScript compile step) to keep the
// maintenance surface tiny: edit extension.js, reload the window. The only
// runtime dependency is `vscode-languageclient`, which spawns the server
// binary and shuttles JSON-RPC over stdio. The server does ALL the work
// (diagnostics); this file just launches it.

const os = require("os");
const path = require("path");
const fs = require("fs");

// The language ids this extension contributes.
const OWN_LANGUAGES = new Set(["vyrn", "vyx", "von", "syntax", "vyrn-dsl"]);

// The profile commands: the verb that runs the program, the flag that measures it, and the
// format VS Code's own profile viewer opens as a table and a flame graph.
const PROFILES = {
  "vyrn.profile": { title: "◷ Profile", verb: "run", flag: "--profile=time", format: "cpuprofile" },
  "vyrn.profileMemory": { title: "◷ Memory", verb: "run", flag: "--profile", format: "heapprofile" },
  "vyrn.profileTests": {
    title: "◷ Profile tests",
    verb: "test",
    flag: "--profile=time",
    format: "cpuprofile",
  },
  "vyrn.profileTestsMemory": {
    title: "◷ Test memory",
    verb: "test",
    flag: "--profile",
    format: "heapprofile",
  },
};

/** @param {import("vscode").ExtensionContext} context */
function activate(context) {
  const vsc = require("vscode");
  // Required here rather than at the top so this file loads outside VS Code
  // with nothing installed — which is what lets `test/resolve.test.mjs` import
  // the real server-resolution helpers instead of a copy of them.
  const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

  // Shared handle to the started language client, so the CodeLens provider can
  // query the server's `vyrn/isDevEntry` predicate for the
  // "▶ Run dev server" lens. Stays null until (and unless) the server starts.
  const lspState = { client: null };

  // A "▶ Run" CodeLens above `fn main` + the command it invokes. Mostly
  // independent of the language server (the Run/test/bench lenses work purely
  // from the document text and a terminal, so they register even if the server
  // binary is missing below); the "▶ Run dev server" lens additionally consults
  // `lspState.client` and simply stays hidden until the server is up.
  registerRun(context, vsc, lspState);
  registerGoals(context, vsc, lspState);
  registerDebug(context, vsc);
  context.subscriptions.push(
    vsc.commands.registerCommand("vyrn.associateLanguages", () => associateLanguages(vsc))
  );

  // Where the language server comes from, first hit wins:
  //   1. the `vyrn.serverPath` setting;
  //   2. `vyrn-lsp` from the installed toolchain — on PATH, or beside the
  //      `vyrn` that is on PATH (release archives carry both);
  //   3. the repository's own debug build, which is what F5 uses.
  const cfg = vsc.workspace.getConfiguration("vyrn");
  let serverPath = cfg.get("serverPath", "");

  if (!serverPath) {
    const win = process.platform === "win32";
    const exe = win ? "vyrn-lsp.exe" : "vyrn-lsp";
    const driver = win ? "vyrn.exe" : "vyrn";
    // 2. The server that came with the toolchain. `vyrn-lsp` ships in the same
    //    release archive as `vyrn` and lands in the same directory, so an
    //    install.sh / install.ps1 user already has it: take it off PATH
    //    directly, or from beside the `vyrn` that is on PATH (a shim or a
    //    symlink into ~/.vyrn/bin resolves through `realpathSync`).
    const installed = onPath(exe) || beside(onPath(driver), exe);
    // 3. Dev fallback: the extension lives at <repo>/editor/vscode, so the
    //    freshly-built dev server is two levels up, then into
    //    compiler/vyrn-lsp/target/debug. Resolved relative to the EXTENSION's
    //    own location, not the workspace folder — the workspace may be empty
    //    (a single .vyrn file opened directly), in which case
    //    `workspaceFolders[0]` is undefined and a relative path fails to spawn.
    const dev = path.join(
      context.extensionPath,
      "..",
      "..",
      "compiler",
      "vyrn-lsp",
      "target",
      "debug",
      exe
    );
    serverPath = installed || dev;
  }

  // A missing server is a setup problem, not a crash. Name every way to get one
  // and bail out cleanly instead of taking down the host.
  if (!fs.existsSync(serverPath)) {
    vsc.window.showWarningMessage(
      `Vyrn: language server not found (looked for "${serverPath}"). ` +
        `Either install the toolchain (the release archive carries vyrn-lsp beside vyrn), ` +
        `or build it with: cargo build --manifest-path compiler/vyrn-lsp/Cargo.toml, ` +
        `or point the "vyrn.serverPath" setting at a binary you already have.`
    );
    return;
  }

  const serverOptions = {
    run: { command: serverPath, transport: TransportKind.stdio },
    debug: { command: serverPath, transport: TransportKind.stdio },
  };

  const clientOptions = {
    // `.vyrn` sources, plus `.vyx`, the generator inputs this extension ships a
    // grammar for. The server registers the other inputs a project's
    // `vyrn.json` lists under `inputs`, and the files its languages map names.
    // A generated module's read-only document is a Vyrn document too.
    documentSelector: [
      { scheme: "file", language: "vyrn" },
      { scheme: "file", language: "vyx" },
      { scheme: "vyrn-gen", language: "vyrn" },
    ],
    // A function, so a restart reads the setting as it is then.
    initializationOptions: () => ({
      costHints: vsc.workspace.getConfiguration("vyrn").get("costHints", true),
      hintStyle: vsc.workspace.getConfiguration("vyrn").get("hints.style", "compact"),
    }),
    // A compact cost hover ends in a link to one of these; no other command runs from one.
    markdown: { isTrusted: { enabledCommands: ["vyrn.whyCost", "vyrn._showWhy"] } },
    // A document the server claims through a `languages` entry reopens as
    // `vyrn-dsl`, so its tab shows that language's icon; the reopened document
    // comes back here and goes to the server. A generator input the server
    // claims through `inputs` keeps its own language.
    middleware: {
      didOpen: (doc, next) =>
        OWN_LANGUAGES.has(doc.languageId) || !readByModule(vsc, doc)
          ? next(doc)
          : vsc.languages.setTextDocumentLanguage(doc, "vyrn-dsl").then(
              () => undefined,
              () => next(doc)
            ),
    },
  };

  const client = new LanguageClient(
    "vyrn-lsp",
    "Vyrn Language Server",
    serverOptions,
    clientOptions
  );

  // `start()` returns a promise that rejects if the server can't be spawned;
  // catching it surfaces a clean error message instead of an unhandled
  // rejection that would crash the Extension Development Host.
  const started = client.start();
  context.subscriptions.push(started);
  // The read-only documents a definition lands in, a generated module's or the
  // builtins': the server answers their text (`vyrn/generatedSource`).
  for (const scheme of ["vyrn-gen", "vyrn-builtin"]) {
    context.subscriptions.push(
      vsc.workspace.registerTextDocumentContentProvider(scheme, {
        provideTextDocumentContent: async (uri) => {
          const text = await lspState.client
            ?.sendRequest("vyrn/generatedSource", { uri: uri.toString() })
            .catch(() => null);
          return text ?? "// The server writes no such document.\n";
        },
      })
    );
  }
  // All `vyrn why` says of one line, in a read-only document beside the code. The URI's
  // query is the `{ uri, line }` the server answers for (`vyrn/whyLine`).
  context.subscriptions.push(
    vsc.workspace.registerTextDocumentContentProvider("vyrn-why", {
      provideTextDocumentContent: async (uri) => {
        const text = await lspState.client
          ?.sendRequest("vyrn/whyLine", JSON.parse(uri.query))
          .catch(() => null);
        return text ?? "The file changed, or the compiler says nothing about this line.\n";
      },
    }),
    vsc.commands.registerCommand("vyrn._showWhy", async (uri, line) => {
      const file = path.posix.basename(vsc.Uri.parse(uri).path);
      const doc = await vsc.workspace.openTextDocument(
        // The time keeps VS Code from showing the text of an earlier edit.
        vsc.Uri.from({
          scheme: "vyrn-why",
          path: `/${file} line ${line}`,
          query: JSON.stringify({ uri, line, at: Date.now() }),
        })
      );
      await vsc.window.showTextDocument(doc, {
        viewColumn: vsc.ViewColumn.Beside,
        preserveFocus: true,
        preview: true,
      });
    })
  );
  // The server reads these settings once, at `initialize`.
  context.subscriptions.push(
    vsc.workspace.onDidChangeConfiguration((e) => {
      const read = ["vyrn.costHints", "vyrn.hints.style"];
      if (read.some((k) => e.affectsConfiguration(k)) && lspState.client) {
        lspState.client.restart().catch(() => undefined);
      }
    })
  );
  started
    .then(() => {
      // The server is up: expose it to the CodeLens provider and nudge VS Code
      // to recompute lenses now that "▶ Run dev server" can be answered.
      lspState.client = client;
      vsc.commands.executeCommand("vyrn._refreshDevLens");
    })
    .catch((err) => {
      vsc.window.showErrorMessage(
        `Vyrn: failed to start language server "${serverPath}": ${err.message}`
      );
    });
}

/**
 * Register the "▶ Run" CodeLens over `fn main` and the `vyrn.run` command that
 * it fires. Vyrn's only entry point is `fn main`, so that is the one place a
 * "run this program" affordance belongs.
 *
 * @param {import("vscode").ExtensionContext} context
 * @param {typeof import("vscode")} vsc
 * @param {{ client: import("vscode-languageclient/node").LanguageClient | null }} lspState
 */
function registerRun(context, vsc, lspState) {
  // Fired to make VS Code re-request CodeLenses — used once the language server
  // finishes starting, so the async "▶ Run dev server" lens can
  // appear without the user having to edit the file first.
  const onDidChangeCodeLenses = new vsc.EventEmitter();

  // CodeLenses: "▶ Run" over each `fn main`, and — for tests — a
  // "▶ Run test" over each `test "name" { .. }` plus a "▶ Run all tests" over
  // the first one. A fresh regex per pass (the `g` flag makes `lastIndex`
  // stateful — never share it across calls).
  const provider = {
    onDidChangeCodeLenses: onDidChangeCodeLenses.event,
    async provideCodeLenses(document) {
      const lenses = [];
      const text = document.getText();
      const mainRe = /^[ \t]*fn\s+main\s*\(/gm;
      let m;
      while ((m = mainRe.exec(text)) !== null) {
        const pos = document.positionAt(m.index);
        const range = new vsc.Range(pos, pos);
        lenses.push(
          new vsc.CodeLens(range, {
            title: "▶ Run",
            command: "vyrn.run",
            arguments: [document.uri],
          }),
          new vsc.CodeLens(range, {
            title: "◆ Debug",
            command: "vyrn.debug",
            arguments: [document.uri],
          })
        );
        // Beside it: "why is this slow" arrives while the reader looks at the code.
        for (const [command, p] of Object.entries(PROFILES).filter(([, p]) => p.verb === "run")) {
          lenses.push(
            new vsc.CodeLens(range, { title: p.title, command, arguments: [document.uri] })
          );
        }
        // A zero-width match can't happen here (the pattern consumes `fn main(`),
        // but guard against an accidental infinite loop regardless.
        if (mainRe.lastIndex === m.index) mainRe.lastIndex++;
      }

      // `test "name"` blocks. The name is captured so the lens can filter to it
      // with `vyrn test --name "<name>"`. Mirrors the parser's contextual
      // recognition: `test` directly before a string literal.
      const testRe = /^[ \t]*test\s+"((?:[^"\\]|\\.)*)"/gm;
      let first = true;
      let t;
      while ((t = testRe.exec(text)) !== null) {
        const pos = document.positionAt(t.index);
        const range = new vsc.Range(pos, pos);
        const name = t[1];
        if (first) {
          lenses.push(
            new vsc.CodeLens(range, {
              title: "▶ Run all tests",
              command: "vyrn.testAll",
              arguments: [document.uri],
            })
          );
          // A suite is where a slow test hides, so the lenses profile the whole run.
          for (const [command, p] of Object.entries(PROFILES).filter(([, p]) => p.verb === "test")) {
            lenses.push(
              new vsc.CodeLens(range, { title: p.title, command, arguments: [document.uri] })
            );
          }
          first = false;
        }
        lenses.push(
          new vsc.CodeLens(range, {
            title: "▶ Run test",
            command: "vyrn.test",
            arguments: [document.uri, name],
          })
        );
        if (testRe.lastIndex === t.index) testRe.lastIndex++;
      }

      // `bench "name"` blocks: "▶ Run bench" over each, "▶ Run all
      // benches" over the first. Same contextual shape as `test`.
      const benchRe = /^[ \t]*bench\s+"((?:[^"\\]|\\.)*)"/gm;
      let firstBench = true;
      let b;
      while ((b = benchRe.exec(text)) !== null) {
        const pos = document.positionAt(b.index);
        const range = new vsc.Range(pos, pos);
        const name = b[1];
        if (firstBench) {
          lenses.push(
            new vsc.CodeLens(range, {
              title: "▶ Run all benches",
              command: "vyrn.benchAll",
              arguments: [document.uri],
            })
          );
          firstBench = false;
        }
        lenses.push(
          new vsc.CodeLens(range, {
            title: "▶ Run bench",
            command: "vyrn.bench",
            arguments: [document.uri, name],
          })
        );
        if (benchRe.lastIndex === b.index) benchRe.lastIndex++;
      }

      // The derived wire path above each procedure a generator mounts, and what the
      // last profile counted in each function (`vyrn.costHints`; none when it is off).
      // The path is derived from the file's own location and the
      // export's name, so nothing in the buffer states it — which is exactly
      // what makes it worth a lens. Semantic, and it comes from the symbol map
      // the generator baked in, so the server answers it (`vyrn/routeLenses`,
      // `vyrn/costLenses`).
      //
      // How the check left each theorem (`vyrn/theoremLenses`), from the run that made
      // the diagnostics.
      //
      // No command on a route: a POST endpoint is not something a click can usefully open,
      // and the lens exists to make a derived fact visible rather than to do
      // anything. `command: ""` is VS Code's own spelling for a lens that is
      // text.
      if (lspState.client) {
        for (const method of ["vyrn/routeLenses", "vyrn/costLenses", "vyrn/theoremLenses"]) {
          let answered = [];
          try {
            answered = await lspState.client.sendRequest(method, {
              textDocument: { uri: document.uri.toString() },
            });
          } catch (_e) {
            answered = []; // server down / not ready: no such lenses, no error noise.
          }
          for (const r of answered || []) {
            const pos = new vsc.Position(r.line, 0);
            // A theorem's lens, the one with a name, prints the axioms it rests on.
            const command = r.name
              ? { command: "vyrn.axioms", arguments: [document.uri, r.name] }
              : { command: "" };
            lenses.push(new vsc.CodeLens(new vsc.Range(pos, pos), { title: r.title, ...command }));
          }
        }
      }

      // "▶ Run dev server": shown ONLY on a dev-server entry — a root
      // that imports `std/rpc` and has an `rpcServer(...)` call site. That
      // predicate is semantic, so the language server answers it (`vyrn/isDevEntry`)
      // rather than a brittle client-side regex. The lens sits above `fn main`
      // (or line 1 if there is none), alongside the "▶ Run" lens.
      if (lspState.client) {
        let isDev = false;
        try {
          isDev = await lspState.client.sendRequest("vyrn/isDevEntry", {
            textDocument: { uri: document.uri.toString() },
          });
        } catch (_e) {
          isDev = false; // server down / not ready: no dev lens, no error noise.
        }
        if (isDev) {
          const mainMatch = /^[ \t]*fn\s+main\s*\(/m.exec(text);
          const pos = document.positionAt(mainMatch ? mainMatch.index : 0);
          const range = new vsc.Range(pos, pos);
          lenses.push(
            new vsc.CodeLens(range, {
              title: "▶ Run dev server",
              command: "vyrn.dev",
              arguments: [document.uri],
            })
          );
        }
      }
      return lenses;
    },
  };

  context.subscriptions.push(
    vsc.languages.registerCodeLensProvider({ scheme: "file", language: "vyrn" }, provider),
    // Internal: fire the lens-refresh event (used when the server finishes
    // starting so the dev-server lens can appear without a manual edit).
    vsc.commands.registerCommand("vyrn._refreshDevLens", () => onDidChangeCodeLenses.fire())
  );

  context.subscriptions.push(
    vsc.commands.registerCommand("vyrn.run", (uri) => runVyrn(vsc, uri, (file) => ["run", file])),
    vsc.commands.registerCommand("vyrn.testAll", (uri) =>
      runVyrn(vsc, uri, (file) => ["test", file])
    ),
    // The name is the JSON-string body as it appears in source (with escapes);
    // unescape it so `vyrn test --name` matches the runtime test name.
    vsc.commands.registerCommand("vyrn.test", (uri, name) =>
      runVyrn(vsc, uri, (file) => ["test", file, "--name", unescapeTestName(name)])
    ),
    // Benches: `vyrn bench` compiles native and times; a single-bench
    // lens filters with `--name` exactly like `vyrn.test`.
    vsc.commands.registerCommand("vyrn.benchAll", (uri) =>
      runVyrn(vsc, uri, (file) => ["bench", file])
    ),
    vsc.commands.registerCommand("vyrn.bench", (uri, name) =>
      runVyrn(vsc, uri, (file) => ["bench", file, "--name", unescapeTestName(name)])
    ),
    ...Object.entries(PROFILES).map(([command, p]) =>
      vsc.commands.registerCommand(command, (uri) => runProfile(vsc, uri, p))
    ),
    vsc.commands.registerCommand("vyrn.whyCost", (uri) =>
      runVyrn(vsc, uri, (file) => ["why", "--cost", file])
    ),
    // The axioms a theorem rests on. Its lens names it; the palette asks.
    vsc.commands.registerCommand("vyrn.axioms", async (uri, name) => {
      const of = name || (await vsc.window.showInputBox({ prompt: "Theorem name" }));
      if (of) runVyrn(vsc, uri, (file) => ["why", "--axioms", of, file]);
    }),
    // "▶ Run dev server": `vyrn dev` is manifest-driven (it reads the
    // project's `server`/`client` keys), so this runs it in the manifest
    // directory, in a dedicated restartable terminal.
    vsc.commands.registerCommand("vyrn.dev", (uri) => runDev(vsc, uri))
  );
}

/**
 * The debugger. `vyrn debug` is the adapter: it speaks the Debug Adapter Protocol on
 * stdin and stdout, so the extension only says which program to start.
 */
function registerDebug(context, vsc) {
  context.subscriptions.push(
    vsc.debug.registerDebugAdapterDescriptorFactory("vyrn", {
      createDebugAdapterDescriptor(session) {
        const { command, args } = resolveVyrn(vsc, session.configuration.program);
        return new vsc.DebugAdapterExecutable(command, [...args, "debug"]);
      },
    }),
    vsc.debug.registerDebugConfigurationProvider("vyrn", {
      resolveDebugConfiguration(folder, config) {
        const editor = vsc.window.activeTextEditor;
        const file =
          editor && editor.document.languageId === "vyrn" ? editor.document.uri.fsPath : undefined;
        const launch = debugLaunch(config, file, folder && folder.uri.fsPath);
        if (!launch) vsc.window.showWarningMessage("Vyrn: no file to debug.");
        return launch;
      },
    }),
    vsc.commands.registerCommand("vyrn.debug", (uri) => {
      const target = uri || (vsc.window.activeTextEditor && vsc.window.activeTextEditor.document.uri);
      if (!target || target.scheme !== "file") {
        vsc.window.showWarningMessage("Vyrn: no file to debug.");
        return;
      }
      const folder = vsc.workspace.getWorkspaceFolder(target);
      return vsc.debug.startDebugging(
        folder,
        debugLaunch({}, target.fsPath, folder && folder.uri.fsPath)
      );
    })
  );
}

/**
 * The launch VS Code starts for `config`, a `launch.json` entry, or `{}` for F5 in a folder
 * with none. An entry that names no program debugs `file`, the open one. Undefined if
 * neither names one. The program runs in `folder`, as a terminal does, unless the entry says
 * otherwise; with no folder open it runs beside its file.
 */
function debugLaunch(config, file, folder) {
  const program = config.program || file;
  if (!program) return undefined;
  return {
    type: "vyrn",
    request: "launch",
    name: `Debug ${path.basename(program)}`,
    cwd: folder || path.dirname(program),
    ...config,
    program,
  };
}

/**
 * The goal panel beside the editor, as Lean's infoview: `vyrn.goals` opens it,
 * and each cursor move in a Vyrn document asks the server's `vyrn/goals` for
 * the goals before and after the tactic under the cursor.
 */
function registerGoals(context, vsc, lspState) {
  let panel = null;
  const show = async (editor) => {
    if (!panel || !editor || editor.document.languageId !== "vyrn" || !lspState.client) return;
    let answer = null;
    try {
      answer = await lspState.client.sendRequest("vyrn/goals", {
        textDocument: { uri: editor.document.uri.toString() },
        position: editor.selection.active,
      });
    } catch (_e) {
      answer = null; // server down / not ready: the panel says there is nothing here.
    }
    if (panel) panel.webview.html = goalsHtml(answer);
  };
  context.subscriptions.push(
    vsc.commands.registerCommand("vyrn.goals", () => {
      if (!panel) {
        panel = vsc.window.createWebviewPanel(
          "vyrn.goals",
          "Vyrn Goals",
          { viewColumn: vsc.ViewColumn.Beside, preserveFocus: true },
          {}
        );
        panel.onDidDispose(() => (panel = null));
      }
      show(vsc.window.activeTextEditor);
    }),
    vsc.window.onDidChangeTextEditorSelection((e) => show(e.textEditor))
  );
}

/**
 * The goal panel's page for an answer of `vyrn/goals`: `{ before, after }`,
 * each goal `{ hyps, target }`, `after` null for an arm or a failed tactic;
 * or null where the cursor is on no tactic.
 *
 * @param {{ before: {hyps: string[], target: string}[], after: ({hyps: string[], target: string}[] | null) } | null} answer
 * @returns {string}
 */
function goalsHtml(answer) {
  const esc = (t) =>
    String(t).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const goals = (gs) =>
    gs.length === 0
      ? "<p>no goals</p>"
      : gs
          .map((g) => `<pre>${[...g.hyps, `|- ${g.target}`].map(esc).join("\n")}</pre>`)
          .join("");
  const body = !answer
    ? "<p>The cursor is on no tactic.</p>"
    : `<h3>Before</h3>${goals(answer.before)}` +
      (answer.after ? `<h3>After</h3>${goals(answer.after)}` : "");
  return `<!DOCTYPE html><html><body>${body}</body></html>`;
}

/**
 * Turn the source spelling of a test name (the characters between the quotes,
 * with `\"`/`\\` escapes) into its runtime value, so `--name` matches.
 *
 * @param {string} s
 * @returns {string}
 */
function unescapeTestName(s) {
  return String(s).replace(/\\(["\\])/g, "$1");
}

/**
 * The first executable named `exe` on PATH, with symlinks and shims resolved to
 * the real file — so "what is beside it" means what is beside the binary, not
 * what is beside the link. Null if PATH has none. No dependency: `which` is a
 * loop over `process.env.PATH`, and this needs no PATHEXT search because every
 * caller passes the full file name including `.exe`.
 *
 * @param {string} exe
 * @returns {string | null}
 */
function onPath(exe) {
  const dirs = (process.env.PATH || "").split(path.delimiter);
  for (const dir of dirs) {
    if (!dir) continue;
    const candidate = path.join(dir, exe);
    try {
      if (fs.existsSync(candidate)) return fs.realpathSync(candidate);
    } catch (_e) {
      // An unreadable PATH entry is not this extension's problem: keep looking.
    }
  }
  return null;
}

/**
 * `exe` in the same directory as `anchor`, if both exist. Null when the anchor
 * is null, so it composes directly with [onPath].
 *
 * @param {string | null} anchor
 * @param {string} exe
 * @returns {string | null}
 */
function beside(anchor, exe) {
  if (!anchor) return null;
  const candidate = path.join(path.dirname(anchor), exe);
  return fs.existsSync(candidate) ? candidate : null;
}

/**
 * The Vyrn repo root that owns `startDir`: the nearest ancestor containing
 * `compiler/Cargo.toml`. Walking up from the FILE (not the workspace folder)
 * is what makes the run command work when a subdirectory — `examples/`, a
 * project scaffold — is opened as the workspace: the workspace root then has
 * no `compiler/`, but an ancestor does.
 *
 * @param {string} startDir
 * @returns {string | null}
 */
function findRepoRoot(startDir) {
  let dir = startDir;
  for (let i = 0; i < 12; i++) {
    if (fs.existsSync(path.join(dir, "compiler", "Cargo.toml"))) return dir;
    const parent = path.dirname(dir);
    if (parent === dir) return null; // filesystem root
    dir = parent;
  }
  return null;
}

/**
 * Run vyrn against a `.vyrn` file in the integrated terminal. `buildArgs(file)`
 * returns the full vyrn argument vector (e.g. `["run", file]` or
 * `["test", file, "--name", "..."]`). Resolution order for the compiler (first
 * hit wins):
 *   1. the `vyrn.path` setting, if set;
 *   2. `<repo>/compiler/target/release/vyrn.exe`, if it exists;
 *   3. `<repo>/compiler/target/debug/vyrn.exe`, if it exists;
 *   4. `cargo run -q --manifest-path <repo>/compiler/Cargo.toml -p vyrn-cli -- <args>`;
 *   5. no repo found at all: bare `vyrn <args>` (PATH install).
 * `<repo>` is found by walking up from the file (see [findRepoRoot]).
 *
 * @param {typeof import("vscode")} vsc
 * @param {import("vscode").Uri=} uri  the file (defaults to the active editor)
 * @param {(file: string) => string[]} buildArgs  vyrn args for the resolved file
 */
function runVyrn(vsc, uri, buildArgs) {
  const target = uri || (vsc.window.activeTextEditor && vsc.window.activeTextEditor.document.uri);
  if (!target || target.scheme !== "file") {
    vsc.window.showWarningMessage("Vyrn: no file to run.");
    return;
  }
  const file = target.fsPath;
  const command = resolveVyrnCommand(vsc, file, buildArgs(file));

  // Reuse a single named terminal rather than spawning one per click.
  const name = "vyrn";
  let terminal = vsc.window.terminals.find((t) => t.name === name);
  if (!terminal) {
    terminal = vsc.window.createTerminal(name);
  }
  terminal.show(true);
  terminal.sendText(command);
}

/**
 * Run `file` under the profiler in a terminal, then open the run in VS Code's profile viewer.
 *
 * @param {typeof import("vscode")} vsc
 * @param {import("vscode").Uri | undefined} uri
 * @param {{ title: string, verb: string, flag: string, format: string }} profile
 */
async function runProfile(vsc, uri, profile) {
  const target = uri || (vsc.window.activeTextEditor && vsc.window.activeTextEditor.document.uri);
  if (!target || target.scheme !== "file") {
    vsc.window.showWarningMessage("Vyrn: no file to profile.");
    return;
  }
  const file = target.fsPath;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "vyrn-profile-"));
  const out = path.join(dir, `${path.basename(file, path.extname(file))}.${profile.format}`);
  for (const { args, mayFail } of profileSteps(file, out, profile)) {
    const code = await runTask(vsc, "vyrn profile", resolveVyrnCommand(vsc, file, args));
    if (code === undefined || (code !== 0 && !mayFail)) return;
  }
  await vsc.commands.executeCommand("vscode.open", vsc.Uri.file(out));
}

/**
 * The commands of a profile: check `file`, measure it, write the run to `out`. The check is
 * there because the measured command's exit code is the program's own, or a failed test's, and
 * those runs were still measured; without it a compile error would open the run before. The
 * flag comes before the file: in `vyrn run`, everything after the file is the program's own.
 */
function profileSteps(file, out, { verb, flag }) {
  return [
    { args: ["check", file] },
    { args: [verb, flag, file], mayFail: true },
    { args: ["profile", file, "-o", out] },
  ];
}

/** Run a shell command as a task in one shared terminal; its exit code, if it has one. */
async function runTask(vsc, name, command) {
  const task = new vsc.Task(
    { type: "vyrn", task: name },
    vsc.TaskScope.Workspace,
    name,
    "vyrn",
    new vsc.ShellExecution(command)
  );
  task.presentationOptions = { panel: vsc.TaskPanelKind.Shared, showReuseMessage: false };
  let ended;
  const code = new Promise((resolve) => {
    ended = vsc.tasks.onDidEndTaskProcess((e) => {
      if (e.execution === run) resolve(e.exitCode);
    });
  });
  const run = await vsc.tasks.executeTask(task);
  try {
    return await code;
  } finally {
    ended.dispose();
  }
}

/**
 * The terminal command line that runs `vyrn <args>` for a file.
 *
 * @param {typeof import("vscode")} vsc
 * @param {string} file  the .vyrn file (used only to locate the repo)
 * @param {string[]} args  the vyrn argument vector (e.g. `["run", file]`, `["dev"]`)
 * @returns {string}
 */
function resolveVyrnCommand(vsc, file, args) {
  const { command, args: first } = resolveVyrn(vsc, file);
  return invoke(command, [...first, ...args]);
}

/**
 * The program that is `vyrn` for a file, and the arguments that come before its own
 * (first hit wins):
 *   1. the `vyrn.path` setting, if set;
 *   2. `<repo>/compiler/target/release/vyrn(.exe)`, if it exists;
 *   3. `<repo>/compiler/target/debug/vyrn(.exe)`, if it exists;
 *   4. `cargo run -q --manifest-path <repo>/compiler/Cargo.toml -p vyrn-cli --`;
 *   5. no repo found at all: `vyrn` on PATH.
 * `<repo>` is found by walking up from the file (see [findRepoRoot]).
 *
 * @param {typeof import("vscode")} vsc
 * @param {string} file
 * @returns {{ command: string, args: string[] }}
 */
function resolveVyrn(vsc, file) {
  const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
  const cfg = vsc.workspace.getConfiguration("vyrn");
  const vyrnPath = cfg.get("path", "");
  const repo = findRepoRoot(path.dirname(file));

  if (vyrnPath) {
    return { command: vyrnPath, args: [] };
  }
  if (repo) {
    const release = path.join(repo, "compiler", "target", "release", exe);
    const debug = path.join(repo, "compiler", "target", "debug", exe);
    if (fs.existsSync(release)) {
      return { command: release, args: [] };
    }
    if (fs.existsSync(debug)) {
      return { command: debug, args: [] };
    }
    const manifest = path.join(repo, "compiler", "Cargo.toml");
    return {
      command: "cargo",
      args: ["run", "-q", "--manifest-path", manifest, "-p", "vyrn-cli", "--"],
    };
  }
  // Not inside a Vyrn repo: assume an installed `vyrn` on PATH (and point at the
  // setting if that guess is wrong).
  vsc.window.setStatusBarMessage(
    'Vyrn: no compiler/ found above this file — using `vyrn` from PATH ' +
      '(set "vyrn.path" if that is not what you want)',
    8000
  );
  return { command: "vyrn", args: [] };
}

/**
 * The nearest ancestor directory of `startDir` that contains a `vyrn.json`, or
 * null. `vyrn dev` reads its `server`/`client` keys, so this is the directory
 * the command must run in.
 *
 * @param {string} startDir
 * @returns {string | null}
 */
function findManifestDir(startDir) {
  let dir = startDir;
  for (let i = 0; i < 20; i++) {
    if (fs.existsSync(path.join(dir, "vyrn.json"))) return dir;
    const parent = path.dirname(dir);
    if (parent === dir) return null; // filesystem root
    dir = parent;
  }
  return null;
}

/**
 * "▶ Run dev server". `vyrn dev` is manifest-driven — it reads the
 * project's `server`/`client` keys from `vyrn.json` and takes NO file argument —
 * so this runs `vyrn dev` in the project's manifest directory (the file's
 * nearest `vyrn.json`; falling back to the file's own dir if none is found, so
 * the CLI's own "needs a vyrn.json" error surfaces).
 *
 * The command runs in a DEDICATED terminal named `vyrn dev`, with restart
 * semantics: an existing one is disposed and replaced on re-click, so two
 * stacked dev servers never fight over the port.
 *
 * @param {typeof import("vscode")} vsc
 * @param {import("vscode").Uri=} uri  the server file (defaults to the active editor)
 */
function runDev(vsc, uri) {
  const target = uri || (vsc.window.activeTextEditor && vsc.window.activeTextEditor.document.uri);
  if (!target || target.scheme !== "file") {
    vsc.window.showWarningMessage("Vyrn: no file to run.");
    return;
  }
  const file = target.fsPath;
  const cwd = findManifestDir(path.dirname(file)) || path.dirname(file);
  const command = resolveVyrnCommand(vsc, file, ["dev"]);

  // Dedicated, restartable terminal: dispose an existing "vyrn dev" first so a
  // re-click restarts the server rather than stacking a second one on the port.
  const name = "vyrn dev";
  const existing = vsc.window.terminals.find((t) => t.name === name);
  if (existing) {
    existing.dispose();
  }
  const terminal = vsc.window.createTerminal({ name, cwd });
  terminal.show(true);
  terminal.sendText(command);
}

/**
 * Build a terminal command that invokes the quoted program `exe` with `args`.
 * A quoted path is a plain string literal in PowerShell (the modern default
 * shell on Windows) and would be echoed, not run — so on Windows the call
 * operator `&` is prepended to actually execute it. POSIX shells run a quoted
 * path directly, so no prefix there.
 *
 * @param {string} exe
 * @param {string[]} args
 * @returns {string}
 */
function invoke(exe, args) {
  const line = [quote(exe)].concat(args.map(quote)).join(" ");
  return process.platform === "win32" ? `& ${line}` : line;
}

/**
 * Quote a single path/argument for the integrated terminal: PowerShell rules
 * (double quotes, backtick escapes) on Windows, POSIX single quotes elsewhere.
 *
 * @param {string} s
 * @returns {string}
 */
function quote(s) {
  if (process.platform === "win32") {
    // The integrated terminal on Windows is PowerShell (the `&` in `invoke`
    // already assumes it). Inside its double-quoted strings a backtick, a `$`
    // and a `"` are all live: each is escaped with a backtick, and a literal
    // backtick doubles. Order matters — the backtick that escapes `"` is
    // inserted after literal backticks have been doubled.
    return `"${s.replace(/`/g, "``").replace(/\$/g, "`$").replace(/"/g, '`"')}"`;
  }
  // POSIX shells: single quotes keep every byte literal except `'` itself,
  // which closes the string, is an escaped literal quote, and reopens.
  return `'${s.replace(/'/g, `'\\''`)}'`;
}

/**
 * The `files.associations` that open every file a `languages` entry gives a
 * module as `vyrn-dsl`. `manifests` holds each `vyrn.json`'s text and its
 * directory relative to the workspace folder. VS Code matches a pattern with a
 * `/` against the whole path and one without against the file name, so a glob
 * below the folder's root is written under `**` and a root one as it is. An
 * entry with `"module": null` serves no module and gets no association.
 *
 * @param {{ dir: string, text: string }[]} manifests
 * @returns {Record<string, string>}
 */
function languageAssociations(manifests) {
  /** @type {Record<string, string>} */
  const out = {};
  for (const { dir, text } of manifests) {
    let languages;
    try {
      languages = JSON.parse(text).languages;
    } catch {
      continue;
    }
    if (!Array.isArray(languages)) continue;
    const base = dir.split(path.sep).join("/");
    for (const l of languages) {
      if (!l || typeof l.files !== "string" || l.module == null) continue;
      const glob = base ? `${base}/${l.files}` : l.files;
      const key = !glob.includes("/") || glob.startsWith("**/") ? glob : `**/${glob}`;
      out[key] = "vyrn-dsl";
    }
  }
  return out;
}

/**
 * Whether a module reads `doc`: the last `languages` entry of its nearest
 * `vyrn.json` whose glob matches it names one. VS Code matches each glob
 * relative to the manifest, as it matches the patterns the server registers.
 *
 * @param {typeof import("vscode")} vsc
 * @param {import("vscode").TextDocument} doc
 */
function readByModule(vsc, doc) {
  const dir = doc.uri.scheme === "file" ? findManifestDir(path.dirname(doc.uri.fsPath)) : null;
  if (!dir) return false;
  let languages;
  try {
    languages = JSON.parse(fs.readFileSync(path.join(dir, "vyrn.json"), "utf8")).languages;
  } catch {
    return false;
  }
  if (!Array.isArray(languages)) return false;
  const matches = (l) =>
    l && typeof l.files === "string" &&
    vsc.languages.match({ pattern: new vsc.RelativePattern(dir, l.files) }, doc) > 0;
  const last = languages.findLast(matches);
  return Boolean(last && last.module != null);
}

/**
 * Writes the associations of every `vyrn.json` in each workspace folder into
 * that folder's `.vscode/settings.json`, beside the ones already there.
 *
 * @param {typeof import("vscode")} vsc
 */
async function associateLanguages(vsc) {
  let written = 0;
  for (const folder of vsc.workspace.workspaceFolders || []) {
    const pattern = new vsc.RelativePattern(folder, "**/vyrn.json");
    const found = await vsc.workspace.findFiles(pattern, "**/node_modules/**");
    const manifests = found.map((u) => ({
      dir: path.relative(folder.uri.fsPath, path.dirname(u.fsPath)),
      text: fs.readFileSync(u.fsPath, "utf8"),
    }));
    const add = languageAssociations(manifests);
    if (!Object.keys(add).length) continue;
    const files = vsc.workspace.getConfiguration("files", folder.uri);
    const have = files.inspect("associations")?.workspaceFolderValue || {};
    await files.update("associations", { ...have, ...add }, vsc.ConfigurationTarget.WorkspaceFolder);
    written += Object.keys(add).length;
  }
  vsc.window.showInformationMessage(`Vyrn: ${written} language association(s) written.`);
}

function deactivate() {}

// `onPath`, `beside`, `languageAssociations`, `goalsHtml` and `debugLaunch` are exported for the tests under
// `test/`. VS Code reads `activate`/`deactivate` and ignores the rest.
module.exports = {
  activate,
  deactivate,
  onPath,
  beside,
  languageAssociations,
  goalsHtml,
  debugLaunch,
  PROFILES,
  profileSteps,
};