// The compiler, off the page's thread. One module is downloaded and compiled per page, and every editor on the
// page shares two workers over it, so a slow check never holds back the colours or a completion.
const LANES = {
  edit: ["files", "tokens", "complete", "hover", "signature", "definition", "rename", "format", "tests", "references", "main", "stdExports", "exports", "importEdit"],
  build: ["check", "names", "lenses", "why", "compile", "compileTests"],
};
const CALL_LIMIT_MS = 15000;

let opened = null;

export function openCompiler() {
  opened ??= fetchModule().then(compilerOf, (err) => {
    opened = null;
    throw err;
  });
  return opened;
}

async function fetchModule() {
  const source = await fetch(new URL("play.wasm", import.meta.url));
  if (!source.ok) throw new Error(`play.wasm: ${source.status} ${source.statusText}`);
  // Not compileStreaming: it needs a content type a static host may not send.
  return WebAssembly.compile(await source.arrayBuffer());
}

const compilerWorker = (module) => {
  const worker = new Worker(new URL("play-worker.js", import.meta.url), { type: "module" });
  worker.postMessage({ module });
  return worker;
};

function compilerOf(module) {
  const api = {};
  for (const calls of Object.values(LANES)) {
    const ask = lane(() => compilerWorker(module), CALL_LIMIT_MS);
    for (const call of calls) api[call] = (...args) => answered(ask, call, args);
  }
  return api;
}

// A call that read files of a repository or packages that are not loaded answers which, as `{needs, packages}`. It is
// asked again with the project that `bring` answers, which has them. One that did not come is absent no more, and a
// package has its error, so each turn has fewer to ask for.
export async function answered(ask, call, args) {
  for (;;) {
    const result = await ask(call, args.map((a) => (a?.bring ? { ...a, bring: undefined } : a)));
    const at = result?.needs ? args.findIndex((a) => a?.bring) : -1;
    if (at < 0) return result;
    args = args.with(at, await args[at].bring(result));
  }
}

// Sends one call at a time to a worker, in order. A call past its limit ends the worker, and the next call starts
// another. The limit counts from the call's own start, not from the wait behind the calls before it.
export function lane(start, limitMs) {
  let worker = null;
  let timer = null;
  const waiting = [];

  function next() {
    if (!waiting.length) return;
    if (!worker) {
      worker = start();
      worker.onmessage = (e) => settle(e.data);
      worker.onerror = () => drop("The compiler's worker failed to start.");
    }
    timer = setTimeout(() => drop(`The compiler was stopped after ${limitMs / 1000} seconds.`), limitMs);
    worker.postMessage({ call: waiting[0].call, args: waiting[0].args });
  }

  function drop(error) {
    worker.terminate();
    worker = null;
    settle({ error });
  }

  function settle({ result, error, deep }) {
    clearTimeout(timer);
    const { resolve, reject } = waiting.shift();
    if (error === undefined) resolve(result);
    else reject(Object.assign(new Error(error), { deep: deep === true }));
    next();
  }

  return (call, args) =>
    new Promise((resolve, reject) => {
      waiting.push({ call, args, resolve, reject });
      if (waiting.length === 1) next();
    });
}
