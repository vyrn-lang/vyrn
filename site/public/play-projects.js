// The projects of this browser, each with its files, its commits and what was open. Plain values over a storage, so
// Node tests them.
//
// A project is `{id, name, from, files, folders, commits, blobs, session}`: `files` and a commit's `files` are Maps by
// path, the first to a text and the second to the key of one in `blobs`. The last commit is the newest. `from` names the
// example it began as, or is the address of its repository. One of a repository has its place in `repo`, and its first
// commit gets each file when the file is loaded.

const LIST = "vyrn.play.projects.v2";
const ONE = "vyrn.play.project.v2.";
// What the playground stored when it had one list of files.
const OLD = { files: "vyrn.play.files.v1", bases: "vyrn.play.bases.v1", folders: "vyrn.play.folders.v1", session: "vyrn.play.session.v1" };

// The key of a text: 53 bits of it, and its length.
export function keyOf(text) {
  let [a, b] = [0xdeadbeef, 0x41c6ce57];
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    a = Math.imul(a ^ c, 2654435761);
    b = Math.imul(b ^ c, 1597334677);
  }
  a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
  b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
  return (4294967296 * (2097151 & b) + (a >>> 0)).toString(36) + "-" + text.length.toString(36);
}

export const newId = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 6);

export function projectOf(name, files = [], more = {}) {
  return { id: newId(), name, from: null, files: new Map(files), folders: new Set(), commits: [], blobs: new Map(), session: null, ...more };
}

// The files of the newest commit, or of `commit`, as a Map from path to text.
export function treeOf(project, commit = project.commits.at(-1)) {
  return new Map([...(commit?.files ?? [])].map(([name, key]) => [name, project.blobs.get(key)]));
}

// What differs from the tree `before` to the tree `after`: `{name, was, now, change}` in order of name, where a side that
// has no such file is undefined.
export function changesOf(before, after) {
  const names = [...new Set([...before.keys(), ...after.keys()])].sort();
  return names.flatMap((name) => {
    const [was, now] = [before.get(name), after.get(name)];
    if (was === now) return [];
    return [{ name, was, now, change: was === undefined ? "added" : now === undefined ? "deleted" : "modified" }];
  });
}

// The first commit of a project: its files as they came, or those of `names`.
export const begin = (p, names = [...p.files.keys()]) => commit(p, "Initial commit", names);

// Commits the texts that the files `names` have, over the tree of the commit before. Answers the commit.
export function commit(project, message, names, time = Date.now()) {
  const files = new Map(project.commits.at(-1)?.files);
  for (const name of names) {
    const text = project.files.get(name);
    if (text === undefined) files.delete(name);
    else {
      const key = keyOf(text);
      project.blobs.set(key, text);
      files.set(name, key);
    }
  }
  const made = { id: keyOf(message + time + [...files].join()).slice(0, 7), message, time, files };
  project.commits.push(made);
  return made;
}

// Gives the project the file `name` of its repository, which every commit has.
export function arrive(project, name, text) {
  const key = keyOf(text);
  project.blobs.set(key, text);
  for (const c of project.commits) c.files.set(name, key);
  project.files.set(name, text);
}

// The project of a repository without the files that no commit and no edit changed: the host has them.
export function withoutOwn(project) {
  const same = [...project.commits[0].files].filter(([name, key]) => project.files.get(name) === project.blobs.get(key) && project.commits.every((c) => c.files.get(name) === key));
  const own = new Set(same.map(([name]) => name));
  const kept = (files) => new Map([...files].filter(([name]) => !own.has(name)));
  const commits = project.commits.map((c) => ({ ...c, files: kept(c.files) }));
  const used = new Set(commits.flatMap((c) => [...c.files.values()]));
  return { ...project, files: kept(project.files), commits, blobs: new Map([...project.blobs].filter(([key]) => used.has(key))) };
}

// Takes the newest commit back. Its files stay as they are, so they count as changed again.
export function uncommit(project) {
  project.commits.pop();
  const used = new Set(project.commits.flatMap((c) => [...c.files.values()]));
  for (const key of project.blobs.keys()) if (!used.has(key)) project.blobs.delete(key);
}

const packed = (p) => ({ ...p, files: [...p.files], folders: [...p.folders], commits: p.commits.map((c) => ({ ...c, files: [...c.files] })), blobs: [...p.blobs] });
const opened = (p) => ({ ...p, files: new Map(p.files), folders: new Set(p.folders), commits: p.commits.map((c) => ({ ...c, files: new Map(c.files) })), blobs: new Map(p.blobs) });

export class Store {
  constructor(storage) {
    this.storage = storage;
    this.list = this.#read(LIST) ?? { current: null, rows: [] };
    this.#takeOld();
  }

  #read(key) {
    try {
      return JSON.parse(this.storage.getItem(key));
    } catch (err) {
      return null;
    }
  }
  // False when the browser has no room or no storage.
  #write(key, value) {
    try {
      this.storage.setItem(key, JSON.stringify(value));
      return true;
    } catch (err) {
      return false;
    }
  }

  // The files of the one list become a project, and the list goes once that is stored.
  #takeOld() {
    const files = this.#read(OLD.files);
    if (!Array.isArray(files)) return;
    if (files.length) {
      const bases = new Map(this.#read(OLD.bases) ?? []);
      const p = projectOf("My files", files.map((f) => [f.name, bases.get(f.name) || f.text]), { folders: new Set(this.#read(OLD.folders) ?? []), session: this.#read(OLD.session) });
      begin(p, files.filter((f) => bases.get(f.name) !== "").map((f) => f.name));
      p.files = new Map(files.map((f) => [f.name, f.text]));
      if (!this.save(p)) return;
      this.open(p.id);
    }
    for (const key of Object.values(OLD)) this.storage.removeItem(key);
  }

  // The rows `{id, name, from, time}`, the last used first.
  rows() {
    return [...this.list.rows].sort((a, b) => b.time - a.time);
  }
  has(id) {
    return this.list.rows.some((r) => r.id === id);
  }
  load(id) {
    const p = this.#read(ONE + id);
    return p && opened(p);
  }
  save(p) {
    if (!this.#write(ONE + p.id, packed(p.repo ? withoutOwn(p) : p))) return false;
    const row = { id: p.id, name: p.name, from: p.from, time: Date.now() };
    this.list.rows = [...this.list.rows.filter((r) => r.id !== p.id), row];
    return this.#write(LIST, this.list);
  }
  open(id) {
    this.list.current = id;
    this.#write(LIST, this.list);
  }
  remove(id) {
    this.list.rows = this.list.rows.filter((r) => r.id !== id);
    if (this.list.current === id) this.list.current = null;
    this.storage.removeItem(ONE + id);
    this.#write(LIST, this.list);
  }
}
