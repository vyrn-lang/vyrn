// Brainfuck::Array, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/brainfuck.vyrn. N is the first argument.

'use strict';

const order = Number(process.argv[2]);

function source(depth) {
  const alphabet = '>++[<+++++++++++++>-]<[[>+>+<<-]>[<+>-]++++++++[>++++++++<-]>.[-]<<>++++++++++';
  return alphabet + '[>++++++++++'.repeat(depth) + '[-]<-]' + '<-]'.repeat(depth - 1) + '<-]++++++++++.';
}

function compile(text) {
  const ops = Buffer.from(text);
  const jumps = new Int32Array(ops.length);
  const open = [];
  ops.forEach((op, at) => {
    if (op === 91) {
      open.push(at);
    } else if (op === 93) {
      const start = open.pop();
      jumps[start] = at;
      jumps[at] = start;
    }
  });
  return { ops, jumps };
}

function run({ ops, jumps }) {
  let cells = new Uint8Array(30000);
  let at = 0;
  let result = 0;
  for (let pc = 0; pc < ops.length; pc++) {
    switch (ops[pc]) {
      case 43: // +
        cells[at]++;
        break;
      case 45: // -
        cells[at]--;
        break;
      case 62: // >
        at++;
        if (at === cells.length) {
          const grown = new Uint8Array(cells.length * 2);
          grown.set(cells);
          cells = grown;
        }
        break;
      case 60: // <
        if (at > 0) at--;
        break;
      case 91: // [
        if (cells[at] === 0) pc = jumps[pc];
        break;
      case 93: // ]
        if (cells[at] !== 0) pc = jumps[pc];
        break;
      case 46: // .
        result = ((result << 2) + cells[at]) >>> 0;
        break;
    }
  }
  return result;
}

console.log(`checksum ${run(compile(source(order)))}`);
