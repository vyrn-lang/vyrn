// A transcription of bench/harness/vyrn/liveorders.vyrn. N is the first argument.
function orderOf(id) {
  return { id, buyer: `buyer ${id % 9973}`, items: [id % 7, id % 11, id % 13, id % 17] };
}

const n = Number(process.argv[2] || 10);
const size = n * 1000;
const live = [];
for (let id = 0; id < size; id++) live.push(orderOf(id));
const times = [];
let sum = 0;
let next = size;
for (let step = 0; step < n * 3; step++) {
  const start = process.hrtime.bigint();
  for (let i = 0; i < 1000; i++) {
    const at = next % size;
    sum += live[at].items[2] + live[at].buyer.length;
    live[at] = orderOf(next);
    next++;
  }
  times.push(Number(process.hrtime.bigint() - start));
}
console.log(`sum ${sum}`);
times.sort((a, b) => a - b);
console.error(`step p50 ${times[times.length >> 1]} p999 ${times[Math.floor((times.length * 999) / 1000)]} max ${times[times.length - 1]} ns`);
