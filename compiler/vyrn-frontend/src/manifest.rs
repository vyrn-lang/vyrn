//! The project context on disk: `vyrn.json`, `vyrn.lock`, the caches beside
//! them, and the `std/` and `web/` roots a toolchain binary walks up to find.
//!
//! The `vyrn` driver and the language server both read a project, and a second
//! copy of this reader drifted (it skipped hash checks and accepted a lock the
//! build refuses), so the one reader lives in the crate both depend on. The
//! network stays out: fetching, resolving a floating ref and writing the lock
//! back are the driver's, and the editor never does them. The compiler proper
//! never reaches this module.

use crate::schema::Json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Returns what the filesystem calls `path`: the one canonicalization that
/// decides file identity. A second spelling (another case on
/// Windows, a junction) must not make one file two audiences. `None` for a
/// path the OS cannot resolve: a remote key, an in-memory module, a missing
/// file.
pub fn real_path(path: &str) -> Option<String> {
    let p = Path::new(path).canonicalize().ok()?;
    Some(dos_to_slash(&p.to_string_lossy()))
}

/// Returns a canonical Windows path slash-separated and prefix-free.
/// `canonicalize` yields `\\?\C:\..` for a drive and `\\?\UNC\server\share\..`
/// for a network location, which spells back to `//server/share/..`, the form
/// the rest of the toolchain uses.
pub fn dos_to_slash(s: &str) -> String {
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!("//{rest}")
    } else {
        s.trim_start_matches(r"\\?\").to_string()
    };
    stripped.replace('\\', "/")
}

/// Names the kind of a JSON value, for a diagnostic.
pub(crate) fn json_kind(v: &Json) -> &'static str {
    match v {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Num(_) => "a number",
        Json::Str(_) => "a string",
        Json::Arr(_) => "an array",
        Json::Obj(_) => "an object",
    }
}

/// Returns a directory beside the executable's repo root: `$var` if it names
/// one that exists, else the nearest `name/` above the executable that holds
/// `marker`.
fn root_near_exe(var: &str, name: &str, marker: &str) -> Option<String> {
    if let Ok(p) = std::env::var(var) {
        if Path::new(&p).exists() {
            return Some(p.replace('\\', "/"));
        }
    }
    root_above(&std::env::current_exe().ok()?, name, marker)
}

/// The nearest `<ancestor>/name` of `exe` that holds the file `marker`. The walk
/// has no depth bound: Cargo's build-dir layout puts a test executable under
/// `target/<profile>/build/<pkg>/<hash>/out/`, eight levels below the repo. The
/// marker keeps a `name/` directory that is not the root from answering.
fn root_above(exe: &Path, name: &str, marker: &str) -> Option<String> {
    (exe.ancestors().skip(1))
        .map(|dir| dir.join(name))
        .find(|cand| cand.join(marker).is_file())
        .map(|cand| cand.to_string_lossy().replace('\\', "/"))
}

/// The std-library root: `$VYRN_STD`, or the `std/` holding `runtime.vyrn`
/// above the executable. `None` is an error only for a program that imports
/// `std/...`.
pub fn std_root() -> Option<String> {
    root_near_exe("VYRN_STD", "std", "runtime.vyrn")
}

/// The sentence for a `std/...` import when [`std_root`] found nothing: it names
/// where the search looked, so a failure on a machine nobody can log into says
/// which of the two places was wrong.
pub fn std_root_missing() -> String {
    let var = std::env::var("VYRN_STD").map_or("unset".to_string(), |v| format!("`{v}`"));
    let exe = std::env::current_exe().map_or(
        "an executable path the system did not give".to_string(),
        |p| format!("`{}`", p.to_string_lossy().replace('\\', "/")),
    );
    format!("std library not available: VYRN_STD is {var}, and no std/ holding runtime.vyrn lies above {exe}")
}

/// The `web/` root holding the browser runtimes (`wasi-min.js`, `vyrn-rpc.js`,
/// `vyrn-query.js`): `$VYRN_WEB`, or the `web/` holding `wasi-min.js` above
/// the executable.
pub fn web_root() -> Option<String> {
    root_near_exe("VYRN_WEB", "web", "wasi-min.js")
}

/// The project manifest, `vyrn.json`. Every field is optional; unknown keys are
/// ignored.
#[derive(Clone)]
pub struct Manifest {
    /// Directory the manifest lives in (slash-separated), as walked up to.
    pub dir: String,
    /// The parsed document. Every rule the manifest carries (`audience`, `roles`,
    /// `dependencies`, the rewrite `vyrn add` performs) reads this one parse, so
    /// no second reader can get a different answer.
    pub doc: Json,
    pub main: Option<String>,
    pub dependencies: Vec<(String, String)>,
    /// The `settings` object: a build setting's name and value ([`crate::settings`]).
    pub settings: Vec<(String, String)>,
    /// The `settings` of the `build` object, which `vyrn build` reads after `settings`.
    pub build_settings: Vec<(String, String)>,
    /// The `toolchain` object: tool name to version string, empty when
    /// absent. A tool is a dependency, resolved through the same lock, cache and
    /// `--offline`.
    pub toolchain: Vec<(String, String)>,
    /// The declared audience vocabulary; `None` without an `audience`
    /// key, which leaves every module universal.
    pub audience: Option<crate::audience::AudienceMap>,
    /// What the project builds: the `artifacts` map plus the `main`,
    /// `server` and `client` keys that are sugar for it; `None` when it declares
    /// neither. It shares the audience base and identity function, because an
    /// artifact entry and an audience entry are the same paths.
    pub artifacts: Option<crate::artifacts::ArtifactMap>,
    /// The `nativeTarget` key as written, so a diagnostic can quote it.
    pub native_target: Option<String>,
    /// The `stylesheets` key: globs, relative to `dir`, naming the app's own
    /// CSS, which the editor's class hover reads. Empty when absent.
    pub stylesheets: Vec<String>,
    /// The `inputs` key: globs, relative to `dir`, naming the generator inputs
    /// the editor sends the language server. Empty when absent.
    pub inputs: Vec<String>,
    /// The `proved` key: the modules where every check must be proved.
    pub proved: Proved,
    /// The `languages` key, in order: the last entry whose glob names a file
    /// decides which module reads it.
    pub languages: Vec<Language>,
    /// The `libraries` key: the libraries of other languages an `extern "name" fn` may call.
    /// Only the root project's counts, so no dependency calls one the project did not name.
    pub libraries: Vec<Library>,
}

/// The foreign libraries std calls, which `std/c/vyrn.json` names beside their C.
pub fn std_libraries() -> Result<Vec<Library>, String> {
    let root = std_root().ok_or_else(std_root_missing)?;
    Ok(find(&Path::new(&root).join("c"))?.map_or_else(Vec::new, |m| m.libraries))
}

/// The libraries of the manifest text `json`, for a host with no files.
pub fn libraries_of(json: &str) -> Result<Vec<Library>, String> {
    let doc = crate::schema::parse_json(json)?;
    libraries(doc.get("libraries"), "", std::env::consts::OS)
}

/// One key of a library with its strings. A relative path in it starts at `folder`, that of the
/// manifest it stands in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub name: String,
    pub values: Vec<String>,
    pub folder: String,
}

/// One entry of the `libraries` key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    pub name: String,
    /// The module that builds it, an import specifier, and the folder of the manifest that holds
    /// it, where the specifier starts.
    pub by: (String, String),
    /// What the module that builds the library reads; it says which keys there are.
    pub settings: Vec<Setting>,
    /// Whether a web page gives the functions in JavaScript.
    pub page: bool,
    /// The package `from` takes the library from, if it names one.
    pub package: Option<Package>,
}

/// A directory of a repository that describes a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// `from` as written, which `vyrn.lock` pins.
    pub spec: String,
    /// Whether its files are here. If not, the library has only its name until the driver
    /// fetches them.
    pub held: bool,
}

/// A directory of a GitHub repository at one commit: what `vyrn.lock` pins a [`Package`] to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// `https://github.com/owner/repo`.
    pub repo: String,
    pub commit: String,
    /// Empty for the whole repository.
    pub dir: String,
}

impl Folder {
    /// The page that shows it, the URL of the pin.
    pub fn url(&self) -> String {
        let slash = if self.dir.is_empty() { "" } else { "/" };
        format!("{}/tree/{}{slash}{}", self.repo, self.commit, self.dir)
    }

    /// Reads [`Folder::url`]. A lock is data, so nothing else becomes an argument of git or a
    /// path outside the directory.
    pub fn of_url(url: &str) -> Option<Folder> {
        let (owner, rest) = url.strip_prefix("https://github.com/")?.split_once('/')?;
        let (name, rest) = rest.split_once("/tree/")?;
        let (commit, dir) = rest.split_once('/').unwrap_or((rest, ""));
        let word = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && !matches!(s, "" | "." | "..")
        };
        let hex = commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
        let inside = dir.is_empty()
            || (dir.split('/')).all(|s| !matches!(s, "" | "." | "..") && !s.contains(['\\', ':']));
        (word(owner) && word(name) && hex && inside).then(|| Folder {
            repo: format!("https://github.com/{owner}/{name}"),
            commit: commit.to_string(),
            dir: dir.to_string(),
        })
    }
}

/// The directory of the package `spec` on this machine, as the lock of the project `base` pins
/// it. `None`: it is not pinned or not here.
fn package_dir(base: &str, spec: &str) -> Result<Option<String>, String> {
    let lock = Lock::in_project(base)?;
    let Some((url, sha)) = lock.entries.get(spec) else {
        return Ok(None);
    };
    let folder = Folder::of_url(url).ok_or_else(|| {
        format!("vyrn.lock pins `{spec}` to {url}, which is no directory of a repository")
    })?;
    let at = crate::toolpin::unpacked(Some(base), spec, sha)?;
    Ok(at.map(|d| dos_to_slash(&d.join(&folder.dir).to_string_lossy())))
}

impl Library {
    /// Takes the keys of the entry `v`, whose manifest is in `base`, on `host`.
    fn read(&mut self, at: &str, v: &Json, base: &str, host: &str) -> Result<(), String> {
        let (on, keys): (Vec<_>, Vec<_>) = (object(v, at, "")?.iter())
            .filter(|(k, _)| k != "from")
            .partition(|(k, _)| k == "on");
        for (k, v) in keys {
            self.set(at, k, v, base)?;
        }
        for (_, v) in on {
            let at = format!("{at}.on");
            for (of, v) in object(v, &at, " of hosts by name")? {
                if !HOSTS.contains(&of.as_str()) {
                    return Err(format!("`{at}.{of}` is no host ({})", HOSTS.join(", ")));
                }
                let at = format!("{at}.{of}");
                // Another host's keys are read too, so each host refuses the same manifests.
                let mut other = Library::default();
                let to = if of == host { &mut *self } else { &mut other };
                for (k, v) in object(v, &at, "")? {
                    to.set(&at, k, v, base)?;
                }
            }
        }
        Ok(())
    }

