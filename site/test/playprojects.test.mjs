import { test } from "node:test";
import assert from "node:assert/strict";
import { changesOf, commit, projectOf, Store, treeOf, uncommit } from "../public/play-projects.js";

function storage(given = {}, room = Infinity) {
  const rows = new Map(Object.entries(given));
  return {
    rows,
    getItem: (key) => rows.get(key) ?? null,
    setItem: (key, value) => {
      if (value.length > room) throw new Error("no room");
      rows.set(key, value);
    },
    removeItem: (key) => rows.delete(key),
  };
}

test("a commit holds the files it was given, and the rest stay changed", () => {
  const p = projectOf("p", [["a", "1"], ["b", "1"]]);
  commit(p, "first", ["a", "b"]);
  p.files.set("a", "2");
  p.files.delete("b");
  p.files.set("c", "3");
  const changes = () => changesOf(treeOf(p), p.files).map((c) => [c.name, c.change]);
  assert.deepEqual(changes(), [["a", "modified"], ["b", "deleted"], ["c", "added"]]);
  commit(p, "second", ["a", "b"]);
  assert.deepEqual(changes(), [["c", "added"]]);
  assert.deepEqual([...treeOf(p, p.commits[0])], [["a", "1"], ["b", "1"]]);
  uncommit(p);
  assert.deepEqual(changes(), [["a", "modified"], ["b", "deleted"], ["c", "added"]]);
  assert.equal(p.blobs.size, 1);
});

test("a project comes back from the storage as it was, and each is on its own", () => {
  const kept = storage();
  const store = new Store(kept);
  const [p, q] = [projectOf("p", [["a", "1"]], { from: "life" }), projectOf("q", [["a", "other"]])];
  commit(p, "first", ["a"]);
  store.save(p);
  store.save(q);
  store.open(p.id);
  const again = new Store(kept);
  assert.equal(again.list.current, p.id);
  assert.deepEqual(again.load(p.id), p);
  again.remove(p.id);
  assert.deepEqual([again.rows().map((r) => r.name), again.list.current, again.load(p.id)], [["q"], null, null]);
});

test("the files of the one list become a project, and stay if there is no room for it", () => {
  const old = {
    "vyrn.play.files.v1": JSON.stringify([{ name: "a.vyrn", text: "new" }, { name: "b.vyrn", text: "mine" }]),
    "vyrn.play.bases.v1": JSON.stringify([["a.vyrn", "old"], ["b.vyrn", ""]]),
  };
  const kept = storage(old);
  const store = new Store(kept);
  const p = store.load(store.list.current);
  assert.deepEqual([...p.files], [["a.vyrn", "new"], ["b.vyrn", "mine"]]);
  assert.deepEqual(changesOf(treeOf(p), p.files).map((c) => [c.name, c.change]), [["a.vyrn", "modified"], ["b.vyrn", "added"]]);
  assert.ok(![...kept.rows.keys()].some((key) => key.endsWith(".v1")));
  const full = storage(old, 10);
  assert.deepEqual(new Store(full).rows(), []);
  assert.ok(full.rows.has("vyrn.play.files.v1"));
});
