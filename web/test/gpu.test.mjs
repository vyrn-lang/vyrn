// A kernel whose start the browser refuses with an exception: the loop ends as failed, so the
// program runs it on the CPU, and the reason is kept (`vyrn-gpu.js`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { library } from "../vyrn-gpu.js";

const AT = 1024; // the table of a job
const SLOTS = 2048; // the kernel's slots
const ARRAY = 4096; // the array the loop changes
const [RUN, WHY, LAND] = [0, 4, 9];
const FAILED = 2;

const buffer = () => ({ getMappedRange: () => new ArrayBuffer(64), unmap() {}, destroy() {} });

test("an exception as a kernel starts ends its loop as failed", async () => {
  let scopes = 0;
  const device = {
    lost: new Promise(() => {}),
    queue: { writeBuffer() {}, submit() {} },
    createBuffer: buffer,
    createCommandEncoder: () => ({}),
    createBindGroupLayout: () => ({}),
    createPipelineLayout: () => ({}),
    createShaderModule: () => { throw new Error("no room for a module"); },
    pushErrorScope() { scopes++; },
    popErrorScope: async () => { scopes--; return null; },
  };
  const limits = { maxStorageBufferBindingSize: 1 << 20, maxBufferSize: 1 << 20 };
  const gpu = { requestAdapter: async () => ({ limits, requestDevice: async () => device }) };
  Object.defineProperty(globalThis, "navigator", { value: { gpu }, configurable: true });
  globalThis.GPUBufferUsage = { STORAGE: 1, COPY_SRC: 2, COPY_DST: 4, MAP_READ: 8 };
  globalThis.GPUMapMode = { READ: 1 };
  globalThis.GPUShaderStage = { COMPUTE: 1 };

  const memory = { buffer: new ArrayBuffer(65536) };
  const waits = [];
  const { vyrn_gpu_work: work } = await library({ memory: () => memory, wait: (p) => waits.push(p), named: "" });
  const table = new BigInt64Array(memory.buffer, AT, 38);
  const ask = (...words) => {
    table.fill(0n);
    table.set(words.map(BigInt));
    return work(AT, BigInt(words.length));
  };

  const spans = [SLOTS, 64, 0, ARRAY, 64, 2];
  assert.equal(ask(AT, RUN, 0, 64, 0, 512, 8, 256, ...spans), 1);
  // The program asks how the loop ended, and waits for the promise it is given.
  ask(AT, LAND, 0, 0, 0, 0, 0, 256, ARRAY, 64, 0);
  await waits[0];
  ask(AT, LAND, 0, 0, 0, 0, 0, 256, ARRAY, 64, 0);
  assert.equal(table[11], BigInt(FAILED));
  assert.equal(scopes, 0);

  ask(AT, WHY);
  const text = new TextDecoder().decode(new Uint8Array(memory.buffer, AT + 48, Number(table[5])));
  assert.equal(text, "no room for a module");
});