    /// Gives the key `k` of `at` the strings of `v`, which the manifest in `base` holds.
    fn set(&mut self, at: &str, k: &str, v: &Json, base: &str) -> Result<(), String> {
        if k == "page" {
            let Json::Bool(page) = v else {
                return Err(format!(
                    "`{at}.page` must be true or false, found {}",
                    json_kind(v)
                ));
            };
            self.page = *page;
            return Ok(());
        }
        if k == "by" {
            let Json::Str(by) = v else {
                return Err(format!(
                    "`{at}.by` must be a module, found {}",
                    json_kind(v)
                ));
            };
            self.by = (by.clone(), base.to_string());
            return Ok(());
        }
        let wrong = |found: String| {
            Err(format!(
                "`{at}.{k}` must be a string or an array of strings, found {found}"
            ))
        };
        let mut values = Vec::new();
        for item in match v {
            Json::Arr(items) => items,
            one => std::slice::from_ref(one),
        } {
            match item {
                Json::Str(s) => values.push(s.clone()),
                _ if matches!(v, Json::Arr(_)) => {
                    return wrong(format!("{} in it", json_kind(item)))
                }
                _ => return wrong(json_kind(v).to_string()),
            }
        }
        self.settings.retain(|s| s.name != k);
        self.settings.push(Setting {
            name: k.to_string(),
            values,
            folder: base.to_string(),
        });
        Ok(())
    }
}

/// One `languages` entry: the files a glob relative to the manifest's
/// directory names, and the module that reads them, an import specifier
/// resolved against that directory. `None` leaves the files to no module.
/// `icon` is the svg an editor shows on them, relative to that directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    pub files: String,
    pub module: Option<String>,
    pub icon: Option<String>,
}

/// Returns the entry that decides the file at `rel`, a slash path relative to
/// the manifest's directory: the last whose glob names it.
pub fn language_entry<'a>(languages: &'a [Language], rel: &str) -> Option<&'a Language> {
    languages.iter().rfind(|l| glob_path(&l.files, rel))
}

/// Reads the `languages` key of the manifest text `json` in directory
/// `slash_dir`, with `exists` for the files of its project. It serves a host
/// whose project is not on a filesystem.
pub fn languages_of(
    json: &str,
    slash_dir: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<Language>, String> {
    let doc = crate::schema::parse_json(json)?;
    languages(doc.get("languages"), slash_dir, exists)
}

/// Reads the `dependencies` key of the manifest text `json`, each alias with
/// its specifier. It serves the host [`languages_of`] serves.
pub fn dependencies_of(json: &str) -> Result<Vec<(String, String)>, String> {
    str_map(
        &crate::schema::parse_json(json)?,
        "dependencies",
        "names to version strings",
    )
}

/// The toolchain's own languages: entries before a project's, so a project's
/// entry over the same file wins. Their globs match anywhere.
const DEFAULT_LANGUAGES: [(&str, &str); 1] = [("**/*.syntax", "std/generator/grammar")];

/// Returns the globs of the toolchain's own languages, which match anywhere.
pub fn default_language_globs() -> impl Iterator<Item = &'static str> {
    DEFAULT_LANGUAGES.iter().map(|(g, _)| *g)
}

/// Returns what reads the file at slash path `path`: the importer a module
/// resolves against and the module's specifier, `None` for an entry that
/// leaves the file to no module. The last entry of `m` whose glob names the
/// file decides, against `m`'s `vyrn.json`, else the default whose glob does,
/// against the file. `None` where no entry names the file.
pub fn language_of(m: Option<&Manifest>, path: &str) -> Option<(String, Option<String>)> {
    let path = path.replace('\\', "/");
    let own = m.and_then(|m| {
        let rel = crate::audience::relative_to(&path, &m.dir)?;
        let last = language_entry(&m.languages, &rel)?;
        Some((format!("{}/vyrn.json", m.dir), last.module.clone()))
    });
    own.or_else(|| {
        (DEFAULT_LANGUAGES.iter())
            .find(|(g, _)| glob_path(g, &path))
            .map(|(_, module)| (path.clone(), Some(module.to_string())))
    })
}

impl Manifest {
    /// Warns, at the manifest, of each `languages` entry that reads no file
    /// of the project because entries after it take every file it matches,
    /// naming both by index and glob. An entry that matches no file earns no
    /// warning. The walk skips what [`glob_files`] skips.
    pub fn language_warnings(&self) -> Vec<crate::diagnostics::Diagnostic> {
        let dir = Path::new(&self.dir);
        let named = |i: usize| format!("languages[{i}] ({})", self.languages[i].files);
        let mut out = Vec::new();
        for (i, entry) in self.languages.iter().enumerate() {
            let mut files = Vec::new();
            glob_files(dir, &glob_segs(&entry.files), usize::MAX, &mut files);
            // The entry that reads each file: the last whose glob names it.
            let rel = |f: &PathBuf| {
                Some(
                    f.strip_prefix(dir)
                        .ok()?
                        .to_string_lossy()
                        .replace('\\', "/"),
                )
            };
            let mut takers: Vec<usize> = (files.iter().filter_map(rel))
                .filter_map(|f| self.languages.iter().rposition(|l| glob_path(&l.files, &f)))
                .collect();
            takers.sort_unstable();
            takers.dedup();
            if takers.is_empty() || takers.contains(&i) {
                continue;
            }
            let by: Vec<String> = takers.into_iter().map(named).collect();
            let message = format!(
                "{} reads no file: every file it matches is taken by {} below it",
                named(i),
                by.join(" and ")
            );
            let d = crate::diagnostics::Diagnostic::warning(1, 0, "load", message);
            out.push(d.in_file(Some(format!("{}/vyrn.json", self.dir))));
        }
        out
    }
}

impl Manifest {
    /// Sets in `opts` what a load reads of the manifest: the dependencies and
    /// the directory they resolve against, the audience, the artifacts and the
    /// `proved` modules. Every host that loads a project calls it.
    pub fn load_options(&self, opts: &mut crate::loader::LoadOptions) {
        opts.aliases = self.dependencies.iter().cloned().collect();
        opts.alias_base = Some(self.dir.clone());
        opts.audience = self.audience.clone();
        opts.artifacts = self.artifacts.clone();
        opts.proved = self.proved.clone();
        opts.libraries = self.libraries.iter().map(|l| l.name.clone()).collect();
    }
}

/// The modules a manifest's `proved` key names: slash globs relative to its
/// directory ([`glob_path`]). Every tool's load reads it through
/// `LoadOptions::proved`; without the key it names none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proved {
    /// The manifest's directory as the filesystem names it.
    base: String,
    globs: Vec<String>,
}

impl Proved {
    /// Whether the globs name no module: the manifest has no `proved` key, or
    /// an empty one.
    pub fn is_empty(&self) -> bool {
        self.globs.is_empty()
    }

    /// Whether the module `key` is one the globs name: its real path,
    /// relative to the manifest's directory, matches one. A module outside
    /// the directory (std, a remote or vendored module) is none.
    pub fn holds(&self, key: &str) -> bool {
        self.module(key).is_some()
    }

    /// The name the [`Proved::book`] records the module `key` by, if the
    /// globs name it: its real path relative to the manifest's directory,
    /// without `.vyrn`.
    pub fn module(&self, key: &str) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let path = real_path(key).unwrap_or_else(|| key.replace('\\', "/"));
        let rel = crate::audience::relative_to(&path, &self.base)?;
        let named = self.globs.iter().any(|g| glob_path(g, &rel));
        named.then(|| rel.strip_suffix(".vyrn").unwrap_or(&rel).to_string())
    }

    /// The path of the module `key` relative to the manifest's directory,
    /// without `.vyrn`, whether or not the globs name it; `None` for a module
    /// outside the directory.
    pub fn relative(&self, key: &str) -> Option<String> {
        let path = real_path(key).unwrap_or_else(|| key.replace('\\', "/"));
        let rel = crate::audience::relative_to(&path, &self.base)?;
        Some(rel.strip_suffix(".vyrn").unwrap_or(&rel).to_string())
    }

    /// The project's book of laws, its `vyrn.lock`.
    pub fn book(&self) -> crate::laws::Book {
        crate::laws::Book::project(&self.base)
    }

    /// The modules the globs name, each by [`Proved::module`]'s name, in
    /// path order. The walk skips what [`glob_files`] skips.
    pub fn modules(&self) -> Vec<(String, PathBuf)> {
        let mut files = Vec::new();
        glob_files(
            Path::new(&self.base),
            &["**", "*.vyrn"],
            usize::MAX,
            &mut files,
        );
        let named = |f: PathBuf| Some((self.module(f.to_str()?)?, f));
        files.into_iter().filter_map(named).collect()
    }
}

/// Whether the slash path `path` matches the slash glob `glob`, one segment
/// against one name ([`glob_name`]): a `**` segment matches any number of
/// directories. Each step consumes a segment of the glob or of the path.
pub fn glob_path(glob: &str, path: &str) -> bool {
    fn go(g: &[&str], p: &[&str]) -> bool {
        match g.split_first() {
            None => p.is_empty(),
            Some((&"**", rest)) => go(rest, p) || (!p.is_empty() && go(g, &p[1..])),
            Some((first, rest)) => p
                .split_first()
                .is_some_and(|(n, pr)| glob_name(first.as_bytes(), n.as_bytes()) && go(rest, pr)),
        }
    }
    go(&glob_segs(glob), &glob_segs(path))
}

/// Whether the name `s` matches the one-segment glob `p` (`*`, `?`, literals).
pub fn glob_name(p: &[u8], s: &[u8]) -> bool {
    match (p.split_first(), s.split_first()) {
        (None, None) => true,
        (Some((b'*', pr)), _) => glob_name(pr, s) || (!s.is_empty() && glob_name(p, &s[1..])),
        (Some((b'?', pr)), Some((_, sr))) => glob_name(pr, sr),
        (Some((a, pr)), Some((b, sr))) if a == b => glob_name(pr, sr),
        _ => false,
    }
}

/// Returns the nearest directory at or above `start` that holds `vyrn.json`.
/// The one walk of the project-root rule: one marker, a stat per level, up to
/// the filesystem root, no depth limit.
fn nearest_manifest_dir(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|d| d.join("vyrn.von").is_file() || d.join("vyrn.json").is_file())
        .map(Path::to_path_buf)
}

/// Finds `vyrn.json` by walking up from the directory `start`.
///
/// `Ok(None)`: the project declares nothing. `Ok(Some)`: what it declares.
/// `Err`: it declares something unreadable. An unreadable policy is not the
/// empty policy; a trailing comma must not switch the audience boundary off.
pub fn find(start: &Path) -> Result<Option<Manifest>, String> {
    let Some(dir) = nearest_manifest_dir(start) else {
        return Ok(None);
    };
    let von = dir.join("vyrn.von");
    if let Ok(text) = std::fs::read_to_string(&von) {
        let doc = document(&text, &von)?;
        return from_doc(doc, dos_to_slash(&dir.to_string_lossy())).map(Some);
    }
    let candidate = dir.join("vyrn.json");
    let text = std::fs::read_to_string(&candidate)
        .map_err(|e| format!("cannot read {}: {e}", candidate.display()))?;
    let doc = crate::schema::parse_json(&text)
        .map_err(|e| format!("{} is not valid JSON: {e}", candidate.display()))?;
    from_doc(doc, dos_to_slash(&dir.to_string_lossy())).map(Some)
}

