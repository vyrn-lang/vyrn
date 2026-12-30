import { runVyrn } from "./wasi-min.js";

const TRAP = /(?:^|\n)error: ([^]*)$/;

self.onmessage = async ({ data: { module, stdin, tests, only } }) => {
  let said = "";
  try {
    const { exitCode, stdout, stderr, exports } = await runVyrn(module, { stdin, onStderr: (text) => (said += text) });
    const doors = tests ? Object.keys(exports).filter((name) => name.startsWith("__vyrn_body_")) : [];
    for (let k = 0; k < doors.length; k++) if ((only ?? k) === k) self.postMessage({ test: k, failed: await failure(exports[`__vyrn_body_${k}`]) });
    self.postMessage({ result: { exitCode, stdout, stderr } });
  } catch (err) {
    self.postMessage({ error: String((err && err.message) || err) });
  }

  // Why the `test` block refused, null when it did not: the module's own last `error:` line, else the engine's words.
  async function failure(door) {
    said = "";
    try {
      await door();
      return null;
    } catch (err) {
      return TRAP.exec(said)?.[1].trimEnd() ?? String((err && err.message) || err);
    }
  }
};
