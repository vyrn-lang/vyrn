// The GPU of a page, for `std/gpu`: the functions of its C library `gpu` (`std/c/vyrn.json`), which
// `wasi-min.js` loads for a module that calls one. `std/c/gpu.h` says what the words of a table
// mean, and `std/gpu/wgsl.vyrn` writes the kernels.
//
// Nothing here waits. A step that must wait answers the number of a promise, and the program runs
// other tasks until it settles. So a kernel the program stands still for does not run here.

const AT = { at: 0, asked: 1, device: 2, lanes: 3, how: 4, code: 5, size: 6, number: 7, spans: 8 };
const ASKED = ["run", "send", "home", "drop", "why", "tell", "named", "shared", "next", "land", "leave", "give"];
const HOW = { back: 0, keep: 1, later: 2, lent: 3, trial: 4 };
const TEXT = { which: 3, known: 4, length: 5, at: 6, end: 38, bytes: 256 };
const TEXTS = { name: 0, driver: 1, id: 2 };
const TELL = { kind: 38, maker: 39, largest: 40, memory: 41, free: 42, end: 43 };
const NEXT = { good: 11, wait: 12 };
const TURNS = { done: 0, run: 1, failed: 2 };
const RESULTS = 1, CHANGED = 2, STAYS = 1 << 18;
// The lanes of a group, and the groups in a row of a dispatch.
const GROUP = 64, ROW = 65535;
const SOFTWARE = 4;
const MOST_PIPELINES = 64;
const NONE = 0xffffffff;

