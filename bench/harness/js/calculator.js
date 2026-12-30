// Calculator::Ast and Calculator::Interpreter, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/calculator.vyrn. N is the first argument.

'use strict';

const order = Number(process.argv[2]);

// Every value is a BigInt wrapped to 64 bits, because the products overflow a
// double.

class Random {
  constructor() {
    this.last = 42;
  }

  below(max) {
    this.last = (this.last * 3877 + 29573) % 139968;
    return Math.floor((this.last * max) / 139968);
  }
}

function sampleProgram(lines) {
  const random = new Random();
  const out = ['v0 = 1\n'];
  for (let i = 0; i < 10; i++) {
    out.push(`v${i + 1} = v${i} + ${i + 1}\n`);
  }
  const terms = [
    (v, i) => `(v${v - 1} / 3) * 4 - ${i} / (3 + (18 - v${v - 2})) % v${v - 3} + 2 * ((9 - v${v - 6}) * (v${v - 5} + 7))`,
    (v) => `v${v - 1} + (v${v - 2} + v${v - 3}) * v${v - 4} - (v${v - 5} / v${v - 6})`,
    (v) => `(3789 - (((v${v - 7})))) + 1`,
    (v) => `4/2 * (1-3) + v${v - 9}/v${v - 5}`,
    (v) => `1+2+3+4+5+6+v${v - 1}`,
    (v) => `(99999 / v${v - 3})`,
    (v) => `0 + 0 - v${v - 8}`,
    (v) => `((((((((((v${v - 6})))))))))) * 2`,
    (v, i) => `${i} * (v${v - 1}%6)%7`,
    (v) => `(1)/(0-v${v - 5}) + (v${v - 7})`,
  ];
  for (let i = 0; i < lines; i++) {
    const v = i + 10;
    out.push(`v${v} = v${v - 1} + ${terms[random.below(10)](v, i)}\n`);
  }
  return out.join('');
}

const isDigit = (b) => b >= '0' && b <= '9';
const isLetter = (b) => (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z');

class Parser {
  constructor(text) {
    this.text = text;
    this.at = 0;
  }

  peek() {
    return this.at < this.text.length ? this.text[this.at] : '';
  }

  next() {
    while (this.peek() === ' ' || this.peek() === '\n') this.at++;
    return this.peek();
  }

  expression() {
    let e = this.term();
    while (this.next() === '+' || this.next() === '-') {
      const op = this.peek();
      this.at++;
      e = { kind: 'binary', op, left: e, right: this.term() };
    }
    return e;
  }

  term() {
    let e = this.factor();
    while (this.next() === '*' || this.next() === '/' || this.next() === '%') {
      const op = this.peek();
      this.at++;
      e = { kind: 'binary', op, left: e, right: this.factor() };
    }
    return e;
  }

  factor() {
    const b = this.next();
    if (isDigit(b)) return this.number();
    if (isLetter(b)) return this.variable();
    this.at++;
    if (b !== '(') return { kind: 'number', value: 0n };
    const e = this.expression();
    if (this.next() === ')') this.at++;
    return e;
  }

  number() {
    const start = this.at;
    while (isDigit(this.peek())) this.at++;
    return { kind: 'number', value: BigInt(this.text.slice(start, this.at)) };
  }

  variable() {
    const start = this.at;
    while (isLetter(this.peek()) || isDigit(this.peek())) this.at++;
    const name = this.text.slice(start, this.at);
    if (this.next() === '=') {
      this.at++;
      return { kind: 'assign', name, value: this.expression() };
    }
    return { kind: 'variable', name };
  }
}

function parse(text) {
  const p = new Parser(text);
  const out = [];
  while (p.next() !== '') out.push(p.expression());
  return out;
}

function evaluate(e, vars) {
  switch (e.kind) {
    case 'number':
      return e.value;
    case 'variable':
      return vars.get(e.name) ?? 0n;
    case 'binary':
      return BigInt.asIntN(64, apply(e.op, evaluate(e.left, vars), evaluate(e.right, vars)));
    case 'assign': {
      const v = evaluate(e.value, vars);
      vars.set(e.name, v);
      return v;
    }
  }
}

function apply(op, a, b) {
  if (op === '+') return a + b;
  if (op === '-') return a - b;
  if (op === '*') return a * b;
  if (b === 0n) return 0n;
  return op === '/' ? a / b : a % b;
}

const text = sampleProgram(11000);
let parsed = 0;
let sum = 0n;
for (let r = 0; r < order; r++) {
  const lines = parse(text);
  parsed += lines.length;
  const vars = new Map();
  let last = 0n;
  for (const e of lines) last = evaluate(e, vars);
  sum += BigInt.asUintN(32, last);
}
console.log(`lines ${parsed} checksum ${BigInt.asUintN(32, sum)}`);
