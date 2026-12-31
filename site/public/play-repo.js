// The files of a repository on a host such as GitHub, read by the page itself. `site/play/hosts.json` says of each host
// how its links are written, where its lists and texts are, and where its pages are. A new host is a row there.
//
// In an address, `{name}` is a value with every sign encoded and `{+name}` one that keeps its slashes. In `links`,
// `{rest}` is a branch, a tag or a commit, and after it a path. A branch can hold a slash, so the host says where it ends.
// `raw` lists the origins whose addresses are texts the page may read as they are.

const AT_ONCE = 8;
// A branch with more parts than this is not looked for.
const REF_PARTS = 4;
// Longer texts are no source.
const TEXT_LIMIT = 2e6;
// The commits whose files the browser keeps.
const KEPT = 8;
const KEEP = "vyrn.play.repo ";

export class RepoError extends Error {}

const encoded = (path) => path.split("/").map(encodeURIComponent).join("/");
const fill = (template, values) =>
  template.replace(/\{(\+?)(\w+)\}/g, (_, plus, name) => (plus ? encoded(values[name]) : encodeURIComponent(values[name])));

const literal = (text) => text.replace(/[.*+?^$()|[\]\\]/g, "\\$&");
const patternOf = (host, link) => new RegExp("^" + literal(link).replace("{repo}", `(?<repo>${host.repo})`).replace("{rest}", "(?<rest>.+)") + "$");