/// The manifest `text` of the file `von`.
fn document(text: &str, von: &Path) -> Result<Json, String> {
    let path = dos_to_slash(&von.to_string_lossy());
    let read = crate::document::read(text, &path).map_err(|refused| {
        let said = |d: &crate::diagnostics::Diagnostic| {
            let file = d.file.as_deref().unwrap_or(&path);
            format!("{file}:{}:{}: {}", d.line, d.col, d.message)
        };
        refused.iter().map(said).collect::<Vec<_>>().join("\n")
    })?;
    Ok(crate::document::manifest(read))
}

/// Returns the `format` rules of the nearest `vyrn.json` at or above the absolute directory
/// `start`, and that manifest's directory. If there is none, the rules are the defaults.
/// It reads no other key.
pub fn style(start: &Path) -> Result<(crate::fmt::Style, PathBuf), String> {
    let Some(dir) = nearest_manifest_dir(start) else {
        return Ok((crate::fmt::Style::default(), start.to_path_buf()));
    };
    let von = dir.join("vyrn.von");
    if let Ok(text) = std::fs::read_to_string(&von) {
        let doc = document(&text, &von)?;
        return Ok((crate::fmt::Style::of(doc.get("format"))?, dir));
    }
    let file = dir.join("vyrn.json");
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let style =
        crate::fmt::Style::of_manifest(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((style, dir))
}

/// Returns the project root for the directory `start`: the directory of the
/// nearest `vyrn.json`, else `start`. It walks as [`find`] does, so the editor,
/// `vyrn why --contract` and the build name one root.
pub fn app_root(start: &Path) -> PathBuf {
    nearest_manifest_dir(start).unwrap_or_else(|| start.to_path_buf())
}

/// The directories of a project that hold none of its source: build output, and what
/// another tool or `vyrn vendor` fetched.
pub const NO_SOURCE: [&str; 3] = ["target", "node_modules", "vyrn_vendor"];

/// Whether a walk of a project enters no directory named `name`: a hidden one, or one of
/// [`NO_SOURCE`].
pub fn holds_no_source(name: &str) -> bool {
    name.starts_with('.') || NO_SOURCE.contains(&name)
}

/// Appends the files under `dir` whose relative path matches the glob segments
/// `segs`: `**` is any number of directories, `*` and `?` match within one name.
/// A directory that [`holds_no_source`] is not entered; symbolic links are not followed, so the walk ends
/// on any tree. It stops at `cap` files.
pub fn glob_files(dir: &Path, segs: &[&str], cap: usize, out: &mut Vec<PathBuf>) {
    let Some((first, rest)) = segs.split_first() else {
        return;
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, std::fs::FileType)> = (rd.flatten())
        .filter_map(|e| Some((e.path(), e.file_type().ok()?)))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if *first == "**" {
        glob_files(dir, rest, cap, out);
    }
    for (path, kind) in entries {
        if out.len() >= cap {
            return;
        }
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if kind.is_dir() && holds_no_source(&name) {
            continue;
        }
        if *first == "**" {
            if kind.is_dir() {
                glob_files(&path, segs, cap, out);
            }
        } else if glob_name(first.as_bytes(), name.as_bytes()) {
            if rest.is_empty() {
                if kind.is_file() && !out.contains(&path) {
                    out.push(path);
                }
            } else if kind.is_dir() {
                glob_files(&path, rest, cap, out);
            }
        }
    }
}

/// The segments of a slash glob, without empty and `.` ones.
pub fn glob_segs(glob: &str) -> Vec<&str> {
    (glob.split('/'))
        .filter(|s| !s.is_empty() && *s != ".")
        .collect()
}

/// Reads the `languages` key of a manifest in `slash_dir`: an array of
/// `{ "files": glob, "module": specifier or null }`, in order. A relative
/// module is a file of the project, which must exist; any other specifier
/// resolves as an import does.
fn languages(
    key: Option<&Json>,
    slash_dir: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<Language>, String> {
    let Some(key) = key else {
        return Ok(Vec::new());
    };
    let shape =
        "`languages` must be an array of { \"files\": glob, \"module\": specifier or null }";
    let Json::Arr(items) = key else {
        return Err(format!("{shape}, found {}", json_kind(key)));
    };
    let entry = |i: usize, v: &Json| -> Result<Language, String> {
        let at = format!("`languages[{i}]`");
        let Some(Json::Str(files)) = v.get("files") else {
            return Err(format!("{shape}; {at} has no string `files`"));
        };
        let module = match v.get("module") {
            Some(Json::Str(m)) => Some(m.clone()),
            Some(Json::Null) => None,
            _ => return Err(format!("{shape}; {at} has no string or null `module`")),
        };
        let relative = |m: &&String| m.starts_with("./") || m.starts_with("../");
        if let Some(m) = module.as_ref().filter(relative) {
            let file = format!("{}/{m}.vyrn", slash_dir.trim_end_matches('/'));
            if !exists(&file) {
                return Err(format!("{at} ({files}): no module {m}.vyrn"));
            }
        }
        let icon = match v.get("icon") {
            None => None,
            Some(Json::Str(i)) => {
                if !exists(&format!("{}/{i}", slash_dir.trim_end_matches('/'))) {
                    return Err(format!("{at} ({files}): no icon {i}"));
                }
                Some(i.clone())
            }
            _ => return Err(format!("{at} ({files}): `icon` is no string")),
        };
        let files = files.clone();
        Ok(Language {
            files,
            module,
            icon,
        })
    };
    (items.iter().enumerate())
        .map(|(i, v)| entry(i, v))
        .collect()
}

/// The hosts an `on` of the `libraries` key may name, as `std::env::consts::OS` does.
const HOSTS: [&str; 3] = ["linux", "macos", "windows"];

/// Reads the `libraries` key of a manifest whose directory is `base`: an object of
/// libraries by name, each an object of strings and string arrays. A key under
/// `on.<host>` replaces the library's own on that host. `from` names a directory
/// whose own manifest describes the library, and a key beside it replaces
/// that description's.
fn libraries(key: Option<&Json>, base: &str, host: &str) -> Result<Vec<Library>, String> {
    let Some(key) = key else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (name, v) in object(key, "libraries", " of libraries by name")? {
        let at = format!("libraries.{name}");
        let mut lib = Library {
            name: name.clone(),
            ..Library::default()
        };
        if let Some(from) = v.get("from") {
            described(&mut lib, &at, from, base, host)?;
        }
        lib.read(&at, v, base, host)?;
        if lib.by.0.is_empty() && lib.package.as_ref().is_none_or(|p| p.held) {
            return Err(format!(
                "`{at}.by` is missing: name the module that builds the library, as \
                 `std/foreign/c` builds one of C"
            ));
        }
        out.push(lib);
    }
    Ok(out)
}

/// The build settings of the key `at`: each name and its value as source writes it.
fn settings(v: Option<&Json>, at: &str) -> Result<Vec<(String, String)>, String> {
    let Some(v) = v else { return Ok(Vec::new()) };
    (object(v, at, " of build settings")?.iter())
        .map(|(name, v)| {
            let value = match v {
                Json::Str(s) => s.clone(),
                Json::Bool(b) => b.to_string(),
                Json::Num(n) => n.to_string(),
                other => {
                    return Err(format!(
                        "`{at}.{name}` must be a name, a number or a boolean, found {}",
                        json_kind(other)
                    ))
                }
            };
            Ok((name.clone(), value))
        })
        .collect()
}

/// Gives `lib` what the manifest in the directory `from` says of it. That
/// manifest has to describe the library itself, so a chain of `from` ends here.
fn described(
    lib: &mut Library,
    at: &str,
    from: &Json,
    base: &str,
    host: &str,
) -> Result<(), String> {
    let Json::Str(from) = from else {
        return Err(format!(
            "`{at}.from` must be a directory, found {}",
            json_kind(from)
        ));
    };
    let dir = if from.starts_with("github:") {
        let dir = package_dir(base, from)?;
        lib.package = Some(Package {
            spec: from.clone(),
            held: dir.is_some(),
        });
        let Some(dir) = dir else { return Ok(()) };
        dir
    } else if crate::loader::is_remote(from) {
        return Err(format!(
            "`{at}.from` must be a directory on this machine or in a repository, as \
             `github:owner/repo@v1/directory`, found `{from}`"
        ));
    } else {
        under(base, from)
    };
    let file = format!("{dir}/vyrn.json");
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("`{at}.from`: cannot read {file}: {e}"))?;
    let doc = crate::schema::parse_json(&text)
        .map_err(|e| format!("`{at}.from`: {file} is not valid JSON: {e}"))?;
    let entry = (doc.get("libraries").and_then(|l| l.get(&lib.name)))
        .ok_or_else(|| format!("`{at}.from`: {file} names no library `{}`", lib.name))?;
    if entry.get("from").is_some() {
        return Err(format!(
            "`{at}.from`: {file} takes `{}` from another directory: name that one",
            lib.name
        ));
    }
    (lib.read(at, entry, &dir, host)).map_err(|e| format!("{file}: {e}"))
}

/// The path `s` of a manifest whose directory is `base`.
fn under(base: &str, s: &str) -> String {
    // `/lib` has a root and no drive, so Windows does not call it absolute.
    match Path::new(s).has_root() {
        true => s.to_string(),
        false => format!("{}/{s}", base.trim_end_matches('/')),
    }
}

/// Reads the key `k` of a manifest, an object of strings that maps `what`.
/// A present key of another shape is refused, not read as empty; empty would
/// surface later as an unrelated "cannot resolve import".
fn str_map(doc: &Json, k: &str, what: &str) -> Result<Vec<(String, String)>, String> {
    let Some(v) = doc.get(k) else {
        return Ok(Vec::new());
    };
    (object(v, k, " of strings")?.iter())
        .map(|(name, v)| match v {
            Json::Str(s) => Ok((name.clone(), s.clone())),
            other => Err(format!(
                "`{k}.{name}` must be a string, found {} \u{2014} vyrn.json's \
                 `{k}` maps {what}",
                json_kind(other)
            )),
        })
        .collect()
}

/// The entries of `v`, the value of the key `at`.
pub(crate) fn object<'a>(v: &'a Json, at: &str, of: &str) -> Result<&'a [(String, Json)], String> {
    match v {
        Json::Obj(entries) => Ok(entries),
        _ => Err(format!(
            "`{at}` must be an object{of}, found {}",
            json_kind(v)
        )),
    }
}

