// Sort::Self, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/sorting.vyrn. N is the first argument.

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

const numbers = new Random();
const xs = Array.from({ length: 400000 }, () => numbers.below(1000000));
const random = new Random();
let sum = 0;
for (let r = 0; r < order; r++) {
  sum += xs[random.below(xs.length)];
  const ys = xs.slice().sort((a, b) => a - b);
  sum += ys[random.below(ys.length)];
}
console.log(`checksum ${sum % 4294967296}`);
