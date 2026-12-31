import { test } from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { linkOf, Packages, Repo, textAt } from "../public/play-repo.js";
import { answered } from "../public/play-compiler.js";
import { arrive, changesOf, commit, projectOf, Store, treeOf } from "../public/play-projects.js";

const hosts = JSON.parse(await readFile(new URL("../play/hosts.json", import.meta.url), "utf8"));
const named = (text) => {
  const { host, repo, rest, line } = linkOf(hosts, text) ?? {};
  return host && [host.name, repo, rest, line];
};

// Answers `fetch` from `pages`, an object by address, for the length of `work`. The rest is 404.
async function served(pages, work) {
  const before = globalThis.fetch;
  const asked = [];
  globalThis.fetch = async (url) => {
    asked.push(url);
    const page = pages[url];
    if (page instanceof Response) return page.clone();
    return page === undefined ? new Response("", { status: 404 }) : new Response(typeof page === "string" ? page : JSON.stringify(page));
  };
  try {
    return [await work(), asked];
  } finally {
    globalThis.fetch = before;
  }
}
const listOf = (paths, more) => ({ sha: "c0ffee1234", truncated: false, tree: paths.map((path) => ({ path, type: "blob" })), ...more });
const TREES = "https://api.github.com/repos/o/r/git/trees/";

test("a link of each host names its repository, what follows it, and a line", () => {
  assert.deepEqual(named("https://github.com/o/r"), ["GitHub", "o/r", "", 0]);
  assert.deepEqual(named("github.com/o/r.git/"), ["GitHub", "o/r", "", 0]);
  assert.deepEqual(named("https://github.com/o/r/blob/main/a%20b/x.vyrn#L10-L12"), ["GitHub", "o/r", "main/a b/x.vyrn", 10]);
  assert.deepEqual(named("https%3A%2F%2Fgithub.com%2Fo%2Fr%2Ftree%2Fmain%2Fa"), ["GitHub", "o/r", "main/a", 0]);
  assert.deepEqual(named("https://github.com/o/r/blob/main/x.vyrn%23L3"), ["GitHub", "o/r", "main/x.vyrn", 3]);
  assert.deepEqual(named("https://gitlab.com/g/sub/r"), ["GitLab", "g/sub/r", "", 0]);
  assert.deepEqual(named("https://gitlab.com/g/sub/r/-/tree/main/a"), ["GitLab", "g/sub/r", "main/a", 0]);
  assert.deepEqual(named("https://codeberg.org/o/r/src/branch/main/a"), ["Codeberg", "o/r", "main/a", 0]);
});

test("an address no host has keeps its web page, and what is no address has none", () => {
  assert.deepEqual(linkOf(hosts, "http://example.org/o/r"), { url: "https://example.org/o/r" });
  assert.deepEqual(linkOf(hosts, "https://github.com/o/r/issues"), { url: "https://github.com/o/r/issues" });
  for (const none of ["", "a repository", "javascript:alert(1)"]) assert.equal(linkOf(hosts, none), null);
});

test("every host's own address of a file is a link it reads back", () => {
  for (const host of hosts) {
    const it = new Repo(host, { host: host.name, repo: "o/r", commit: "c0ffee", path: "a/x y.vyrn" }, { files: ["a/x y.vyrn"] });
    assert.deepEqual(named(it.page("a/x y.vyrn")), [host.name, "o/r", "c0ffee/a/x y.vyrn", 0]);
    assert.deepEqual(named(it.page("gone")), [host.name, "o/r", "", 0]);
  }
});

test("a file's address keeps the branch of the link, and names the commit if the link has none", async () => {
  const pages = { [TREES + "fix?recursive=1"]: new Response("", { status: 404 }), [TREES + "fix%2Fa?recursive=1"]: listOf(["x y", "z"]), [TREES + "HEAD?recursive=1"]: listOf(["z"]) };
  const opened = async (link) => (await served(pages, () => Repo.open(linkOf(hosts, link))))[0];
  assert.equal((await opened("https://github.com/o/r/blob/fix/a/z")).address("x y"), "https://github.com/o/r/blob/fix/a/x%20y");
  assert.equal((await opened("https://github.com/o/r")).address("z"), "https://github.com/o/r/blob/c0ffee1234/z");
});