/// Builds a [`Manifest`] from a parsed document rooted at `slash_dir`: the
/// one place the audience base is formed, testable without a file. `Err` is a
/// contradictory declaration (an artifact), which travels with an unparseable
/// manifest because it means the same: a rule that cannot be read.
fn from_doc(doc: Json, slash_dir: String) -> Result<Manifest, String> {
    let str_key = |k: &str| match doc.get(k) {
        Some(Json::Str(s)) => Some(s.clone()),
        _ => None,
    };
    // A present list key that is not an array of strings is refused, as a map
    // key is.
    let str_list = |k: &str| -> Result<Vec<String>, String> {
        match doc.get(k) {
            None => Ok(Vec::new()),
            Some(Json::Arr(items)) => (items.iter())
                .map(|v| match v {
                    Json::Str(s) => Ok(s.clone()),
                    other => Err(format!(
                        "`{k}` must be an array of glob strings, found {} in it",
                        json_kind(other)
                    )),
                })
                .collect(),
            Some(other) => Err(format!(
                "`{k}` must be an array of glob strings, found {}",
                json_kind(other)
            )),
        }
    };
    let dependencies = str_map(&doc, "dependencies", "names to version strings")?;
    let settings = settings(doc.get("settings"), "settings")?;
    let build_settings = match doc.get("build") {
        None => Vec::new(),
        Some(b) => {
            for (k, _) in object(b, "build", "")? {
                if k != "settings" {
                    return Err(format!("`build.{k}` is no key of `build` (settings)"));
                }
            }
            self::settings(b.get("settings"), "build.settings")?
        }
    };
    // The formatter reads its rules itself. A wrong one is refused wherever the manifest is
    // read, as every other key is.
    crate::fmt::Style::of(doc.get("format"))?;
    let stylesheets = str_list("stylesheets")?;
    let inputs = str_list("inputs")?;
    let proved = str_list("proved")?;
    // A relative module is a file of the project, which must exist; any other
    // specifier resolves as an import does.
    let languages = languages(doc.get("languages"), &slash_dir, &|f| {
        Path::new(f).is_file()
    })?;
    // An unknown tool name is refused where it is written: a typo that declared
    // nothing would leave the build on PATH, a silent fallback.
    let toolchain = str_map(&doc, "toolchain", "names to version strings")?;
    for (name, _) in &toolchain {
        if !crate::toolpin::KNOWN_TOOLS.contains(&name.as_str()) {
            return Err(crate::toolpin::unknown_tool(name));
        }
    }
    // The base is the project directory as the filesystem names it; an empty
    // walk-up result is the working directory. It is canonical before the entry
    // points join it, because `with_realpath` repairs only an existing file.
    let audience_base = real_path(if slash_dir.is_empty() {
        "."
    } else {
        &slash_dir
    })
    .unwrap_or_else(|| slash_dir.clone());
    let audience =
        crate::audience::from_manifest(&doc, &audience_base).map(|m| m.with_realpath(real_path));
    // Artifact entry points join the same base: `client` names one file for both
    // rules.
    let artifacts =
        crate::artifacts::from_manifest(&doc, &audience_base)?.map(|m| m.with_realpath(real_path));
    let libraries = libraries(doc.get("libraries"), &audience_base, std::env::consts::OS)?;
    let proved = Proved {
        base: audience_base,
        globs: proved,
    };
    Ok(Manifest {
        main: str_key("main"),
        native_target: str_key("nativeTarget"),
        stylesheets,
        inputs,
        proved,
        languages,
        libraries,
        dependencies,
        settings,
        build_settings,
        toolchain,
        audience,
        artifacts,
        dir: slash_dir,
        doc,
    })
}

/// Returns the modules role discovery reads, as `(slash path,
/// source)` pairs: the manifest's entry points and every `.vyrn` directly in
/// the app directory.
///
/// Generator imports live in an app's root modules, never in a page, so a
/// shallow scan suffices. `doc` is the manifest the caller already read: a
/// second read could answer "no entry points" about a file the first refused.
pub fn role_roots(app_dir: &Path, doc: Option<&Json>) -> Vec<(String, String)> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(doc) = doc {
        for key in ["main", "server", "client"] {
            if let Some(Json::Str(p)) = doc.get(key) {
                paths.push(app_dir.join(p));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(app_dir) {
        for e in entries.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("vyrn") {
                paths.push(p);
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .filter_map(|p| {
            let src = std::fs::read_to_string(&p).ok()?;
            Some((p.to_string_lossy().replace('\\', "/"), src))
        })
        .collect()
}

/// `vyrn.lock`: `specifier<TAB>resolved-url<TAB>sha256` per line, sorted by
/// specifier.
#[derive(Debug)]
pub struct Lock {
    pub path: PathBuf,
    pub entries: BTreeMap<String, (String, String)>,
    pub dirty: bool,
    /// `entries` as read: [`Lock::save`] applies only what changed since.
    loaded: BTreeMap<String, (String, String)>,
    /// The law rows ([`crate::laws::ROW`]) and proved-impl rows
    /// ([`crate::proved::ROW`]) as read, each with its line break, which
    /// [`Lock::save`] keeps.
    laws: String,
}

impl Lock {
    /// Reads the lock, or names the line that stops it.
    ///
    /// A damaged lock (tabs turned to spaces, a truncated write, a bad merge) is
    /// not an unpinned project: an unpinned specifier is fetched and re-pinned to
    /// whatever arrives. A missing file is `Ok`: never pinned.
    pub fn load(path: PathBuf) -> Result<Lock, String> {
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Lock::parse(path, &text)
    }

    /// Reads `text`, the lock at `path`, for a host that holds the file itself.
    pub fn parse(path: PathBuf, text: &str) -> Result<Lock, String> {
        let mut entries: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut laws = String::new();
        for (i, line) in text.lines().enumerate() {
            let no = i + 1;
            if line.trim().is_empty() {
                continue;
            }
            if line.starts_with(crate::laws::ROW) || line.starts_with(crate::proved::ROW) {
                laws.extend([line, "\n"]);
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let [spec, url, sha] = fields[..] else {
                return Err(format!(
                    "{}:{no}: expected `specifier<TAB>url<TAB>sha256`, found {} \
                     tab-separated field(s)",
                    path.display(),
                    fields.len()
                ));
            };
            // Two pins for one specifier would let an appended line change the build
            // while the reviewed line stays in place.
            if entries.contains_key(spec) {
                return Err(format!(
                    "{}:{no}: `{spec}` is pinned twice; a specifier has exactly one pin",
                    path.display()
                ));
            }
            entries.insert(spec.to_string(), (url.to_string(), sha.to_string()));
        }
        Ok(Lock {
            path,
            loaded: entries.clone(),
            entries,
            dirty: false,
            laws,
        })
    }

    /// Returns the lock beside the manifest in `project_dir`.
    pub fn in_project(project_dir: &str) -> Result<Lock, String> {
        Lock::load(Path::new(project_dir).join("vyrn.lock"))
    }

    /// The URL and the sha256 of `spec`. Only a build pins a specifier.
    pub fn pin(&self, spec: &str) -> Result<&(String, String), String> {
        self.entries.get(spec).ok_or_else(|| {
            format!(
                "`{spec}` is not pinned in vyrn.lock \u{2014} run `vyrn check` once to fetch it"
            )
        })
    }

    /// Writes this lock's changes over the file as it is now, so a pin another
    /// process saved since [`Lock::load`] survives, and replaces the file whole.
    pub fn save(&self) -> Result<(), String> {
        let dir = self.path.parent().filter(|d| !d.as_os_str().is_empty());
        let _held = lock_project_files(dir.unwrap_or(Path::new(".")))?;
        let now = Lock::load(self.path.clone())?;
        let mut merged = now.entries;
        merged.retain(|spec, _| self.entries.contains_key(spec) || !self.loaded.contains_key(spec));
        for (spec, pin) in &self.entries {
            if self.loaded.get(spec) != Some(pin) {
                merged.insert(spec.clone(), pin.clone());
            }
        }
        let mut out = String::new();
        for (spec, (url, sha)) in &merged {
            // A tab or newline in a field would split differently on read. Specifiers
            // come from unconstrained source strings, so refuse them here.
            for field in [spec, url, sha] {
                if field.contains('\t') || field.contains('\n') || field.contains('\r') {
                    return Err(format!(
                        "`{field}` contains a tab or a line break and cannot be written to \
                         {}",
                        self.path.display()
                    ));
                }
            }
            out.push_str(&format!("{spec}\t{url}\t{sha}\n"));
        }
        out.push_str(&now.laws);
        write_whole(&self.path, out.as_bytes()).map_err(|e| e.to_string())
    }
}

fn home() -> String {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string())
}

/// Takes this machine's lock on the `vyrn.lock` and `vyrn.json` of
/// `project_dir`, waiting while another process holds it. The lock goes with
/// the returned file. Hold it across one reload, merge and rename, never
/// across a build.
pub fn lock_project_files(project_dir: &Path) -> Result<std::fs::File, String> {
    let file = project_lock_file(project_dir, "files")?;
    file.lock()
        .map_err(|e| format!("cannot lock {}: {e}", project_dir.display()))?;
    Ok(file)
}

/// Takes the lock `vyrn dev` holds on `project_dir` for its life, or `None`
/// while another process holds it. Its own file, not [`lock_project_files`]'s:
/// a lock held for a server's life would stop every build's save.
pub fn try_lock_dev(project_dir: &Path) -> Result<Option<std::fs::File>, String> {
    let file = project_lock_file(project_dir, "dev")?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => {
            Err(format!("cannot lock {}: {e}", project_dir.display()))
        }
    }
}

/// Where the holder of [`try_lock_dev`] records its port. Not in the locked
/// file: on Windows another process cannot read a locked range.
pub fn dev_port_file(project_dir: &Path) -> PathBuf {
    project_lock_path(project_dir, "port")
}

/// Opens `~/.vyrn/locks/<hash of the canonical directory>.<what>`: one file
/// per project and purpose, outside the project, so a checkout gains no file.
/// An OS lock on it goes with a killed holder.
fn project_lock_file(project_dir: &Path, what: &str) -> Result<std::fs::File, String> {
    let path = project_lock_path(project_dir, what);
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            let mut open = std::fs::OpenOptions::new();
            open.create(true).truncate(false).write(true).open(&path)
        })
        .map_err(|e| format!("cannot open the project lock {}: {e}", path.display()))
}

fn project_lock_path(project_dir: &Path, what: &str) -> PathBuf {
    let key = std::fs::canonicalize(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let name = crate::hash::sha256_hex(key.to_string_lossy().as_bytes());
    Path::new(&home()).join(format!(".vyrn/locks/{name}.{what}"))
}

/// How far a filesystem's mtime can trail the clock: the coarsest common
/// timestamp (FAT's 2 s; HFS+ keeps 1 s, Linux a scheduler tick). A file whose
/// mtime lies within it of a check can change again without moving its mtime.
pub const MTIME_SLACK: std::time::Duration = std::time::Duration::from_secs(2);

/// A file's settled stamp: its length, its two times and, on unix, its inode.
/// The times are the modification and change times on unix, else the
/// modification and creation times. Only [`settled_stamp`] makes one, and an
/// authenticated generator cache entry carries one back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp(pub(crate) String);

/// The stamp of the file at `path`, once both its times lie [`MTIME_SLACK`]
/// before now; `None` for a directory, an unreadable file or a time inside the
/// slack. A write through the filesystem after the stat moves a time past the
/// one stamped, so a later equal stamp proves the bytes unchanged. A tool that
/// sets a time explicitly can forge that proof only where the second time is
/// a creation time: a change time is set from the clock.
pub fn settled_stamp(path: &Path) -> Option<Stamp> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    #[cfg(unix)]
    let (second, id) = {
        use std::os::unix::fs::MetadataExt;
        let since =
            std::time::Duration::new(m.ctime().try_into().ok()?, m.ctime_nsec().try_into().ok()?);
        (UNIX_EPOCH.checked_add(since)?, m.ino())
    };
    #[cfg(not(unix))]
    let (second, id) = (m.created().ok()?, 0);
    let now = SystemTime::now();
    let settled = |t: SystemTime| match now.duration_since(t) {
        Ok(age) if age >= MTIME_SLACK => Some(t.duration_since(UNIX_EPOCH).ok()?.as_nanos()),
        _ => None,
    };
    let (first, second) = (settled(m.modified().ok()?)?, settled(second)?);
    Some(Stamp(format!("{}:{first}:{second}:{id}", m.len())))
}

/// The user's module cache: `~/.vyrn/cache/sha256/<hex>`.
pub fn cache_dir() -> PathBuf {
    Path::new(&home()).join(".vyrn/cache/sha256")
}

/// The native route's cache: `~/.vyrn/cache/native`. Each subdirectory holds
/// the objects and the precompiled header of one toolchain and flag set.
pub fn native_cache_dir() -> PathBuf {
    Path::new(&home()).join(".vyrn/cache/native")
}

/// A project's committed, air-gapped copy of the same blobs.
pub fn vendor_dir(project_dir: &str) -> PathBuf {
    Path::new(project_dir).join("vyrn_vendor/sha256")
}

/// The generator cache directory: `~/.vyrn/cache/gen`, or
/// `VYRN_GEN_CACHE_DIR`. The CLI and the LSP share it, so a build's generation
/// is reused per keystroke.
pub fn gen_cache_dir() -> PathBuf {
    if let Ok(d) = std::env::var("VYRN_GEN_CACHE_DIR") {
        return PathBuf::from(d);
    }
    Path::new(&home()).join(".vyrn/cache/gen")
}

/// Where `vyrn run --profile` saves the counts of its last run: `~/.vyrn/cache/profile`, or
/// `VYRN_PROFILE_DIR`. One file per root.
pub fn profile_dir() -> PathBuf {
    if let Ok(d) = std::env::var("VYRN_PROFILE_DIR") {
        return PathBuf::from(d);
    }
    Path::new(&home()).join(".vyrn/cache/profile")
}

/// What was entered at the prompt of `vyrn repl`: `~/.vyrn/repl-history`.
pub fn repl_history() -> PathBuf {
    Path::new(&home()).join(".vyrn/repl-history")
}

/// This build's part of the generator cache: `<gen>/<build>/`, where
/// `<build>` is 32 hex digits of the sha256 of
/// [`crate::gen::compiler_identity`]. Every persisted entry, generator output
/// and artifact lives under it, so no other build reads one, and no cache key
/// repeats the identity.
///
/// The first call of a process stamps the directory's [`BUILD_MARK`] when the
/// mark is a day old or missing, and then removes each sibling build
/// directory whose mark, or the directory itself when it has none, is older
/// than [`BUILD_TTL`], and each record in `<gen>/exe/` as old. So the cache
/// holds the builds run in the last eight days. A reader whose directory
/// another process removes sees a miss; a put recreates the directory.
pub fn gen_build_dir() -> &'static Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let root = gen_cache_dir();
        marked_dir(&root, &crate::gen::compiler_identity())
    })
}

