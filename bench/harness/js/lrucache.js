// Etc::CacheSimulation, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/lrucache.vyrn. N is the first argument.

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

class Cache {
  constructor(capacity) {
    this.capacity = capacity;
    this.slots = new Map();
    this.head = null;
    this.tail = null;
  }

  unlink(node) {
    if (node.prev) node.prev.next = node.next;
    else this.head = node.next;
    if (node.next) node.next.prev = node.prev;
    else this.tail = node.prev;
  }

  linkFirst(node) {
    node.prev = null;
    node.next = this.head;
    if (this.head) this.head.prev = node;
    else this.tail = node;
    this.head = node;
  }

  holds(key) {
    const node = this.slots.get(key);
    if (node === undefined) return false;
    this.unlink(node);
    this.linkFirst(node);
    return true;
  }

  put(key, value) {
    let node = this.slots.get(key);
    if (node !== undefined) {
      node.value = value;
      this.unlink(node);
      this.linkFirst(node);
      return;
    }
    if (this.slots.size >= this.capacity) {
      const oldest = this.tail;
      this.unlink(oldest);
      this.slots.delete(oldest.key);
    }
    node = { key, value, prev: null, next: null };
    this.slots.set(key, node);
    this.linkFirst(node);
  }
}

const random = new Random();
const cache = new Cache(2500);
let hits = 0;
let misses = 0;
for (let r = 0; r < order; r++) {
  for (let i = 0; i < 1000; i++) {
    const key = `item_${random.below(5000)}`;
    if (cache.holds(key)) {
      hits++;
      cache.put(key, `updated_${r}`);
    } else {
      misses++;
      cache.put(key, `new_${r}`);
    }
  }
}
console.log(`hits ${hits} misses ${misses} size ${cache.slots.size}`);
