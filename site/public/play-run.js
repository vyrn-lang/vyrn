const RUN_LIMIT_MS = 5000;

const TOO_DEEP =
  "This program nests deeper than the browser's own stack allows while the compiler reads it. The ceiling is the engine's, not the language's: `vyrn run` compiles this program.";

let worker = null;
let runTimer = null;
let runs = 0;

export function stopWorker() {
  runs++;
  clearTimeout(runTimer);
  runTimer = null;
  if (worker) {
    worker.terminate();
    worker = null;
  }
}

// Compiles `src` with `compiler`, then runs the module in a worker of its own, which the limit can end.
export async function runInWorker(src, stdin, project, compiler, { done, fail }) {
  stopWorker();
  const mine = runs;
  let answer;
  try {
    answer = await compiler.compile(src, project);
  } catch (err) {
    if (mine === runs) fail(err.deep ? TOO_DEEP : err.message, "Stopped");
    return;
  }
  if (mine !== runs) return;
  if (!answer.module) {
    done(answer);
    return;
  }
  worker = new Worker(new URL("play-runner.js", import.meta.url), { type: "module" });
  worker.onmessage = ({ data }) => {
    stopWorker();
    if (data.error === undefined) done(data.result);
    else fail(data.error, "Stopped");
  };
  worker.onerror = () => {
    stopWorker();
    fail("The playground worker failed to start.", "Failed");
  };
  runTimer = setTimeout(() => {
    stopWorker();
    fail(`Stopped after ${RUN_LIMIT_MS / 1000} seconds. The program was still running.`, "Stopped");
  }, RUN_LIMIT_MS);
  worker.postMessage({ module: answer.module, stdin });
}

export function say(pane, text, cls) {
  pane.textContent = "";
  const el = document.createElement("span");
  el.className = cls || "dim";
  el.textContent = text;
  pane.append(el);
}

function block(cls, text) {
  const el = document.createElement("div");
  el.className = cls;
  el.textContent = text;
  return el;
}

export function showRun(pane, r) {
  pane.textContent = "";
  if (r.stdout) pane.append(block("stdout", r.stdout));
  if (r.stderr) pane.append(block("stderr", r.stderr));
  pane.append(block("exit " + (r.exitCode === 0 ? "good" : "bad"), "exit " + r.exitCode));
  if (!r.stdout && !r.stderr) {
    const nothing = document.createElement("span");
    nothing.className = "dim";
    nothing.textContent = "The program wrote nothing. ";
    pane.prepend(nothing);
  }
}