/// The directory of `id` under the cache `root`, stamped and its stale
/// siblings removed as [`gen_build_dir`] says. The native cache keeps one per
/// toolchain, the generator cache one per build.
pub fn marked_dir(root: &Path, id: &str) -> PathBuf {
    let dir = build_dir(root, id);
    if age(&dir.join(BUILD_MARK)).is_none_or(|a| a > DAY) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(BUILD_MARK), id);
        prune_builds(root, &dir);
    }
    dir
}

/// The directory under the generator cache `root` of the build `id` names.
fn build_dir(root: &Path, id: &str) -> PathBuf {
    root.join(&crate::hash::sha256_hex(id.as_bytes())[..32])
}

/// The file whose modification time says when a build last ran.
pub const BUILD_MARK: &str = "build";

const DAY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// How long a build directory outlives its build's last run: a worktree left
/// for a week pays one cold miss per root when it comes back.
pub const BUILD_TTL: std::time::Duration = DAY.saturating_mul(7);

/// How long ago `path` was modified; `None` when it cannot be read.
fn age(path: &Path) -> Option<std::time::Duration> {
    let t = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    Some(
        std::time::SystemTime::now()
            .duration_since(t)
            .unwrap_or_default(),
    )
}

/// Removes the stale build directories under `root` other than `own`, and the
/// stale executable records. A name that no build directory has, such as an
/// earlier layout's flat entry, stays. Every failure is ignored: a file
/// another process holds open is removed by a later prune.
fn prune_builds(root: &Path, own: &Path) {
    let stale = |p: &Path| age(p).is_some_and(|a| a > BUILD_TTL);
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let (path, name) = (e.path(), e.file_name());
        let build = name.len() == 32
            && name
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_hexdigit());
        let mark = path.join(BUILD_MARK);
        if build && path != own && stale(if mark.exists() { &mark } else { &path }) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
    for e in std::fs::read_dir(root.join("exe"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if stale(&e.path()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Reads this build's cached entry under `key`.
pub fn gen_cache_get(key: &str) -> Option<String> {
    if crate::pack::holds(key) {
        return crate::pack::get(key);
    }
    std::fs::read_to_string(gen_build_dir().join(key)).ok()
}

/// Stores this build's entry under `key`; a failure is ignored, as the cache
/// is optional.
pub fn gen_cache_put(key: &str, value: &str) {
    let dir = gen_build_dir();
    let _ = std::fs::create_dir_all(dir);
    let _ = write_whole(&dir.join(key), value.as_bytes());
    if crate::pack::holds(key) {
        crate::pack::keep(key, value);
    }
}

/// Writes `bytes` to `path` so that a concurrent reader sees the old file or
/// the new one, never a part: every running compiler shares the caches.
///
/// The bytes go to a name no other writer uses, then a rename replaces
/// `path`. On a failed rename the staged file is removed.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let stage = stage_beside(path);
    std::fs::write(&stage, bytes)?;
    std::fs::rename(&stage, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&stage);
    })
}

/// A name beside `path` that no other writer, process or thread, uses. It
/// keeps `path`'s extension last, so a linker that reads it writes the same
/// kind of file.
pub fn stage_beside(path: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{seq}.tmp", std::process::id()));
    if let Some(ext) = path.extension() {
        name.push(".");
        name.push(ext);
    }
    path.with_file_name(name)
}

/// Replaces the user's file at `path` with `bytes` if it still holds `read`,
/// the bytes the caller read from it.
///
/// The write goes to the canonical path, so a symlink keeps pointing at the
/// file, through a staged file beside it with the target's permissions, so a
/// reader sees the old bytes or the new ones.
///
/// # Errors
///
/// The file changed since the caller read it (another writer, such as an
/// editor's save, came between), or an I/O step failed. Either way nothing is
/// written. The check and the rename are two steps: a write between them is
/// lost, and no lock can stop a writer that takes none.
pub fn rewrite_whole(path: &Path, read: &[u8], bytes: &[u8]) -> Result<(), String> {
    let shown = path.display();
    let target = std::fs::canonicalize(path).map_err(|e| format!("cannot resolve {shown}: {e}"))?;
    let perms = std::fs::metadata(&target)
        .map_err(|e| format!("cannot read {shown}: {e}"))?
        .permissions();
    let stage = stage_beside(&target);
    let staged =
        std::fs::write(&stage, bytes).and_then(|()| std::fs::set_permissions(&stage, perms));
    let placed = match staged {
        Err(e) => Err(format!("cannot write {shown}: {e}")),
        Ok(()) if std::fs::read(&target).ok().as_deref() != Some(read) => Err(format!(
            "{shown} changed after it was read; nothing was written, run the command again"
        )),
        Ok(()) => {
            std::fs::rename(&stage, &target).map_err(|e| format!("cannot write {shown}: {e}"))
        }
    };
    if placed.is_err() {
        let _ = std::fs::remove_file(&stage);
    }
    placed
}

/// Reads a content-addressed blob and verifies its hash.
///
/// `None`: no copy here, look elsewhere. `Some(Err)`: a copy that is not the
/// pinned content, which is never a reason to keep looking. The check sits in
/// the bytes core because a pinned toolchain archive is a tarball.
fn read_blob_bytes(dir: &Path, sha: &str) -> Option<Result<Vec<u8>, String>> {
    let path = dir.join(sha);
    let bytes = std::fs::read(&path).ok()?;
    if crate::hash::sha256_hex(&bytes) != sha {
        return Some(Err(format!(
            "cached copy at `{}` does not match its recorded sha256 \u{2014} delete it and \
             re-fetch (or restore a good copy: any file hashing {sha} works)",
            path.display()
        )));
    }
    Some(Ok(bytes))
}

/// Decodes a verified blob as a module's UTF-8 text.
fn as_module_text(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| "cached module is not UTF-8".to_string())
}

/// Returns the pinned content of `sha` from the project's vendor directory or
/// the user cache, hash-verified. `None`: neither holds a copy; only the
/// driver may fetch.
pub fn pinned_blob(project_dir: Option<&str>, sha: &str) -> Option<Result<String, String>> {
    Some(pinned_blob_bytes(project_dir, sha)?.and_then(as_module_text))
}

/// [`pinned_blob`] without the UTF-8 requirement, for a pinned toolchain
/// archive.
pub fn pinned_blob_bytes(project_dir: Option<&str>, sha: &str) -> Option<Result<Vec<u8>, String>> {
    if let Some(dir) = project_dir {
        if let Some(r) = read_blob_bytes(&vendor_dir(dir), sha) {
            return Some(r);
        }
    }
    read_blob_bytes(&cache_dir(), sha)
}

