// A transcription of bench/harness/vyrn/sqlorders.vyrn, with the SQLite that
// Node or Bun has built in. N is the first argument.
const db = process.versions.bun
  ? new (require("bun:sqlite").Database)(":memory:")
  : new (require("node:sqlite").DatabaseSync)(":memory:");

const size = Number(process.argv[2] || 1) * 1000;
db.exec("CREATE TABLE orders (id INTEGER PRIMARY KEY, buyer TEXT NOT NULL, cents INTEGER NOT NULL)");
db.exec("BEGIN");
const add = db.prepare("INSERT INTO orders (id, buyer, cents) VALUES (?, ?, ?)");
for (let id = 0; id < size; id++) add.run(id, `buyer ${(id * 7919) % 997}`, (id * 31) % 10007);
db.exec("COMMIT");
const one = db.prepare("SELECT buyer, cents FROM orders WHERE id = ?");
let sum = 0;
for (let i = 0; i < size / 10; i++) {
  const order = one.get((i * 7907) % size);
  sum += order.buyer.length + order.cents;
}
console.log(`looked up ${sum}`);
const best = db.prepare("SELECT buyer, COUNT(*) AS orders, SUM(cents) AS cents FROM orders GROUP BY buyer ORDER BY cents DESC, buyer LIMIT 5");
for (const b of best.all()) console.log(`${b.buyer} ${b.orders} ${b.cents}`);
