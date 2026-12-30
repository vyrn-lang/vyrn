// Json::Generate and Json::ParseDom, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/jsoncoords.vyrn. N is the first argument.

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

  fraction() {
    this.last = (this.last * 3877 + 29573) % 139968;
    return this.last / 139968;
  }
}

const round8 = (x) => Math.floor(x * 100000000 + 0.5) / 100000000;

function sample(n) {
  const random = new Random();
  const coordinates = [];
  for (let i = 0; i < n; i++) {
    const x = round8(random.fraction());
    const y = round8(random.fraction());
    const z = round8(random.fraction());
    const name = `${random.fraction().toFixed(7)} ${random.below(10000)}`;
    coordinates.push({ x, y, z, name, opts: { 1: 1 } });
  }
  return { coordinates, info: 'some info' };
}

function average(text) {
  const items = JSON.parse(text).coordinates;
  const c = { x: 0, y: 0, z: 0 };
  for (const item of items) {
    c.x += item.x;
    c.y += item.y;
    c.z += item.z;
  }
  return { x: c.x / items.length, y: c.y / items.length, z: c.z / items.length };
}

const data = sample(10000);
let c = { x: 0, y: 0, z: 0 };
for (let r = 0; r < order; r++) {
  c = average(JSON.stringify(data));
}
console.log(`center ${c.x.toFixed(7)} ${c.y.toFixed(7)} ${c.z.toFixed(7)}`);