test("a branch with a slash ends where the host knows it", async () => {
  const [it, asked] = await served({ [TREES + "fix%2Fa?recursive=1"]: listOf(["b/x.vyrn", "y"]) }, () => Repo.open(linkOf(hosts, "https://github.com/o/r/blob/fix/a/b/x.vyrn")));
  assert.deepEqual([it.at.path, it.folder, it.first], ["b/x.vyrn", "b/", "b/x.vyrn"]);
  assert.deepEqual(asked, [TREES + "fix?recursive=1", TREES + "fix%2Fa?recursive=1"]);
});

test("the pages of a list are asked for until one is not full", async () => {
  const api = "https://gitlab.com/api/v4/projects/g%2Fr/repository/";
  const rows = (from, n) => Array.from({ length: n }, (_, i) => ({ type: "blob", path: `f${from + i}` }));
  const pages = { [api + "commits/HEAD"]: { id: "abc" } };
  for (const [n, size] of [100, 100, 7].entries()) pages[`${api}tree?ref=abc&recursive=true&per_page=100&page=${n + 1}`] = rows(n * 100, size);
  for (let n = 4; n <= 9; n++) pages[`${api}tree?ref=abc&recursive=true&per_page=100&page=${n}`] = [];
  const [it] = await served(pages, () => Repo.open(linkOf(hosts, "https://gitlab.com/g/r")));
  assert.deepEqual([it.files.length, it.cut, it.at.commit], [207, false, "abc"]);
});

test("a host at its limit still gives the one file of a link, and says why for a folder", async () => {
  const limit = new Response("", { status: 403, headers: { "x-ratelimit-reset": "1800000000" } });
  const pages = { [TREES + "main?recursive=1"]: limit, "https://raw.githubusercontent.com/o/r/main/a/x.vyrn": "text" };
  const [it] = await served(pages, () => Repo.open(linkOf(hosts, "https://github.com/o/r/blob/main/a/x.vyrn")));
  assert.deepEqual([it.files, it.cut], [["a/x.vyrn"], true]);
  await assert.rejects(served(pages, () => Repo.open(linkOf(hosts, "https://github.com/o/r/tree/main/a"))), /GitHub answers no more requests from this network until/);
});

test("a repository, a branch and a path that are not there are told apart from a list", async () => {
  await assert.rejects(served({}, () => Repo.open(linkOf(hosts, "https://github.com/o/r"))), /GitHub shows no public repository o\/r\./);
  const pages = { [TREES + "main?recursive=1"]: listOf(["x"]) };
  await assert.rejects(served(pages, () => Repo.open(linkOf(hosts, "https://github.com/o/r/tree/main/none"))), /o\/r has no none at main/);
});

test("a file that is no text is null, and one that did not come is asked for again", async () => {
  const at = { host: "GitHub", repo: "o/r", commit: "c", path: "" };
  const keep = { match: async () => undefined, put: async () => {} };
  const it = new Repo(hosts[0], at, { files: ["a", "b"] }, keep);
  const raw = "https://raw.githubusercontent.com/o/r/c/";
  assert.equal((await served({ [raw + "a"]: new Response(Uint8Array.of(0x89, 0x50, 0xff)) }, () => it.text("a")))[0], null);
  await assert.rejects(served({}, () => it.text("b")), /has no b/);
  assert.equal((await served({ [raw + "b"]: "text" }, () => it.text("b")))[0], "text");
});

test("a call that needs files is asked again until it has them or they did not come", async () => {
  const texts = { a: "1" };
  const projectWith = (files, absent) => ({
    path: "p",
    files,
    absent,
    bring: async ({ needs: names }) => projectWith({ ...files, ...Object.fromEntries(names.filter((n) => n in texts).map((n) => [n, texts[n]])) }, absent.filter((n) => !names.includes(n))),
  });
  const seen = [];
  const ask = async (call, [src, p]) => {
    seen.push(p.absent.join());
    const next = ["a", "lost"].find((n) => p.absent.includes(n));
    return next ? { needs: [next] } : { src, files: p.files };
  };
  assert.deepEqual(await answered(ask, "check", ["src", projectWith({}, ["a", "lost", "other"])]), { src: "src", files: { a: "1" } });
  assert.deepEqual(seen, ["a,lost,other", "lost,other", "other"]);
});

