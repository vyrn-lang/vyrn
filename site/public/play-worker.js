import { instantiatePlay } from "./play-wasm.js";

let module = null;
let play = null;

self.onmessage = async ({ data }) => {
  if (data.module) {
    module = data.module;
    return;
  }
  try {
    play ??= await instantiatePlay(module);
    self.postMessage({ result: play[data.call](...data.args) });
  } catch (err) {
    // A RangeError mid-call leaves an instance that panics on the next call, so the next call gets a fresh one.
    play = null;
    self.postMessage({ error: String((err && err.message) || err), deep: err instanceof RangeError });
  }
};
