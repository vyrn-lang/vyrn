// The microphone of a page, for `std/sound/microphone`: the functions of its C library `microphone`
// (`std/c/microphone.h`), which `wasi-min.js` loads for a module that calls one.

const WORKLET = `registerProcessor("vyrn-microphone", class extends AudioWorkletProcessor {
  process([[samples]]) {
    if (samples) this.port.postMessage(samples.slice());
    return true;
  }
});`;

export async function library({ memory }) {
  let why = "", last = 0, open = null;
  const close = () => {
    for (const track of open?.stream?.getTracks() ?? []) track.stop();
    open?.context?.close();
    open = null;
  };
  const start = async (self, rate) => {
    // A page gets the microphone over https only.
    if (!navigator.mediaDevices) throw new Error("the page has no microphone, which needs https");
    self.stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true } });
    if (open !== self) return self.stream.getTracks().forEach((track) => track.stop());
    const context = (self.context = new AudioContext({ sampleRate: rate }));
    const url = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
    await context.audioWorklet.addModule(url).finally(() => URL.revokeObjectURL(url));
    if (open !== self) return;
    const node = new AudioWorkletNode(context, "vyrn-microphone", { numberOfOutputs: 0 });
    node.port.onmessage = ({ data }) => {
      self.blocks.push(data);
      self.ready += data.length;
      while (self.ready > rate * 10) self.ready -= self.blocks.shift().length;
    };
    context.createMediaStreamSource(self.stream).connect(node);
    await context.resume();
    self.state = 1n;
  };
  return {
    vyrn_microphone_open: (rate) => {
      if (open) return -2n;
      const self = (open = { state: 0n, blocks: [], ready: 0 });
      start(self, rate).catch((e) => {
        why = e.message;
        self.state = -1n;
      });
      return BigInt(++last);
    },
    vyrn_microphone_state: () => open?.state ?? -1n,
    vyrn_microphone_error: (at, n) => BigInt(new TextEncoder().encodeInto(why, new Uint8Array(memory().buffer, at, Number(n))).written),
    vyrn_microphone_ready: () => BigInt(open?.ready ?? 0),
    vyrn_microphone_take: (id, at, n) => {
      const out = new Float32Array(memory().buffer, at, Number(n));
      let k = 0;
      while (open.blocks.length && k + open.blocks[0].length <= out.length) {
        const block = open.blocks.shift();
        out.set(block, k);
        k += block.length;
      }
      open.ready -= k;
      return BigInt(k);
    },
    vyrn_microphone_close: (id) => {
      if (Number(id) === last) close();
    },
  };
}
