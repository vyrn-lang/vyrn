// Compress::HuffEncode and Compress::HuffDecode, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/huffman.vyrn. N is the first argument.

'use strict';

const order = Number(process.argv[2]);

function sampleBytes(n) {
  const pattern = Buffer.from('ABRACADABRA');
  const out = new Uint8Array(n);
  for (let i = 0; i < n; i++) out[i] = pattern[i % pattern.length];
  return out;
}

// A tree is a byte or a pair of trees.
function plant(data) {
  const counts = new Array(256).fill(0);
  for (const b of data) counts[b]++;
  const open = [];
  counts.forEach((count, i) => {
    if (count > 0) open.push({ count, first: i, tree: i });
  });
  while (open.length > 1) {
    open.sort((a, b) => a.count - b.count || a.first - b.first);
    const [a, b] = open.splice(0, 2);
    open.push({ count: a.count + b.count, first: Math.min(a.first, b.first), tree: [a.tree, b.tree] });
  }
  return open[0].tree;
}

function fill(codes, t, bits, length) {
  if (typeof t === 'number') {
    codes.bits[t] = bits;
    codes.lengths[t] = length;
  } else {
    fill(codes, t[0], bits << 1, length + 1);
    fill(codes, t[1], (bits << 1) | 1, length + 1);
  }
}

function encode(data, tree) {
  const codes = { bits: new Int32Array(256), lengths: new Int32Array(256) };
  fill(codes, tree, 0, 0);
  const out = [];
  let current = 0;
  let held = 0;
  for (const b of data) {
    const bits = codes.bits[b];
    for (let i = codes.lengths[b] - 1; i >= 0; i--) {
      current = (current << 1) | ((bits >> i) & 1);
      if (++held === 8) {
        out.push(current);
        current = 0;
        held = 0;
      }
    }
  }
  if (held > 0) out.push(current << (8 - held));
  return Uint8Array.from(out);
}

function decode(data, tree, count) {
  const out = new Uint8Array(count);
  let n = 0;
  let at = tree;
  for (const b of data) {
    for (let i = 7; i >= 0; i--) {
      at = at[(b >> i) & 1];
      if (typeof at === 'number') {
        out[n++] = at;
        if (n === count) return out;
        at = tree;
      }
    }
  }
  return out;
}

const data = sampleBytes(1000000);
let packed = 0;
let restored = 0;
for (let r = 0; r < order; r++) {
  const tree = plant(data);
  const code = encode(data, tree);
  packed += code.length;
  if (Buffer.compare(decode(code, tree, data.length), data) === 0) restored++;
}
console.log(`packed ${packed} restored ${restored}`);