// `memory` answers the module's memory, `wait` gives a promise a number, and `named` is what
// `VYRN_GPU` is to a native program: "off", or a part of a GPU's name.
export async function library({ memory, wait, named }) {
  let why = "the page has no GPU";
  let check = false; // whether `why` is what a failed check prints
  const because = (s, isCheck = false) => { why = s; check = isCheck; return 0; };
  // A table has words of 64 bits, and each number in one is exact here.
  const words = (at, n) => new BigInt64Array(memory().buffer, at, n);
  const read = (at, n) => Array.from(words(at, n), Number);
  const bytes = (at, n) => new Uint8Array(memory().buffer, at, n);
  const even = (n) => Math.max(4, (n + 3) & ~3);

  const adapter = await globalThis.navigator?.gpu?.requestAdapter({ powerPreference: "high-performance" });
  const most = adapter ? Math.min(adapter.limits.maxStorageBufferBindingSize, adapter.limits.maxBufferSize) : 0;
  let device = null;
  const kept = new Map(); // what the GPU holds, by where the array is in the module's memory
  const pipelines = new Map(); // by the kernel's text; an address in the module is used again
  let loops = []; // the loops whose turns run, the last one first
  let lastLoop = 0;
  if (adapter) {
    const limits = { maxStorageBufferBindingSize: adapter.limits.maxStorageBufferBindingSize, maxBufferSize: adapter.limits.maxBufferSize };
    device = await adapter.requestDevice({ requiredLimits: limits }).catch(() => null);
    device?.lost.then((l) => {
      because(`the GPU was lost: ${l.message || l.reason}`);
      device = null;
      kept.clear();
      pipelines.clear();
    });
  }

  // A buffer of the GPU. Each job that reads it and each array it is counts as one use, and the
  // last one to end destroys it: a job that failed a check runs again over what it read.
  const room = (n, from) => {
    const usage = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST;
    const buffer = device.createBuffer({ size: even(n), usage, mappedAtCreation: from !== undefined });
    if (from !== undefined) {
      new Uint8Array(buffer.getMappedRange()).set(bytes(from, n));
      buffer.unmap();
    }
    return { buffer, uses: 1 };
  };
  const use = (r) => { r.uses++; return r; };
  const free = (r) => { if (--r.uses === 0) r.buffer.destroy(); };

  const pipeline = (code, kinds) => {
    const had = pipelines.get(code);
    if (had) return had;
    const entries = kinds.map((type, binding) => ({ binding, visibility: GPUShaderStage.COMPUTE, buffer: { type } }));
    const layout = device.createBindGroupLayout({ entries });
    const compute = { module: device.createShaderModule({ code }), entryPoint: "main" };
    const pipe = device.createComputePipeline({ layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }), compute });
    if (pipelines.size === MOST_PIPELINES) pipelines.delete(pipelines.keys().next().value);
    pipelines.set(code, { layout, pipe });
    return pipelines.get(code);
  };

  // Gives the GPU what `record` writes, and then copies the parts `[buffer, from, length]` to the
  // page. It answers their bytes, or null where the GPU refused or failed, and then `why` says so.
  const give = async (record, parts) => {
    const on = device;
    on.pushErrorScope("validation");
    on.pushErrorScope("out-of-memory");
    let seen, scopes;
    try {
      try {
        const size = parts.reduce((n, p) => n + even(p[2]), 0);
        seen = on.createBuffer({ size: even(size), usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
        const commands = on.createCommandEncoder();
        record(commands);
        let to = 0;
        for (const [buffer, from, n] of parts) {
          commands.copyBufferToBuffer(buffer, from, seen, to, even(n));
          to += even(n);
        }
        on.queue.submit([commands.finish()]);
      } finally {
        scopes = [on.popErrorScope(), on.popErrorScope()];
      }
      const [, ...errors] = await Promise.all([seen.mapAsync(GPUMapMode.READ), ...scopes]);
      const error = errors.find(Boolean);
      if (error) { because(error.message); return null; }
      const all = new Uint8Array(seen.getMappedRange());
      let at = 0;
      return parts.map(([, , n]) => { at += even(n); return all.slice(at - even(n), at - even(n) + n); });
    } catch (e) {
      if (device === on) because(e.message);
      return null;
    } finally {
      seen?.destroy();
    }
  };

  // What the kernel's text says of check `text`: its comments stand first, a line each.
  const textOf = (code, text, number) => {
    const hex = code.split("\n", text + 1)[text].slice(2);
    const raw = new Uint8Array(hex.length / 2);
    for (let i = 0; i < raw.length; i++) raw[i] = parseInt(hex.substr(2 * i, 2), 16);
    return new TextDecoder().decode(raw).replace("\u0001", String(number));
  };

  // Runs the lanes of the job `j`, and answers the bytes of `parts` of its buffers, or null.
  const lanes = async (j, from, count, parts) => {
    const slots = j.slots.slice();
    const view = new DataView(slots.buffer);
    const end = slots.length;
    view.setBigUint64(end - 32, BigInt(from), true);
    view.setBigUint64(end - 24, BigInt(count), true);
    view.setUint32(end - 16, NONE, true);
    device.queue.writeBuffer(j.rooms[0].buffer, 0, slots);
    const groups = Math.ceil(count / GROUP);
    const all = await give((commands) => {
      const { layout, pipe } = pipeline(j.code, j.kinds);
      for (const s of j.stays) commands.copyBufferToBuffer(s.was.buffer, 0, s.room.buffer, 0, even(s.n));
      const pass = commands.beginComputePass();
      pass.setPipeline(pipe);
      pass.setBindGroup(0, device.createBindGroup({ layout, entries: j.rooms.map((r, binding) => ({ binding, resource: { buffer: r.buffer } })) }));
      pass.dispatchWorkgroups(Math.min(groups, ROW), Math.ceil(groups / ROW));
      pass.end();
    }, [[j.rooms[0].buffer, 0, end], ...parts]);
    if (!all) return null;
    const left = new DataView(all[0].buffer);
    return { first: left.getUint32(end - 16, true), text: left.getUint32(end - 12, true), number: left.getBigInt64(end - 8, true), parts: all.slice(1) };
  };

  // Runs the job `j`, and answers the bytes of `parts`, or null where it made nothing. The first
  // lane that failed a check runs again alone, so that no other writes what the check says. The
  // turns of a loop get the arrays they change as they were: the program's own did not change yet.
  const finish = async (j, parts) => {
    try {
      let all = await lanes(j, 0, j.lanes, parts);
      if (!all || all.first === NONE) return all && all.parts;
      const lane = all.first;
      if (device) j.spans.forEach((s, b) => { if (s.does === CHANGED && !s.stays) device.queue.writeBuffer(j.rooms[b].buffer, 0, padded(s.from, s.n)); });
      all = device && await lanes(j, lane, 1, []);
      if (all) because(textOf(j.code, all.text, all.number), true);
      return null;
    } finally {
      j.rooms.forEach(free);
      j.stays.forEach((s) => free(s.was));
    }
  };

  const padded = (from, n) => {
    const out = new Uint8Array(even(n));
    out.set(bytes(from, n));
    return out;
  };

  const forget = (from) => {
    const h = kept.get(from);
    if (h) { kept.delete(from); free(h.room); }
  };

  // Starts a kernel. What it reads is copied before this returns, or is on the GPU.
  const run = (at, count) => {
    const w = read(at, count);
    const how = w[AT.how];
    if (!w[AT.size]) return because("the GPU of a page does not promise to compute floats as the CPU does");
    if (how === HOW.trial) return 1;
    const spans = [];
    for (let k = AT.spans; k + 3 <= count; k += 3) spans.push({ from: w[k], n: w[k + 1], does: w[k + 2] & 15 });
    const isLoop = spans.length < 2 || spans[1].does !== RESULTS;
    if (!isLoop && how === HOW.back) return because("a page cannot stand still while its GPU runs a kernel");
    const over = spans.find((s) => s.n > most);
    if (over) return because(`an array takes ${over.n} bytes, and the page's GPU takes at most ${most}`);
    const code = new TextDecoder().decode(bytes(w[AT.code], w[AT.size]));
    // The turns of a loop change a copy of an array the GPU holds, which then takes its place.
    for (const [b, s] of spans.entries()) {
      const h = s.does === CHANGED && kept.get(s.from);
      if (!h) continue;
      if (!h.good || h.busy || h.n !== s.n) return because("no GPU has an array it changes");
      s.stays = true;
      const role = words(at, count).subarray(AT.spans + 3 * b + 2);
      role[0] |= BigInt(STAYS);
    }
    const rooms = spans.map((s, b) => {
      if (b === 0 || s.stays) return room(s.n);
      if (s.does === RESULTS) return room(s.n);
      const h = s.does ? undefined : kept.get(s.from);
      return h && h.n === s.n ? use(h.room) : room(s.n, s.from);
    });
    const kinds = spans.map((s, b) => (b === 0 || s.does ? "storage" : "read-only-storage"));
    const stays = spans.map((s, b) => ({ ...s, room: rooms[b] })).filter((s) => s.stays);
    for (const s of stays) {
      s.was = use(kept.get(s.from).room);
      use(s.room);
    }
    const j = { code, rooms, kinds, stays, spans, lanes: w[AT.lanes], slots: bytes(spans[0].from, spans[0].n).slice() };
    if (isLoop) {
      const changed = spans.map((s, b) => ({ ...s, b })).filter((s) => s.does === CHANGED && !s.stays);
      const l = { number: ++lastLoop, changed, stays, state: TURNS.run };
      l.done = finish(j, changed.map((s) => [rooms[s.b].buffer, 0, s.n])).then((all) => {
        l.state = all ? TURNS.done : TURNS.failed;
        l.bytes = all;
      });
      loops.unshift(l);
      return 1;
    }
    const { from, n } = spans[RESULTS];
    forget(from);
    const h = { n, room: use(rooms[RESULTS]), good: false, parts: new Map() };
    kept.set(from, h);
    h.busy = finish(j, how === HOW.keep ? [] : [[h.room.buffer, 0, n]]).then((all) => {
      h.good = !!all;
      h.bytes = all?.[0];
      h.busy = null;
    });
    return 1;
  };

  const text = (at, s) => {
    const w = words(at, TEXT.end);
    w[TEXT.known] = s === undefined ? 0n : check && s === why ? 2n : 1n;
    const b = new TextEncoder().encode(s ?? "").slice(0, TEXT.bytes);
    w[TEXT.length] = BigInt(b.length);
    bytes(at + 8 * TEXT.at, b.length).set(b);
    return 1;
  };

  // The page tells no program its GPU's driver, its memory or a name that stays.
  const tell = (at, w) => {
    if (w[AT.device] !== 0) return 0;
    const i = adapter.info;
    const name = i.description || [i.vendor, i.architecture].filter(Boolean).join(" ") || "the page's GPU";
    text(at, w[TEXT.which] === TEXTS.name ? name : undefined);
    const t = words(at, TELL.end);
    t[TELL.kind] = BigInt(i.isFallbackAdapter ? SOFTWARE : 0);
    t[TELL.largest] = BigInt(most);
    t[TELL.free] = -1n;
    return 1;
  };

  // Writes into the table at `at` how its step went, and the promise the next one waits for.
  const answer = (at, good, promise) => {
    const t = words(at, TEXT.end);
    t[NEXT.good] = BigInt(good);
    if (promise) t[NEXT.wait] = BigInt(wait(promise));
    return 1;
  };

  // One step towards having the array at `from` on the GPU, or in the module's memory too.
  const next = (at, w, from, n) => {
    const h = kept.get(from);
    if (!h) return 0;
    if (h.busy) return answer(at, 1, h.busy);
    if (!h.good || h.n !== n) return 0;
    if (w[AT.lanes]) {
      const i = w[AT.code], size = n / w[AT.lanes], part = h.bytes?.subarray(i * size, (i + 1) * size) ?? h.parts.get(i);
      if (part) {
        h.parts.delete(i);
        bytes(from + i * size, size).set(part);
        return answer(at, 1);
      }
      if (w[AT.how] && h.lost) return 0;
      // A copy starts and ends at a multiple of four.
      const skip = (i * size) & 3;
      return answer(at, 1, give(() => {}, [[h.room.buffer, i * size - skip, skip + size]]).then((all) => {
        if (all) h.parts.set(i, all[0].slice(skip)); else h.lost = true;
      }));
    }
    if (w[AT.how] === HOW.keep || h.bytes) return answer(at, 1);
    h.busy = give(() => {}, [[h.room.buffer, 0, n]]).then((all) => {
      h.good = !!all;
      h.bytes = all?.[0];
      h.busy = null;
    });
    return answer(at, 1, h.busy);
  };

  const land = (at, w, asked) => {
    const l = loops.find((l) => !w[AT.how] || l.number === w[AT.how]);
    if (!l) return 0;
    if (asked === "land") {
      words(at, AT.spans)[AT.how] = BigInt(l.number);
      if (l.state === TURNS.run) return answer(at, TURNS.run, l.done);
      l.bytes?.forEach((b, k) => bytes(l.changed[k].from, b.length).set(b));
      if (l.state === TURNS.done) {
        for (const s of l.stays) {
          forget(s.from);
          kept.set(s.from, { n: s.n, room: use(s.room), good: true, parts: new Map() });
        }
      }
      answer(at, l.state);
    }
    l.stays.forEach((s) => free(s.room));
    loops = loops.filter((o) => o !== l);
    return 1;
  };

  const work = (at, count) => {
    const w = read(at, count);
    const asked = ASKED[w[AT.asked]];
    if (asked === "why") return text(at, why);
    if (asked === "named") return text(at, named);
    if (!device || asked === "shared") return 0;
    if (asked === "tell") return tell(at, w);
    // The module asks for no array until its memory has a number (`gpu.h`).
    new Int32Array(memory().buffer, w[AT.number], 1)[0] = 1;
    const from = w[AT.spans], n = w[AT.spans + 1];
    if (asked === "run") return run(at, count);
    if (asked === "next") return next(at, w, from, n);
    if (asked === "land" || asked === "leave") return land(at, w, asked);
    if (asked === "give") return because("a web page cannot share the memory of its GPU");
    if (asked === "drop") {
      for (const k of [...kept.keys()]) if (k >= from && k < n) forget(k);
      return 1;
    }
    if (asked === "send") {
      if (n > most) return because(`an array takes ${n} bytes, and the page's GPU takes at most ${most}`);
      forget(from);
      kept.set(from, { n, room: room(n, from), good: true, bytes: undefined, parts: new Map() });
      return 1;
    }
    // Only bytes that are in the page already can be there at once.
    const h = kept.get(from);
    if (!h?.bytes || h.n !== n) {
      console.error("an array is on the page's GPU alone, and a page cannot stand still for it: take it with `await`, by `toArray` or `get`, before a copy or the CPU reads it");
      return 0;
    }
    bytes(from, n).set(h.bytes);
    return 1;
  };

  return { vyrn_gpu_work: (at, count) => work(at >>> 0, Number(count)) };
}