// What the address `text` names: `{url, host, repo, rest, line}`, with no `host` for one that no host of `hosts` has, and
// null for no address. `form` is the one of the host's `links` it was read by.
export function linkOf(hosts, text) {
  let url;
  try {
    // An address inside another may be encoded, whole or in its last sign.
    const plain = (/^https?%3a/i.test(text) ? decodeURIComponent(text) : text).replace(/%23(?=L\d+$)/, "#");
    url = new URL(/^https?:\/\//.test(plain) ? plain : "https://" + plain);
  } catch (err) {
    return null;
  }
  if (!url.hostname.includes(".")) return null;
  url.protocol = "https:";
  const none = { url: url.href };
  let path;
  try {
    path = decodeURIComponent(url.pathname).replace(/^\/|\/$/g, "");
  } catch (err) {
    return none;
  }
  const host = hosts.find((h) => h.site === url.origin);
  if (!host) return none;
  for (const link of [...host.links, "{repo}.git", "{repo}"]) {
    const found = patternOf(host, link).exec(path)?.groups;
    if (found) return { url: url.href, host, repo: found.repo, rest: found.rest ?? "", form: link, line: Number(/^#L(\d+)/.exec(url.hash)?.[1] ?? 0) };
  }
  return none;
}

const NOTHING_KEPT = { match: async () => undefined, put: async () => {} };

// The answers of a commit never change, so the browser keeps them.
async function keeperOf(name) {
  try {
    const names = (await caches.keys()).filter((n) => n.startsWith(KEEP));
    if (!names.includes(KEEP + name)) for (const old of names.slice(0, Math.max(0, names.length + 1 - KEPT))) await caches.delete(old);
    const cache = await caches.open(KEEP + name);
    return { match: (url) => cache.match(url), put: (url, answer) => cache.put(url, answer).catch(() => {}) };
  } catch (err) {
    return NOTHING_KEPT;
  }
}

async function ask(host, url) {
  let got;
  try {
    got = await fetch(url);
  } catch (err) {
    throw new RepoError(`${host.name} did not answer. It may be down, or this network may block it.`);
  }
  if (got.ok) return got;
  if (got.status === 403 || got.status === 429) {
    const at = Number(got.headers.get(host.reset ?? "") ?? 0);
    const until = at ? ` until ${new Date(at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}` : " for now";
    throw Object.assign(new RepoError(`${host.name} answers no more requests from this network${until}.`), { limit: true });
  }
  if (got.status >= 500) throw new RepoError(`${host.name} answered with the error ${got.status}.`);
  return null;
}

const jsonAt = async (host, url) => (await ask(host, url))?.json() ?? null;

// The commit that `ref` names and the paths of its files: `{commit, files, cut}`, or null for no such name.
async function listing(host, repo, ref) {
  const { list } = host;
  let commit = null;
  if (host.commit) {
    commit = (await jsonAt(host, fill(host.commit.url, { repo, ref })))?.[host.commit.at];
    if (!commit) return null;
  }
  const page = (n) => jsonAt(host, fill(list.url, { repo, ref: commit ?? ref, page: String(n) }));
  const rowsOf = (answer) => (list.rows ? answer?.[list.rows] : answer) ?? [];
  const first = await page(1);
  if (!first) return null;
  commit ??= first[list.commit];
  const rows = [...rowsOf(first)];
  let last = rows.length;
  let n = 1;
  while (list.size && last === list.size && n < list.most) {
    const more = await Promise.all(Array.from({ length: Math.min(AT_ONCE, list.most - n) }, (_, i) => page(n + 1 + i)));
    n += more.length;
    for (const answer of more) rows.push(...rowsOf(answer));
    last = rowsOf(more.at(-1)).length;
  }
  const [key, value] = list.file;
  return { commit, files: rows.filter((r) => r[key] === value).map((r) => r.path), cut: list.size ? last === list.size : first[list.cut] === true };
}

// Where the page can read the text at `url`, an address a `vyrn.lock` pins: `{host, url}`, or null for no host of `hosts`.
export function textAt(hosts, url) {
  const origin = URL.canParse(url) ? new URL(url).origin : "";
  const raw = hosts.find((h) => h.raw?.includes(origin));
  if (raw) return { host: raw, url };
  const link = linkOf(hosts, url);
  // A pin names a commit, so its first part is the whole of it.
  const [, commit, path] = /^([0-9a-f]{40,64})\/(.+)$/.exec(link?.rest ?? "") ?? [];
  return commit ? { host: link.host, url: fill(link.host.text, { repo: link.repo, commit, path }) } : null;
}

const hex = (bytes) => Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");

// The packages of the projects on the page, by the sha256 their lock pins, as play.wasm reads them: the text, or `{error}`
// for one that did not come. A text is given only if its bytes have that hash.
export class Packages {
  #asked = new Map();
  get({ url, sha256 }, hosts) {
    const key = `${sha256} ${url}`;
    if (!this.#asked.has(key)) {
      const answer = this.#load(url, sha256, hosts).catch((err) => {
        if (!(err instanceof RepoError)) throw err;
        this.#asked.delete(key);
        return { error: err.message };
      });
      this.#asked.set(key, answer);
    }
    return this.#asked.get(key);
  }
  async #load(url, sha256, hosts) {
    const at = textAt(hosts, url);
    if (!at) return { error: `the playground loads packages from ${hosts.map((h) => h.name).join(", ")}, not from ${url}` };
    const keep = await keeperOf("packages");
    // Kept by its hash and not by its address, since the text at an address with a branch can change under a new pin.
    const name = `https://packages.invalid/${encodeURIComponent(sha256)}`;
    const kept = await keep.match(name);
    const got = kept ?? (await ask(at.host, at.url));
    if (!got) return { error: `${at.host.name} has no ${url}` };
    const bytes = await got.arrayBuffer();
    const hash = hex(await crypto.subtle.digest("SHA-256", bytes));
    if (hash !== sha256) return { error: `${url} hashes ${hash}, but vyrn.lock pins ${sha256}: the text there changed` };
    if (bytes.byteLength > TEXT_LIMIT) return { error: `${url} is larger than the ${TEXT_LIMIT / 1e6} MB the playground loads` };
    if (!kept) await keep.put(name, new Response(bytes));
    try {
      return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
    } catch (err) {
      return { error: `${url} is not UTF-8 text` };
    }
  }
}

export class Repo {
  // `at` is `{host, repo, commit, path, root}`: the host's name, the commit whose files these are, the file or folder the
  // link named, and the start of the link up to its branch, or "" for one that names none. It is what a stored project
  // holds.
  constructor(host, at, { files, cut }, keep) {
    Object.assign(this, { host, at, files, cut, keep, known: new Set(files), asked: new Map(), running: 0, waiting: [] });
  }