pub fn write_blob(dir: &Path, sha: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    write_whole(&dir.join(sha), bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audience::{audience_of, Audience};

    #[test]
    fn two_compilers_do_not_share_a_cache_directory() {
        let root = Path::new("gen");
        assert_ne!(build_dir(root, "0.1.0:1:2"), build_dir(root, "0.1.0:1:3"));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vyrn-manifest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Writes `path` with a modification time `ago` in the past.
    fn aged(path: &Path, ago: std::time::Duration) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(std::time::SystemTime::now() - ago).unwrap();
    }

    const OLD: std::time::Duration = BUILD_TTL.saturating_add(DAY);
    const YOUNG: std::time::Duration = std::time::Duration::from_secs(60 * 60);

    #[test]
    fn a_prune_of_an_empty_or_missing_cache_removes_nothing() {
        let root = tmp("prune-empty");
        prune_builds(&root, &root.join("a".repeat(32)));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        prune_builds(&root.join("missing"), &root.join("missing/x"));
    }

    #[test]
    fn a_prune_keeps_its_own_build_however_old() {
        let root = tmp("prune-own");
        let own = root.join("a".repeat(32));
        aged(&own.join(BUILD_MARK), OLD);
        aged(&own.join("rows-1"), OLD);
        prune_builds(&root, &own);
        assert!(own.join("rows-1").exists());
    }

    /// Of many builds only the stale ones go; a name no build directory has
    /// stays, as does a directory whose mark is not written yet.
    #[test]
    fn a_prune_removes_the_stale_builds_and_records_only() {
        let root = tmp("prune-many");
        let build = |c: char| root.join(c.to_string().repeat(32));
        aged(&build('a').join(BUILD_MARK), YOUNG);
        aged(&build('b').join(BUILD_MARK), OLD);
        aged(&build('c').join(BUILD_MARK), YOUNG);
        aged(&build('d').join(BUILD_MARK), OLD);
        aged(&build('d').join("wasm/x"), OLD);
        std::fs::create_dir_all(build('e')).unwrap();
        aged(&root.join("wasm").join(BUILD_MARK), OLD);
        aged(&root.join("f".repeat(64)), OLD);
        aged(&root.join("exe/exe-old"), OLD);
        aged(&root.join("exe/exe-young"), YOUNG);
        prune_builds(&root, &build('a'));
        let mut left: Vec<String> = walk(&root);
        left.sort();
        let (a, c, e) = ("a".repeat(32), "c".repeat(32), "e".repeat(32));
        let mut want = vec![
            format!("{a}/{BUILD_MARK}"),
            format!("{c}/{BUILD_MARK}"),
            e,
            "exe/exe-young".to_string(),
            "f".repeat(64),
            format!("wasm/{BUILD_MARK}"),
        ];
        want.sort();
        assert_eq!(left, want);
    }

    /// The files and empty directories under `root`, relative, with `/`.
    fn walk(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(d) = todo.pop() {
            let mut empty = true;
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                empty = false;
                match e.file_type().unwrap().is_dir() {
                    true => todo.push(e.path()),
                    false => out.push(e.path()),
                }
            }
            if empty && d != root {
                out.push(d);
            }
        }
        let rel = |p: PathBuf| {
            p.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        };
        out.into_iter().map(rel).collect()
    }

    /// A reader whose build another process prunes sees the whole entry or a
    /// miss, never an error or a part.
    #[test]
    fn a_reader_of_a_pruned_build_sees_the_entry_or_a_miss() {
        let root = tmp("prune-reader");
        let other = root.join("b".repeat(32));
        let entry = other.join("rows-1");
        let body = "x".repeat(1 << 20);
        for _ in 0..20 {
            aged(&other.join(BUILD_MARK), OLD);
            write_whole(&entry, body.as_bytes()).unwrap();
            let reader = std::thread::spawn({
                let (entry, body) = (entry.clone(), body.clone());
                move || {
                    for _ in 0..50 {
                        let got = std::fs::read_to_string(&entry).ok();
                        assert!(got.is_none_or(|g| g == body), "a part of the entry");
                    }
                }
            });
            prune_builds(&root, &root.join("a".repeat(32)));
            reader.join().unwrap();
        }
        assert!(!entry.exists());
    }

    /// The project root is the nearest `vyrn.json` however deep the start is,
    /// else the start itself.
    #[test]
    fn the_project_root_is_the_nearest_manifest_at_any_depth() {
        let d = tmp("approot");
        let deep = (0..12).fold(d.clone(), |p, i| p.join(format!("d{i}")));
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(app_root(&deep), deep, "no vyrn.json: the start directory");
        std::fs::write(d.join("vyrn.json"), "{}").unwrap();
        assert_eq!(app_root(&deep), d, "twelve levels up");
        let found = find(&deep).unwrap().unwrap();
        assert_eq!(found.dir, d.to_string_lossy().replace('\\', "/"));
        let inner = d.join("d0");
        std::fs::write(inner.join("vyrn.json"), "{}").unwrap();
        assert_eq!(app_root(&deep), inner, "the nearest wins");
    }

    /// The std root is found eight levels above the executable, where Cargo's
    /// build-dir layout puts a test binary, and a `std/` without the marker is
    /// passed over.
    #[test]
    fn the_std_root_is_found_at_any_depth_by_its_marker() {
        let repo = tmp("stdwalk");
        let out = repo.join("compiler/target/debug/build/vyrn-cli/0123abcd/out");
        std::fs::create_dir_all(&out).unwrap();
        let exe = out.join("columns-0123abcd");
        let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
        assert_eq!(root_above(&exe, "std", "runtime.vyrn"), None, "no std/");
        std::fs::create_dir_all(repo.join("std")).unwrap();
        std::fs::create_dir_all(repo.join("compiler/target/std")).unwrap();
        assert_eq!(root_above(&exe, "std", "runtime.vyrn"), None, "no marker");
        std::fs::write(repo.join("std/runtime.vyrn"), "").unwrap();
        let found = root_above(&exe, "std", "runtime.vyrn");
        assert_eq!(found, Some(slash(&repo.join("std"))), "eight levels up");
    }

    /// A reader racing a writer on one cache entry reads a whole version. A
    /// write in place let a parallel `vyrn check` read an empty or cut entry,
    /// which it reports as foreign (record `0125-m11-gencache`).
    #[test]
    fn a_reader_racing_a_writer_reads_a_whole_entry() {
        const LEN: usize = 4 << 20;
        let path = tmp("write-whole").join("entry");
        let versions = [vec![b'a'; LEN], vec![b'b'; LEN]];
        write_whole(&path, &versions[0]).unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                for i in 0..100 {
                    // A rename can lose to the reader's open on Windows; the
                    // cache ignores that, and so does this writer.
                    let _ = write_whole(&path, &versions[i % 2]);
                }
                done.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            let mut reads = 0;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                if let Ok(got) = std::fs::read(&path) {
                    assert!(
                        versions.contains(&got),
                        "read {} bytes, not a whole version",
                        got.len()
                    );
                    reads += 1;
                }
            }
            assert!(reads > 0);
        });
    }

    #[test]
    fn lock_round_trips() {
        let path = tmp("lock-roundtrip").join("vyrn.lock");
        let mut lock = Lock::load(path.clone()).unwrap();
        lock.entries.insert(
            "github:a/b@v1/x.vyrn".into(),
            (
                "https://raw.githubusercontent.com/a/b/deadbeef/x.vyrn".into(),
                "abc123".into(),
            ),
        );
        lock.save().unwrap();
        let reloaded = Lock::load(path).unwrap();
        assert_eq!(lock.entries, reloaded.entries);
    }

    /// A pin's save keeps the law rows a load wrote ([`crate::laws::Book`]).
    #[test]
    fn a_save_keeps_the_law_rows() {
        let path = tmp("lock-laws").join("vyrn.lock");
        std::fs::write(&path, "law:core/m\tf\t-> value >= 0\n").unwrap();
        let mut lock = Lock::load(path.clone()).unwrap();
        lock.entries
            .insert("tool:x".into(), ("u".into(), "h".into()));
        lock.save().unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(text, "tool:x\tu\th\nlaw:core/m\tf\t-> value >= 0\n");
    }

    #[test]
    fn a_save_keeps_the_pin_another_process_saved_since_the_load() {
        let path = tmp("lock-merge").join("vyrn.lock");
        let pin = |sha: &str| ("https://x.dev/m.vyrn".to_string(), sha.to_string());
        let mut first = Lock::load(path.clone()).unwrap();
        let mut second = Lock::load(path.clone()).unwrap();
        first
            .entries
            .insert("https://x.dev/a.vyrn".into(), pin("aa"));
        first.save().unwrap();
        second
            .entries
            .insert("https://x.dev/b.vyrn".into(), pin("bb"));
        second.save().unwrap();
        let on_disk = Lock::load(path).unwrap().entries;
        assert_eq!(
            on_disk.keys().collect::<Vec<_>>(),
            ["https://x.dev/a.vyrn", "https://x.dev/b.vyrn"]
        );
    }

    #[test]
    fn a_project_lock_excludes_a_second_holder_until_it_drops() {
        let dir = tmp("project-lock");
        let held = lock_project_files(&dir).unwrap();
        let other = project_lock_file(&dir, "files").unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        assert!(other.try_lock().is_ok());
    }

    #[test]
    fn a_rewrite_refuses_a_file_that_changed_after_the_read() {
        let path = tmp("rewrite-changed").join("a.vyrn");
        std::fs::write(&path, "saved by the editor").unwrap();
        let e = rewrite_whole(&path, b"read by fmt", b"formatted").unwrap_err();
        assert!(e.contains("changed after it was read"), "{e}");
        assert_eq!(std::fs::read(&path).unwrap(), b"saved by the editor");
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1,
            "no staged file is left"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_rewrite_keeps_the_symlink_and_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("rewrite-link");
        let (real, link) = (dir.join("real.vyrn"), dir.join("link.vyrn"));
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        rewrite_whole(&link, b"old", b"new").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        assert_eq!(
            std::fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    /// A damaged lock stops the build instead of reading as unpinned.
    #[test]
    fn a_lock_file_that_does_not_parse_stops_the_build() {
        let dir = tmp("lock-damaged");
        let good = "github:a/b@v1/x.vyrn\thttps://x.dev/x.vyrn\tabc123\n";

        // Absent is `Ok`: never pinned.
        let absent = Lock::load(dir.join("absent.lock")).unwrap();
        assert!(absent.entries.is_empty());

        // A duplicate specifier.
        let path = dir.join("dupe.lock");
        std::fs::write(
            &path,
            format!("{good}github:a/b@v1/x.vyrn\thttps://evil.dev/x.vyrn\tdef456\n"),
        )
        .unwrap();
        let e = Lock::load(path).unwrap_err();
        assert!(e.contains("dupe.lock:2"), "names the line: {e}");
        assert!(e.contains("github:a/b@v1/x.vyrn"), "names the pin: {e}");

        // Tabs turned to spaces.
        let path = dir.join("spaces.lock");
        std::fs::write(&path, good.replace('\t', " ")).unwrap();
        let e = Lock::load(path).unwrap_err();
        assert!(e.contains("spaces.lock:1"), "{e}");

        // A truncated write.
        let path = dir.join("cut.lock");
        std::fs::write(&path, "github:a/b@v1/x.vyrn\thttps://x.dev\n").unwrap();
        assert!(Lock::load(path).is_err());

        // A blank line is not damage.
        let path = dir.join("blank.lock");
        std::fs::write(&path, format!("{good}\n")).unwrap();
        assert_eq!(Lock::load(path).unwrap().entries.len(), 1);
    }

    /// A field carrying the separator is never written.
    #[test]
    fn a_specifier_carrying_a_separator_is_never_written() {
        let path = tmp("lock-separator").join("vyrn.lock");
        let mut lock = Lock::load(path.clone()).unwrap();
        lock.entries.insert(
            "https://x.dev/a.vyrn\tb\tc".into(),
            ("https://x.dev/a.vyrn".into(), "abc123".into()),
        );
        assert!(lock.save().is_err(), "a tab in a specifier is not writable");
        assert!(!path.is_file(), "and nothing was written");
    }

    #[test]
    fn a_blob_whose_bytes_do_not_hash_to_its_name_is_refused() {
        let d = tmp("blob-tamper");
        let sha = crate::hash::sha256_hex(b"the reviewed module");
        std::fs::write(d.join(&sha), b"something else entirely").unwrap();
        let r = read_blob_bytes(&d, &sha).expect("a copy is there");
        let e = r.unwrap_err();
        assert!(e.contains("does not match its recorded sha256"), "{e}");
    }

    /// The core returns bytes (a toolchain archive is a tarball); text is what
    /// module readers ask for.
    #[test]
    fn a_good_blob_reads_back_as_bytes_and_as_text() {
        let d = tmp("blob-good");
        let sha = crate::hash::sha256_hex(b"fn main() {}");
        std::fs::write(d.join(&sha), b"fn main() {}").unwrap();
        let bytes = read_blob_bytes(&d, &sha).unwrap().unwrap();
        assert_eq!(bytes, b"fn main() {}");
        assert_eq!(as_module_text(bytes).unwrap(), "fn main() {}");

        // Not UTF-8 is the wrapper's verdict, not the core's.
        let sha = crate::hash::sha256_hex(&[0xff, 0xfe]);
        std::fs::write(d.join(&sha), [0xff, 0xfe]).unwrap();
        let bytes = read_blob_bytes(&d, &sha).unwrap().unwrap();
        assert_eq!(bytes, vec![0xff, 0xfe]);
        assert!(as_module_text(bytes).unwrap_err().contains("not UTF-8"));
    }

    /// The audience base is the project directory as the filesystem names it,
    /// however the directory was spelled, and is canonical before the entry points
    /// join it. The editor and the build reach a project by different spellings.
    #[test]
    fn the_audience_base_is_canonical_however_the_directory_was_spelled() {
        let d = tmp("audience-base");
        std::fs::create_dir_all(d.join("server")).unwrap();
        std::fs::write(d.join("server/store.vyrn"), "fn f() {}").unwrap();
        let doc = crate::schema::parse_json(
            r#"{"audience":{"server":["server"]},"client":"client/boot.vyrn"}"#,
        )
        .unwrap();

        let canon = real_path(&d.to_string_lossy().replace('\\', "/")).unwrap();
        let m = from_doc(doc, format!("{canon}/server/.."))
            .unwrap()
            .audience
            .unwrap();

        assert_eq!(m.base, canon, "the base is what the filesystem calls it");
        assert_eq!(
            m.entries[0].0,
            format!("{canon}/client/boot.vyrn"),
            "an entry point that is not written yet still hangs off that base"
        );
        let key = format!("{canon}/server/store.vyrn");
        assert_eq!(
            audience_of(&key, &m, &mut |p| m.real(p)).audience,
            Audience::Server
        );
    }

    /// An artifact entry hangs off the audience base, and a contradictory
    /// manifest stops the read.
    #[test]
    fn artifacts_hang_off_the_same_base_and_a_contradiction_stops_the_read() {
        let d = tmp("artifacts-base");
        std::fs::create_dir_all(d.join("server")).unwrap();
        let canon = real_path(&d.to_string_lossy().replace('\\', "/")).unwrap();
        let parse = |src: &str| crate::schema::parse_json(src).unwrap();

        let m = from_doc(
            parse(
                r#"{"client":"client/boot.vyrn",
                    "artifacts":{"api":{"entry":"server/main.vyrn","target":"native"}}}"#,
            ),
            format!("{canon}/server/.."),
        )
        .unwrap();
        let a = m.artifacts.unwrap();
        assert_eq!(a.base, canon, "the base is what the filesystem calls it");
        assert_eq!(a.list[0].entry, format!("{canon}/client/boot.vyrn"));
        assert_eq!(a.list[1].entry, format!("{canon}/server/main.vyrn"));

        // A manifest with neither declares nothing, as with `audience`.
        assert!(from_doc(parse(r#"{"name":"x"}"#), canon.clone())
            .unwrap()
            .artifacts
            .is_none());

        let e = from_doc(
            parse(r#"{"artifacts":{"app":{"entry":"x.vyrn","target":"wasm"}}}"#),
            canon.clone(),
        )
        .err()
        .expect("a target nobody can build for is not a manifest this reads");
        assert!(e.contains("unknown target `wasm`"), "{e}");

        // An unknown tool stops the read the same way.
        let m = from_doc(
            parse(r#"{"toolchain":{"wasmtime":"46.0.1","simde":"0.8.2"}}"#),
            canon.clone(),
        )
        .unwrap();
        assert_eq!(
            m.toolchain,
            vec![
                ("wasmtime".to_string(), "46.0.1".to_string()),
                ("simde".to_string(), "0.8.2".to_string())
            ]
        );
        assert!(from_doc(parse(r#"{"main":"m.vyrn"}"#), canon.clone())
            .unwrap()
            .toolchain
            .is_empty());
        let e = from_doc(
            parse(r#"{"toolchain":{"wasmtimee":"46.0.1"}}"#),
            canon.clone(),
        )
        .err()
        .expect("a tool the table cannot resolve is not a manifest this reads");
        assert!(e.contains("unknown tool `wasmtimee`"), "{e}");
        assert!(
            e.contains("wasmtime, cargo-nextest, wabt, simde, binaryen"),
            "{e}"
        );
        // The two wasi-sdk tools left the table with the C shim: nothing reads them.
        for gone in ["wasi-sysroot", "wasi-builtins"] {
            let doc = format!(r#"{{"toolchain":{{"{gone}":"25.0"}}}}"#);
            let e = from_doc(parse(&doc), canon.clone())
                .err()
                .expect("a tool nothing reads is not a manifest this reads");
            assert!(e.contains(&format!("unknown tool `{gone}`")), "{e}");
        }
    }

    #[test]
    fn a_glob_segment_matches_a_star_and_a_question_mark_within_one_name() {
        assert!(glob_name(b"app*.css", b"app.css"));
        assert!(glob_name(b"app*.css", b"app-dark.css"));
        assert!(!glob_name(b"app*.css", b"decoy.css"));
        assert!(glob_name(b"?.css", b"a.css"));
        assert!(!glob_name(b"?.css", b"ab.css"));
        assert!(glob_name(b"", b""));
        assert!(!glob_name(b"", b"a"));
    }

    #[test]
    fn a_double_star_segment_matches_any_number_of_directories() {
        assert!(glob_path("src/core/**", "src/core/scan.vyrn"));
        assert!(glob_path("src/core/**", "src/core/deep/scan.vyrn"));
        assert!(glob_path("**/scan.vyrn", "scan.vyrn"));
        assert!(glob_path("src/*.vyrn", "./src/scan.vyrn"));
        assert!(!glob_path("src/*.vyrn", "src/core/scan.vyrn"));
        assert!(!glob_path("src/core/**", "src/scan.vyrn"));
        assert!(!glob_path("", "scan.vyrn"));
    }

    /// A glob list reads in order; a present list that is not one is refused.
    #[test]
    fn a_stylesheets_list_reads_in_order_and_a_mistyped_one_stops_the_read() {
        let parse = |src: &str| crate::schema::parse_json(src).unwrap();
        let m = from_doc(
            parse(r#"{"stylesheets":["b.css","**/a.css"]}"#),
            String::new(),
        );
        assert_eq!(m.unwrap().stylesheets, ["b.css", "**/a.css"]);
        let m = from_doc(parse(r#"{"inputs":["**/*.tbl"]}"#), String::new());
        assert_eq!(m.unwrap().inputs, ["**/*.tbl"]);
        let none = from_doc(parse(r#"{"name":"x"}"#), String::new());
        assert!(none.unwrap().stylesheets.is_empty());
        for doc in [
            r#"{"stylesheets":"a.css"}"#,
            r#"{"stylesheets":["a.css",1]}"#,
        ] {
            let e = from_doc(parse(doc), String::new()).err().expect(doc);
            assert!(
                e.contains("`stylesheets` must be an array of glob strings"),
                "{e}"
            );
        }
    }

    /// A test reads a library's key as its strings, each with the folder it starts at.
    fn key(l: &Library, name: &str) -> Vec<String> {
        (l.settings.iter().filter(|s| s.name == name))
            .flat_map(|s| s.values.iter().map(|v| format!("{} {v}", s.folder)))
            .collect()
    }

    #[test]
    fn a_library_is_its_module_and_the_strings_of_its_keys() {
        let read = |l: &str| {
            let doc = crate::schema::parse_json(&format!("{{\"libraries\":{l}}}")).unwrap();
            from_doc(doc, "/p".to_string()).map(|m| m.libraries)
        };
        let all = read(r#"{"z":{"by":"./z","one":"a","many":["b","c"]}}"#).unwrap();
        assert_eq!(all[0].name, "z");
        assert_eq!(all[0].by, ("./z".to_string(), "/p".to_string()));
        assert_eq!(key(&all[0], "one"), ["/p a"]);
        assert_eq!(key(&all[0], "many"), ["/p b", "/p c"]);
        for (l, says) in [
            ("[]", "`libraries` must be an object of libraries by name"),
            (r#"{"z":1}"#, "`libraries.z` must be an object"),
            (r#"{"z":{"link":["m"]}}"#, "`libraries.z.by` is missing"),
            (r#"{"z":{"by":["m"]}}"#, "`libraries.z.by` must be a module"),
            (
                r#"{"z":{"link":1}}"#,
                "`libraries.z.link` must be a string or an array of strings",
            ),
            (
                r#"{"z":{"link":[1]}}"#,
                "`libraries.z.link` must be a string or an array of strings",
            ),
        ] {
            let e = read(l).err().expect(l);
            assert!(e.starts_with(says), "{l}: {e}");
        }
    }

    #[test]
    fn a_library_is_described_where_it_lives() {
        let d = tmp("c-from");
        let base = dos_to_slash(&d.to_string_lossy());
        std::fs::create_dir_all(d.join("lib")).unwrap();
        std::fs::write(
            d.join("lib/vyrn.json"),
            r#"{"libraries":{"z":{"by":"./b","sources":["z.c"],"link":["z"],"on":{"linux":{"link":["lz"]}}},
                "y":{"from":"../y"},"x":{"by":"b","libs":1}}}"#,
        )
        .unwrap();
        let read = |c: &str, host: &str| {
            libraries(Some(&crate::schema::parse_json(c).unwrap()), &base, host)
        };
        let on = |c: &str, host: &str| read(c, host).unwrap().remove(0);
        let plain = r#"{"z":{"from":"lib"}}"#;
        assert_eq!(
            key(&on(plain, "linux"), "sources"),
            [format!("{base}/lib z.c")]
        );
        assert_eq!(on(plain, "linux").by.1, format!("{base}/lib"));
        assert_eq!(key(&on(plain, "linux"), "link"), [format!("{base}/lib lz")]);
        assert_eq!(key(&on(plain, "macos"), "link"), [format!("{base}/lib z")]);
        let own = on(
            r#"{"z":{"search":["s"],"link":["mine"],"from":"lib"}}"#,
            "linux",
        );
        assert_eq!(key(&own, "link"), [format!("{base} mine")]);
        assert_eq!(key(&own, "search"), [format!("{base} s")]);
        assert_eq!(key(&own, "sources"), [format!("{base}/lib z.c")]);
        for (c, says) in [
            (r#"{"z":{"from":["lib"]}}"#, "must be a directory, found"),
            (
                r#"{"z":{"from":"https://a.b/lib"}}"#,
                "or in a repository, as `github:owner/repo@v1/directory`",
            ),
            (r#"{"z":{"from":"none"}}"#, "cannot read"),
            (r#"{"w":{"from":"lib"}}"#, "names no library `w`"),
            (r#"{"y":{"from":"lib"}}"#, "from another directory"),
            (
                r#"{"x":{"from":"lib"}}"#,
                "`libraries.x.libs` must be a string",
            ),
        ] {
            let e = read(c, "linux").expect_err(c);
            assert!(e.contains(says), "{c}: {e}");
        }
    }

    #[test]
    fn a_library_of_a_package_waits_for_its_files() {
        let d = tmp("package");
        let base = dos_to_slash(&d.to_string_lossy());
        let read = || {
            let json = r#"{"z":{"from":"github:a/b@v1/lib","link":["m"]}}"#;
            libraries(
                Some(&crate::schema::parse_json(json).unwrap()),
                &base,
                "linux",
            )
        };
        let package = Package {
            spec: "github:a/b@v1/lib".to_string(),
            held: false,
        };
        assert_eq!(read().unwrap()[0].package, Some(package));
        let sha = "a".repeat(64);
        for url in ["https://x.dev/z", "https://github.com/a/b/tree/main/lib"] {
            let lock = format!("github:a/b@v1/lib\t{url}\t{sha}\n");
            std::fs::write(d.join("vyrn.lock"), lock).unwrap();
            assert!(read().unwrap_err().contains("no directory of a repository"));
        }
    }

    #[test]
    fn a_lock_names_no_folder_outside_its_repository() {
        let c = "0123456789".repeat(4);
        for dir in ["", "lib", "libs/box 3d"] {
            let folder = Folder {
                repo: "https://github.com/a/b.c".to_string(),
                commit: c.clone(),
                dir: dir.to_string(),
            };
            assert_eq!(Folder::of_url(&folder.url()), Some(folder));
        }
        for url in [
            format!("https://github.com/a/b/tree/{c}/../x"),
            format!("https://github.com/a/b/tree/{c}//x"),
            format!("https://github.com/a/b/tree/{c}/x/.."),
            format!("https://github.com/a/b/tree/{c}/C:\\x"),
            format!("https://github.com/../b/tree/{c}"),
            format!("https://github.com/a/b c/tree/{c}"),
            "https://github.com/a/b/tree/--upload-pack=x".to_string(),
            format!("http://github.com/a/b/tree/{c}"),
        ] {
            assert_eq!(Folder::of_url(&url), None, "{url}");
        }
    }

    #[test]
    fn a_page_gives_a_library_that_says_so() {
        let pages =
            |json: &str| libraries_of(json).map(|ls| ls.iter().map(|l| l.page).collect::<Vec<_>>());
        let both = r#"{"libraries":{"a":{"by":"b","page":true},"b":{"by":"b"}}}"#;
        assert_eq!(pages(both), Ok(vec![true, false]));
        let refused = pages(r#"{"libraries":{"a":{"page":"yes"}}}"#);
        assert!(refused.is_err_and(|e| e.contains("`libraries.a.page` must be true or false")));
    }

    #[test]
    fn a_library_differs_by_host() {
        let read = |c: &str, host: &str| {
            libraries(Some(&crate::schema::parse_json(c).unwrap()), "/p", host)
        };
        let c = r#"{"z":{"by":"b","on":{"windows":{"link":["winz"],"include":["w"]}},
            "headers":["z.h"],"include":["c"],"link":["z","m"]}}"#;
        let on = |host: &str| read(c, host).unwrap().remove(0);
        assert_eq!(key(&on("windows"), "link"), ["/p winz"]);
        assert_eq!(key(&on("windows"), "include"), ["/p w"]);
        assert_eq!(key(&on("windows"), "headers"), ["/p z.h"]);
        assert_eq!(key(&on("linux"), "link"), ["/p z", "/p m"]);
        assert_eq!(key(&on("linux"), "include"), ["/p c"]);
        for (c, says) in [
            (
                r#"{"z":{"on":[]}}"#,
                "`libraries.z.on` must be an object of hosts",
            ),
            (
                r#"{"z":{"on":{"win":{}}}}"#,
                "`libraries.z.on.win` is no host",
            ),
            (
                r#"{"z":{"on":{"macos":{"libs":1}}}}"#,
                "`libraries.z.on.macos.libs` must be a string or an array of strings",
            ),
            (
                r#"{"z":{"on":{"macos":{"link":{}}}}}"#,
                "`libraries.z.on.macos.link` must be a string or an array of strings",
            ),
        ] {
            let e = read(c, "linux").err().expect(c);
            assert!(e.starts_with(says), "{c}: {e}");
        }
    }

    /// The last entry naming a file reads it, a project's after the defaults;
    /// a null module leaves the file to none; a missing module or icon is
    /// refused.
    #[test]
    fn the_last_languages_entry_naming_a_file_reads_it() {
        let d = tmp("languages");
        std::fs::write(d.join("calc.vyrn"), "").unwrap();
        let read = |json: &str| {
            std::fs::write(d.join("vyrn.json"), json).unwrap();
            find(&d)
        };
        let m = read(
            r#"{"languages":[{"files":"*.calc","module":"std/x"},{"files":"*.calc","module":"./calc"},
                {"files":"**/*.syntax","module":"./calc"},{"files":"off/*.syntax","module":null}]}"#,
        );
        let m = m.unwrap().unwrap();
        let file = |name: &str| format!("{}/{name}", m.dir);
        let calc = Some((file("vyrn.json"), Some("./calc".to_string())));
        assert_eq!(language_of(Some(&m), &file("a.calc")), calc);
        assert_eq!(language_of(Some(&m), &file("x/a.syntax")), calc);
        let off = Some((file("vyrn.json"), None));
        assert_eq!(language_of(Some(&m), &file("off/a.syntax")), off);
        let std = Some((
            file("x/a.syntax"),
            Some("std/generator/grammar".to_string()),
        ));
        assert_eq!(language_of(None, &file("x/a.syntax")), std);
        assert_eq!(language_of(Some(&m), &file("a.txt")), None);
        let e = read(r#"{"languages":[{"files":"*.calc","module":"./none"}]}"#)
            .err()
            .unwrap();
        assert_eq!(e, "`languages[0]` (*.calc): no module ./none.vyrn");
        let icon = |icon: &str| {
            let entry = format!(r#"{{"files":"*.calc","module":"./calc","icon":{icon}}}"#);
            read(&format!(r#"{{"languages":[{entry}]}}"#))
        };
        let e = icon(r#""calc.svg""#).err().unwrap();
        assert_eq!(e, "`languages[0]` (*.calc): no icon calc.svg");
        let e = icon("7").err().unwrap();
        assert_eq!(e, "`languages[0]` (*.calc): `icon` is no string");
        std::fs::write(d.join("calc.svg"), "").unwrap();
        let m = icon(r#""calc.svg""#).unwrap().unwrap();
        assert_eq!(m.languages[0].icon.as_deref(), Some("calc.svg"));
        let e = read(r#"{"languages":{"*.calc":"./calc"}}"#).err().unwrap();
        assert!(e.starts_with("`languages` must be an array of"), "{e}");
    }

    /// An entry every file of which a later entry takes reads nothing, and
    /// says so naming both; an entry that keeps one file, or matches none,
    /// does not.
    #[test]
    fn a_languages_entry_a_later_one_shadows_is_a_warning() {
        let d = tmp("shadow");
        std::fs::create_dir_all(d.join("config/data")).unwrap();
        std::fs::write(d.join("config/data/a.json"), "").unwrap();
        let entries = r#"[{"files":"none/*.json","module":"std/x"},{"files":"config/data/*.json","module":"std/x"},{"files":"config/**/*.json","module":"std/y"}]"#;
        std::fs::write(d.join("vyrn.json"), format!(r#"{{"languages":{entries}}}"#)).unwrap();
        let m = find(&d).unwrap().unwrap();
        let said: Vec<String> = m
            .language_warnings()
            .into_iter()
            .map(|w| w.message)
            .collect();
        assert_eq!(
            said,
            [
                "languages[1] (config/data/*.json) reads no file: every file it matches is \
              taken by languages[2] (config/**/*.json) below it"
            ]
        );
        std::fs::write(d.join("config/b.json"), "").unwrap();
        std::fs::write(d.join("config/data/c.txt"), "").unwrap();
        let entries = r#"[{"files":"config/**/*","module":"std/x"},{"files":"config/**/*.json","module":"std/y"}]"#;
        std::fs::write(d.join("vyrn.json"), format!(r#"{{"languages":{entries}}}"#)).unwrap();
        assert!(find(&d).unwrap().unwrap().language_warnings().is_empty());
    }

    /// A present but mistyped map is refused, not read as no dependencies.
    #[test]
    fn a_mistyped_dependencies_or_toolchain_value_stops_the_read() {
        let parse = |src: &str| crate::schema::parse_json(src).unwrap();
        let e = from_doc(
            parse(r#"{"dependencies":{"pad":{"ref":"v1"}}}"#),
            String::new(),
        )
        .err()
        .expect("an object-of-objects dependencies is not silently nothing");
        assert!(
            e.contains("`dependencies.pad`") && e.contains("must be a string"),
            "{e}"
        );
        let e = from_doc(parse(r#"{"dependencies":["pad"]}"#), String::new())
            .err()
            .expect("an array of names declares nothing readable");
        assert!(
            e.contains("`dependencies` must be an object of strings, found an array"),
            "{e}"
        );
        let e = from_doc(parse(r#"{"toolchain":{"wasmtime":46}}"#), String::new())
            .err()
            .expect("a number is not a version string");
        assert!(
            e.contains("`toolchain.wasmtime`") && e.contains("found a number"),
            "{e}"
        );
    }

    /// A `\\?\UNC\` path spells back to `//server/share`, or audience and artifact
    /// rules would miss share-hosted projects.
    #[test]
    fn a_verbatim_unc_path_spells_back_to_its_share_form() {
        assert_eq!(
            dos_to_slash(r"\\?\UNC\server\share\proj"),
            "//server/share/proj"
        );
        assert_eq!(dos_to_slash(r"\\?\C:\repo\proj"), "C:/repo/proj");
        assert_eq!(dos_to_slash("/already/slashy"), "/already/slashy");
    }
}
