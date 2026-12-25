import { runVyrn } from "./wasi-min.js";

self.onmessage = async ({ data: { module, stdin } }) => {
  try {
    const { exitCode, stdout, stderr } = await runVyrn(module, { stdin });
    self.postMessage({ result: { exitCode, stdout, stderr } });
  } catch (err) {
    self.postMessage({ error: String((err && err.message) || err) });
  }
};
