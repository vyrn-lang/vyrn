import { test } from "node:test";
import assert from "node:assert/strict";
import { lane } from "../public/play-compiler.js";
import { carry, highlight, lineHtml } from "../public/play-paint.js";

// A worker that answers each call with its argument, throws for "deep", and never answers "hang".
function workers() {
  const started = [];
  const start = () => {
    const w = {
      ended: false,
      terminate: () => (w.ended = true),
      postMessage: ({ call, args }) => {
        if (call === "hang") return;
        const data = call === "deep" ? { error: "too much recursion", deep: true } : { result: args[0] };
        queueMicrotask(() => w.onmessage({ data }));
      },
    };
    started.push(w);
    return w;
  };
  return { start, started };
}

test("calls are answered in order by one worker", async () => {
  const { start, started } = workers();
  const ask = lane(start, 1000);
  assert.deepEqual(await Promise.all([ask("echo", [1]), ask("echo", [2]), ask("echo", [3])]), [1, 2, 3]);
  assert.equal(started.length, 1);
});

test("a call past the limit ends its worker, and the calls behind it reach a new one", async () => {
  const { start, started } = workers();
  const ask = lane(start, 20);
  const stuck = ask("hang", []);
  const behind = ask("echo", ["next"]);
  await assert.rejects(stuck, /stopped after 0.02 seconds/);
  assert.equal(await behind, "next");
  assert.deepEqual(started.map((w) => w.ended), [true, false]);
});

test("a refusal by the engine's stack says it is one", async () => {
  const ask = lane(workers().start, 1000);
  await assert.rejects(ask("deep", []), (err) => err.deep === true);
});

test("carried spans keep the text's colours across an edit", () => {
  const spans = [[0, 3, "k"], [8, 1, "n"], [10, 4, "c"]];
  const from = "let x = 1 // a";
  assert.deepEqual(carry(from, "let xy = 1 // a", spans), [[0, 3, "k"], [9, 1, "n"], [11, 4, "c"]]);
  assert.deepEqual(carry(from, "let x = 1 // ab", spans), [[0, 3, "k"], [8, 1, "n"], [10, 5, "c"]]);
  assert.deepEqual(carry(from, "", spans), []);
  assert.deepEqual(carry("", from, []), []);
});

test("a span over two lines colours both", () => {
  assert.deepEqual(lineHtml("a\n<b\n", [[0, 4, "s"]]), ['<span class="s">a</span>', '<span class="s">&lt;b</span>', ""]);
  assert.equal(highlight("", []), "");
});

test("a hint stands before its character and is no text of the line", () => {
  assert.deepEqual(lineHtml("ab\nc", [[0, 2, "k"]], [{ at: 1, label: ": <T>", cls: "type" }, { at: 4, label: "end", cls: "cost" }]), [
    '<span class="k">a</span><span class="hint type" data-h=": &lt;T&gt;"></span><span class="k">b</span>',
    'c<span class="hint cost" data-h="end"></span>',
  ]);
});
