// Graph::BFS and Graph::AStar, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/graphsearch.vyrn. N is the first argument.

'use strict';

const order = Number(process.argv[2]);

class Random {
  constructor() {
    this.last = 42;
  }

  below(max) {
    this.last = (this.last * 3877 + 29573) % 139968;
    return Math.floor((this.last * max) / 139968);
  }
}

function sampleGraph(places, jumps, reach) {
  const random = new Random();
  const g = Array.from({ length: places }, () => []);
  const connect = (a, b) => {
    g[a].push(b);
    g[b].push(a);
  };
  for (let i = 1; i < places; i++) connect(i, i - 1);
  for (let a = 0; a < places; a++) {
    const n = random.below(jumps);
    for (let j = 0; j < n; j++) {
      const b = a + random.below(reach) - reach / 2;
      if (b >= 0 && b < places && b !== a) connect(a, b);
    }
  }
  return g;
}

function breadthFirst(g, start, target) {
  const seen = new Uint8Array(g.length);
  const queue = [{ place: start, distance: 0 }];
  seen[start] = 1;
  for (let head = 0; head < queue.length; head++) {
    const { place, distance } = queue[head];
    for (const b of g[place]) {
      if (b === target) return distance + 1;
      if (!seen[b]) {
        seen[b] = 1;
        queue.push({ place: b, distance: distance + 1 });
      }
    }
  }
  return 0;
}

const less = (a, b) => a.total < b.total || (a.total === b.total && a.place < b.place);

class Heap {
  constructor() {
    this.items = [];
  }

  push(v) {
    let i = this.items.length;
    this.items.push(v);
    while (i > 0) {
      const parent = (i - 1) >> 1;
      if (!less(v, this.items[parent])) break;
      this.items[i] = this.items[parent];
      i = parent;
    }
    this.items[i] = v;
  }

  pop() {
    const top = this.items[0];
    const v = this.items.pop();
    if (this.items.length > 0) {
      let i = 0;
      for (;;) {
        let child = 2 * i + 1;
        if (child >= this.items.length) break;
        if (child + 1 < this.items.length && less(this.items[child + 1], this.items[child])) child++;
        if (!less(this.items[child], v)) break;
        this.items[i] = this.items[child];
        i = child;
      }
      this.items[i] = v;
    }
    return top;
  }
}

function aStar(g, start, target) {
  const walked = new Array(g.length).fill(Infinity);
  walked[start] = 0;
  const open = new Heap();
  open.push({ total: target - start, place: start });
  while (open.items.length > 0) {
    const { place } = open.pop();
    if (place === target) return walked[target];
    const distance = walked[place] + 1;
    for (const b of g[place]) {
      if (distance < walked[b]) {
        walked[b] = distance;
        open.push({ total: distance + target - b, place: b });
      }
    }
  }
  return 0;
}

const places = 50000;
const g = sampleGraph(places, 20, 1000);
let wide = 0;
let direct = 0;
for (let r = 0; r < order; r++) {
  wide += breadthFirst(g, 0, places - 1);
  direct += aStar(g, 0, places - 1);
}
console.log(`breadth first ${wide} A* ${direct}`);