  // Opens what `link` names.
  static async open(link) {
    const { host, repo, rest, form } = link;
    const parts = rest ? rest.split("/") : ["HEAD"];
    for (let n = 1; n <= Math.min(parts.length, REF_PARTS); n++) {
      const [ref, path] = [parts.slice(0, n).join("/"), parts.slice(n).join("/")];
      const root = rest ? form.replace("{repo}", encoded(repo)).replace("{rest}", encoded(ref)) : "";
      let found;
      try {
        found = await listing(host, repo, ref);
      } catch (err) {
        const alone = err.limit && path ? await Repo.#alone(host, { host: host.name, repo, commit: ref, path, root }) : null;
        if (alone) return alone;
        throw err;
      }
      if (!found) continue;
      const keep = await keeperOf(`${host.site} ${repo} ${found.commit}`);
      await keep.put(Repo.#listUrl(host, repo, found.commit), new Response(JSON.stringify(found)));
      const it = new Repo(host, { host: host.name, repo, commit: found.commit, path, root }, found, keep);
      if (path && !it.known.has(path) && !found.files.some((f) => f.startsWith(path + "/"))) throw new RepoError(`${repo} has no ${path} at ${ref}.`);
      return it;
    }
    throw new RepoError(`${host.name} shows no public repository ${repo}${rest ? ` with ${rest}` : ""}.`);
  }

  // The one file of a link, for a host that lists nothing more now.
  static async #alone(host, at) {
    const it = new Repo(host, at, { files: [at.path], cut: true }, NOTHING_KEPT);
    return (await it.text(at.path).catch(() => null)) === null ? null : it;
  }

  // The repository of a stored project.
  static async again(host, at) {
    const keep = await keeperOf(`${host.site} ${at.repo} ${at.commit}`);
    const known = await (await keep.match(Repo.#listUrl(host, at.repo, at.commit)))?.json();
    const found = known ?? (await listing(host, at.repo, at.commit));
    if (!found) throw new RepoError(`${host.name} no longer shows ${at.repo} at ${at.commit.slice(0, 7)}.`);
    if (!known) await keep.put(Repo.#listUrl(host, at.repo, at.commit), new Response(JSON.stringify(found)));
    return new Repo(host, at, found, keep);
  }
  static #listUrl = (host, repo, commit) => fill(host.list.url, { repo, ref: commit, page: "1" });

  // The folder the link named, or the one that holds its file, with a slash at its end. The whole repository is "".
  get folder() {
    const { path } = this.at;
    if (!path) return "";
    return this.known.has(path) ? path.slice(0, path.lastIndexOf("/") + 1) : path + "/";
  }

  // The file to show first: the link's own, or the one a reader of the folder begins with.
  get first() {
    if (this.known.has(this.at.path)) return this.at.path;
    const here = this.files.filter((f) => f.startsWith(this.folder) && !f.slice(this.folder.length).includes("/"));
    return [/\/main\.vyrn$/, /\/readme\.md$/i, /\.vyrn$/].map((p) => here.find((f) => p.test("/" + f))).find(Boolean) ?? null;
  }

  // The page of the file at `path` on the host, or of the repository.
  page(path) {
    return this.known.has(path) ? this.place(path) : this.host.site + "/" + fill("{+repo}", this.at);
  }
  // The address of the file or the folder at `path` in this commit.
  place(path) {
    return this.host.site + "/" + fill(this.host.page, { ...this.at, path });
  }

  // The address of the file at `path` as the link that was opened writes it, with its branch.
  address(path) {
    return this.at.root ? `${this.host.site}/${this.at.root}/${encoded(path)}` : this.place(path);
  }

  // The text of the file at `path`, or null for one that is no text.
  text(path) {
    if (!this.asked.has(path)) {
      const answer = this.#turn(() => this.#load(path));
      this.asked.set(path, answer);
      // A file that did not come can be asked for again.
      answer.catch(() => this.asked.delete(path));
    }
    return this.asked.get(path);
  }
  async #load(path) {
    const url = fill(this.host.text, { ...this.at, path });
    let got = await this.keep.match(url);
    if (!got) {
      got = await ask(this.host, url);
      if (!got) throw new RepoError(`${this.host.name} has no ${path} at ${this.at.commit.slice(0, 7)}.`);
      await this.keep.put(url, got.clone());
    }
    const bytes = await got.arrayBuffer();
    if (bytes.byteLength > TEXT_LIMIT) return null;
    try {
      const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      return text.includes("\0") ? null : text;
    } catch (err) {
      return null;
    }
  }
  async #turn(work) {
    if (this.running >= AT_ONCE) await new Promise((go) => this.waiting.push(go));
    this.running++;
    try {
      return await work();
    } finally {
      this.running--;
      this.waiting.shift()?.();
    }
  }
}
