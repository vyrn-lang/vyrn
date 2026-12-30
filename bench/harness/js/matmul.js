// Matmul::Single, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/matmul.vyrn. N is the first argument.

'use strict';

const order = Number(process.argv[2]);

const zeros = (n) => Array.from({ length: n }, () => new Float64Array(n));

function generate(n) {
  const scale = 1 / (n * n);
  const m = zeros(n);
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      m[i][j] = scale * (i - j) * (i + j);
    }
  }
  return m;
}

function transpose(m) {
  const t = zeros(m.length);
  for (let i = 0; i < m.length; i++) {
    for (let j = 0; j < m.length; j++) {
      t[j][i] = m[i][j];
    }
  }
  return t;
}

function dot(a, b) {
  let sum = 0;
  for (let i = 0; i < a.length; i++) {
    sum += a[i] * b[i];
  }
  return sum;
}

function multiply(a, b) {
  const columns = transpose(b);
  const c = zeros(a.length);
  for (let i = 0; i < a.length; i++) {
    for (let j = 0; j < a.length; j++) {
      c[i][j] = dot(a[i], columns[j]);
    }
  }
  return c;
}

const mid = Math.floor(order / 2);
console.log(`center ${multiply(generate(order), generate(order))[mid][mid].toFixed(7)}`);