test("a package comes only from a host of the list, and only with the pinned hash", async () => {
  const commit = "0123456789abcdef0123456789abcdef01234567";
  const raw = `https://raw.githubusercontent.com/o/r/${commit}/`;
  const at = (url) => textAt(hosts, url)?.url ?? null;
  assert.equal(at(raw + "x.vyrn"), raw + "x.vyrn");
  assert.equal(at(`https://gitlab.com/g/r/-/raw/${commit}/src/x.vyrn`), `https://gitlab.com/api/v4/projects/g%2Fr/repository/files/src%2Fx.vyrn/raw?ref=${commit}`);
  assert.equal(at(`https://codeberg.org/o/r/raw/commit/${commit}/x.vyrn`), `https://codeberg.org/api/v1/repos/o/r/raw/x.vyrn?ref=${commit}`);
  for (const url of ["https://gitlab.com/g/r/-/raw/main/x.vyrn", "https://raw.githubusercontent.com.evil.example/o/r/c/x", "https://evil.example/x", "http://raw.githubusercontent.com/x", ""]) assert.equal(at(url), null);

  const sha256 = "982d9e3eb996f559e633f4d194def3761d909f5a3b647d1a851fead67c32c9d1"; // of "text"
  const url = raw + "x.vyrn";
  const packages = new Packages();
  assert.deepEqual((await served({ [url]: "text" }, () => packages.get({ url, sha256 }, hosts)))[0], "text");
  assert.match((await served({ [url]: "text" }, () => packages.get({ url, sha256: "00" }, hosts)))[0].error, /but vyrn\.lock pins 00/);

  // The text at an address with a branch changes, and the lock gets a new pin.
  const kept = new Map();
  globalThis.caches = { keys: async () => [], open: async () => ({ match: async (name) => kept.get(name)?.clone(), put: async (name, answer) => void kept.set(name, answer) }) };
  try {
    const moved = "https://raw.githubusercontent.com/o/r/main/x.vyrn";
    const other256 = "d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa"; // of "other"
    const read = (text, pin) => served({ [moved]: text }, () => new Packages().get({ url: moved, sha256: pin }, hosts));
    assert.deepEqual(await read("text", sha256), ["text", [moved]]);
    assert.deepEqual(await read("other", other256), ["other", [moved]]);
    assert.deepEqual(await read("other", sha256), ["text", []]);
  } finally {
    delete globalThis.caches;
  }

  const [other, asked] = await served({}, () => packages.get({ url: "https://evil.example/x", sha256 }, hosts));
  assert.match(other.error, /not from https:\/\/evil\.example\/x/);
  assert.deepEqual(asked, []);
});

test("a repository's file that nothing changed is no change and is not stored", () => {
  const rows = new Map();
  const store = new Store({ getItem: (k) => rows.get(k) ?? null, setItem: (k, v) => rows.set(k, v), removeItem: (k) => rows.delete(k) });
  const p = projectOf("o/r", [], { from: "https://github.com/o/r", repo: { host: "GitHub", repo: "o/r", commit: "c", path: "" } });
  commit(p, "o/r at c", []);
  for (const name of ["same", "edited", "gone"]) arrive(p, name, name);
  p.files.set("edited", "mine");
  p.files.delete("gone");
  const changes = (of) => changesOf(treeOf(of), of.files).map((c) => [c.name, c.change]);
  assert.deepEqual(changes(p), [["edited", "modified"], ["gone", "deleted"]]);
  store.save(p);
  const again = store.load(p.id);
  assert.deepEqual([[...again.files.keys()], changes(again)], [["edited"], changes(p)]);
  assert.equal(p.files.get("same"), "same");
});

test("every link of the README and the docs to the playground names a file of this repository", async () => {
  const root = new URL("../../", import.meta.url);
  const docs = (await readdir(new URL("docs/", root))).filter((name) => name.endsWith(".md"));
  for (const name of ["README.md", ...docs.map((name) => "docs/" + name)]) {
    const text = await readFile(new URL(name, root), "utf8");
    const links = [...text.matchAll(/https:\/\/vyrn-lang\.github\.io\/play\.html#open=([^)\s]+)/g)].map((m) => linkOf(hosts, m[1]));
    if (["README.md", "docs/tactics.md"].includes(name)) assert.ok(links.length > 0, name);
    for (const { repo, rest } of links) {
      assert.equal(repo, "vyrn-lang/vyrn");
      await readFile(new URL(rest.replace(/^main\//, ""), root));
    }
  }
});
