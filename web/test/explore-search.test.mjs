// The three rules behind the explorer's search and the masthead's marker. Each
// one is silent when it breaks — a search that matches nothing still renders a
// list, a link built from what was typed still looks like a link, and a marker
// on the wrong row still marks something — so they are the three worth a test.
//
// Run: node --test web/test/
import { test } from "node:test";
import assert from "node:assert/strict";
import { matchingExports } from "../../site/public/search.js";
import { navOwns } from "../../site/public/masthead.js";

const row = (names) => ({ dataset: { e: names } });

const hits = (r, q, limit) => matchingExports(r, q, limit).join(" ");

test("a search over a row's exports matches on any part of a name", () => {
  const strings = row("joinWith substring indexOf split toLower");
  assert.equal(hits(strings, "join", 10), "joinWith");
  // The haystack is the export name and the needle is already lowercased by the
  // caller, so a lowercase query still finds a camelCase name.
  assert.equal(hits(strings, "tolower", 10), "toLower");
  assert.equal(hits(strings, "in", 10), "joinWith substring indexOf");
  assert.equal(hits(strings, "zzz", 10), "");
  assert.equal(hits(row(""), "in", 10), "");
});

test("a row shows a bounded number of matches, not all forty", () => {
  const many = row("a1 a2 a3 a4 a5");
  assert.equal(hits(many, "a", 3), "a1 a2 a3");
});

test("a navigation row owns the pages under each of its paths", () => {
  const docs = ["/guide", "/web", "/docs"];
  for (const root of ["", "/vyrn"]) {
    const own = (page, paths) => navOwns(`${root}${paths[0]}.html`, root + page, paths);
    for (const page of ["/guide.html", "/guide/values.html", "/web/views.html", "/docs/std/json.html"]) {
      assert.equal(own(page, docs), true, page);
    }
    // A page whose name merely starts with a path is not under it.
    for (const page of ["/webbing.html", "/vyx.html", "/explore.html", "/index.html"]) {
      assert.equal(own(page, docs), false, page);
    }
    assert.equal(own("/vyx/button.html", ["/vyx"]), true);
  }
});
