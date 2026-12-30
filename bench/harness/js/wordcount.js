// Etc::Words, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/wordcount.vyrn. N is the first argument.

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

function sampleText(words) {
  const random = new Random();
  const out = [];
  for (let i = 0; i < words; i++) {
    const length = random.below(4) + random.below(3) + 3;
    let word = '';
    for (let j = 0; j < length; j++) {
      word += String.fromCharCode(97 + random.below(26));
    }
    out.push(word);
  }
  return out.join(' ');
}

function countWords(text) {
  const counts = new Map();
  for (const word of text.split(/\s+/)) {
    counts.set(word, (counts.get(word) ?? 0) + 1);
  }
  const top = { word: '', count: 0, distinct: counts.size };
  for (const [word, count] of counts) {
    if (count > top.count) {
      top.word = word;
      top.count = count;
    }
  }
  return top;
}

const text = sampleText(50000);
let total = 0;
for (let r = 0; r < order; r++) {
  const { word, count, distinct } = countWords(text);
  total += count + distinct;
  if (r === 0) {
    console.log(`${word} ${count} of ${distinct}`);
  }
}
console.log(`total ${total}`);
