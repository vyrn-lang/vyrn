// The speakers of a page, for `std/sound/speakers`: the functions of its C library `sound`
// (`std/c/sound.h`), which `wasi-min.js` loads for a module that calls one.
//
// The program's own instance sends what it asks of the mixer to a worker, which runs this file too
// and mixes in a second instance of the module. That sends its samples to an audio worklet, which
// plays them. All of it goes in messages, so a page needs no header for shared memory. Where a
// browser starts no worker, the program's instance mixes ahead itself.
//
// Frame n of the program is frame n of the audio context's clock.

const RING = 131072; // frames the worklet holds, a power of two
const EVERY = 256; // frames between two words of the worklet to the worker
const AHEAD = 2048; // frames the worker keeps mixed ahead of what is heard

const WORKLET = `registerProcessor("vyrn-sound", class extends AudioWorkletProcessor {
  ring = new Float32Array(${RING} * 2);
  filled = 0;
  mixer = null;
  asked = true; // whether the worker has a word it has not answered
  constructor() {
    super();
    this.port.onmessage = ({ data }) => {
      if (data.mixer) (this.mixer = data.mixer).onmessage = (e) => this.take(e.data);
      else this.take(data);
    };
  }
  take({ from, samples }) {
    const n = samples.length / 2;
    for (let i = Math.max(0, currentFrame - from); i < n; i++) {
      const at = ((from + i) & ${RING - 1}) * 2;
      this.ring[at] = samples[i * 2];
      this.ring[at + 1] = samples[i * 2 + 1];
    }
    this.filled = from + n;
    this.asked = false;
  }
  process(_, [[left, right]]) {
    for (let i = 0; i < left.length; i++) {
      const n = currentFrame + i, at = (n & ${RING - 1}) * 2;
      if (n < this.filled) {
        left[i] = this.ring[at];
        right[i] = this.ring[at + 1];
      }
    }
    if (!this.asked && this.mixer && currentFrame % ${EVERY} === 0) {
      this.mixer.postMessage(currentFrame + left.length);
      this.asked = true;
    }
    return true;
  }
});`;

const NAME = "vyrn-sound";

export async function library({ memory, module, line }) {
  let why = "", last = 0, open = null;
  const close = () => {
    if (!open) return;
    const { worker, context } = open;
    worker?.terminate();
    // What the device still holds is heard.
    setTimeout(() => context.close(), 1000 * (context.outputLatency || 0));
    open = null;
  };
  // A browser lets a page be heard once its user has done something in it.
  const wake = () => open?.context.resume().catch(() => {});
  for (const event of ["pointerdown", "pointerup", "keydown", "touchend"]) {
    globalThis.addEventListener?.(event, wake, { capture: true, passive: true });
  }
  const now = () => Math.round(open.context.currentTime * open.context.sampleRate);

  return {
    vyrn_sound_open: (rate) => {
      if (open) return -2n;
      try {
        if (!globalThis.AudioWorkletNode) throw new Error("the page has no audio worklet, which needs https");
        const context = new AudioContext({ sampleRate: rate, latencyHint: "interactive" });
        const self = (open = { context, worker: null, node: null, early: [], next: 0, since: null, filled: 0, takes: AHEAD });
        const url = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
        context.audioWorklet.addModule(url).then(() => {
          if (open !== self) return;
          self.node = new AudioWorkletNode(context, NAME, { numberOfInputs: 0, outputChannelCount: [2] });
          self.node.connect(context.destination);
          if (self.worker) self.node.port.postMessage(...self.early);
        }).catch((e) => console.error(`no sound: ${e.message}`)).finally(() => URL.revokeObjectURL(url));
      } catch (e) {
        why = e.message;
        close();
        return -1n;
      }
      return BigInt(++last);
    },
    vyrn_sound_error: (at, n) => {
      const text = new Uint8Array(memory().buffer, at, Number(n));
      return BigInt(new TextEncoder().encodeInto(why, text).written);
    },
    vyrn_sound_close: (id) => {
      if (open && Number(id) === last) close();
    },
    vyrn_sound_beside: () => {
      let worker;
      try {
        worker = new Worker(import.meta.url, { type: "module", name: NAME });
        const words = new MessageChannel(), samples = new MessageChannel();
        worker.postMessage({ module, words: words.port1, samples: samples.port1 }, [words.port1, samples.port1]);
        worker.onerror = (e) => console.error(`the sound has ended: ${e.message}`);
        open.worker = worker;
        open.early = [{ mixer: samples.port2 }, [samples.port2]];
        return line(words.port2);
      } catch {
        worker?.terminate();
        open.worker = null;
        return 0;
      }
    },
    vyrn_sound_next: () => {
      open.began = performance.now();
      open.next = Math.ceil((now() + open.takes) / 64) * 64;
      return BigInt(open.next);
    },
    // Nothing is heard before the worklet runs, so the sounds begin with it.
    vyrn_sound_since: () => BigInt(open.since ?? open.next),
    vyrn_sound_put: (id, from, at, n) => {
      if (!open.node) return;
      open.since = Number(from);
      open.filled = open.since + Number(n) / 2;
      const samples = new Float32Array(memory().buffer, at, Number(n)).slice();
      open.node.port.postMessage({ from: open.since, samples }, [samples.buffer]);
      // The next mix may take twice as long as this one.
      const took = (performance.now() - open.began) / 500 * open.context.sampleRate + EVERY * 2;
      open.takes = Math.min(2400, Math.max(took, open.takes - open.takes / 32));
    },
    vyrn_sound_end: () => BigInt(open.filled),
    vyrn_sound_heard: () => {
      const { context } = open;
      return BigInt(now() - Math.round((context.outputLatency || context.baseLatency || 0) * context.sampleRate));
    },
  };
}

// The worker.
if (globalThis.name === NAME && !globalThis.document) {
  globalThis.onmessage = async ({ data: { module, words, samples } }) => {
    const { runVyrn } = await import("./wasi-min.js");
    let filled = 0, played = 0, gap = false, channel;
    const library = ({ memory, line }) => {
      channel = line(words);
      return {
        vyrn_sound_gap: () => gap,
        vyrn_sound_add: (id, at, n) => {
          const block = new Float32Array(memory().buffer, at, Number(n)).slice();
          samples.postMessage({ from: filled, samples: block }, [block.buffer]);
          filled += Number(n) / 2;
        },
        vyrn_sound_end: () => BigInt(filled),
        vyrn_sound_heard: () => BigInt(played),
      };
    };
    const { exports } = await runVyrn(module, { start: false, libraries: { sound: library } });
    samples.onmessage = ({ data }) => {
      played = data;
      gap = filled < played;
      // After a gap the mix has a while to arrive.
      if (gap) filled = played + AHEAD * 3 / 4;
      exports.vyrnSoundMix(channel, BigInt(Math.ceil((played + AHEAD - filled) / 64) * 64));
    };
    // The worklet tells what it played from now on.
    samples.postMessage({ from: 0, samples: new Float32Array(0) });
  };
}
