// A transcription of examples/measurements.vyrn. Lines come on standard input,
// and are read at once, as scripts do.
const fs = require("fs");

function tenths(text) {
  let n = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c >= 48 && c <= 57) n = n * 10 + (c - 48);
  }
  return text.startsWith("-") ? -n : n;
}

function degrees(t) {
  const size = Math.abs(t);
  return `${t < 0 ? "-" : ""}${Math.floor(size / 10)}.${size % 10}`;
}

const text = fs.readFileSync(0, "latin1");
const stations = new Map();
let start = 0;
while (start < text.length) {
  let end = text.indexOf("\n", start);
  if (end < 0) end = text.length;
  const line = text.slice(start, end);
  start = end + 1;
  const at = line.indexOf(";");
  if (at < 0) continue;
  const name = line.slice(0, at);
  const t = tenths(line.slice(at + 1));
  const s = stations.get(name);
  if (s) {
    if (t < s.low) s.low = t;
    if (t > s.high) s.high = t;
    s.sum += t;
    s.count++;
  } else {
    stations.set(name, { low: t, high: t, sum: t, count: 1 });
  }
}
const rows = [];
for (const name of [...stations.keys()].sort()) {
  const s = stations.get(name);
  const mean = Math.floor((s.sum * 2 + s.count) / (s.count * 2));
  rows.push(`${name} ${degrees(s.low)} ${degrees(mean)} ${degrees(s.high)}`);
}
console.log(rows.join("\n"));
