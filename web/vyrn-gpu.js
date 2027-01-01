// The GPU of a page as the host of `std/gpu`'s devices. `await gpuHost(memory)` opens the GPU,
// and its `work` is what the extern `webgpuWork` calls: it reads the table of words at `at`
// (`std/c/gpu.h` names them) and starts the WGSL that `std/wgsl` wrote. No call of it waits:
// the program asks whether an array is still busy, and other tasks run meanwhile.

const AT = { asked: 1, device: 2, lanes: 3, how: 4, code: 5, size: 6, spans: 8 };
const TEXT = { which: 3, known: 4, length: 5, at: 6, end: 70 };
const ASKED = ["run", "send", "home", "drop", "why", "tell", "named", "shared", "busy", "kept"];
const GROUP = 64, ROW = 65535;
const KINDS = { integrated: 1, discrete: 2, software: 4 };

// `named` is what `VYRN_GPU` is to a native program: "off", or a part of a name.
export async function gpuHost(memory, named) {
  let why = "the page has no GPU";
  const kept = new Map(); // where the array is in the module's memory: its buffer and bytes
  const pipelines = new Map();
  const stats = { kernels: 0, lanes: 0 };
  const words = (at, n) => new Int32Array(memory().buffer, at, n);
  const bytes = (at, n) => new Uint8Array(memory().buffer, at, n);
  const even = (n) => Math.max(4, (n + 3) & ~3);
  const use = () => GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST;

  const adapter = await navigator.gpu?.requestAdapter({ powerPreference: "high-performance" });
  let device = null;
  if (adapter) {
    const { maxStorageBufferBindingSize, maxBufferSize } = adapter.limits;
    device = await adapter.requestDevice({ requiredLimits: { maxStorageBufferBindingSize, maxBufferSize } });
    device.lost.then((l) => { why = `the GPU was lost: ${l.message}`; device = null; kept.clear(); pipelines.clear(); });
  }

  // A buffer with a copy of `n` bytes of the module's memory. It copies before anything waits.
  const sent = (device, at, n) => {
    const b = device.createBuffer({ size: even(n), usage: use(), mappedAtCreation: true });
    new Uint8Array(b.getMappedRange()).set(bytes(at, n));
    b.unmap();
    return b;
  };

  // The pipeline of the module `code`.
  const pipeline = (code, kinds) => {
    const key = kinds.join() + code;
    if (!pipelines.has(key)) {
      const layout = device.createBindGroupLayout({ entries: kinds.map((type, binding) => ({ binding, visibility: GPUShaderStage.COMPUTE, buffer: { type } })) });
      const module = device.createShaderModule({ code });
      pipelines.set(key, { layout, pipe: device.createComputePipeline({ layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }), compute: { module, entryPoint: "main" } }) });
    }
    return pipelines.get(key);
  };

  // Maps what `commands` copied to `seen`, and calls `then` with the bytes, or with null.
  const later = (h, seen, then) => {
    h.busy = true;
    const errors = [device.popErrorScope(), device.popErrorScope()];
    Promise.all([seen.mapAsync(GPUMapMode.READ), ...errors]).then(([, ...es]) => {
      const e = es.find(Boolean);
      if (e) why = e.message;
      then(e ? null : new Uint8Array(seen.getMappedRange()));
    }, (e) => { why = e.message; then(null); }).then(() => { h.busy = false; seen.destroy(); h.done?.(); });
  };

  // Starts a kernel. Everything it reads is copied before this returns; the program asks for
  // the results once the array is no longer busy.
  const run = (at) => {
    const w = words(at, AT.spans).slice();
    const lanes = w[AT.lanes] >>> 0, how = w[AT.how];
    if (!w[AT.size]) { why = "WebGPU does not promise floats as the CPU computes them"; return 0; }
    if (!how) { why = "a page's GPU runs no loop yet"; return 0; }
    const made = [], buffers = [], kinds = [];
    // The table has no count of its spans: the module names them.
    const source = new TextDecoder().decode(bytes(w[AT.code], w[AT.size]));
    const count = (source.match(/@binding\(/g) || []).length;
    const table = words(at, AT.spans + 3 * count).slice();
    const limit = Math.min(device.limits.maxStorageBufferBindingSize, device.limits.maxBufferSize);
    let h = null;
    for (let b = 0; b < count; b++) {
      const [from, len, role] = table.subarray(AT.spans + 3 * b, AT.spans + 3 * b + 3);
      const n = len >>> 0, does = role & 15;
      if (n > limit) { why = `an array has ${n} bytes, and the page's GPU allows ${limit}`; made.forEach((x) => x.destroy()); return 0; }
      const had = does === 0 && b > 0 && kept.get(from);
      if (had && had.n === n) {
        buffers.push(had.buffer);
      } else if (does === 1) {
        h = { from, n, buffer: device.createBuffer({ size: even(n), usage: use() }) };
        buffers.push(h.buffer);
      } else {
        const buffer = sent(device, from, n);
        buffers.push(buffer);
        made.push(buffer);
      }
      kinds.push(b === 0 || does ? "storage" : "read-only-storage");
    }
    device.pushErrorScope("validation");
    device.pushErrorScope("out-of-memory");
    const slots = table[AT.spans + 1];
    const { pipe, layout } = pipeline(source, kinds);
    const commands = device.createCommandEncoder();
    const pass = commands.beginComputePass();
    pass.setPipeline(pipe);
    pass.setBindGroup(0, device.createBindGroup({ layout, entries: buffers.map((buffer, binding) => ({ binding, resource: { buffer } })) }));
    const groups = Math.ceil(lanes / GROUP);
    pass.dispatchWorkgroups(Math.min(groups, ROW), Math.ceil(groups / ROW));
    pass.end();
    const back = how === 2;
    const seen = device.createBuffer({ size: even(slots) + (back ? even(h.n) : 0), usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
    commands.copyBufferToBuffer(buffers[0], 0, seen, 0, even(slots));
    if (back) commands.copyBufferToBuffer(h.buffer, 0, seen, even(slots), even(h.n));
    device.queue.submit([commands.finish()]);
    made.forEach((b) => b.destroy());
    later(h, seen, (all) => {
      h.good = all && !new DataView(all.buffer).getUint32(slots - 8, true);
      if (all && !h.good) why = "a lane failed a check, and what it read has changed since";
      if (h.good && back) h.bytes = all.slice(even(slots), even(slots) + h.n);
    });
    stats.kernels++;
    stats.lanes += lanes;
    kept.get(h.from)?.buffer.destroy();
    kept.set(h.from, h);
    holds(at);
    return 1;
  };

  // The elements of `h` in the program's memory; 0 if they are not here yet, and then the
  // first call starts to bring them.
  const home = (h) => {
    if (!h || h.busy || !h.good) return 0;
    if (h.bytes) { bytes(h.from, h.n).set(h.bytes); return 1; }
    device.pushErrorScope("validation");
    device.pushErrorScope("out-of-memory");
    const seen = device.createBuffer({ size: even(h.n), usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
    const commands = device.createCommandEncoder();
    commands.copyBufferToBuffer(h.buffer, 0, seen, 0, even(h.n));
    device.queue.submit([commands.finish()]);
    later(h, seen, (all) => { h.bytes = all?.slice(0, h.n); });
    return 0;
  };

  const text = (at, s) => {
    const b = new TextEncoder().encode(s).slice(0, 256);
    const w = words(at, TEXT.end);
    w[TEXT.known] = 1;
    w[TEXT.length] = b.length;
    bytes(at + 4 * TEXT.at, b.length).set(b);
    return 1;
  };

  // The module asks for no array until its memory has a number (`gpu.h`).
  const holds = (at) => { words(words(at, AT.spans)[7] >>> 0, 1)[0] = 1; };

  const work = (at) => {
    const w = words(at, AT.spans + 3).slice();
    const asked = ASKED[w[AT.asked]];
    const [from, len] = [w[AT.spans], w[AT.spans + 1] >>> 0];
    if (asked === "why") return text(at, why);
    if (asked === "named") return named ? text(at, named) : 0;
    if (asked === "shared") return 0;
    if (asked === "drop") {
      for (const [k, h] of kept) if (k >= from && k < len) { h.buffer.destroy(); kept.delete(k); }
      return 1;
    }
    if (!device) return 0;
    if (asked === "run") return run(at);
    if (asked === "busy") return kept.get(from)?.busy ? 1 : 0;
    if (asked === "kept") return kept.get(from)?.good ? 1 : 0;
    if (asked === "home") return home(kept.get(from));
    if (asked === "send") {
      kept.get(from)?.buffer.destroy();
      kept.set(from, { from, n: len, buffer: sent(device, from, len), good: true });
      holds(at);
      return 1;
    }
    // Tell of device 0, the only one a page has.
    if (w[AT.device] !== 0) return 0;
    const which = w[TEXT.which], i = adapter.info;
    if (which !== 0) return 0;
    text(at, i.description || [i.vendor, i.architecture].filter(Boolean).join(" ") || "the page's GPU");
    const t = words(at, TEXT.end + 8);
    t[TEXT.end] = i.isFallbackAdapter ? KINDS.software : 0;
    const most = BigInt(Math.min(adapter.limits.maxStorageBufferBindingSize, adapter.limits.maxBufferSize));
    t[TEXT.end + 2] = Number(BigInt.asIntN(32, most));
    t[TEXT.end + 3] = Number(most >> 32n);
    t[TEXT.end + 6] = t[TEXT.end + 7] = -1;
    return 1;
  };
  return { work, stats, why: () => why };
}
