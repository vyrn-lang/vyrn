//! Module loader and linker. Lexes and parses each file, resolves
//! imports recursively, and links everything into one [`Program`], so the passes
//! after it never see modules. All I/O goes through [`ModuleResolver`]. The
//! loader refuses import cycles, an imported name that is missing or not
//! exported, a top-level name defined twice, a foreign name used without an
//! import (importing a protocol brings its methods), two impls of one
//! `(protocol, type)`, and an impl of `MustUse`, `Owned` or `Copy` outside its type's module.

use crate::ast::NodeMap;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use crate::ast::*;
use crate::diagnostics::Diagnostic;
use crate::gen::{Author, Island, Pos, Report, Shown, SpanRow, Written};
use crate::rules::{refuse, rule, DeclName, Rule};
use crate::{lexer, parser};

/// Provides module source text for a resolved specifier: a normalized,
/// slash-separated path (see [`resolve_spec`]).
pub trait ModuleResolver {
    fn read(&self, resolved: &str) -> Result<String, String>;
    /// The bytes of the file `resolved`, which need not be UTF-8: a
    /// generation-time `readFileBytes` and the generator cache's check read
    /// them. The default is [`ModuleResolver::read`]'s text.
    fn read_bytes(&self, resolved: &str) -> Result<Vec<u8>, String> {
        self.read(resolved).map(String::into_bytes)
    }
    /// Lists the entry names directly under the directory `resolved`, without
    /// `.` and `..`; a directory's name ends in `/`. Only generation-time
    /// `listDir` calls it, and the generator cache validates
    /// a listing with it. The default is unsupported.
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        Err(crate::trap::io_at("listerr", resolved))
    }
    /// The settled stamp of the file `read` serves for `resolved`, which the
    /// generator cache trusts in place of reading it. `None`, the default, for a
    /// resolver that serves anything but the disk's bytes at the stat.
    fn stamp(&self, _resolved: &str) -> Option<crate::manifest::Stamp> {
        None
    }
    /// The path of the file or folder `resolved` with every link followed
    /// ([`crate::manifest::real_path`]), which a generator's read is held to. `None`, the
    /// default, where no disk is behind it or nothing is there.
    fn real(&self, _resolved: &str) -> Option<String> {
        None
    }
    /// This resolver, where several threads may read by it at once. `None`, the
    /// default, for one that is not known to allow it.
    fn shared(&self) -> Option<&(dyn ModuleResolver + Sync)> {
        None
    }
    /// Returns a cached generator output by its content-address key.
    /// The default is a permanent miss.
    fn gen_cache_get(&self, _key: &str) -> Option<String> {
        None
    }
    /// Stores a generator output under its content-address key. The default is a
    /// no-op. A failure is swallowed: the cache is never a correctness dependency.
    fn gen_cache_put(&self, _key: &str, _value: &str) {}
}

thread_local! {
    /// Generator bodies run (cache misses) on this thread. Thread-local, so each
    /// parallel test sees its own count.
    static GEN_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn bump_gen_runs() {
    GEN_RUNS.with(|c| c.set(c.get() + 1));
}

/// The number of generator runs so far on this thread (cache misses).
pub fn gen_run_count() -> u64 {
    GEN_RUNS.with(|c| c.get())
}

thread_local! {
    /// Test overrides of the generator budgets; `None` means the default.
    static GEN_FUEL_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    static GEN_MAX_OUTPUT_OVERRIDE: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// Lowers the two generator budgets on this thread, so a test reaches one fast.
/// `None` restores the default.
///
/// Public for `tests/loader_run.rs`: running a `gen fn` needs the driver's engine.
pub fn set_gen_budgets_for_test(fuel: Option<u64>, max_output: Option<usize>) {
    GEN_FUEL_OVERRIDE.with(|c| c.set(fuel));
    GEN_MAX_OUTPUT_OVERRIDE.with(|c| c.set(max_output));
}

/// `resolver` with the root's text served at the root's key. A host holds the
/// root as text (an editor buffer, the playground's page), and a generator's
/// load may read the root again.
pub struct WithRoot<'a> {
    key: String,
    source: &'a str,
    resolver: &'a dyn ModuleResolver,
}

impl<'a> WithRoot<'a> {
    /// `resolver` with `source` served at the key the load gives `root_path`.
    pub fn new(root_path: &str, source: &'a str, resolver: &'a dyn ModuleResolver) -> Self {
        let key = normalize(root_path);
        WithRoot {
            key,
            source,
            resolver,
        }
    }
}

impl ModuleResolver for WithRoot<'_> {
    fn read(&self, resolved: &str) -> Result<String, String> {
        match resolved == self.key {
            true => Ok(self.source.to_string()),
            false => self.resolver.read(resolved),
        }
    }
    fn read_bytes(&self, resolved: &str) -> Result<Vec<u8>, String> {
        match resolved == self.key {
            true => Ok(self.source.as_bytes().to_vec()),
            false => self.resolver.read_bytes(resolved),
        }
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        self.resolver.list_kinds(resolved)
    }
    fn real(&self, resolved: &str) -> Option<String> {
        self.resolver.real(resolved)
    }
    fn stamp(&self, resolved: &str) -> Option<crate::manifest::Stamp> {
        (resolved != self.key).then(|| self.resolver.stamp(resolved))?
    }
    fn gen_cache_get(&self, key: &str) -> Option<String> {
        self.resolver.gen_cache_get(key)
    }
    fn gen_cache_put(&self, key: &str, value: &str) {
        self.resolver.gen_cache_put(key, value)
    }
}

/// A resolver over an in-memory map, for tests.
pub struct MapResolver(pub HashMap<String, String>);

impl ModuleResolver for MapResolver {
    fn read(&self, resolved: &str) -> Result<String, String> {
        self.0
            .get(resolved)
            .cloned()
            .ok_or_else(|| format!("module not found: {resolved}"))
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        // A segment with more path after it is a directory; an exact key is a
        // file. If both hold (keys `a/b` and `a/b/c`), the directory wins,
        // because a walker acts on it.
        let prefix = format!("{}/", resolved.trim_end_matches('/'));
        let mut dirs: std::collections::BTreeSet<String> = Default::default();
        let mut files: std::collections::BTreeSet<String> = Default::default();
        let mut any_under = false;
        for key in self.0.keys() {
            if let Some(rest) = key.strip_prefix(&prefix) {
                any_under = true;
                match rest.split_once('/') {
                    Some((seg, _)) if !seg.is_empty() => {
                        dirs.insert(seg.to_string());
                    }
                    None if !rest.is_empty() => {
                        files.insert(rest.to_string());
                    }
                    _ => {}
                }
            }
        }
        if !any_under {
            return Err(crate::trap::io_at("listerr", resolved));
        }
        let mut out: Vec<String> = Vec::new();
        for d in &dirs {
            out.push(format!("{d}/"));
        }
        for f in files {
            if !dirs.contains(&f) {
                out.push(f);
            }
        }
        Ok(out)
    }
}

/// A resolver over the filesystem.
///
/// The driver and every suite share this one copy, so no suite loads a corpus
/// the driver would refuse. The listings sort, so a generator that walks a
/// directory produces the same module on two machines. An entry
/// whose type cannot be read counts as a file; the walk then reports the real
/// error at that entry.
pub struct DiskResolver;

impl ModuleResolver for DiskResolver {
    fn read(&self, resolved: &str) -> Result<String, String> {
        std::fs::read_to_string(resolved).map_err(|e| e.to_string())
    }
    fn read_bytes(&self, resolved: &str) -> Result<Vec<u8>, String> {
        std::fs::read(resolved).map_err(|e| e.to_string())
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        let mut names = read_dir_names(resolved)?;
        names.sort();
        Ok(names)
    }
    fn real(&self, resolved: &str) -> Option<String> {
        // The working directory's own key is empty.
        crate::manifest::real_path(if resolved.is_empty() { "." } else { resolved })
    }
    fn stamp(&self, resolved: &str) -> Option<crate::manifest::Stamp> {
        crate::manifest::settled_stamp(std::path::Path::new(resolved))
    }
    fn shared(&self) -> Option<&(dyn ModuleResolver + Sync)> {
        Some(self)
    }
    fn gen_cache_get(&self, key: &str) -> Option<String> {
        crate::manifest::gen_cache_get(key)
    }
    fn gen_cache_put(&self, key: &str, value: &str) {
        crate::manifest::gen_cache_put(key, value)
    }
}

/// The entry names directly under `dir`, unsorted; a directory's name carries a
/// trailing `/`. The error is the project's own `listerr` wording, never the
/// operating system's.
fn read_dir_names(dir: &str) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(dir).map_err(|_| crate::trap::io_at("listerr", dir))?;
    Ok(entries
        .filter_map(|e| e.ok())
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                format!("{name}/")
            } else {
                name
            }
        })
        .collect())
}

/// Forwards every call to an inner resolver and records each successful `read`
/// as `(resolved key, content)`. `moduleInterface` links a module's
/// type closure, and every module that link reads joins the generator's cache
/// inputs.
pub struct RecordingResolver<'a> {
    inner: &'a dyn ModuleResolver,
    reads: std::cell::RefCell<Vec<(String, String)>>,
}

impl<'a> RecordingResolver<'a> {
    pub fn new(inner: &'a dyn ModuleResolver) -> Self {
        Self {
            inner,
            reads: std::cell::RefCell::new(Vec::new()),
        }
    }
    /// The recorded reads, in first-read order, deduplicated by path.
    pub fn into_reads(self) -> Vec<(String, String)> {
        let mut seen = HashSet::new();
        self.reads
            .into_inner()
            .into_iter()
            .filter(|(p, _)| seen.insert(p.clone()))
            .collect()
    }
}

impl ModuleResolver for RecordingResolver<'_> {
    fn read(&self, resolved: &str) -> Result<String, String> {
        let r = self.inner.read(resolved);
        if let Ok(s) = &r {
            self.reads
                .borrow_mut()
                .push((resolved.to_string(), s.clone()));
        }
        r
    }
    fn read_bytes(&self, resolved: &str) -> Result<Vec<u8>, String> {
        self.inner.read_bytes(resolved)
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        self.inner.list_kinds(resolved)
    }
    fn real(&self, resolved: &str) -> Option<String> {
        self.inner.real(resolved)
    }
    fn gen_cache_get(&self, key: &str) -> Option<String> {
        self.inner.gen_cache_get(key)
    }
    fn gen_cache_put(&self, key: &str, value: &str) {
        self.inner.gen_cache_put(key, value)
    }
}

/// Normalizes a slash-separated path lexically: resolves `.` and `..` and
/// collapses duplicate separators.
///
/// A load asks for many paths, so the answer is the one allocation.
pub fn normalize(path: &str) -> String {
    let sep = |c: char| c == '/' || c == '\\';
    // A verbatim path (`\\?\D:\..`, which `canonicalize` gives on Windows)
    // names the same file as the path after its prefix.
    let path = match path.as_bytes() {
        [b'/' | b'\\', b'/' | b'\\', b'?', b'/' | b'\\', ..] => &path[4..],
        _ => path,
    };
    let mut out = String::with_capacity(path.len() + 1);
    // An absolute path stays one ("N:/..", "/..").
    if path.starts_with(sep) {
        out.push('/');
    }
    let root = out.len();
    for seg in path.split(sep) {
        let last = out[root..].rfind('/').map_or(root, |i| root + i + 1);
        match seg {
            "" | "." => {}
            ".." if out.len() > root && &out[last..] != ".." => {
                out.truncate(last.saturating_sub(1).max(root));
            }
            seg => {
                if out.len() > root {
                    out.push('/');
                }
                out.push_str(seg);
            }
        }
    }
    out
}

/// Returns the import specifier for the module at resolved key `key`, written
/// from a file in `importer_dir`. A `std/` module keeps its `std/`
/// specifier and a remote module its key; a local module becomes a relative path
/// without `.vyrn`. It inverts [`resolve_spec`] for these cases.
pub fn import_specifier(importer_dir: &str, key: &str, std_root: Option<&str>) -> String {
    let strip = |s: &str| s.strip_suffix(".vyrn").unwrap_or(s).to_string();
    if is_remote(key) {
        return strip(key);
    }
    if let Some(root) = std_root {
        let root = normalize(root);
        if let Some(rest) = normalize(key).strip_prefix(&format!("{root}/")) {
            return format!("std/{}", strip(rest));
        }
    }
    let keyn = normalize(key);
    let from: Vec<String> = if importer_dir.is_empty() {
        Vec::new()
    } else {
        normalize(importer_dir)
            .split('/')
            .map(str::to_string)
            .collect()
    };
    let to: Vec<String> = keyn.split('/').map(str::to_string).collect();
    let mut i = 0;
    while i < from.len() && i < to.len() && from[i] == to[i] {
        i += 1;
    }
    let mut segs: Vec<String> = Vec::new();
    for _ in i..from.len() {
        segs.push("..".to_string());
    }
    for s in &to[i..] {
        segs.push(s.clone());
    }
    let joined = strip(&segs.join("/"));
    if segs.first().map(|s| s == "..").unwrap_or(false) {
        joined
    } else {
        format!("./{joined}")
    }
}

/// The file name a `panic` in this module reports.
///
/// Not the module key: a key can be absolute, and a shipped wasm module would
/// carry the build machine's directory layout. The root module gets its base
/// name; every other module gets the specifier an import would spell, plus
/// `.vyrn`. Two machines building one program bake the same bytes.
fn site_file(key: &str, root_key: &str, std_root: Option<&str>) -> String {
    if key == root_key {
        return key.rsplit('/').next().unwrap_or(key).to_string();
    }
    // A generated module's key is a banner ending in its importer's path.
    // Name the generator and the file it was generated for.
    if let Some(importer) = generated_importer(key) {
        // Spell the control-character separators as ` at ` and drop the
        // trailing one the suffix strip leaves.
        let head = key
            .strip_suffix(importer)
            .unwrap_or(key)
            .trim_end()
            .trim_end_matches(GEN_SEP);
        return format!(
            "{} {}",
            shown_key(head, None),
            site_file(importer, root_key, std_root)
        );
    }
    let spec = import_specifier(dir_of(root_key), key, std_root);
    format!("{}.vyrn", spec.strip_prefix("./").unwrap_or(&spec))
}

/// Stamps every body [`crate::project::walk_program`] visits with what only the
/// loader knows (see [`site_stamp`]).
fn stamp_sites(program: &mut Program, file: &str, key: &str) {
    let panics = panic_locals(program);
    crate::project::walk_program(program, &mut site_stamp(file, key, &panics));
}

/// The local names of the module's imports of `std/assert`'s `panic`.
fn panic_locals(program: &Program) -> HashSet<String> {
    let home = |i: &&ImportDecl| match &i.source {
        ImportSource::Path(p) => p.strip_suffix(".vyrn").unwrap_or(p) == "std/assert",
        ImportSource::Generator { .. } => false,
    };
    (program.imports.iter().filter(home).flat_map(|i| &i.names))
        .filter(|n| n.original == "panic")
        .map(|n| n.local().to_string())
        .collect()
}

/// The rewrite [`stamp_sites`] makes at each expression, in one walk:
/// - `panic(msg)`, where the module imports `panic` (`locals` are its local
///   names), becomes [`PANIC_AT`]`(msg, "file")`, and so does a desugar's
///   `@panicAt(msg)`. The lowering appends the call's line, which a body's
///   recheck key counts from the body's first. None in the runtime module:
///   its `panic` is a fixed `trap.rs` wording (`malloc`'s `out of memory`),
///   printed without a site. None in std where the message spells
///   [`crate::ast::CALLER_LINE`]: it names the caller's line. An unimported
///   `panic` stays, an unknown name to the checker.
/// - a quote ([`crate::ast::QUOTE`]) gains the module key, its parts' author.
fn site_stamp<'a>(
    file: &'a str,
    key: &'a str,
    locals: &'a HashSet<String>,
) -> impl FnMut(&mut Expr) + 'a {
    let unsited = file.strip_suffix(".vyrn") == Some(RUNTIME_SPEC);
    let std = file.starts_with("std/");
    let names_caller = move |message: &Expr| {
        let mut names = Vec::new();
        if std {
            crate::ast::expr_spelled(message, &mut names);
        }
        names.contains(&crate::ast::CALLER_LINE)
    };
    move |e: &mut Expr| {
        if let Expr::Call {
            form: _,
            given,
            mark: _,
            name,
            args,
            line: _,
            type_args: _,
            id: _,
        } = e
        {
            let panic = locals.contains(name.as_str()) || name == PANIC_AT;
            // Its one parameter needs no name.
            if panic && given.names().iter().any(|n| n.name == "msg") {
                *given = Given::InOrder;
            }
            let panic = panic && given.names().is_empty();
            if panic && args.len() == 1 && !unsited && !names_caller(&args[0]) {
                *name = PANIC_AT.to_string();
                args.push(Expr::str(file));
            } else if name == crate::ast::QUOTE
                && crate::ast::Quote::of(args).is_some_and(|q| q.key().is_none())
            {
                args.insert(1, Expr::str(key));
            }
        }
    }
}

/// The directory part of a resolved module path ("" when it has none).
fn dir_of(resolved: &str) -> &str {
    match resolved.rfind('/') {
        Some(i) => &resolved[..i],
        None => "",
    }
}

/// The separator in a generated module's banner key. A control character cannot
/// occur in a path, so the banner splits whatever the importer's directory is.
pub(crate) const GEN_SEP: &str = "\u{1f}";

/// `key` as a reader sees it: every [`GEN_SEP`] spelled ` at `, so no diagnostic prints the
/// control character (#589), and each file under `std_root` spelled `std/<name>.vyrn` as a
/// panic site spells it, so a refusal in std reads the same on every machine.
pub fn shown_key(key: &str, std_root: Option<&str>) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    push_shown_key(&mut out, key, std_root);
    out
}

/// Appends [`shown_key`] of `key` to `out`.
fn push_shown_key(out: &mut String, key: &str, std_root: Option<&str>) {
    let root = std_root.map(normal);
    for (i, part) in key.split(GEN_SEP).enumerate() {
        if i > 0 {
            out.push_str(" at ");
        }
        match root.as_deref().and_then(|r| under(part, r)) {
            Some(rest) => {
                out.push_str("std/");
                out.push_str(rest);
            }
            None => out.push_str(part),
        }
    }
}

/// Whether `key` is a file under `std_root`, which [`shown_key`] does not say: a project may have
/// a folder `std` of its own.
pub fn under_std(key: &str, std_root: Option<&str>) -> bool {
    std_root.is_some_and(|root| under(&normal(key), &normal(root)).is_some())
}

/// `path` below the folder `dir`, which ends in no slash.
fn under<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)?.strip_prefix('/')
}

/// [`normalize`], borrowing a path that is in that form already.
fn normal(path: &str) -> Cow<'_, str> {
    let rest = path.strip_prefix('/').unwrap_or(path);
    let kept = |seg: &str| !matches!(seg, "" | "." | "..") && !seg.contains('\\');
    match rest.split('/').all(kept) {
        true => Cow::Borrowed(path),
        false => Cow::Owned(normalize(path)),
    }
}

/// Returns the importer file a generated module's banner key names
/// (`generated by <fn>(<args>)` + [`GEN_SEP`] + `<importer>`), or
/// `None` for any other key. A generated module's relative imports, visibility
/// and audience resolve against this file.
///
/// A nested banner's importer is itself a banner; [`written_chain`] unwraps
/// it to a real file.
pub fn generated_importer(key: &str) -> Option<&str> {
    written_chain(key).map(|(file, _)| file)
}

/// The generator call a generated module's banner key opens with, `<fn>(<args>)`; `None` for
/// any other key.
pub fn generator_call(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("generated by ")?;
    rest.split(GEN_SEP).next()
}

/// The module the declarations of the module `key` belong to: the file an annotation stands in
/// for what it wrote ([`Module::joins`]), or `key` itself.
pub fn declares_for(key: &str) -> &str {
    let annotation = generator_call(key).is_some_and(|c| c.starts_with('@'));
    (generated_importer(key).filter(|_| annotation)).unwrap_or(key)
}

/// Whether the banner keys `a` and `b` name one generation: the same call from files in
/// the same directory, so a load gives them one module ([`run_generator`]'s identity). A load
/// keys that module by its first importer, so another load can spell it as the other key.
pub fn same_generation(a: &str, b: &str) -> bool {
    let at = |k| Some((generator_call(k)?, dir_of(generated_importer(k)?)));
    at(a).is_some_and(|x| at(b) == Some(x))
}

/// The real file at the end of a banner key's chain, and how many generator
/// outputs the chain holds: 1 for a module a hand-written file imports.
///
/// A banner without the separator splits on the last `" at "`, because
/// cached generations outlive the compiler that wrote them.
fn written_chain(key: &str) -> Option<(&str, u32)> {
    let mut rest = key.strip_prefix("generated by ")?;
    let mut outputs = 1;
    loop {
        let next = if let Some(i) = rest.find(GEN_SEP) {
            &rest[i + GEN_SEP.len()..]
        } else if let Some(i) = rest.rfind(" at ") {
            &rest[i + 4..]
        } else {
            return None;
        };
        match next.strip_prefix("generated by ") {
            Some(inner) => {
                rest = inner;
                outputs += 1;
            }
            None => return Some((next, outputs)),
        }
    }
}

/// Whether a specifier/key is remote (`github:`, `gist:`, `https:`).
pub fn is_remote(spec: &str) -> bool {
    spec.starts_with("github:") || spec.starts_with("gist:") || spec.starts_with("https://")
}

/// The immutable base of a remote key (`github:o/r@ref`, `gist:u/id[@rev]`,
/// or `https://host`). Relative imports inside a remote module stay under it,
/// so a remote file never reads your disk or climbs out of its pinned tree.
fn remote_base(key: &str) -> Option<String> {
    if let Some(rest) = key.strip_prefix("github:") {
        let at = rest.find('@')?;
        let slash = rest[at + 1..].find('/')?;
        return Some(format!("github:{}", &rest[..at + 1 + slash]));
    }
    if let Some(rest) = key.strip_prefix("gist:") {
        // gist:user/id[@rev]/file: the base is user/id[@rev].
        let mut segs = rest.splitn(3, '/');
        let user = segs.next()?;
        let id = segs.next()?;
        return Some(format!("gist:{user}/{id}"));
    }
    if let Some(rest) = key.strip_prefix("https://") {
        let host = rest.split('/').next()?;
        return Some(format!("https://{host}"));
    }
    None
}

/// Normalize the path part of a remote key (the scheme/anchor is left alone).
pub(crate) fn normalize_key(key: &str) -> String {
    let Some(base) = remote_base(key) else {
        return normalize(key);
    };
    let rest = &key[base.len()..];
    let rest = rest.trim_start_matches('/');
    format!("{base}/{}", normalize(rest))
}

/// The key of `path` written in a module of the directory `dir`, local or remote.
pub(crate) fn joined(dir: &str, path: &str) -> String {
    match dir {
        "" => normalize(path),
        _ => normalize_key(&format!("{dir}/{path}")),
    }
}

/// The base of the remote key `key`, normalized, or `None` where its path climbs out of it.
fn held_base(key: &str) -> Option<String> {
    let base = remote_base(key)?;
    let path = key[base.len()..].strip_prefix('/')?;
    crate::gen::under("", path).then_some(base)
}

/// Resolves an import specifier written inside `importer` to a module key.
///
/// The editor reuses it for go-to-definition on an import path. The
/// key is a local slash path for a relative or `std/` specifier (with `.vyrn`
/// appended when it has no extension), or a remote key. It reads no file.
pub fn resolve_spec(spec: &str, importer: &str, opts: &LoadOptions) -> Result<String, String> {
    // A generated module resolves its imports against the file that triggered
    // it, named in its banner key.
    let importer = generated_importer(importer).unwrap_or(importer);
    let with_ext = |p: String| {
        if p.ends_with(".vyrn") || p.ends_with(".json") {
            p
        } else {
            format!("{p}.vyrn")
        }
    };
    if let Some(rest) = spec.strip_prefix("std/") {
        let root = opts
            .std_root
            .as_deref()
            .ok_or_else(crate::manifest::std_root_missing)?;
        let twin = opts.runs.twin().unwrap_or("");
        let twin = match TWINS.contains(&(rest, twin)) {
            true => twin,
            false => "",
        };
        return Ok(normalize(&with_ext(format!("{root}/{rest}{twin}"))));
    }
    if spec.starts_with("http://") {
        return Err(format!(
            "insecure `http:` import `{spec}` \u{2014} use https"
        ));
    }
    // A remote specifier is its own key; the CLI's resolver fetches it through
    // the lockfile, the cache or the network.
    if is_remote(spec) {
        let key = normalize_key(&with_ext(spec.to_string()));
        held_base(&key).ok_or_else(|| format!("malformed remote specifier `{spec}`"))?;
        return Ok(key);
    }
    if spec.starts_with("./") || spec.starts_with("../") {
        // Inside a remote module, a relative import stays under the pinned base:
        // never onto the local disk, never above the anchor.
        if let Some(base) = remote_base(importer) {
            let dir = dir_of(importer);
            let key = normalize_key(&with_ext(format!("{dir}/{spec}")));
            if held_base(&key).is_none() {
                return Err(format!(
                    "`{spec}` escapes its remote module's base `{base}`"
                ));
            }
            return Ok(key);
        }
        let base = dir_of(importer);
        let joined = if base.is_empty() {
            spec.to_string()
        } else {
            format!("{base}/{spec}")
        };
        return Ok(normalize(&with_ext(joined)));
    }
    // A bare specifier resolves through the manifest's dependency map; the target
    // is itself a specifier, rooted at the manifest's directory. A remote module
    // has no manifest, so its bare specifiers are errors.
    if remote_base(importer).is_none() {
        if let Some(target) = opts.aliases.get(spec) {
            if target.starts_with("./") || target.starts_with("../") {
                let joined = match opts.alias_base.as_deref() {
                    Some(base) if !base.is_empty() => format!("{base}/{target}"),
                    _ => target.clone(),
                };
                return Ok(normalize(&with_ext(joined)));
            }
            if target.starts_with("std/") || is_remote(target) {
                return resolve_spec(target, importer, opts);
            }
            return Err(format!(
                "manifest maps `{spec}` to `{target}`, which is not a supported specifier"
            ));
        }
    }
    Err(format!(
        "cannot resolve import `{spec}`: use a relative path (`./name`), `std/name`, \
         a remote specifier (github:/gist:/https:), or declare it in vyrn.json's \
         `dependencies`"
    ))
}

/// Each std module with a twin, and the twin's suffix: `std/<stem><suffix>.vyrn` stands for
/// `std/<stem>` in a load whose program runs where [`Runs::twin`] names the suffix. The two
/// export the same names. `build.rs` lists them from the std tree.
pub const TWINS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/twins.rs"));

/// Where a program runs.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Runs {
    /// In the wasm engine of `vyrn run`, or in a wasm host that is no page.
    #[default]
    Engine,
    /// In a page, whose host lacks some of what std needs.
    Page,
    /// By itself on the machine, as `vyrn build` writes it. Its addresses have 64 bits.
    Native,
}

impl Runs {
    /// The suffix of the std modules written for such a program.
    pub fn twin(self) -> Option<&'static str> {
        match self {
            Runs::Engine => None,
            Runs::Page => Some(".page"),
            Runs::Native => Some(".native"),
        }
    }

    /// Whether the std module `stem` is a twin.
    fn names(stem: &str) -> bool {
        let of = |r: Runs| r.twin().is_some_and(|t| stem.ends_with(t));
        of(Runs::Page) || of(Runs::Native)
    }
}

/// Options for a load: the std root and the manifest's dependency aliases.
/// `aliases` maps a bare specifier (`"pad"`) to a real one; a relative target
/// resolves against `alias_base`, not the importing file.
#[derive(Default, Clone)]
pub struct LoadOptions {
    pub std_root: Option<String>,
    pub aliases: std::collections::HashMap<String, String>,
    /// The manifest's directory, slash-separated, empty for the current one;
    /// `None` without a manifest.
    pub alias_base: Option<String>,
    /// The project's audience vocabulary, or `None` when `vyrn.json`
    /// has no `audience` key. `None` makes every module universal.
    pub audience: Option<crate::audience::AudienceMap>,
    /// The artifacts the manifest declares, or `None`. The floor
    /// ([`crate::floor`]) runs only when the root is one artifact's entry point.
    pub artifacts: Option<crate::artifacts::ArtifactMap>,
    /// Where the program runs, which picks a module's twin of [`TWINS`]. A load whose root
    /// is the entry of a `browser` artifact sets it itself; a generator runs in the engine
    /// of the compiler, so its load resets it.
    pub runs: Runs,
    /// The modules the manifest's `proved` key names ([`Program::proved`]).
    pub proved: crate::manifest::Proved,
    /// The foreign libraries the manifest names.
    pub libraries: Vec<String>,
    /// Whether the program keeps its projection expansions: a compile passes
    /// [`crate::project::Expansions::shared`]. Each load gives its program a table of its
    /// own ([`crate::project::Expansions::another`]), so options may serve many loads.
    pub expansions: std::sync::Arc<crate::project::Expansions>,
    /// The host's session, stamped on every program the load links, a
    /// generator's included; `None` keeps nothing between loads.
    pub session: Option<std::sync::Arc<crate::session::Session>>,
    /// The generator runs that enclose this load. A host's load is outermost:
    /// the default.
    pub nest: Nest,
    /// The functions a host calls into the linked program that no source
    /// names: `vyrn bench`'s harness and `vyrn routes`. The link keeps them and
    /// what they reach ([`drop_unreached`]).
    pub host_calls: &'static [&'static str],
    /// The blocks of the root a host calls: the check judges and returns the program with
    /// each of them an export ([`crate::bodies::lift`]).
    pub doors: Option<crate::bodies::Doors>,
    /// The span table of a root that is a generated module's text, loaded under its banner
    /// key ([`generated_modules`]), so each import is judged by its author as in the load
    /// that generated it. `None` for a hand-written root; a generator's load clears it.
    pub root_spans: Option<std::sync::Arc<[SpanRow]>>,
    /// The module state whose value is not its initializer's, in a program that continues
    /// another.
    pub held: std::sync::Arc<crate::held::States>,
}

/// The generator runs that enclose a load or a check.
#[derive(Default, Clone)]
pub struct Nest {
    /// How many loads enclose this one. A generator import's own load and a
    /// load its run makes are one deeper than the load that imports it.
    pub(crate) depth: u32,
    /// The gen fn whose own load this is, as its module declares it. The link
    /// keeps only what it reaches ([`keep_reached`]). Only
    /// [`checked_generator`] sets it, and the loads a generator's run makes
    /// clear it ([`generator_opts`]). No host can set it, so no host narrows
    /// its own load, and `LoadOptions { .., ..Default::default() }` still
    /// builds.
    pub(crate) gen: Option<String>,
    /// The std modules whose stored rows the loads enclosing this one are
    /// writing, outermost first ([`rows_writer`]). This load takes each as
    /// written, so a runtime module that injects another writes no cycle.
    writing: Vec<String>,
    /// The modules whose generator imports enclose this load, outermost
    /// first. A generator that reflects one of them would load its own
    /// importer again ([`crate::gen::gen_module_lit`]).
    pub(crate) importers: Vec<String>,
}

/// Returns the objection, if any, to `importer` importing `imported`.
/// `None` when the project declares no `audience` key.
///
/// The message names both files, because the objection is about the edge. The
/// note cites the `vyrn.json` key that decided it.
fn audience_objection(
    importer: &str,
    imported: &str,
    line: usize,
    opts: &LoadOptions,
    real_paths: &mut HashMap<String, Option<String>>,
) -> Option<Diagnostic> {
    use crate::audience;
    let map = opts.audience.as_ref()?;
    let mut real = |p: &str| real_path(p, opts, real_paths);
    let from = audience::audience_of(importer, map, &mut real);
    let to = audience::audience_of(imported, map, &mut real);
    if !audience::widens(from.audience, to.audience) {
        return None;
    }
    let d = refuse!(
        "audience",
        line,
        0,
        AudienceCannotImport,
        importer = audience::display_path(importer, map),
        from = from.audience.phrase(),
        imported = audience::display_path(imported, map),
        to = to.audience.phrase()
    );
    Some(d.with_note(format!(
        "audience `{}` is declared by vyrn.json:{} \u{2014} {}; the importer's own audience comes from {}",
        to.audience,
        to.audience.key(),
        audience::remedy(to.audience, importer, imported, map),
        from.because()
    )))
}

/// Whether module keys `a` and `b` name one file. A key and a std spec can
/// spell one file two ways (`vyrn check std/runtime.vyrn` is relative to the
/// shell, the std root absolute), so identity falls back to the real path,
/// which `real_paths` caches.
fn same_file(
    a: &str,
    b: &str,
    opts: &LoadOptions,
    real_paths: &mut HashMap<String, Option<String>>,
) -> bool {
    if a == b {
        return true;
    }
    learn_real_path(a, opts, real_paths);
    learn_real_path(b, opts, real_paths);
    matches!((&real_paths[a], &real_paths[b]), (Some(x), Some(y)) if x == y)
}

/// What the filesystem calls `p`, from the host's session or the disk, asked
/// once per load: `real_paths` is the load's table. The audience asks for
/// both ends of every import edge, which cost a warm check of
/// `examples/bin/server.vyrn` 8.9 ms of canonicalizing before the table.
fn real_path(
    p: &str,
    opts: &LoadOptions,
    real_paths: &mut HashMap<String, Option<String>>,
) -> Option<String> {
    learn_real_path(p, opts, real_paths);
    real_paths[p].clone()
}

fn learn_real_path(p: &str, opts: &LoadOptions, real_paths: &mut HashMap<String, Option<String>>) {
    if real_paths.contains_key(p) {
        return;
    }
    let real = match &opts.session {
        Some(s) => s.real_path(p),
        None => crate::manifest::real_path(p),
    };
    real_paths.insert(p.to_string(), real);
}

/// The module an `export to` judgment reads an importer as. Only [`author_of`]
/// and [`Judged::document`] build one, so [`admits`] never judges a generated
/// module by its key.
pub(crate) struct Judged<'a>(&'a str);

impl<'a> Judged<'a> {
    /// An open document, which no generator wrote: its own author.
    pub(crate) fn document(key: &'a str) -> Self {
        Judged(key)
    }
}

/// The author of the byte at `line:col` (1-based) of generated module `m`, with
/// that byte's line in the author's file; `None` for a module without a span
/// table. A position past the text is the last span's.
fn author_at(m: &Module, line: usize, col: usize) -> Option<(&Author, usize)> {
    author_in(
        m.spans.as_deref()?,
        &m.generated.as_ref()?.source,
        line,
        col,
    )
}

/// [`author_at`] over a span table `rows` of `text`.
fn author_in<'a>(
    rows: &'a [SpanRow],
    text: &str,
    line: usize,
    col: usize,
) -> Option<(&'a Author, usize)> {
    let start = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let rest = &text[start..];
    let offset = start
        + rest
            .char_indices()
            .nth(col.saturating_sub(1))
            .map_or(rest.len(), |(i, _)| i);
    let row = &rows[rows
        .partition_point(|r| r.offset <= offset)
        .checked_sub(1)?];
    let line_in = match &row.author {
        Author::File { at, .. } => at.line + text[row.offset..offset].matches('\n').count(),
        Author::CallSite => 0,
    };
    Some((&row.author, line_in))
}

/// Returns the module a relative specifier at `line:col` of module `key`
/// resolves beside: its writer. Text `codeAt` copied resolves beside its input
/// file, quote text beside the module that holds the quote, and the call site's
/// data beside the file that wrote the generator call. A module without a span
/// table resolves as [`resolve_spec`] reads its key.
fn spec_base<'a>(
    key: &'a str,
    table: Option<(&'a [SpanRow], &str)>,
    (line, col): (usize, usize),
) -> &'a str {
    match table.and_then(|(rows, text)| author_in(rows, text, line, col)) {
        Some((Author::File { key, .. }, _)) => key,
        Some((Author::CallSite, _)) | None => key,
    }
}

/// Returns the module an import at `line:col` of module `m` is judged as: the
/// author of its `import` keyword. A hand-written module is its own author. In
/// a generated module a quote's text is judged as the module that holds the
/// quote, and the call site's data as the file that wrote the generator call
/// (the real file under nested banners).
fn author_of(m: &Module, line: usize, col: usize) -> Judged<'_> {
    match author_at(m, line, col) {
        None => Judged(&m.key),
        Some((Author::File { key, .. }, _)) => Judged(key),
        Some((Author::CallSite, _)) => Judged(generated_importer(&m.key).unwrap_or(&m.key)),
    }
}

/// The text of each span of the call site's in module `m`, none in a
/// hand-written module.
fn call_site_spans(m: &Module) -> impl Iterator<Item = &str> {
    let text = m.generated.as_ref().map_or("", |g| &*g.source);
    let rows = m.spans.as_deref().filter(|_| !text.is_empty());
    let rows = rows.unwrap_or_default();
    (rows.iter().enumerate())
        .filter(|(_, r)| r.author == Author::CallSite)
        .map(move |(i, r)| &text[r.offset..rows.get(i + 1).map_or(text.len(), |n| n.offset)])
}

/// Whether module `m` names `name` where only a protocol, or a constant's kind,
/// may stand.
fn bounds_by(m: &Module, name: &str) -> bool {
    let p = &m.program;
    let bound = |bs: &crate::ast::Bounds| bs.values().flatten().any(|b| b.protocol == name);
    let methods = p.impls.iter().flat_map(|i| &i.methods);
    let laws = p.protocols.iter().flat_map(|p| &p.theorems);
    let mut theorems = p.theorems.iter().chain(&p.lemmas).chain(laws);
    (p.functions.iter().chain(methods)).any(|f| bound(&f.type_bounds))
        || (p.impls.iter()).any(|i| i.protocol == name || bound(&i.type_bounds))
        || (p.protocols.iter()).any(|p| {
            p.requires.iter().any(|r| r == name) || p.methods.iter().any(|s| bound(&s.type_bounds))
        })
        || theorems.any(|t| bound(&t.type_bounds))
}

/// Whether the call site wrote `name` on generated line `line` of module `m`:
/// a span of the call site's whose text is `name`. False for a hand-written
/// module.
fn call_site_wrote(m: &Module, name: &str, line: usize) -> bool {
    let (Some(rows), Some(text)) = (m.spans.as_deref(), m.generated.as_ref().map(|g| &*g.source))
    else {
        return false;
    };
    let (mut at, mut counted) = (1, 0);
    for (i, r) in rows.iter().enumerate() {
        at += text[counted..r.offset].matches('\n').count();
        counted = r.offset;
        if at > line {
            return false;
        }
        let end = rows.get(i + 1).map_or(text.len(), |n| n.offset);
        if at == line && r.author == Author::CallSite && &text[r.offset..end] == name {
            return true;
        }
    }
    false
}

/// Whether `importer` may import a declaration of `exporter` whose `export to`
/// paths are `to`. Every module may when `to` is empty. A path resolves as an
/// import written in `exporter` would; one that does not resolve admits
/// nothing, and the link reports it at the declaration.
pub(crate) fn admits(
    to: &[String],
    exporter: &str,
    importer: Judged<'_>,
    opts: &LoadOptions,
    real_paths: &mut HashMap<String, Option<String>>,
) -> bool {
    to.is_empty()
        || to.iter().any(|spec| {
            resolve_spec(spec, exporter, opts)
                .is_ok_and(|k| same_file(&k, importer.0, opts, real_paths))
        })
}

/// [`Rule::ExportedOnlyTo`] for `importer`'s use of `name`, a declaration of
/// `exporter` with `export to` paths `to`. Each module is spelled as an import
/// in `importer` would spell it.
fn exported_only_to(
    name: &str,
    to: &[String],
    exporter: &str,
    importer: &str,
    opts: &LoadOptions,
) -> Rule {
    let importers = importers(to, exporter, importer, opts);
    let target = spoken(importer, exporter, opts);
    rule!(ExportedOnlyTo, name, target, importers)
}

/// The paths `to` that `exporter` admits, as a sentence in `importer` lists them.
fn importers(to: &[String], exporter: &str, importer: &str, opts: &LoadOptions) -> String {
    (to.iter())
        .map(|spec| match resolve_spec(spec, exporter, opts) {
            Ok(k) => format!("`{}`", spoken(importer, &k, opts)),
            Err(_) => format!("`{spec}`"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The module `key` as a sentence in `importer` names it: the specifier
/// `importer` would import it by, so the text holds no machine's path.
pub(crate) fn spoken(importer: &str, key: &str, opts: &LoadOptions) -> String {
    let dir = dir_of(generated_importer(importer).unwrap_or(importer));
    import_specifier(dir, key, opts.std_root.as_deref())
}

/// Refuses an impl of `MustUse`, `Owned` or `Copy` outside the module that
/// declares its type. The kernel reads these three in every body that holds
/// the type, the declaring module's included, so a foreign impl would change
/// verdicts that module's own load gave. `owner` is the link's flat namespace
/// after [`resolve_aliases`], whose `spellings` the sentence speaks; a
/// `clashed` name is refused already.
fn foreign_kernel_impls(
    modules: &[Module],
    owner: &HashMap<&str, (&str, bool)>,
    clashed: &HashSet<&str>,
    spellings: &Spellings,
    opts: &LoadOptions,
) -> Vec<Diagnostic> {
    use crate::prelude::Role::{Copy, MustUse, Owned};
    let (must_use, owned, copy) = (MustUse.name(), Owned.name(), Copy.name());
    let mut out = Vec::new();
    for m in modules {
        let kernel =
            (m.program.impls.iter()).filter(|i| [must_use, owned, copy].contains(&&*i.protocol));
        for imp in kernel {
            let (protocol, ty) = (&imp.protocol, &imp.ty);
            let Some(key) = crate::types::type_key(ty) else {
                continue;
            };
            let rule = match owner.get(&*key) {
                Some((owner, _)) if *owner == home(m) || clashed.contains(&*key) => continue,
                Some((home, _)) => {
                    let home = spoken(&m.key, home, opts);
                    rule!(ImplAwayFromType, protocol, ty, home, key = DeclName(&key))
                }
                None => continue,
            };
            let mut d = load_error(&m.key, &spellings.root, imp.line, rule);
            d.speak(spellings);
            out.push(d.with_note(format!(
                "the kernel reads a type's `{must_use}`, `{owned}` and `{copy}` in every body \
                 that holds it, so only the type's own module may declare them"
            )));
        }
    }
    out
}

/// One parsed module awaiting linking.
struct Module {
    key: String,
    program: Program,
    /// The resolved key each import points at, in `program.imports` order.
    import_targets: Vec<String>,
    /// The generated module, for `vyrn emit-gen` and a generator that holds it;
    /// `None` for a module read from disk.
    generated: Option<GenModule>,
    /// A generated module's span table, by offset in its source; `None` for a
    /// module read from disk.
    spans: Option<Rc<[SpanRow]>>,
    /// `Some(prefix)` when a builtin injected this module and nothing imported
    /// it. Its declarations are renamed to that reserved prefix (see
    /// [`RT_PREFIX`]), so they neither collide with nor are captured by a user's.
    injected: Option<&'static str>,
    /// The parsed text's hash ([`Program::module_hashes`]); `None` for a
    /// module synthesized from JSON Schema.
    hash: Option<String>,
    /// [`program_ref_names`] of `program` as loaded, before `link` renames.
    refs: Rc<HashSet<String>>,
    /// [`Parsed::gen_refs`].
    gen_refs: Rc<HashSet<String>>,
    /// The parse whose cut bodies ([`Parsed::bodies`]) `program`'s empty and
    /// given ones stand for.
    cut: Option<Rc<Parsed>>,
    /// Whether a stateful row of it could not be given for want of a fresh
    /// closed entry ([`Program::unclosed`]).
    unclosed: bool,
    /// The module whose annotation wrote this one, whose names it shares: the
    /// link registers its declarations under that key, and it holds a copy of
    /// that module's imports. `None` for every other module.
    joins: Option<String>,
    /// The linked names its `T.f(..)` calls resolved to, which it sees as an
    /// importer sees what it imports.
    type_calls: HashSet<String>,
    /// The specifier the load linked this module by without an import: a
    /// type's home on a mention, or a builtin's runtime module.
    linked_by: Option<&'static str>,
}

impl Module {
    /// Whether a declaration or a body of it, cut ones included, spells `name`
    /// as a reference.
    fn spells(&self, name: &str) -> bool {
        self.refs.contains(name) || (self.cut.iter()).any(|c| c.mentions.contains(name))
    }

    /// Whether a declaration or a body of it, cut ones included, writes the intrinsic type
    /// `name`. A cut body's map literal counts once the body is reached
    /// ([`crate::ast::spelled`]).
    fn writes_type(&self, name: &str) -> bool {
        self.program.heads.contains(name) || (self.cut.iter()).any(|c| c.mentions.contains(name))
    }

    /// Whether it exports a `gen fn` and spells a builtin that reflects a
    /// module.
    fn reflects(&self) -> bool {
        use crate::schema_reflect::Reflect;
        let bodies = self.cut.iter().filter_map(|c| c.bodies.as_ref());
        let gen = self
            .program
            .functions
            .iter()
            .any(|f| f.is_gen && f.exported)
            || bodies.flat_map(|b| &b.rows).any(|r| r.gen && r.exported);
        gen && (Reflect::ALL.iter()).any(|r| self.spells(r.builtin()))
    }
}

/// The state one load walks: the modules entered, their loading state, the
/// generated-module identities, the origin maps, the warnings, the cycle stack
/// and the real paths the runtime fence asked for.
struct Work {
    modules: Vec<Module>,
    /// `false` = loading, `true` = loaded.
    states: HashMap<String, bool>,
    /// A generator import's resolved-inputs key, mapped to the banner of the first
    /// module synthesized for it. Two imports whose path arguments
    /// resolve alike, however spelled, share one module and its state.
    identities: HashMap<String, String>,
    origins: crate::origin::OriginMaps,
    /// Warnings of a load that succeeds. They travel beside the
    /// program and never change an exit code or its output.
    warnings: Vec<Diagnostic>,
    /// The modules on the path to the one being entered, for the cycle report.
    stack: Vec<String>,
    /// `key -> manifest::real_path(key)`. A file's identity does not change
    /// during a load, and [`runtime_fence`] asks for the same keys on every edge.
    real_paths: HashMap<String, Option<String>>,
    /// Each generation input's hash as this load read it ([`current_input_hash`]),
    /// which the linked program carries on ([`Seen`]).
    inputs: HashMap<String, Option<String>>,
    /// Each generator program this load checked ([`checked_generator`]).
    checked: CheckedGens,
    /// The exported gen fns of each module [`unlinked_import`] left out, by key,
    /// in key order for the search of a generator no import of its module names.
    unlinked: BTreeMap<String, GenFns>,
    /// The root's text until this load runs the generators it will need
    /// ([`ahead::run`]), and `None` where it runs each as it meets it.
    ahead: Option<String>,
    /// The modules whose generators the generator cache missed in this load.
    missed: HashSet<String>,
}

/// The key the link registers `m`'s declarations under: the module its
/// annotation output joins, or its own.
fn home(m: &Module) -> &str {
    m.joins.as_deref().unwrap_or(&m.key)
}

/// The prefix every declaration of an injected runtime module is renamed to.
/// `$` is not an identifier character, so no source can spell these names: a
/// desugar calling `json$emit` is never captured by a program's `fn emit`, and
/// `link`'s uniqueness check never reports a module the user did not import.
pub const RT_PREFIX: &str = "json$";

/// The module of std that declares `JsonForm` and no other protocol, by which the compiler
/// knows the protocol ([`crate::ast::ProtocolDecl::json`]).
const JSON_FORM: &str = "json/form.vyrn";

/// The module the `toJson` desugar links: `std/json`'s value tree and writer.
const RT_JSON_SPEC: &str = "std/json";

/// The `std/json` generator that writes `toJson`'s encoders, under its reserved
/// name. `toJson(x)` calls what it wrote for `x`'s type ([`crate::gen::derive`]).
pub const JSON_ENCODERS: &str = "json$jsonEncoders";

/// The reserved prefix of `std/json/decoder`'s declarations.
pub const JSONDEC_PREFIX: &str = "jsondec$";

/// The `std/json/decoder` generator that writes `fromJson`'s decoders, under its
/// reserved name. `fromJson<T>(s)` calls what it wrote for `T`.
pub const JSON_DECODERS: &str = "jsondec$jsonDecoders";

/// The reserved prefix of `std/validation`'s declarations.
pub const VALIDATION_PREFIX: &str = "validation$";

/// The builtins `std/validation` writes code for, each with its generator under its
/// reserved name.
pub const VALIDATORS: &[(&str, &str)] = &[
    ("validate", "validation$validators"),
    ("checkRules", "validation$ruleChecks"),
    ("rulesOf", "validation$ruleLists"),
];

/// The reserved prefix of `std/test/values`' declarations.
pub const VALUES_PREFIX: &str = "values$";

/// The `std/test/values` generator that writes `anyValue`, under its reserved name.
pub const VALUE_MAKERS: &str = "values$valueMakers";

/// The functions of `std/test/values` that `vyrn test` calls around each run of a test,
/// which a test host exports ([`crate::bodies::lift`]).
pub const CASE_CALLS: &[&str] = &[
    CASE_BEGIN,
    CASE_GIVE,
    CASE_RENEW,
    CASE_FORGET,
    CASE_WORD,
    CASE_TEXT,
];
pub const CASE_BEGIN: &str = "values$caseBegin";
pub const CASE_GIVE: &str = "values$caseGive";
pub const CASE_RENEW: &str = "values$caseRenew";
pub const CASE_FORGET: &str = "values$caseForget";
pub const CASE_WORD: &str = "values$caseWord";
pub const CASE_TEXT: &str = "values$caseText";

/// The calls that need `std/validation`: each of [`VALIDATORS`], and `fromJson`, whose
/// decoders report failed rules with it.
const VALIDATING: [&str; VALIDATORS.len() + 1] = {
    let mut calls = ["fromJson"; VALIDATORS.len() + 1];
    let mut i = 0;
    while i < VALIDATORS.len() {
        calls[i] = VALIDATORS[i].0;
        i += 1;
    }
    calls
};

/// A Vyrn module a builtin's implementation lives in, and the reserved prefix
/// its declarations are renamed to.
pub struct RtModule {
    /// The import spec, resolved against the std root like any other.
    pub spec: &'static str,
    /// The prefix every declaration of the module is renamed to (see
    /// [`RT_PREFIX`]).
    pub prefix: &'static str,
    /// Builtins whose mention links the module but whose lowering stays a
    /// compiler part: `toJson` needs its argument's static type, so only the
    /// serializer lives in the module.
    pub desugared: &'static [&'static str],
    /// Linked into every program, mentioned or not. [`RUNTIME_SPEC`] is, because
    /// the wasm emitter calls it from lowerings no builtin names (a `String`
    /// comparison calls `strCmp`). `std/text` is, because the float formatter's
    /// `asciiStr` mentions `stringFromBytes` after the mention scan has run.
    ///
    /// A second scan pass would inject `std/text` for every program too, and
    /// would change the load order and so every emitted index. The direct
    /// backend's sweep drops an unreached function's code and data.
    pub always: bool,
    /// Whether a hand import takes the reserved spellings when no mention links the
    /// module, because a consumer's own names must not meet its names. `std/regex`
    /// is no consumer's runtime until a `=~` mentions it, so until then a hand
    /// import keeps its own spellings and its program emits as it did.
    pub global: bool,
    /// The functions the link keeps though no body spells them ([`reached`]).
    pub entries: Entries,
}

/// The functions of a runtime module the emitter or a desugar calls by their
/// reserved spellings. A route needs no row: a reached builtin reaches the
/// function it routes to ([`routes_of`]).
pub enum Entries {
    /// Each function but a gen fn. A desugar calls what a generator writes
    /// after the check, and that code may call any of them.
    Every,
    /// These reserved spellings, and no other function.
    Named(&'static [&'static str]),
}

/// The module the compiler carries as its runtime.
pub const RUNTIME_SPEC: &str = "std/runtime";

/// The raw-memory primitives.
pub const MEM_SPEC: &str = "std/runtime/memory";

/// How wide an address is.
pub const ADDRESS_SPEC: &str = "std/runtime/address";

/// The logic's own types and definitions: a type it declares exists only in
/// proofs ([`Program::logic_only`]).
pub const LOGIC_SPEC: &str = "std/logic";

/// Whether `spec` has no reader outside the compiler: a module behind the
/// runtime fence, `std/types/builtins`, which only the table `prelude::BUILT_IN`
/// and `prelude::built_in_member` read, `std/types/array-protocols`, which only the
/// tables `prelude::methods` writes read, and a twin ([`TWINS`]),
/// which no import names. [`documented`] leaves these modules out of the listings
/// for readers.
pub fn is_fenced(spec: &str) -> bool {
    matches!(
        spec,
        MEM_SPEC
            | ADDRESS_SPEC
            | RUNTIME_SPEC
            | crate::prelude::BUILT_IN_HOME
            | "std/types/array-protocols"
    ) || Runs::names(spec)
}

/// Whether the listings for readers (`vyrn doc --std`, the site's reference) hold the std
/// module `spec` with the text `source`: a program may import it. A fenced module
/// ([`is_fenced`]), one that `export module to` closes, and an editor companion, such as
/// `std/vyx.editor`, are not in them.
pub fn documented(spec: &str, source: &str) -> bool {
    let closed = |line: &str| line.starts_with("export module to ");
    !is_fenced(spec) && !spec.contains('.') && !source.lines().any(closed)
}

/// Each module under the std root `root` and its folders that no fence closes, as its
/// import specifier and its key, in the order of the keys.
pub fn std_modules(root: &str, resolver: &dyn ModuleResolver) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for name in resolver
            .list_kinds(&normalize(&format!("{root}/{folder}")))
            .unwrap_or_default()
        {
            if name.ends_with('/') {
                folders.push(format!("{folder}{name}"));
            } else if let Some(stem) = name.strip_suffix(".vyrn") {
                out.push((
                    format!("std/{folder}{stem}"),
                    format!("{root}/{folder}{name}"),
                ));
            }
        }
    }
    out.retain(|(spec, _)| !is_fenced(spec));
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Returns the one std module that exports the function `name` to every
/// importer, as an import specifier: the export index, read from the modules the
/// resolver lists under the std root. `None` with no listable std root, and when
/// no module or several export the name, because a hint that picks one of
/// several misleads. Only a refusal reads it, so it parses only the modules
/// whose text spells `fn name`.
pub fn std_home(name: &str, opts: &LoadOptions, resolver: &dyn ModuleResolver) -> Option<String> {
    let root = normalize(opts.std_root.as_deref()?);
    let spelled = format!("fn {name}");
    let mut homes = (std_modules(&root, resolver).into_iter())
        .filter(|(_, key)| {
            let Ok(src) = resolver.read(key) else {
                return false;
            };
            if !src.contains(&spelled) {
                return false;
            }
            let Ok(tokens) = crate::lexer::lex_imported(&src) else {
                return false;
            };
            let (program, ..) = crate::parser::parse_imported(tokens, true);
            (program.functions.iter())
                .any(|f| f.name == name && f.exported && f.export_to.is_empty())
        })
        .map(|(spec, _)| spec);
    let home = homes.next()?;
    homes.next().is_none().then_some(home)
}

/// The refusal of the import `imp` of the std module `spec`, which `diags` says does not
/// load as `target`: it names the std modules that export what `imp` takes from it, or
/// else the one module of its last name in another folder. A name several modules export
/// names none of them. `refs` are what the importer spells. `None` where the load failed
/// for another module or for another reason.
fn no_std_module(
    spec: &str,
    imp: &crate::ast::ImportDecl,
    target: &str,
    refs: &HashSet<String>,
    diags: &[Diagnostic],
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Option<Rule> {
    let cannot = |d: &Diagnostic| {
        let Some(Rule::CannotLoad { key, .. }) = &d.rule else {
            return false;
        };
        matches!(key, crate::rules::Hole::Text(k) | crate::rules::Hole::Decl(k) if k == target)
    };
    if !spec.starts_with("std/") || !diags.iter().any(cannot) {
        return None;
    }
    let mut names: Vec<&str> = match &imp.namespace {
        Some(ns) => (refs.iter())
            .filter_map(|r| r.strip_prefix(&**ns)?.strip_prefix('.'))
            .collect(),
        None => imp.names.iter().map(|n| &*n.original).collect(),
    };
    names.sort();
    names.dedup();
    let root = normalize(opts.std_root.as_deref()?);
    let modules = std_modules(&root, resolver);
    // The modules that export each name, and for each such module the names only it does.
    let mut homes: HashMap<&str, Vec<&str>> = HashMap::new();
    for (home, key) in modules.iter().filter(|(m, _)| !m.contains('.')) {
        let Ok(source) = resolver.read(key) else {
            continue;
        };
        if !names.iter().any(|n| source.contains(n)) {
            continue;
        }
        let exports = crate::imports::exports_of(home, &source);
        for name in names
            .iter()
            .filter(|n| exports.iter().any(|e| e.name == **n))
        {
            homes.entry(name).or_default().push(home);
        }
    }
    let mut moved: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for name in names {
        if let Some([home]) = homes.get(name).map(Vec::as_slice) {
            moved.entry(home).or_default().push(name);
        }
    }
    let mut homes: Vec<String> = (moved.iter())
        .map(|(home, names)| {
            let names: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
            format!("{} from `{home}`", names.join(", "))
        })
        .collect();
    if homes.is_empty() {
        let last = |m: &str| m.rsplit('/').next().unwrap_or_default().to_string();
        let mut same = modules.iter().filter(|(m, _)| last(m) == last(spec));
        if let (Some((home, _)), None) = (same.next(), same.next()) {
            homes.push(format!("`{home}`"));
        }
    }
    Some(match homes.is_empty() {
        true => rule!(NoStdModule, module = spec),
        false => rule!(MovedStdModule, module = spec, homes = homes.join(" and ")),
    })
}

/// Turns each refusal of an unknown function that one std module exports into
/// the refusal that names its import ([`std_home`]).
pub fn name_std_homes(diags: &mut [Diagnostic], opts: &LoadOptions, resolver: &dyn ModuleResolver) {
    for d in diags {
        let Some(crate::rules::Rule::UnknownFunction {
            name: crate::rules::Hole::Decl(name),
        }) = &d.rule
        else {
            continue;
        };
        let Some(module) = std_home(name, opts, resolver) else {
            continue;
        };
        let rule = rule!(GoneModule, name, module);
        d.message = rule.render();
        d.rule = Some(rule);
    }
}

/// The reserved prefix of every `std/runtime/memory` declaration. The emitter lowers a call
/// to one of them to one instruction, not a `call`.
pub const MEM_PREFIX: &str = "mem$";

/// The reserved prefix of the two types of `std/runtime/address`.
pub const ADDRESS_PREFIX: &str = "address$";

/// The reserved prefix of every `std/runtime` declaration.
pub const RUNTIME_PREFIX: &str = "runtime$";

/// The builtins `vyrn-genwasm` calls in what it adds to a generator's program
/// after the load: its `main` wrapper and its `TypeArg` decoders. The engine
/// spells each call by its field here, and a generator's own load keeps what
/// [`GenHost::calls`] route to ([`keep_reached`]).
#[derive(Clone, Copy)]
pub struct GenHost {
    pub args: &'static str,
    pub at: &'static str,
    /// The module and name of the function the engine prints the result
    /// through: a generator's own load links the module unmentioned.
    pub print: (&'static str, &'static str),
    pub push: &'static str,
}

/// The one [`GenHost`].
pub const GEN_HOST: GenHost = GenHost {
    args: "runtime$argsV",
    at: "@at",
    print: ("std/io", "print"),
    push: "@push",
};

impl GenHost {
    /// Every call spelled as linked, read by destructuring, so a new field
    /// cannot be left out.
    pub const fn calls(self) -> [&'static str; 4] {
        let GenHost {
            args,
            at,
            print,
            push,
        } = self;
        [args, at, print.1, push]
    }
}

/// One word of the wasm signature of a call the emitter makes by name ([`RUNTIME_CALLS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtWord {
    I32,
    I64,
    /// An address, of the width `std/runtime/address` declares.
    Addr,
}

/// Declares the `std/runtime` functions the emitter calls by name: each by the name the module
/// declares it under, with the wasm signature the emitter calls it with. The loader keeps a row
/// with no `for` in every program it emits, and a row `for ["a"]` in one that spells `a`
/// ([`parse_reached`]); the emitter reserves an index per row and checks the declared signature
/// against it.
macro_rules! runtime_calls {
    ($($(#[$m:meta])* $field:ident = $name:literal ($($p:tt)*) -> ($($r:tt)*) $(for $of:tt)?;)*) => {
        /// Every row: the name, the parameters and the results.
        pub const RUNTIME_CALLS: &[(&str, &[RtWord], &[RtWord])] = {
            use RtWord::{Addr, I32, I64};
            &[$(($name, &[$($p)*], &[$($r)*])),*]
        };

        /// The rows with a `for`, each with the names that bring it: the type whose values it
        /// works on, or the builtin that calls it, a method by its surface name. None bring a row
        /// `std/runtime` alone calls.
        pub const RUNTIME_CALLS_FOR: &[(&str, &[&str])] = &[$($(($name, &$of),)?)*];

        /// A value per row of [`RUNTIME_CALLS`], one field per row.
        #[derive(Debug, Clone, Copy, Default)]
        pub struct RuntimeCalls<T> {
            $($(#[$m])* pub $field: T,)*
        }

        impl<T> RuntimeCalls<T> {
            /// Each row's value, from its name.
            pub fn by_name(mut f: impl FnMut(&'static str) -> T) -> Self {
                RuntimeCalls { $($field: f($name),)* }
            }
        }
    };
}

// Each row states a function once: the field call sites read, the name
// `std/runtime` declares, and the signature. A misspelt field fails the build;
// a misspelt name fails the emitter's check on every program.
/// What brings the leak instrument's rows: no source spells it, and a load of an audited build
/// ([`audit_build`]) names it.
const AUDITED: &str = "@audited";

/// What brings the region arena's rows: the statement's keyword ([`crate::ast::spelled`]).
pub const REGION: &str = "region";

/// The builtins that build a `String` of bytes they check.
const BYTES_CHECKED: [&str; 2] = ["stringFromBytes", "tallyBytes"];

runtime_calls! {
    // The request is an `i64` so `cap * stride` cannot wrap at an `i32` call site; it is the
    // signature `__vyrn_malloc` exports.
    /// A segregated free list whose heads and bump offset live in the heap's first 480 bytes.
    malloc = "malloc" (I64) -> (Addr);
    free = "free" (Addr) -> ();
    // `strFromBytes` returns a flat `Result<Int64, Int64>` as its two words; the check's
    // answer and the interned message are its last two arguments.
    /// Allocate a `String` block: an `Array<UInt8>`'s `{ len, cap }` header, then `cap` bytes.
    str_new = "strNew" (Addr, Addr) -> (Addr);
    concat = "strConcat" (Addr, Addr) -> (Addr);
    /// Grow a `String` accumulator in place; called at every `s = s + ...`.
    str_append = "strAppend" (Addr; 3) -> (Addr);
    /// Its failure message, interned from `io_message`, is its last argument, so the wording
    /// stays `trap.rs`'s. `std/text`'s `stringFault`, called at the site, decides whether it
    /// fails.
    str_from_bytes = "strFromBytes" (Addr; 4) -> (I64, I64) for BYTES_CHECKED;
    strlen = "strLen" (Addr) -> (Addr);
    strcmp = "strCmp" (Addr, Addr) -> (I32);
    /// Called only from `std/runtime`; the row reserves its index.
    starts = "starts" (Addr, Addr) -> (I32) for [];
    int_str = "intStr" (I64, I32) -> (Addr);
    /// Called only from `std/runtime`; the row reserves its index.
    str_i64 = "strI64" (Addr) -> (I64) for [];
    /// Called only from `std/runtime`; the row reserves its index.
    utf8_valid = "utf8Valid" (Addr; 3) -> (I32) for [];
    /// `=~`: walk a complete DFA over a String's bytes. One helper serves every
    /// pattern, because the pattern is entirely in the table it is handed.
    regex_run = "regexRun" (Addr; 4) -> (I32) for [crate::gen::REGEX_ISLAND];
    // The maps. `mapFind`'s `kind` and `klen` are [`MapKey::kind`]'s, and its key is an `i64`:
    // the value for an `Int64` key, a zero-extended address otherwise. The others take the
    // header and the entry bytes of both columns.
    map_find = "mapFind" (I32, Addr, Addr, I64, Addr, I32) -> (I32) for ["Map"];
    map_append = "mapAppend" (Addr, I32, Addr, Addr) -> (I32) for ["Map"];
    map_remove_at = "mapRemoveAt" (Addr, Addr, Addr, I32) -> () for ["Map"];
    map_settle = "mapSettle" (Addr; 3) -> () for ["Map"];
    map_nth = "mapNth" (Addr, I32) -> (I32) for ["Map"];
    map_keys_copy = "mapKeysCopy" (Addr, Addr) -> (Addr) for ["Map"];
    // The probe for a key its impls compare: index, buckets, the stored hash and the bucket
    // to start from.
    map_probe = "mapProbe" (Addr, I32, I32, I32) -> (I32) for ["Map"];
    // The arrays: `dst` and `src` are header addresses and `stride` the element size. `arrGrow`
    // takes a full block and returns the greater one; the emitter frees the old block after it
    // stores the element. `a[i]` and a `push` with room stay inline, by measurement.
    arr_grow = "arrGrow" (Addr, Addr) -> (Addr);
    // `BoundedArray` `push`: the address and `N`, for the index of the new element.
    bounded_push = "boundedPush" (Addr, I64) -> (I64) for ["BoundedArray"];
    arr_reserve = "arrReserve" (Addr, Addr, I64) -> (Addr) for ["reserve", "BoundedArray"];
    arr_append = "arrAppend" (Addr; 3) -> (Addr) for ["append"];
    arr_copy_from = "arrCopyFrom" (Addr; 3) -> (Addr) for ["copyFrom"];
    arr_clear = "arrClear" (Addr) -> () for ["clear"];
    // `bytes(s, from, to)`: the triple's slot leads.
    bytes_of = "bytesOf" (Addr, I64, I64) -> (Addr) for ["bytes"];
    /// `stringOf`'s copy, a flat `Option<Int64>` as its two words.
    str_of = "strOf" (Addr, I64, I64) -> (I64, I64) for ["stringOf"];
    // The I/O family this emitter calls; the builtins route to their own functions
    // (`loader::RT_MODULES`). The fixed-clock keys trail.
    /// The ONE place bytes leave a program, with the stdout buffer behind it.
    write_all = "writeAll" (I32, Addr, Addr) -> (I32);
    print_str = "printStr" (Addr) -> ();
    now_millis = "nowMillis" (Addr) -> (I64) for ["hostNowMillis"];
    mono_nanos = "monoNanos" (Addr) -> (I64) for ["hostMonotonicNanos"];
    random_seed = "randomSeedV" (Addr) -> (I64) for ["hostRandomSeed"];
    open_at = "openAt" (Addr, I32, I64, I32) -> (I32) for [];
    // The traps and renderers. `boolStr` takes the two interned literals; `trapAt`'s table is
    // `trap::Rule`'s, laid out by `runtime`.
    /// Write the canonical line on descriptor 2 and exit 1; every refusal this backend emits
    /// calls it.
    trap = "trapV" (Addr) -> ();
    /// Every check the emitter inserts pushes its row number in [`Rt::trap_table`] and calls
    /// this; the module spells no wording.
    trap_at = "trapAt" (I32, I64, Addr) -> ();
    print_i64 = "printI64" (I64, I32) -> ();
    bool_str = "boolStr" (I32, Addr, Addr) -> (Addr);
    // The region arena: `regionEnter` returns the bump top and `regionExit` restores it. The
    // nesting counter and its trap stay inline (see [`Fn_::region_enter`]).
    /// A `return` out of a region calls neither: the value it carries is arena memory the
    /// caller owns, so the bump stays.
    region_enter = "regionEnter" () -> (Addr) for [REGION];
    region_exit = "regionExit" (Addr) -> () for [REGION];
    // The leak instrument's two ends, which only an audited build calls.
    audit_init = "auditInit" (Addr; 5) -> () for [AUDITED];
    audit_exit = "auditExit" () -> () for [AUDITED];
    // The instrument's count of a block another instance made.
    audit_arrive = "auditArrive" (Addr) -> () for [AUDITED];
}

/// The module of the host's waits and the run queue.
pub const TASK_SPEC: &str = "std/task";

/// The modules whose state serves one instance and that no result shows: the run queue, and
/// the open connections of the HTTP client.
pub const INSTANCE_STATE: &[&str] = &[TASK_SPEC, "std/web/http-client"];

/// The worker instances, whose copies between memories need the primitives.
pub const PAR_SPEC: &str = "std/parallel";

/// The runs of a loop's turns on worker instances.
pub const TURNS_SPEC: &str = "std/parallel/turns";

/// `std/parallel/turns`' functions the emitter calls: how many turns a run has, open an image, a block
/// of it, send it, take an answer in, end one, put the heap back, and end a program whose device
/// ran no loop.
pub const TURNS_CALLS: [&str; 8] = [
    "turns$runOf",
    "turns$runOpen",
    "turns$runBlock",
    "turns$runSend",
    "turns$runLand",
    "turns$runAnswer",
    "turns$runClose",
    "turns$unrun",
];

/// What waits for the turns of `await parallel`, which the parser writes after the loop.
pub const TURNS_LANDED: &str = "turns$landed";

/// What links `std/task`: each host operation that waits, and [`TURNS_LANDED`].
const WAITS: [&str; crate::prelude::HOST_OPS.len() + 1] = {
    let mut all = [TURNS_LANDED; crate::prelude::HOST_OPS.len() + 1];
    let mut i = 0;
    while i < crate::prelude::HOST_OPS.len() {
        all[i] = crate::prelude::HOST_OPS[i];
        i += 1;
    }
    all
};

/// The allocators a program writes, and the regions that use them.
pub const PLACES_SPEC: &str = "std/allocators";

/// `std/allocators`' functions the emitter and `region in` call: open and end a region, and what
/// `malloc` and `free` are in a program that links the module.
pub const PLACES_PREFIX: &str = "places$";
pub const PLACES_OPEN: &str = "places$open";
/// [`PLACES_OPEN`] for a region with an `else`.
pub const PLACES_OPEN_ELSE: &str = "places$openElse";
/// The condition of the `if` that a region with an `else` is ([`crate::attempt`]).
pub const PLACES_ATTEMPT: &str = "places$attempt";
/// The empty `Option` of the type of its argument.
pub const PLACES_UNSET: &str = "places$unset";
/// Ends the region whose buffer it takes, with all that was allocated in it.
pub const PLACES_ABANDON: &str = "places$abandon";
pub const PLACES_CLOSE: &str = "places$close";
pub const PLACES_ALLOCATE: &str = "places$allocate";
pub const PLACES_RELEASE: &str = "places$release";

/// The runtime's allocator, by its reserved spellings.
pub const HEAP_MALLOC: &str = "runtime$malloc";
pub const HEAP_FREE: &str = "runtime$free";

/// The runtime's functions that keep a block for the whole program: the arena's chunks and the
/// environment. A block of theirs in a region's buffer would hold the buffer for good.
pub const HEAP_KEEPERS: [&str; 2] = ["runtime$arenaAlloc", "runtime$envGet"];

/// The module whose backtracking search `=~` calls over a pattern no DFA matches
/// ([`crate::regex::BACKTRACK_MATCH`]). A module that holds such a `=~` mentions
/// [`crate::gen::REGEX_ISLAND`] ([`backtracking`]).
pub const REGEX_SPEC: &str = "std/regex";

/// The function a program starts at, where the root module declares it.
const ENTRY: &str = "main";

/// The reserved prefix of every `std/task` declaration.
pub const TASK_PREFIX: &str = "task$";

/// Whether this build is audited: `VYRN_LEAK_CHECK` set to anything but `0` in
/// the compiler's environment, or the profile instrument ([`profile_build`]),
/// which is the audit plus per-line counters.
///
/// It selects `std/runtime`'s accounting allocator, the `audit` calls, the
/// module-state teardown and the lowering's `<teardown>` root. It is a build
/// flag, so `malloc` has no branch and an unaudited build stays byte-identical
/// under `VYRN_WASM_MANIFEST=check`. The emitter and the lowering both read it
/// here. A generator host is never audited: its exit code is a protocol with
/// the compiler, and a residue report would fail the build.
pub fn audit_build(gen_host: bool) -> bool {
    (flag("VYRN_LEAK_CHECK") || profile_build(gen_host)) && !gen_host
}

/// Whether the environment variable `name` is set to anything but `0`.
fn flag(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0")
}

static PROFILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks for function names and source lines in each module ([`named_build`]).
pub fn names_on() {
    NAMES.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Runs `build` with [`profile_on`] and [`names_on`] undone, for a module no profile of this
/// process measures.
pub fn unmeasured<R>(build: impl FnOnce() -> R) -> R {
    use std::sync::atomic::Ordering::Relaxed;
    let was = [&PROFILE, &NAMES].map(|flag| (flag, flag.swap(false, Relaxed)));
    let out = build();
    for (flag, was) in was {
        flag.store(was, Relaxed);
    }
    out
}

/// Whether a module names its functions and maps its code to source lines, for a sampler
/// ([`names_on`]), the profile instrument or `VYRN_WASM_NAMES`. Its code is the same either way.
pub fn named_build() -> bool {
    NAMES.load(std::sync::atomic::Ordering::Relaxed)
        || profile_build(false)
        || flag("VYRN_WASM_NAMES")
}

/// Asks for the profile instrument: an audited build whose allocator also
/// counts blocks per source line. `vyrn run --profile` calls it before the
/// first load; `VYRN_PROFILE` set in the compiler's environment does the same
/// for any command that emits wasm.
pub fn profile_on() {
    PROFILE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether this build carries the profile instrument ([`profile_on`]). A
/// generator host never does, for the reason [`audit_build`] gives.
pub fn profile_build(gen_host: bool) -> bool {
    (PROFILE.load(std::sync::atomic::Ordering::Relaxed) || flag("VYRN_PROFILE")) && !gen_host
}

/// Whether `name` is one of `std/runtime`'s audit hooks, which a build emits
/// only when [`audit_build`] says it is audited.
pub fn audit_hook(name: &str) -> bool {
    name.strip_prefix(RUNTIME_PREFIX)
        .is_some_and(|n| n.starts_with(AUDIT_HOOKS))
}

/// Takes the calls of the audit's hooks out of a body of `std/runtime`, so a build that is not
/// audited reaches, lowers and emits none of the instrument.
fn drop_audit(b: &mut Block) {
    b.stmts.retain(|s| match s {
        Stmt::Expr(Expr::Call { name, .. }, _) => !name.starts_with(AUDIT_HOOKS),
        _ => true,
    });
    for s in &mut b.stmts {
        match s {
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                drop_audit(then_block);
                else_block.iter_mut().for_each(drop_audit);
            }
            Stmt::While { body, .. } | Stmt::ForIn { body, .. } | Stmt::Region { body, .. } => {
                drop_audit(body)
            }
            _ => {}
        }
    }
}

/// How each of `std/runtime`'s audit hooks begins.
const AUDIT_HOOKS: &str = "audit";

/// Every runtime module, in load order.
pub const RT_MODULES: &[RtModule] = &[
    // `fromJson` links this too: its decoders walk the `Json` tree declared
    // here. Desugared, because both builtins need the argument's static type.
    RtModule {
        spec: RT_JSON_SPEC,
        prefix: RT_PREFIX,
        desugared: &["toJson", "fromJson"],
        always: false,
        global: true,
        entries: Entries::Every,
    },
    // `fromJson`'s decoders: the reader, the path arithmetic, the scalar
    // decoders, and the generator that writes the typed half per target type.
    RtModule {
        spec: "std/json/decoder",
        prefix: JSONDEC_PREFIX,
        desugared: &["fromJson"],
        always: false,
        global: true,
        entries: Entries::Every,
    },
    // What a failed rule pushes, for the decoders too, and the generators of
    // [`VALIDATORS`].
    RtModule {
        spec: "std/validation",
        prefix: VALIDATION_PREFIX,
        desugared: &VALIDATING,
        always: false,
        global: true,
        entries: Entries::Every,
    },
    // `stringFromBytes` is an `intrinsic fn` here, beside its check
    // ([`STRING_FAULT`]); the backend builds the `String`, which needs `std/runtime/memory`.
    //
    // `always`, because the float formatter's `asciiStr` builds its digits with
    // `stringFromBytes`, the only route from bytes to a `String`, and the formatter
    // enters after the mention scan. See [`RtModule::always`].
    RtModule {
        spec: "std/text",
        prefix: "text$",
        desugared: &[],
        always: true,
        global: true,
        entries: Entries::Named(&[STRING_FAULT]),
    },
    // The float formatter. Desugared, because `@str` is type-directed and only
    // its float case is a call. `print` formats a float without `@str`, so it
    // links the module too. Nearly every program links it, and only one that
    // writes a float takes its functions ([`CALLED_FOR`]).
    RtModule {
        spec: "std/numbers",
        prefix: "num$",
        desugared: &["@str", "print"],
        always: false,
        global: true,
        entries: Entries::Named(&[F64_STR, F32_STR]),
    },
    // The run queue, in every program that waits: such a program imports
    // `std/task`, whose `sleep` waits for a timer, or mentions a host operation
    // through the std module that declares it. The emitter calls its queue by
    // these spellings.
    RtModule {
        spec: TASK_SPEC,
        prefix: TASK_PREFIX,
        desugared: &WAITS,
        always: false,
        global: true,
        entries: Entries::Named(&[
            "task$taskBegin",
            "task$taskSettle",
            "task$taskFinish",
            "task$taskResult",
            "task$wake",
            "task$taskTrapped",
            "task$regionSwap",
            "task$regionClose",
            "task$regionCarry",
            "task$waitOn",
            "task$delivery",
            "task$payloadOf",
            "task$taskUnowned",
            "task$mainEnd",
            "task$exitDue",
            "task$taskFork",
            "task$taskForked",
            "task$taskHold",
            "task$waitFor",
        ]),
    },
    // The runs of a loop's turns, in a program that links `std/gpu/kernels`.
    RtModule {
        spec: TURNS_SPEC,
        prefix: "turns$",
        desugared: &[TURNS_LANDED],
        always: false,
        global: true,
        entries: Entries::Named(&TURNS_CALLS),
    },
    // The regions with an allocator, in every program that opens one or writes one.
    RtModule {
        spec: PLACES_SPEC,
        prefix: PLACES_PREFIX,
        desugared: &[PLACES_OPEN, PLACES_OPEN_ELSE, PLACES_ATTEMPT, PLACES_UNSET],
        always: false,
        global: true,
        entries: Entries::Named(&[
            PLACES_OPEN,
            PLACES_OPEN_ELSE,
            PLACES_ATTEMPT,
            PLACES_UNSET,
            PLACES_ABANDON,
            PLACES_CLOSE,
            PLACES_ALLOCATE,
            PLACES_RELEASE,
        ]),
    },
    // The backtracking search, in every program that holds a `=~` over a pattern no
    // DFA matches: the emitter calls its whole match by the reserved spelling.
    RtModule {
        spec: REGEX_SPEC,
        prefix: "regex$",
        desugared: &[crate::gen::REGEX_ISLAND],
        always: false,
        global: false,
        entries: Entries::Named(&[crate::regex::BACKTRACK_MATCH]),
    },
    // What a marked `test` block calls first. `vyrn test` calls the entries.
    RtModule {
        spec: "std/test",
        prefix: "test$",
        desugared: &[PLANNING, PLAN_WITH],
        always: false,
        global: true,
        entries: Entries::Named(&[PLANNING, PLAN_WITH, PLAN_BEGIN, PLAN_TEXT]),
    },
    // The values of a property test. What its generator writes calls it, and so does
    // `vyrn test`.
    RtModule {
        spec: "std/test/values",
        prefix: VALUES_PREFIX,
        desugared: &[],
        always: false,
        global: true,
        entries: Entries::Every,
    },
    // The file system, in a program that imports it.
    RtModule {
        spec: "std/files",
        prefix: "fs$",
        desugared: &[],
        always: false,
        global: true,
        entries: Entries::Named(&[]),
    },
    RtModule {
        spec: "std/env",
        prefix: "env$",
        desugared: &[],
        always: false,
        global: true,
        entries: Entries::Named(&[]),
    },
    RtModule {
        spec: "std/crypto",
        prefix: "crypto$",
        desugared: &[],
        always: false,
        global: true,
        entries: Entries::Named(&[]),
    },
    // The runtime, in every program. `std/runtime/memory` enters as `std/runtime`'s import;
    // its row only names its prefix. The emitter's calls are [`RUNTIME_CALLS`],
    // whose rows carry their signatures.
    RtModule {
        spec: RUNTIME_SPEC,
        prefix: RUNTIME_PREFIX,
        desugared: &[],
        always: true,
        global: true,
        entries: Entries::Named(&[]),
    },
    RtModule {
        spec: MEM_SPEC,
        prefix: MEM_PREFIX,
        desugared: &[],
        always: false,
        global: true,
        entries: Entries::Named(&[]),
    },
    RtModule {
        spec: ADDRESS_SPEC,
        prefix: ADDRESS_PREFIX,
        desugared: &[],
        always: false,
        global: true,
        entries: Entries::Named(&[]),
    },
];

/// The reserved spellings of the functions of `std/test` that a marked `test`
/// block and `vyrn test` call.
pub const PLANNING: &str = "test$planning";
pub const PLAN_WITH: &str = "test$planWith";
pub const PLAN_BEGIN: &str = "test$planBegin";
pub const PLAN_TEXT: &str = "test$planText";

/// The reserved spellings of `std/numbers`'s float formatters, one a width, reached from
/// `@str` and `print`. `the_float_formatter_is_std_nums` checks them against the table.
///
/// Not a route: a route renames a whole builtin, and only the float case of
/// `@str` is a call.
pub const F64_STR: &str = "num$f64Str";
pub const F32_STR: &str = "num$f32Str";

/// The functions of other modules than `std/runtime` that the emitter calls only for what some
/// names spell, each with its module's prefix and those names. A program that writes a float type,
/// or a literal of it, in no module has no value to format, and one that builds no `String` of
/// bytes has none to check.
const CALLED_FOR: &[(&str, &str, &[&str])] = &[
    ("num$", F64_STR, &["Float64"]),
    ("num$", F32_STR, &["Float32"]),
    ("text$", STRING_FAULT, &BYTES_CHECKED),
];

/// The reserved spelling of `std/text`'s byte check, the one statement of what a
/// `String` may hold, reached from `stringFromBytes`. It answers 0 for bytes that
/// can be a `String` and 1 for bytes that are not UTF-8, which
/// [`crate::trap::io`]'s `butf8` words.
///
/// Not a route: the build of the `String` allocates and stays in the backend,
/// behind `std/runtime/memory`'s fence. `the_string_check_is_std_texts` checks the spelling.
pub const STRING_FAULT: &str = "text$stringFault";

/// The functions a call of the builtin `name` may run, in their reserved
/// spellings: the one a generator host calls ([`routed_builtin`]). An
/// intrinsic answers to its linked name and to the spelling its module
/// declares, which is what a call reads before the link renames it.
fn routes_of(name: &str) -> impl Iterator<Item = &'static str> + use<'_> {
    // Every name a program spells asks, so the intrinsics are listed by each
    // of their spellings once: the routes sorted by spelling, and where those
    // of one spelling stand.
    type Ops = (
        Vec<(&'static str, &'static str)>,
        crate::hash::QuickMap<&'static str, std::ops::Range<usize>>,
    );
    static OPS: std::sync::OnceLock<Ops> = std::sync::OnceLock::new();
    let (routes, at) = OPS.get_or_init(|| {
        let all = crate::prelude::intrinsic_ops();
        let mut routes = Vec::with_capacity(all.len() * 6);
        for o in all {
            let (plain, member) = (unprefixed(o.name), crate::types::impl_method_member(o.name));
            let plain = Some(plain).filter(|n| *n != o.name);
            let member = member.filter(|n| *n != o.name && Some(*n) != plain);
            for n in [Some(o.name), plain, member].into_iter().flatten() {
                let of = o.route(false).into_iter().chain(o.gen_route);
                routes.extend(of.map(|r| (n, r)));
            }
        }
        routes.sort_by_key(|(n, _)| *n);
        let mut at: crate::hash::QuickMap<&str, std::ops::Range<usize>> = Default::default();
        at.reserve(routes.len());
        for (i, (n, _)) in routes.iter().enumerate() {
            at.entry(n).or_insert(i..i).end = i + 1;
        }
        (routes, at)
    });
    let row = crate::prelude::builtin(name).into_iter();
    (row.filter_map(|b| b.gen_route))
        .chain((at.get(name).into_iter()).flat_map(|r| routes[r.clone()].iter().map(|(_, r)| *r)))
}

/// A reserved spelling as its module declares it: `runtime$argsV` is `argsV`.
fn unprefixed(name: &str) -> &str {
    name.split_once('$').map_or(name, |(_, n)| n)
}

/// Returns the reserved spelling a routed builtin's call becomes, or `None` for
/// a name no runtime module implements. A generator host takes the row's
/// generation twin, which reads the resource through the loader's resolver
/// (`vyrn_gen.read`) rather than WASI.
pub fn routed_builtin(name: &str, gen_host: bool) -> Option<&'static str> {
    if let Some(o) = crate::prelude::intrinsic_op(name) {
        return o.route(gen_host);
    }
    crate::prelude::builtin(name)?
        .gen_route
        .filter(|_| gen_host)
}

/// The generator that writes the intrinsic `name` for each type argument.
pub fn written_by(name: &str) -> Option<&'static str> {
    match crate::prelude::intrinsic_op(name)?.spec {
        crate::prelude::Spec::Written(g) => Some(g),
        _ => None,
    }
}

/// Returns the function a builtin call calls where its argument's type or name
/// names the callee, and the arguments it hands on; `None` for any other call.
/// `ty_of` answers an argument's static type.
///
/// `contractOf(C)` calls the entry `vyrn-genwasm` appends for `C` and hands on
/// nothing. `toJson(x)` calls what [`JSON_ENCODERS`] wrote for `x`'s type, and
/// `fromJson<T>(s)` what [`JSON_DECODERS`] wrote for `T`; so do [`VALIDATORS`] and [`written_by`]. The builder and the
/// emitter treat it as a call only where the program declares it.
pub fn routed_callee<'e>(
    name: &str,
    type_args: &[Arg],
    args: &'e [Expr],
    ty_of: impl FnOnce(&Expr) -> Option<Type>,
) -> Option<(String, &'e [Expr])> {
    match (name, type_args, args) {
        ("contractOf", _, [Expr::Var { name: c, .. }]) => {
            Some((crate::checker::gen_entry_contract_of(c), &[]))
        }
        ("toJson", _, [a]) => Some((crate::gen::derived_name(JSON_ENCODERS, &ty_of(a)?), args)),
        ("fromJson", [Arg::Type(t)], [_]) => {
            Some((crate::gen::derived_name(JSON_DECODERS, t), args))
        }
        (_, [Arg::Type(t)], _) => {
            let g = match VALIDATORS.iter().find(|(n, _)| *n == name) {
                Some((_, g)) => g,
                None => written_by(name)?,
            };
            Some((crate::gen::derived_name(g, t), args))
        }
        _ => None,
    }
}

/// Returns every generated module reachable from the root, as `(banner, source, spans)` in
/// load order: its text as the load wrote it and its span table. Runs the whole load, cache
/// included, and discards the link. A module analyzes as the load saw it when its source
/// loads under its banner with [`LoadOptions::root_spans`] set to its spans.
pub fn generated_modules(
    root_source: &str,
    root_path: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Result<Vec<(String, String, std::sync::Arc<[SpanRow]>)>, Vec<Diagnostic>> {
    let (modules, ..) =
        load_modules(root_source, root_path, opts, resolver, engine).map_err(|(d, _)| d)?;
    Ok(modules
        .into_iter()
        .filter_map(|m| Some((m.key, m.generated?.source, m.spans.as_deref()?.into())))
        .collect())
}

/// Loads `root_source` (read from `root_path`) and every module it imports
/// transitively, and links them into one [`Program`]. `engine` runs each
/// generator import; with `None`, each one fails.
///
/// # Errors
///
/// Returns every diagnostic found so far; each carries its file in
/// [`Diagnostic::file`].
pub fn load(
    root_source: &str,
    root_path: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Result<Program, Vec<Diagnostic>> {
    let (loaded, _, _, _, pending) =
        load_with_origins(root_source, root_path, opts, resolver, engine);
    let program = loaded?;
    // No judgment answers here, so every scanned carrier stands.
    match pending.and_then(|p| crate::floor::decide(p, None)) {
        Some(d) => Err(vec![d]),
        None => Ok(program),
    }
}

/// The warnings of a load that succeeds, in module-entry order.
pub type Warnings = Vec<Diagnostic>;

/// Like [`load`], and also returns the origin maps of every generated
/// module reachable from the root, the load's warnings, its module graph, and
/// the floor's decision when the outermost load of an artifact could not make it
/// ([`crate::floor::decide`]).
///
/// The maps come back whether or not the load succeeds: they are a line-scan of
/// each generated text, so a `.vyx` whose template fails to lex still maps its
/// lines. The returned diagnostics are already remapped. A failed load
/// returns no warnings. The graph is the one [`module_graph`]
/// derives; the symbol indexer needs it for `import * as ns`, and rebuilding it
/// there would run a second whole load on every keystroke.
pub fn load_with_origins(
    root_source: &str,
    root_path: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> (
    Result<Program, Vec<Diagnostic>>,
    crate::origin::OriginMaps,
    Warnings,
    ModuleGraph,
    Option<crate::floor::Pending>,
) {
    let read_parse = crate::prof::phase("load: read+parse+resolve");
    let loaded = load_modules(root_source, root_path, opts, resolver, engine);
    crate::pack::save();
    drop(read_parse);
    match loaded {
        Err((diags, origins)) => (Err(diags), origins, Vec::new(), Vec::new(), None),
        Ok((modules, root_key, origins, warnings, pending, seen)) => {
            let _p = crate::prof::phase("load: link");
            let graph = graph_of(&modules);
            let lazy = lazy_modules(&modules, &root_key, opts);
            let linked = link(modules, &root_key, &lazy, opts).map(|mut p| {
                member_clauses(&mut p);
                member_effects(&mut p);
                p.expansions = opts.expansions.another();
                p.session = crate::session::SessionRef(opts.session.clone());
                p.seen = seen;
                crate::held::mark(&mut p, &opts.held);
                p
            });
            match linked {
                Ok(p) => (Ok(p), origins, warnings, graph, pending),
                Err(diags) => {
                    let (diags, origins) = failed(diags, origins);
                    (Err(diags), origins, warnings, graph, pending)
                }
            }
        }
    }
}

/// Gives an impl member, and each parameter of one, that states no `effects` clause its
/// protocol member's. So its body is held to the member's, and a call of either holds a
/// function to the parameter's.
fn member_effects(p: &mut Program) {
    let mut bounds: HashMap<String, &MethodSig> = HashMap::new();
    for imp in &p.impls {
        let Some(decl) = p.protocols.iter().rev().find(|d| d.name == imp.protocol) else {
            continue;
        };
        for sig in &decl.methods {
            if !sig.effects.is_empty() || sig.param_effects.iter().any(Option::is_some) {
                bounds.extend(imp.member(&sig.name).map(|n| (n, sig)));
            }
        }
    }
    for f in &mut p.functions {
        let Some(sig) = bounds.get(f.name.as_str()) else {
            continue;
        };
        let own = f.params.iter_mut().skip(usize::from(sig.recv.is_some()));
        for (p, most) in own.zip(&sig.param_effects) {
            p.effects = p.effects.take().or_else(|| most.clone());
        }
        if f.effects.is_empty() {
            f.effects.clone_from(&sig.effects);
        }
    }
}

/// Gives each impl member its protocol member's clause as a result clause, in
/// the impl's parameter names, conjoined to one the member writes. A body is
/// then held to it like any result clause, and a caller reads it. A prelude
/// protocol's clause stays with the prelude's tables.
fn member_clauses(p: &mut Program) {
    let mut clauses: HashMap<String, (&MethodSig, Rules)> = HashMap::new();
    for imp in &p.impls {
        let Some(decl) = p.protocols.iter().rev().find(|d| d.name == imp.protocol) else {
            continue;
        };
        for sig in decl.methods.iter().filter(|m| m.clause.is_some()) {
            let Some(name) = imp.member(&sig.name) else {
                continue;
            };
            clauses.insert(name, (sig, sig.clause.clone().expect("filtered")));
        }
    }
    let fns = (p.functions.iter_mut()).chain(p.intrinsics.iter_mut().flatten());
    for f in fns {
        let Some((sig, c)) = clauses.remove(f.name.as_str()) else {
            continue;
        };
        let c = member_clause(sig, c, f);
        f.ret_clause = Rules::join(Some(c), f.ret_clause.take());
    }
}

/// The clause `c` of the protocol member `sig`, in the parameter names of the
/// impl member `f`.
pub(crate) fn member_clause(sig: &MethodSig, mut c: Rules, f: &Function) -> Rules {
    let declared = (sig.recv.iter().map(|_| "self")).chain(sig.names.iter().map(String::as_str));
    let names: HashMap<&str, String> = std::iter::zip(declared, &f.params)
        .map(|(d, g)| (d, g.name.to_string()))
        .collect();
    crate::project::walk_bare(&mut c, &mut |e| {
        if let Expr::Var { name, .. } = e {
            if let Some(to) = names.get(name.as_str()) {
                *name = to.clone();
            }
        }
    });
    c
}

/// `(module key, resolved import targets, generated module)` per loaded module.
pub type ModuleGraph = Vec<(String, Vec<String>, Option<GenModule>)>;

/// A generated module: its text, and what that text depends on, which stands for the
/// file its banner key does not have.
#[derive(Debug, Clone)]
pub struct GenModule {
    pub source: String,
    pub inputs: GenDeps,
    /// [`crate::gen::Written::grammars`].
    pub grammars: Vec<String>,
    /// [`crate::gen::Written::islands`].
    pub islands: Vec<Island>,
}

/// What a generation's output depends on: each input its run read and each source of
/// its generator, with the content's hash ([`ABSENT`] for an input that was absent).
/// It is flat: a generated module in the generator's closure gives its own.
pub type GenDeps = Rc<[(String, String)]>;

/// The floor's [`crate::floor::Graph`] for a linked load: every module the
/// artifact contains, including a generator's output and the runtime
/// modules a desugar injects, which no resolver can read.
fn floor_graph(modules: &mut [Module]) -> crate::floor::Graph {
    let declared = (modules.iter())
        .flat_map(|m| crate::floor::declared_carriers(&m.program))
        .collect();
    modules
        .iter_mut()
        .map(|m| {
            (
                m.key.clone(),
                m.import_targets.clone(),
                crate::floor::carried(&mut m.program, &declared),
            )
        })
        .collect()
}

/// The floor's graph and the load's root key, for `vyrn why --capability`.
///
/// It is the graph the check walks ([`floor_graph`]), so the report sees a
/// capability only a generated module carries (a client stub's `vyrnRpcCall`
/// `extern`). The caller arms the refusing policies: `vyrn why` clears
/// `opts.audience` and `opts.artifacts` to get the graph instead of the
/// objection.
pub fn capability_graph(
    root_source: &str,
    root_path: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Result<(crate::floor::Graph, String), Vec<Diagnostic>> {
    let (mut modules, root_key, ..) =
        load_modules(root_source, root_path, opts, resolver, engine).map_err(|(d, _)| d)?;
    Ok((floor_graph(&mut modules), root_key))
}

fn graph_of(modules: &[Module]) -> ModuleGraph {
    modules
        .iter()
        .map(|m| (m.key.clone(), m.import_targets.clone(), m.generated.clone()))
        .collect()
}

/// Returns the grammar the module `spec` states, as `importer` resolves it: the
/// first grammar whose parser a generator wrote for one of the module's imports
/// ([`crate::gen::Written::grammars`]). `None` when it writes no parser, and the load's
/// diagnostics when it does not load.
pub fn grammar_of(
    importer: &str,
    spec: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Result<Option<String>, Vec<Diagnostic>> {
    let at_importer = |e| vec![Diagnostic::error(0, 0, "load", e)];
    let key = resolve_spec(spec, importer, opts).map_err(at_importer)?;
    let source = resolver.read(&key).map_err(at_importer)?;
    let graph = module_graph(&source, &key, opts, resolver, engine).0;
    let graph = graph.map_err(|ds| -> Vec<_> {
        // The module is the root of its load, and not the file the caller checks.
        let named = |d: Diagnostic| Diagnostic {
            file: d.file.or_else(|| Some(key.clone())),
            ..d
        };
        ds.into_iter().map(named).collect()
    })?;
    let of = |k: &String| graph.iter().find(|(m, ..)| m == k);
    let targets = of(&key).map_or(&[][..], |(_, targets, _)| targets);
    let stated = |t| of(t)?.2.as_ref()?.grammars.first().cloned();
    Ok(targets.iter().find_map(stated))
}

/// Returns every module reachable from the root, with the load's warnings, and
/// links nothing. A generated module carries its source, since no resolver can
/// read a banner key. A failed load returns no warnings, as [`load_with_origins`].
pub fn module_graph(
    root_source: &str,
    root_path: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> (Result<ModuleGraph, Vec<Diagnostic>>, Warnings) {
    match load_modules(root_source, root_path, opts, resolver, engine) {
        Ok((modules, _, _, warnings, ..)) => (Ok(graph_of(&modules)), warnings),
        Err((diags, _)) => (Err(diags), Vec::new()),
    }
}

/// Loads every module reachable from the root, and returns them with the root
/// key, the origin maps and the warnings.
///
/// A generated module's map is built when the module is entered, from its text
/// alone, so a module that fails to lex or parse still has one. The
/// error path remaps through [`crate::origin::OriginMaps::remap`]. An error on a
/// line no directive governs keeps its generated location and the note.
#[allow(clippy::type_complexity)]
fn load_modules(
    root_source: &str,
    root_path: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Result<
    (
        Vec<Module>,
        String,
        crate::origin::OriginMaps,
        Vec<Diagnostic>,
        Option<crate::floor::Pending>,
        Seen,
    ),
    (Vec<Diagnostic>, crate::origin::OriginMaps),
> {
    // A module of std that is the root is the one its siblings import: one file, one key.
    let root_key = match std_root_module(root_path, opts) {
        Some((std, module)) => normalize(&format!("{std}/{module}.vyrn")),
        None => normalize(root_path),
    };
    let paged = (opts.artifacts.as_ref())
        .and_then(|m| m.artifact_for(&root_key))
        .filter(|a| a.target == crate::artifacts::Target::Browser)
        .map(|_| LoadOptions {
            runs: Runs::Page,
            ..opts.clone()
        });
    let opts = paged.as_ref().unwrap_or(opts);
    let mut w = Work {
        modules: Vec::new(),
        states: HashMap::new(),
        identities: HashMap::new(),
        origins: crate::origin::OriginMaps::new(),
        warnings: Vec::new(),
        stack: Vec::new(),
        real_paths: HashMap::new(),
        inputs: HashMap::new(),
        checked: Vec::new(),
        unlinked: BTreeMap::new(),
        // A generator's own load is one of those the outermost runs side by side.
        ahead: (opts.nest.depth == 0 && !gen_cache_off() && crate::par::threads() > 1)
            .then(|| root_source.to_string()),
        missed: HashSet::new(),
    };

    fn visit(
        key: &str,
        source: Option<&str>,
        generated: Option<(&Generated, (usize, usize))>,
        opts: &LoadOptions,
        resolver: &dyn ModuleResolver,
        engine: Option<&crate::gen::GenEngine>,
        w: &mut Work,
        root_key: &str,
    ) -> Result<(), Vec<Diagnostic>> {
        match w.states.get(key) {
            Some(true) => return Ok(()), // already loaded
            Some(false) => {
                let cycle: Vec<&str> = w.stack.iter().map(|s| s.as_str()).collect();
                return Err(vec![refuse!(
                    "load",
                    0,
                    0,
                    ImportCycle,
                    cycle = cycle.join(" -> "),
                    key
                )]);
            }
            None => {}
        }
        w.states.insert(key.to_string(), false);
        w.stack.push(key.to_string());

        let _read = crate::prof::phase("read");
        let text = match source {
            Some(t) => t.to_string(),
            None => resolver
                .read(key)
                .map_err(|e| vec![refuse!("load", 0, 0, CannotLoad, key, why = e)])?,
        };
        drop(_read);
        crate::prof::read_lines(&text);
        let is_root = key == root_key;
        let hash = text_hash(&text);

        // The generator call's line and column in the importer.
        let (generated, call) = (generated.map(|(g, _)| g), generated.map(|(_, at)| at));
        let written = generated.map(|g| &g.written);
        let spans: Option<Rc<[SpanRow]>> = match written {
            Some(g) => Some(Rc::from(g.spans.as_slice())),
            None => (opts.root_spans.as_deref())
                .filter(|_| is_root)
                .map(Rc::from),
        };
        // A generated module's errors show where its span table says, and its
        // reports are diagnostics at the generator's severity.
        if let Some(g) = written {
            let importer = generated_importer(key).unwrap_or(key);
            let ctx = crate::origin::Context {
                importer_dir: dir_of(importer),
                project: project_dir(opts, root_key),
            };
            w.origins.add_spans(key, &text, &g.spans, &ctx);
            // A page is generated twice and a generator can be re-entered, so
            // de-duplicate on file, place and message, never on the banner.
            let mut errors: Vec<Diagnostic> = Vec::new();
            for r in &g.reports {
                let gen_line = 1 + text[..r.offset].matches('\n').count();
                let call = call.map(|at| (importer, at));
                let Some(d) = crate::origin::report(key, gen_line, &r.line, &ctx, call) else {
                    continue;
                };
                let seen = |list: &[Diagnostic]| {
                    let place = |w: &Diagnostic| (w.line, w.col);
                    list.iter().any(|w| {
                        w.file == d.file && place(w) == place(&d) && w.message == d.message
                    })
                };
                match d.severity {
                    // A generator's error fails the load, reported here so it
                    // keeps the anchor the generator gave.
                    crate::diagnostics::Severity::Error => {
                        if !seen(&errors) {
                            errors.push(d);
                        }
                    }
                    crate::diagnostics::Severity::Warning => {
                        if !seen(&w.warnings) {
                            w.warnings.push(d);
                        }
                    }
                }
            }
            if !errors.is_empty() {
                return Err(errors);
            }
            let read = |file: &str| resolver.read(file).ok();
            for d in crate::classes::warnings(&text, &ctx, &read) {
                let seen = (w.warnings.iter())
                    .any(|x| x.file == d.file && x.line == d.line && x.message == d.message);
                if !seen {
                    w.warnings.push(d);
                }
            }
        }

        // A `.json` module is a JSON Schema document: synthesize validated type
        // declarations from it instead of parsing Vyrn. It imports
        // nothing.
        if key.ends_with(".json") {
            let decls = crate::schema::synthesize(&text, None, key)
                .map_err(|e| vec![Diagnostic::error(0, 0, "load", e)])?;
            let mut module = Module {
                key: key.to_string(),
                program: Program {
                    imports: Vec::new(),
                    type_decls: decls,
                    intrinsic_types: Vec::new(),
                    functions: Vec::new(),
                    intrinsics: None,
                    protocols: Vec::new(),
                    contracts: Vec::new(),
                    impls: Default::default(),
                    globals: Vec::new(),
                    tests: Vec::new(),
                    benches: Vec::new(),
                    theorems: Vec::new(),
                    lemmas: Vec::new(),
                    swaps: Vec::new(),
                    theorem_imports: Default::default(),
                    logic: None,
                    module_to: Default::default(),
                    module_to_line: 0,
                    instance_state: std::sync::Arc::default(),
                    keyed: false,
                    anys: Default::default(),
                    heads: Default::default(),
                    words: Vec::new(),
                    units: 0,
                    host: Host::default(),
                    module_hashes: BTreeMap::new(),
                    expansions: Default::default(),
                    spellings: Default::default(),
                    orders: Default::default(),
                    param_orders: Default::default(),
                    proved: Default::default(),
                    proved_impls: Default::default(),
                    reflectors: Default::default(),
                    given: Default::default(),
                    session: Default::default(),
                    lazy: None,
                    entered: Box::default(),
                    seen: Default::default(),
                    unclosed: Default::default(),
                    islands: Default::default(),
                    homes: Default::default(),
                },
                import_targets: Vec::new(),
                generated: None,
                spans: None,
                injected: None,
                hash: None,
                refs: Rc::default(),
                gen_refs: Rc::default(),
                cut: None,
                unclosed: false,
                joins: None,
                type_calls: HashSet::new(),
                linked_by: None,
            };
            module.refs = Rc::new(program_ref_names(&module.program));
            w.modules.push(module);
            w.stack.pop();
            w.states.insert(key.to_string(), true);
            return Ok(());
        }
        let (mut program, parsed) = match skims(key, root_key, opts) {
            true => interface_parse(key, &text, &hash, root_key, opts, resolver)?,
            false => module_parse(key, &text, &hash, root_key, opts)?,
        };
        if opts.nest.depth == 0 {
            breaks_laws(key, root_key, &program, opts, resolver)?;
        }

        // Module state is legal in any module: module-private, one
        // instance per process, initialized in linker order, never exported.

        // Attribute decls to this module. The root stays `None`.
        if !is_root {
            let key = Name::from(key);
            for slot in decl_modules_mut(&mut program) {
                *slot = Some(key.clone());
            }
        }
        let cut = match &parsed.bodies {
            Some(b) => b.settle(&mut program, key, root_key, opts)?,
            None => false,
        };

        // Stamp every `panic` with its file and line, and every quote part with
        // its author, here: the parser knows neither file nor key, and every
        // later stage clones bodies (a projection into its access site, a
        // generic per instantiation).
        //
        // After the parse cache: two files with identical text share one parse,
        // and must not share one file name. A std module's own load writes the
        // rows its importers read, so it names its sites as they do.
        let site_root = match opts.nest.writing.last() {
            Some(w) if w == root_key => "",
            _ => root_key,
        };
        let site = site_file(key, site_root, opts.std_root.as_deref());
        stamp_sites(&mut program, &site, key);

        // An import from an ambient sum's home (`crate::sums::exports`) binds
        // nothing for the sum's type and variants, which every program names.
        // Recognize the specifier before file resolution, so the sums are
        // never shadowed; refuse `import * as`, since `r.Ok` would be a second
        // spelling; drop the sum's names, and the import where no other is left.
        let mut idx = 0;
        while idx < program.imports.len() {
            let imp = &mut program.imports[idx];
            let ImportSource::Path(spec) = &imp.source else {
                idx += 1;
                continue;
            };
            if crate::sums::exports(spec).is_none() {
                idx += 1;
                continue;
            }
            if imp.namespace.is_some() {
                let rule = rule!(ImportNamespaceBuiltin, spec);
                return Err(vec![load_error(key, root_key, imp.line, rule)]);
            }
            let sum = |n: &str| crate::sums::exports(spec).is_some_and(|mut e| e.any(|x| x == n));
            imp.names.retain(|n| !sum(&n.original));
            if imp.names.is_empty() {
                program.imports.remove(idx);
            } else {
                idx += 1;
            }
        }

        // Resolve and load path imports depth-first. Generator imports run in a
        // second pass, once every path-imported module, the generator's own
        // included, is loaded.
        let mut import_targets: Vec<Option<String>> = vec![None; program.imports.len()];
        for (i, imp) in program.imports.iter().enumerate() {
            if let ImportSource::Path(path) = &imp.source {
                let base = spec_base(
                    key,
                    spans.as_deref().map(|rows| (rows, text.as_str())),
                    imp.source_at,
                );
                let target = resolve_spec(path, base, opts).map_err(|e| {
                    vec![in_module(
                        Diagnostic::error(imp.line, 0, "load", e),
                        key,
                        root_key,
                    )]
                })?;
                // An import may not widen audience. Checked before the
                // target is visited, so the first illegal edge is the one reported.
                if let Some(d) = audience_objection(key, &target, imp.line, opts, &mut w.real_paths)
                {
                    return Err(vec![in_module(d, key, root_key)]);
                }
                let left_out = (!w.states.contains_key(&target))
                    .then(|| {
                        let held = (key, &*parsed, &program);
                        let hand = written.is_none();
                        let read = (&mut w.real_paths, &mut w.inputs);
                        unlinked_import(imp, &target, held, hand, root_key, opts, resolver, read)
                    })
                    .flatten();
                match left_out {
                    Some(found) => {
                        w.unlinked.insert(target.clone(), found);
                    }
                    None => visit(&target, None, None, opts, resolver, engine, w, root_key)
                        .map_err(|diags| {
                            no_std_module(path, imp, &target, &parsed.refs, &diags, opts, resolver)
                                .map_or(diags, |rule| {
                                    let d = Diagnostic::refusal(imp.line, imp.col, "load", rule);
                                    vec![in_module(d, key, root_key)]
                                })
                        })?,
                }
                import_targets[i] = Some(target);
            }
        }
        // Generator imports: run each generator, synthesize the
        // module, and visit it. Calls whose path arguments resolve alike share
        // one module; an exact repeat dedups on `gen_key` and does
        // not re-run.
        // A call that fails does not hide the errors of the next one.
        let mut failed: Vec<Diagnostic> = Vec::new();
        for (i, imp) in program.imports.iter().enumerate() {
            let ImportSource::Generator { name, args, line } = &imp.source else {
                continue;
            };
            let depth = w.stack.len();
            let run = (|| {
                // An edit leaves the calls of few generators to run, and finding
                // the rest reads every module. More say that most may miss.
                if let (Some(text), Some(shared)) = (&w.ahead, resolver.shared()) {
                    let call = ahead::Call::of(imp, (key, &program), &import_targets)
                        .filter(|c| !c.stored(root_key, opts, resolver, &mut w.inputs));
                    if let Some(call) = call {
                        w.missed.insert(call.target().to_string());
                        if w.missed.len() > ahead::FEW {
                            ahead::run((root_key, text), opts, shared, engine);
                            w.ahead = None;
                        }
                    }
                }
                let bound = bound_target(&program, &import_targets, name);
                // A name this module did not import reads any loaded module, so
                // the module another import left out loads here.
                if bound.is_none()
                    && !(w.modules.iter()).any(|m| {
                        exported_gen(&m.program, name).is_some() || gen_row(m, name).is_some()
                    })
                {
                    let left_out = (w.unlinked.iter())
                        .find(|(k, g)| gen_fn(g, name).is_some() && !w.states.contains_key(*k))
                        .map(|(k, _)| k.clone());
                    if let Some(target) = left_out {
                        visit(&target, None, None, opts, resolver, engine, w, root_key)?;
                    }
                }
                let home = (bound.and_then(|t| w.unlinked.get_key_value(t)))
                    .and_then(|(k, g)| Some((k.as_str(), gen_fn(g, name)?.clone())))
                    .or_else(|| {
                        (w.modules.iter())
                            .find_map(|m| Some((m.key.as_str(), module_gen(m, name)?)))
                    });
                let (gen_key, generated) = run_generator(
                    key,
                    name,
                    args,
                    *line,
                    opts,
                    resolver,
                    engine,
                    home,
                    &w.states,
                    &mut w.identities,
                    (&mut w.inputs, &mut w.checked),
                    root_key,
                )?;
                // A generator import is an import, and the audience rule decides
                // it too. The generated module's audience is its input file's, or
                // the mounting root's when the input declares none, so a `.vyx`
                // under `server/` mounted from the client root widens here.
                if let Some(d) = audience_objection(key, &gen_key, *line, opts, &mut w.real_paths) {
                    return Err(vec![in_module(d, key, root_key)]);
                }
                if let Some(mut g) = generated {
                    // An island's declarations join the written module only where
                    // this module spells one of their names, so a program that
                    // names no island pays nothing for them.
                    let spelled = |n: &String| {
                        let qualified = |ns: &String| parsed.refs.contains(&format!("{ns}.{n}"));
                        imp.names.iter().any(|x| &x.original == n)
                            || imp.namespace.as_ref().is_some_and(qualified)
                    };
                    g.written.islands.retain(|i| i.names.iter().any(spelled));
                    if !g.written.islands.is_empty() {
                        g.written.source.push_str(vyrn_syntax::ISLAND_IMPORT);
                    }
                    for i in &g.written.islands {
                        g.written.source.push_str(&i.decls);
                    }
                    visit(
                        &gen_key,
                        Some(&g.written.source),
                        Some((&g, imp.source_at)),
                        opts,
                        resolver,
                        engine,
                        w,
                        root_key,
                    )?;
                }
                import_targets[i] = Some(gen_key);
                Ok(())
            })();
            if let Err(ds) = run {
                for key in w.stack.drain(depth..) {
                    w.states.remove(&key);
                }
                failed.extend(ds);
            }
        }
        if !failed.is_empty() {
            return Err(failed);
        }
        let import_targets: Vec<String> = import_targets
            .into_iter()
            .map(|t| t.expect("every import resolved"))
            .collect();
        let held = (text.as_str(), &mut program, &import_targets[..]);
        annotate(key, held, opts, resolver, engine, w, root_key, visit)?;

        w.stack.pop();
        w.states.insert(key.to_string(), true);
        w.modules.push(Module {
            key: key.to_string(),
            program,
            import_targets,
            // A root given its span table is a generated module's text, which no
            // resolver reads: the module holds it, as a generation's does.
            generated: match generated {
                Some(g) => Some(GenModule {
                    source: text.clone(),
                    inputs: g.inputs.clone(),
                    grammars: g.written.grammars.clone(),
                    islands: g.written.islands.clone(),
                }),
                None => spans.as_ref().map(|_| GenModule {
                    source: text.clone(),
                    inputs: Rc::from([]),
                    grammars: Vec::new(),
                    islands: Vec::new(),
                }),
            },
            spans,
            injected: None,
            hash: Some(hash),
            refs: parsed.refs.clone(),
            gen_refs: parsed.gen_refs.clone(),
            cut: cut.then(|| parsed.clone()),
            unclosed: false,
            joins: None,
            type_calls: HashSet::new(),
            linked_by: None,
        });
        Ok(())
    }

    if let Err(diags) = visit(
        &root_key,
        Some(root_source),
        None,
        opts,
        resolver,
        engine,
        &mut w,
        &root_key,
    ) {
        return Err(failed(diags, w.origins));
    }

    if let Some(root) = w.modules.iter_mut().find(|m| m.key == root_key) {
        root.program.keyed |= opts.held.keyed();
    }

    // The injected imports: a program that mentions a builtin in `RT_MODULES`
    // links that builtin's module although no import names it. Only on a
    // mention, so a program does not carry every runtime module.
    // `program_ref_names` is the scan `resolve_aliases` uses. Only the modules
    // loaded before this loop mention; an injected one does not.
    let mentioning = w.modules.len();
    // A `gen fn`'s mention counts where one may run or be checked: in a
    // generator's own load, in a load that gives no std body its stored row, and
    // beside a user's `gen fn`, test or bench.
    let gens = opts.nest.gen.is_some()
        || !(std_given(opts) || gives_unrun(opts))
        || (w.modules.iter())
            .filter(|m| !skims(&m.key, &root_key, opts))
            .any(|m| {
                let p = &m.program;
                p.functions.iter().any(|f| f.is_gen)
                    || !(p.tests.is_empty() && p.benches.is_empty())
            });
    let mentions = |m: &Module, b: &str| m.refs.contains(b) && (gens || !m.gen_refs.contains(b));
    for rt in RT_MODULES {
        let wanted = rt.always
            || (rt.desugared.iter())
                .any(|b| w.modules[..mentioning].iter().any(|m| mentions(m, b)));
        // A missing std root is not an error here: whoever needs the runtime
        // refuses at the call.
        let Ok(target) = resolve_spec(rt.spec, &root_key, opts) else {
            continue;
        };
        // `wanted` gates the fetch, never the marking below: a module the
        // program imports by hand is program-global too, and must take the
        // reserved spellings, or a hand-imported `std/json`'s `JStr` sits beside
        // a consumer's own `JStr`.
        if !wanted && (!rt.global || !w.states.contains_key(&target)) {
            continue;
        }
        // A spec can resolve against a root without that file, and `@str` and
        // `print` bring nearly every program here. Skip what cannot be read, so
        // a partial std tree (an in-memory or editor resolver) still loads a
        // program that formats no float. A present but broken module still fails.
        if !w.states.contains_key(&target) {
            let Ok(text) = resolver.read(&target) else {
                continue;
            };
            if let Err(diags) = visit(
                &target,
                Some(&text),
                None,
                opts,
                resolver,
                engine,
                &mut w,
                &root_key,
            ) {
                return Err(failed(diags, w.origins));
            }
        }
        // Marked after the visit, whether or not this load performed it: a hand
        // import takes the reserved spellings too, and `resolve_aliases` rewrites
        // its references with everything else.
        if let Some(m) = w.modules.iter_mut().find(|m| m.key == target) {
            m.injected = Some(rt.prefix);
            m.linked_by = Some(rt.spec);
        }
    }

    // A language type's home links on a mention ([`crate::prelude::TYPE_HOMES`]):
    // a `T.f(..)` head naming the type, or a dot call no loaded module
    // declares, which only a home can answer. An injected module mentions too:
    // `std/regex` calls `String.substring` by dot.
    let heads = home_mentions(&w.modules);
    if opts.nest.gen.is_some() {
        if let Ok(target) = resolve_spec(GEN_HOST.print.0, &root_key, opts) {
            if !w.states.contains_key(&target) {
                if let Ok(text) = resolver.read(&target) {
                    let text = Some(text.as_str());
                    if let Err(diags) = visit(
                        &target, text, None, opts, resolver, engine, &mut w, &root_key,
                    ) {
                        return Err(failed(diags, w.origins));
                    }
                }
            }
        }
    }
    for (ty, spec) in crate::prelude::TYPE_HOMES {
        if !heads.contains(ty) {
            continue;
        }
        let Ok(target) = resolve_spec(spec, &root_key, opts) else {
            continue;
        };
        let root_file = || same_file(&root_key, &target, opts, &mut HashMap::new());
        if !w.states.contains_key(&target) && !root_file() {
            let Ok(text) = resolver.read(&target) else {
                continue;
            };
            let text = Some(text.as_str());
            if let Err(diags) = visit(
                &target, text, None, opts, resolver, engine, &mut w, &root_key,
            ) {
                return Err(failed(diags, w.origins));
            }
        }
        if let Some(m) = w.modules.iter_mut().find(|m| m.key == target) {
            m.linked_by = Some(spec);
        }
    }

    let read = parse_reached(&mut w.modules, opts, resolver, &mut w.inputs);
    if let Err(diags) = read.and_then(|()| cite(&mut w.modules)) {
        return Err(failed(diags, w.origins));
    }

    // The floor. Last, so it walks everything the artifact links,
    // injected runtime modules included. It is a whole-artifact rule, because
    // no single import edge knows what the program needs.
    let mut pending = None;
    if let Some(map) = &opts.artifacts {
        let graph = floor_graph(&mut w.modules);
        // A row a judgment answers cannot be decided here: the judgment reads the
        // named core, which needs the checker's types. The load returns that
        // decision for its host to make after the check; every other row is
        // refused here.
        match crate::floor::objects(&graph, &root_key, map) {
            // A nested generator load is not the artifact; only the outermost
            // load may return a decision for the check that follows it.
            true if crate::floor::defers() && opts.nest.depth == 0 => {
                pending = Some(crate::floor::Pending {
                    graph,
                    root: root_key.clone(),
                    map: map.clone(),
                    origins: w.origins.clone(),
                });
            }
            _ => {
                if let Some(mut d) = crate::floor::objection(&graph, &root_key, map) {
                    if d.file.as_deref() == Some(root_key.as_str()) {
                        d.file = None;
                    }
                    return Err(failed(vec![d], w.origins));
                }
            }
        }
    }

    let seen = Seen::of(w.inputs);
    Ok((w.modules, root_key, w.origins, w.warnings, pending, seen))
}

/// A load's failure: every diagnostic remapped onto the input file a generator
/// synthesized it from. An ungoverned line keeps its generated
/// location.
fn failed(
    mut diags: Vec<Diagnostic>,
    origins: crate::origin::OriginMaps,
) -> (Vec<Diagnostic>, crate::origin::OriginMaps) {
    if !origins.is_empty() {
        for d in &mut diags {
            origins.remap(d);
        }
    }
    (diags, origins)
}

/// A generator's step budget and output-size cap.
pub(crate) const GEN_FUEL: u64 = 20_000_000;
pub(crate) const GEN_MAX_OUTPUT: usize = 4 * 1024 * 1024;

/// How deep nested generator loads may go. Far past any honest pipeline, and low
/// enough that the refusal is a diagnostic instead of a stack overflow.
const GEN_DEPTH_MAX: u32 = 32;

thread_local! {
    /// Each generation input's last content and its hash, by path; see
    /// [`current_input_hash`].
    static HASHES: std::cell::RefCell<HashMap<String, InputHash>> =
        std::cell::RefCell::new(HashMap::new());
}

/// One module text's parse, and the facts the loader reads from that text
/// alone.
struct Parsed {
    /// [`program_ref_names`] of the parsed program. No edit `visit` makes to a module
    /// (attribution, panic sites, the dropped `std/result` import) moves a
    /// reference name.
    refs: Rc<HashSet<String>>,
    /// The names of `refs` that only the bodies of an imported std module's
    /// `gen fn`s spell. Such a body runs in its generator's own load, so
    /// elsewhere its mention of a builtin links no runtime module.
    gen_refs: Rc<HashSet<String>>,
    /// The top-level functions an imported std module's parse cut: `program`
    /// holds an empty block for each, and an [`interface_parse`]'s leaves them
    /// out.
    bodies: Option<Bodies>,
    /// The identifiers of the cut bodies, and `.f` for each language type's
    /// function they spell after a `.`, or `T.f` ([`crate::parser::Skimmed::idents`]);
    /// empty for every other parse.
    mentions: Mentions,
}

/// [`Parsed::mentions`]: the names, sorted, each followed by a newline, as
/// one text an [`Interface`] entry reads whole.
#[derive(Clone, Default)]
struct Mentions(String);

impl Mentions {
    fn of(names: HashSet<String>) -> Mentions {
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort();
        Mentions(
            names
                .into_iter()
                .flat_map(|n| [n, "\n".to_string()])
                .collect(),
        )
    }

    fn iter(&self) -> std::str::Lines<'_> {
        self.0.lines()
    }

    /// A scan: only a generator import's names ask.
    fn contains(&self, name: &str) -> bool {
        self.iter().any(|l| l == name)
    }
}

/// The top-level functions with a body that an imported std module's parse
/// cut ([`skims`]): each one's declaration and body as text of the module,
/// which a load lexes and parses only where a spelling reaches it
/// ([`parse_reached`]).
struct Bodies {
    /// The module's text.
    source: Rc<str>,
    /// The method-form names the module answers to, which a body's and a
    /// declaration's parse read.
    answers: HashSet<String>,
    /// A line per row: the numbers [`Row::read`] reads, then its name and its
    /// type parameters, each after a space. The interface entry holds it.
    table: Rc<str>,
    /// By the line and column of the function's name.
    rows: Vec<Row>,
    /// The names the given bodies spell ([`Interface::spells`]), which every
    /// [`Body::Given`] of the module shares; empty in a [`module_parse`].
    names: std::sync::Arc<str>,
    /// Each given function the parse holds, a flattened impl method, by its
    /// index in the parse's functions, and the names its body spells as a
    /// range of `names`; empty in a [`module_parse`].
    given: Vec<(usize, std::ops::Range<usize>)>,
    /// The impl blocks the interface cut whole ([`deferred_blocks`]), each as
    /// its protocol and its member rows; empty in a [`module_parse`].
    deferred: Vec<(String, Vec<usize>)>,
    /// The theorems the interface cut whole ([`Interface::laws`]), which
    /// [`cite`] parses; empty in a [`module_parse`].
    laws: Box<str>,
}

/// One top-level function with a cut body.
struct Row {
    /// Its name and its type parameters, space-separated, as a range of
    /// [`Bodies::table`].
    names: std::ops::Range<usize>,
    gen: bool,
    exported: bool,
    /// The line and column of its declaration's first token.
    start: (usize, usize),
    /// The byte offset of that token in [`Bodies::source`]; the declaration
    /// runs from there to its body's `{`.
    from: usize,
    /// The byte offset past its last `}`: of its proof block where it has one,
    /// otherwise of its body.
    to: usize,
    /// The head `impl T {` of the block that declares it, as a byte range of
    /// [`Bodies::source`] from `impl` through `{`; empty for a top-level
    /// function. Its declaration parses only after the head.
    head: std::ops::Range<usize>,
    cut: Cut,
    /// The names its body spells, as a range of [`Bodies::names`], where it
    /// is given ([`is_given`]).
    given: Option<std::ops::Range<usize>>,
    /// Whether it has type parameters: it is given only where no written body
    /// reaches it ([`is_given_generic`]).
    generic: bool,
    /// Whether its body spells its module's mutable state, so it is given
    /// only where its module's closed entry names it ([`read_closed`]).
    stateful: bool,
}

/// A theorem an interface cut whole: a line of [`Interface::laws`].
struct Law<'a> {
    name: &'a str,
    /// The line and column its text starts at.
    at: (usize, usize),
    /// Its text, `theorem` or `export` to its `}`, as a byte range of the module's.
    span: std::ops::Range<usize>,
}

impl<'a> Law<'a> {
    /// What follows `theorem ` or `export theorem ` at the start of `text`.
    fn body(text: &str) -> Option<&str> {
        let own = text.strip_prefix("export ").unwrap_or(text);
        own.strip_prefix("theorem ")
    }

    /// The law of `t`, a theorem `text` declares at the top level; `None`
    /// where its place is not one the formatter gives, and it stays whole.
    fn of(t: &'a crate::ast::Theorem, text: &str, starts: &[usize]) -> Option<Law<'a>> {
        let start = *starts.get(t.line.checked_sub(1)?)?;
        let line = text[start..].lines().next()?;
        let last = *starts.get(t.end.0.checked_sub(1)?)?;
        let tail = text[last..].lines().next()?;
        let (end, close) = (tail.char_indices()).nth(t.end.1.checked_sub(2)?)?;
        let own = Law::body(line).is_some_and(|l| l.starts_with(t.name.as_str()));
        (own && close == '}').then(|| Law {
            name: t.name.as_str(),
            at: (t.line, 1),
            span: start..last + end + 1,
        })
    }

    fn render(&self) -> String {
        let (from, to) = (self.span.start, self.span.end);
        format!("{} {from} {to} {}\n", self.at.0, self.name)
    }

    /// Reads what [`Law::render`] wrote of `text`.
    fn read(line: &'a str, text: &str) -> Option<Law<'a>> {
        let mut words = line.split(' ');
        let mut num = || words.next()?.parse::<usize>().ok();
        let (at, from, to) = (num()?, num()?, num()?);
        let name = words.next()?;
        let whole = text.get(from..to)?;
        (Law::body(whole).is_some() && whole.ends_with('}')).then_some(Law {
            name,
            at: (at, 1),
            span: from..to,
        })
    }
}

/// One cut body.
struct Cut {
    /// The line and column of its function's name.
    at: (usize, usize),
    /// The line and column of its `{`.
    open: (usize, usize),
    /// Its text, `{` to `}`, as a byte range of [`Bodies::source`]. Only
    /// [`Bodies::of`] and [`Row::read`] build a cut, and both check that the
    /// range holds those braces.
    span: std::ops::Range<usize>,
}

impl Bodies {
    /// The row of each function of `program` whose body the skim `s` of
    /// `text` left.
    fn of(program: &Program, s: parser::Skimmed, text: &str) -> Result<Bodies, Diagnostic> {
        // Each line's byte offset, and a column's within it.
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let at = |(line, col): (usize, usize)| -> Option<usize> {
            let start = *starts.get(line.checked_sub(1)?)?;
            let (i, _) = text[start..].char_indices().nth(col.checked_sub(1)?)?;
            Some(start + i)
        };
        let bytes = text.as_bytes();
        let mut found = Vec::new();
        for f in &program.functions {
            // The skim reads a law's body, which its proof checks though no
            // call reaches it. A longer proved body is cut as any other, with
            // its proof.
            let (Some((open, close)), Some(start), Some(end)) = (s.braces(f), s.start(f), s.end(f))
            else {
                continue;
            };
            let (from, span, to) = match (at(start), at(open), at(close), at(end)) {
                (Some(from), Some(a), Some(z), Some(to))
                    if bytes[a] == b'{' && bytes[z] == b'}' && bytes[to] == b'}' =>
                {
                    (from, a..z + 1, to + 1)
                }
                _ => {
                    let why = format!(
                        "internal error: the braces of `{}` lie where no brace is",
                        f.name
                    );
                    return Err(Diagnostic::error(f.line, 0, "load", why));
                }
            };
            let head = match s.head(f).map(|(i, b)| (at(i), at(b))) {
                None => 0..0,
                Some((Some(i), Some(b))) if bytes[b] == b'{' => i..b + 1,
                Some(_) => {
                    let why = format!("internal error: the head of `{}` is no block", f.name);
                    return Err(Diagnostic::error(f.line, 0, "load", why));
                }
            };
            found.push((f, open, span, start, from, to, head));
        }
        found.sort_unstable_by_key(|(f, ..)| (f.line, f.col));
        found.dedup_by_key(|(f, ..)| (f.line, f.col));
        let mut table = String::new();
        for (f, (open_line, open_col), span, (line, col), from, to, head) in &found {
            let (start, end) = (span.start, span.end);
            let (h, b) = (head.start, head.end);
            table.push_str(&format!(
                "{} {} {open_line} {open_col} {start} {end} {line} {col} {from} {to} {h} {b} {} {} {}",
                f.line,
                f.col,
                u8::from(f.is_gen),
                u8::from(f.exported),
                f.name
            ));
            // A const parameter is `N:UInt32` and a constructor one `G:_`, one
            // word each, which `params` reads.
            for p in &f.type_params {
                table.push(' ');
                table.push_str(&p.name);
                if let Some(t) = p.kind.int_type() {
                    use std::fmt::Write;
                    let _ = write!(table, ":{t}");
                } else if p.kind == Kind::Ctor {
                    table.push_str(":_");
                }
            }
            table.push('\n');
        }
        let rows = Row::table(&table, text).ok_or_else(|| {
            let why = "internal error: a module's cut bodies do not read back".to_string();
            Diagnostic::error(0, 0, "load", why)
        })?;
        Ok(Bodies {
            source: text.into(),
            answers: s.into_answers(),
            table: table.into(),
            rows,
            names: "".into(),
            given: Vec::new(),
            deferred: Vec::new(),
            laws: "".into(),
        })
    }

    /// Lexes and parses each theorem the interface cut whole that `wants`
    /// takes by its name, of module `key`, in source order.
    fn laws(
        &self,
        key: &str,
        wants: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<crate::ast::Theorem>, Vec<Diagnostic>> {
        let in_key = |d: Diagnostic| in_module(d, key, "");
        let mut tokens = Vec::new();
        for l in self.laws.lines() {
            let law = Law::read(l, &self.source).ok_or_else(|| {
                let why = format!("internal error: the theorems of `{key}` do not read back");
                vec![Diagnostic::error(0, 0, "load", why)]
            })?;
            if wants(law.name) {
                tokens.pop();
                let text = &self.source[law.span.clone()];
                lexer::lex_at(text, law.at, true, &mut tokens).map_err(|d| vec![in_key(d)])?;
            }
        }
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let (mut program, errors) = parser::parse_answered(tokens, &self.answers, false);
        if !errors.is_empty() {
            return Err(errors.into_iter().map(in_key).collect());
        }
        let module = Name::from(key);
        for t in &mut program.lemmas {
            t.module = Some(module.clone());
        }
        Ok(program.lemmas)
    }

    /// The row of `f`, a function of the parse with a cut body.
    fn row(&self, f: &Function) -> Option<&Row> {
        let i = (self.rows).binary_search_by_key(&(f.line, f.col), |r| r.cut.at);
        Some(&self.rows[i.ok()?])
    }

    /// The name of row `r`.
    fn name(&self, r: &Row) -> &str {
        let names = &self.table[r.names.clone()];
        names.split(' ').next().unwrap_or(names)
    }

    /// The type parameters of row `r`.
    fn params(&self, r: &Row) -> Vec<TypeParam> {
        let names = self.table[r.names.clone()].split(' ').skip(1);
        (names.map(|w| match w.split_once(':') {
            Some((name, bound)) => TypeParam {
                name: name.to_string(),
                kind: match bound {
                    "_" => Kind::Ctor,
                    b => Kind::of_bound(b),
                },
                default: None,
                of: None,
                refined: None,
            },
            None => TypeParam::ty(w),
        }))
        .collect()
    }

    /// Whether a row declares `name`.
    fn declares(&self, name: &str) -> bool {
        self.rows.iter().any(|r| self.name(r) == name)
    }

    /// The names row `r`'s body spells, where it is given ([`is_given`]).
    fn names_of(&self, r: &Row) -> Option<GivenNames> {
        Some(GivenNames::new(self.names.clone(), r.given.clone()?))
    }

    /// Row `r`'s declaration, past its doc comment.
    fn declared(&self, r: &Row) -> &str {
        let decl = &self.source[r.from..r.cut.span.start];
        let doc = (decl.split_inclusive('\n'))
            .take_while(|l| l.trim_start().starts_with("//"))
            .map(str::len)
            .sum::<usize>();
        &decl[doc..]
    }

    /// Each name called after the first `where` of row `r`'s declaration:
    /// the functions its clauses may call, read
    /// without a parse. A word that names no function reaches nothing.
    fn clause_words<'a>(&'a self, r: &Row) -> impl Iterator<Item = &'a str> {
        let decl = self.declared(r);
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let clause = (decl.match_indices("where"))
            .find(|(i, _)| {
                let before = decl[..*i].chars().next_back().is_none_or(|c| !word(c));
                let after = decl[i + 5..].chars().next().is_none_or(|c| !word(c));
                before && after
            })
            .map_or("", |(i, _)| &decl[i + 5..]);
        let called = move |w: &&str| {
            let end = w.as_ptr() as usize - clause.as_ptr() as usize + w.len();
            clause[end..].starts_with(['(', '<'])
        };
        (clause.split(move |c: char| !word(c)))
            .filter(|w| w.starts_with(|c: char| c.is_alphabetic()))
            .filter(called)
    }

    /// Each name from the first ` = ` of row `r`'s declaration on, but a field's:
    /// what its defaults may call, read without a parse. A word that names no
    /// function reaches nothing.
    fn default_words<'a>(&'a self, r: &Row) -> impl Iterator<Item = &'a str> {
        let decl = self.declared(r);
        let text = decl.find(" = ").map_or("", |i| &decl[i..]);
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let named = move |w: &&str| {
            let at = w.as_ptr() as usize - text.as_ptr() as usize;
            !text[..at].ends_with('.') || text[at + w.len()..].starts_with(['(', '<'])
        };
        (text.split(move |c: char| !word(c)))
            .filter(|w| w.starts_with(|c: char| c.is_alphabetic() || c == '_'))
            .filter(named)
    }

    /// Lexes and parses the body `cut` of the function with `type_params`.
    fn parse(&self, cut: &Cut, type_params: &[TypeParam]) -> Result<Block, Vec<Diagnostic>> {
        let text = &self.source[cut.span.clone()];
        let mut tokens = Vec::new();
        lexer::lex_at(text, cut.open, false, &mut tokens).map_err(|d| vec![d])?;
        parser::body(tokens, &self.answers, type_params)
    }

    /// Lexes and parses the declarations of rows `rows`, in source order, of
    /// module `key` under root `root_key`, in one parse. Each body is the empty block an interface's
    /// cut leaves, and each function names no module. The second list is the
    /// functions that pass their defaults ([`crate::ast::short_name`]), whole.
    fn declarations(
        &self,
        rows: &[usize],
        key: &str,
        root_key: &str,
    ) -> Result<(Vec<Function>, Vec<Function>), Vec<Diagnostic>> {
        let in_key = |ds: Vec<Diagnostic>| -> Vec<Diagnostic> {
            ds.into_iter()
                .map(|d| in_module(d, key, root_key))
                .collect()
        };
        let brace = |tok: lexer::Tok, (line, col): (usize, usize)| lexer::Token {
            tok,
            line,
            col,
            end: (line, col),
        };
        let mut tokens = Vec::new();
        let mut end = (1, 1);
        for &ri in rows {
            let r = &self.rows[ri];
            let head = !r.head.is_empty();
            if head {
                let text = &self.source[r.head.clone()];
                let at = (r.start.0, 1);
                lexer::lex_at(text, at, true, &mut tokens).map_err(|d| in_key(vec![d]))?;
                tokens.pop();
            }
            let text = &self.source[r.from..r.cut.span.start];
            lexer::lex_at(text, r.start, true, &mut tokens).map_err(|d| in_key(vec![d]))?;
            tokens.pop();
            let (line, col) = r.cut.open;
            end = (line, col + 1);
            tokens.push(brace(lexer::Tok::LBrace, r.cut.open));
            tokens.push(brace(lexer::Tok::RBrace, end));
            let proof = &self.source[r.cut.span.end..r.to];
            if !proof.is_empty() {
                let before = &self.source[r.cut.span.clone()];
                let line = r.cut.open.0 + before.matches('\n').count();
                let last = before.rsplit('\n').next().unwrap_or(before);
                lexer::lex_at(proof, (line, last.chars().count() + 1), true, &mut tokens)
                    .map_err(|d| in_key(vec![d]))?;
                end = tokens.pop().map_or(end, |t| (t.line, t.col));
            }
            if head {
                end = (end.0, end.1 + 1);
                tokens.push(brace(lexer::Tok::RBrace, end));
            }
        }
        tokens.push(brace(lexer::Tok::Eof, (end.0, end.1 + 1)));
        let (program, errors) = parser::parse_answered(tokens, &self.answers, false);
        if !errors.is_empty() {
            return Err(in_key(errors));
        }
        // The parse flattens impl members after the top-level functions.
        let (mut short, mut read): (Vec<_>, Vec<_>) =
            (program.functions.into_iter()).partition(Function::is_short);
        // A short function waits where its full one does, which the empty body
        // does not say.
        for f in &mut short {
            let full = crate::ast::full_name(&f.name);
            let row = (rows.iter().map(|&ri| &self.rows[ri])).find(|r| Some(self.name(r)) == full);
            let Some(cut) = row
                .map(|r| &r.cut)
                .filter(|c| self.source[c.span.clone()].contains("await"))
            else {
                continue;
            };
            let body = self.parse(cut, &f.type_params).map_err(in_key)?;
            if body.writes_await() {
                f.mark_short();
            }
        }
        read.sort_unstable_by_key(|f| (f.line, f.col));
        let same = read.len() == rows.len()
            && (read.iter().zip(rows)).all(|(f, &ri)| f.name == self.name(&self.rows[ri]));
        if !same {
            let why = format!("internal error: the interface of `{key}` does not match the module");
            return Err(vec![Diagnostic::error(0, 0, "load", why)]);
        }
        Ok((read, short))
    }

    /// Lexes and parses the impl block the interface cut whole whose members
    /// are rows `rows`, in source order, of module `key`: its head and each
    /// member's declaration, each body the empty block an interface's cut
    /// leaves.
    fn impl_block(&self, rows: &[usize], key: &str) -> Result<ImplBlock, Vec<Diagnostic>> {
        let in_key = |ds: Vec<Diagnostic>| -> Vec<Diagnostic> {
            ds.into_iter().map(|d| in_module(d, key, "")).collect()
        };
        let brace = |tok: lexer::Tok, (line, col): (usize, usize)| lexer::Token {
            tok,
            line,
            col,
            end: (line, col),
        };
        let mismatch = || {
            let why = format!("internal error: the interface of `{key}` does not match the module");
            vec![Diagnostic::error(0, 0, "load", why)]
        };
        let first = rows
            .first()
            .map(|&ri| &self.rows[ri])
            .ok_or_else(mismatch)?;
        let head = &self.source[first.head.clone()];
        let before = &self.source[..first.head.start];
        let line = before.matches('\n').count() + 1;
        let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
        let mut tokens = Vec::new();
        lexer::lex_at(head, (line, col), true, &mut tokens).map_err(|d| in_key(vec![d]))?;
        tokens.pop();
        let mut end = (line, col);
        for &ri in rows {
            let r = &self.rows[ri];
            let text = &self.source[r.from..r.cut.span.start];
            lexer::lex_at(text, r.start, true, &mut tokens).map_err(|d| in_key(vec![d]))?;
            tokens.pop();
            end = (r.cut.open.0, r.cut.open.1 + 1);
            tokens.push(brace(lexer::Tok::LBrace, r.cut.open));
            tokens.push(brace(lexer::Tok::RBrace, end));
        }
        end = (end.0, end.1 + 1);
        tokens.push(brace(lexer::Tok::RBrace, end));
        tokens.push(brace(lexer::Tok::Eof, (end.0, end.1 + 1)));
        let (mut program, errors) = parser::parse_answered(tokens, &self.answers, false);
        if !errors.is_empty() {
            return Err(in_key(errors));
        }
        match (program.impls.pop(), program.impls.is_empty()) {
            (Some(mut im), true) if im.methods.len() == rows.len() => {
                let key = Name::from(key);
                im.module = Some(key.clone());
                for f in &mut im.methods {
                    f.module = Some(key.clone());
                }
                Ok(im)
            }
            _ => Err(mismatch()),
        }
    }

    /// Gives the functions of `program`, module `key`'s, the bodies this load
    /// reads: in a module whose rows it writes ([`writes`]) every row's
    /// declaration with its body parsed, and under [`std_given`] each given
    /// function the parse holds its names; every other row waits for
    /// [`parse_reached`]. Returns whether a row stays cut.
    fn settle(
        &self,
        program: &mut Program,
        key: &str,
        root_key: &str,
        opts: &LoadOptions,
    ) -> Result<bool, Vec<Diagnostic>> {
        let owner = generated_importer(key).unwrap_or(key);
        if writes(owner, root_key, opts) {
            let in_key = |ds: Vec<Diagnostic>| -> Vec<Diagnostic> {
                ds.into_iter()
                    .map(|d| in_module(d, key, root_key))
                    .collect()
            };
            let every: Vec<usize> = (0..self.rows.len()).collect();
            let (mut read, mut short) = self.declarations(&every, key, root_key)?;
            let key = Name::from(key);
            for (f, r) in read.iter_mut().zip(&self.rows) {
                f.module = Some(key.clone());
                f.body = Body::Written(self.parse(&r.cut, &f.type_params).map_err(in_key)?);
            }
            short.iter_mut().for_each(|f| f.module = Some(key.clone()));
            read.append(&mut short);
            place(&mut program.functions, read);
            for (_, at) in &self.deferred {
                program.impls.push(self.impl_block(at, &key)?);
            }
            program.impls.sort_by_key(|i| (i.line, i.col));
            program.lemmas.extend(self.laws(&key, &|_| true)?);
            return Ok(false);
        }
        if std_given(opts) && !logic_module(key, &program.imports, opts) {
            for (fi, names) in &self.given {
                let names = GivenNames::new(self.names.clone(), names.clone());
                program.functions[*fi].body = Body::Given(names);
            }
        }
        Ok(true)
    }
}

impl Row {
    /// The rows a table [`Bodies::of`] wrote holds, of the module text
    /// `source`, or `None` for a damaged table.
    fn table(table: &str, source: &str) -> Option<Vec<Row>> {
        let mut rows = Vec::new();
        let mut at = 0;
        for line in table.split_terminator('\n') {
            rows.push(Row::read(line, at, source)?);
            at += line.len() + 1;
        }
        let sorted = rows.windows(2).all(|w| w[0].cut.at < w[1].cut.at);
        (sorted && at == table.len()).then_some(rows)
    }

    /// The row that `line`, at byte `at` of a [`Bodies::table`], states.
    fn read(line: &str, at: usize, source: &str) -> Option<Row> {
        let mut words = line.splitn(15, ' ');
        let mut num = || words.next()?.parse::<usize>().ok();
        let cut = Cut {
            at: (num()?, num()?),
            open: (num()?, num()?),
            span: num()?..num()?,
        };
        let (start, from, to) = ((num()?, num()?), num()?, num()?);
        let head = num()?..num()?;
        let flag = |n: usize| (n < 2).then_some(n == 1);
        let (gen, exported) = (flag(num()?)?, flag(num()?)?);
        let names = words.next()?;
        let body = source.get(cut.span.clone())?;
        let decl = source.get(from..cut.span.start)?;
        let block = source.get(head.clone())?;
        let proof = source.get(cut.span.end..to)?;
        let ok = body.starts_with('{')
            && body.ends_with('}')
            && !decl.is_empty()
            && (proof.is_empty() || proof.ends_with('}'))
            && (block.is_empty() || block.starts_with("impl") && block.ends_with('{'));
        let row = Row {
            names: at + line.len() - names.len()..at + line.len(),
            gen,
            exported,
            start,
            from,
            to,
            head,
            cut,
            given: None,
            generic: names.contains(' '),
            stateful: false,
        };
        ok.then_some(row)
    }
}

/// Puts the declarations `read` among the functions of `functions` by line
/// and column: the top-level functions first, then the flattened impl
/// methods, whose names hold a `$` no source spells.
fn place(functions: &mut Vec<Function>, read: Vec<Function>) {
    functions.extend(read);
    let key = |f: &Function| (f.name.contains('$'), f.line, f.col);
    functions.sort_unstable_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name)));
}

thread_local! {
    /// Parsed modules by content hash, for a load in a session; see [`remember`].
    static PARSE_CACHE: std::cell::RefCell<HashMap<String, (Program, Rc<Parsed>)>> =
        std::cell::RefCell::new(HashMap::new());
    /// Generator cache entries as `(inputs, output)`, by lookup key; see
    /// `run_generator`.
    static GEN_ENTRIES: std::cell::RefCell<HashMap<String, Rc<CacheEntry>>> =
        std::cell::RefCell::new(HashMap::new());
}

/// A module text's key in [`PARSE_CACHE`]. Non-cryptographic: this key never
/// leaves the process.
fn text_hash(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:x}:{}", text.len())
}

/// Whether `key` is a module of the std tree.
pub fn in_std(key: &str, opts: &LoadOptions) -> bool {
    under_std(key, opts.std_root.as_deref())
}

/// The std tree's key prefix, normalized once, so a link asks [`in_std`] of
/// each module without allocating.
struct StdTree(Option<String>);

impl StdTree {
    fn new(opts: &LoadOptions) -> Self {
        StdTree(opts.std_root.as_deref().map(|r| normalize(r) + "/"))
    }

    /// Whether `key` is under the std root, or is spelled `std/..` from the
    /// working directory. A linked module's key is [`normalize`]d, remote or
    /// generated, and neither of the last two starts with either prefix.
    fn holds(&self, key: &str) -> bool {
        key.starts_with("std/") || self.0.as_deref().is_some_and(|p| key.starts_with(p))
    }
}

/// The package a module belongs to: an impl may join a protocol and a type
/// only in the package that declares one of them.
#[derive(Clone, PartialEq, Eq)]
enum Package {
    /// The std tree, one package however many modules it holds.
    Std,
    /// A remote package, by its pinned base.
    Remote(String),
    /// The project's own files.
    Project,
}

/// The [`Package`] of the module `key`; a generated module is its importer's.
fn package_of(key: &str, std_tree: &StdTree, opts: &LoadOptions) -> Package {
    let key = generated_importer(key).unwrap_or(key);
    if std_tree.holds(key) || std_module(key, opts).is_some() {
        return Package::Std;
    }
    remote_base(key).map_or(Package::Project, Package::Remote)
}

/// The std module the file `key` names, as its path below the std root without the
/// extension, under whatever spelling: a std file checked as its own root has a key
/// outside the std root.
fn std_module(key: &str, opts: &LoadOptions) -> Option<String> {
    let root = opts.std_root.as_deref()?;
    let below = |key: &str, root: &str| {
        let module = normalize(key);
        let module = module.strip_prefix(&*normalize(root))?.strip_prefix('/')?;
        module.strip_suffix(".vyrn").map(str::to_string)
    };
    below(key, root).or_else(|| {
        let mut real_paths = HashMap::new();
        let real = real_path(key, opts, &mut real_paths)?;
        below(&real, &real_path(root, opts, &mut real_paths)?)
    })
}

/// Refuses the module `key` where its exported functions break a row of
/// its book ([`crate::laws`]): the std root's `laws.lock` beside it, or the
/// project's `vyrn.lock` for a module the manifest's `proved` key names. A
/// proved module's accepted change updates the book where the host checks
/// or emits, never in the editor, where a half-typed clause would become a
/// law. Any other module reads no lock, and without a `proved` key it
/// allocates nothing.
fn breaks_laws(
    key: &str,
    root_key: &str,
    program: &Program,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Result<(), Vec<Diagnostic>> {
    let (book, module, writes) = match opts.proved.module(key) {
        Some(module) => (opts.proved.book(), module, true),
        None if key == root_key => match std_root_module(key, opts) {
            Some((root, module)) => (crate::laws::Book::std(root), module, false),
            None => return Ok(()),
        },
        None => return Ok(()),
    };
    let text = resolver.read(&book.path);
    let locked = book.read(&text.unwrap_or_default());
    let locked: Vec<_> = locked.into_iter().filter(|l| l.module == module).collect();
    let now = crate::laws::stated(&module, program);
    let breaks = crate::laws::refused(locked.iter(), &now, book.name());
    if !breaks.is_empty() {
        return Err((breaks.into_iter())
            .map(|(line, rule)| load_error(key, root_key, line, rule))
            .collect());
    }
    let same = book.render(&locked) == book.render(&now);
    if same || !writes || crate::movecheck::host() == crate::movecheck::Host::Report {
        return Ok(());
    }
    let wrote = book.update(&module, now);
    wrote.map_err(|e| vec![Diagnostic::error(0, 0, "load", e)])
}

/// The std root and the module of it the root `key` is, under whatever spelling
/// ([`std_module`]). Only a key with a directory that is `..` or bears the std root's last
/// name, or one under a working directory that holds [`crate::laws::LOCK`], asks; any
/// other root is decided in place.
fn std_root_module<'o>(key: &str, opts: &'o LoadOptions) -> Option<(&'o str, String)> {
    let root = opts.std_root.as_deref()?;
    let last = root
        .rsplit(['/', '\\'])
        .find(|s| !s.is_empty() && *s != ".");
    let named = (dir_of(key).split(['/', '\\'])).any(|dir| dir == ".." || Some(dir) == last)
        || std::path::Path::new(key).is_relative()
            && std::path::Path::new(crate::laws::LOCK).is_file();
    Some((root, named.then(|| std_module(key, opts))??))
}

/// Whether this load gives each non-generic function of an imported std
/// module a [`Body::Given`] its stored row stands for. Only the
/// outermost load of a host that emits nothing does: an emitting host, a
/// generator's load and the floor read bodies.
pub fn std_given(opts: &LoadOptions) -> bool {
    !crate::movecheck::emitting()
        && opts.nest.depth == 0
        && opts.artifacts.is_none()
        && opts.runs == Runs::Engine
}

/// Whether this load gives each non-generic std function no run reaches
/// ([`parse_reached`]): the outermost load of a [`Host::Emit`], which reads
/// the rows as [`std_given`]'s does, where the cache keeps the rows entries.
/// Without the cache an own load would write rows no later run reads. A
/// generator's load runs its gen fn. A page's load gives too: what only a gen fn
/// reaches runs on the machine that compiles, and its rows are for that machine.
///
/// [`Host::Emit`]: crate::movecheck::Host::Emit
fn gives_unrun(opts: &LoadOptions) -> bool {
    crate::movecheck::host() == crate::movecheck::Host::Emit
        && opts.nest.depth == 0
        && opts.artifacts.is_none()
        && !gen_cache_off()
}

/// Whether `f`, a top-level function of an imported std module, may be given:
/// one body for every program. A generic is judged per instance, and an
/// `extern` or `intrinsic fn` has no body. [`Interface::of`] gives it unless
/// its body names its module's mutable state.
pub fn is_given(f: &Function) -> bool {
    f.type_params.is_empty() && !f.is_extern && !f.is_intrinsic
}

/// Whether the generic `f`, declared as `written`, a top-level function of an imported std module or a
/// type's own, may be given where only given bodies reach it: their modules'
/// entries hold a row for each instance they call. An impl member is reached by
/// its type, which no spelling shows, and a row holds no constructor.
pub fn is_given_generic(f: &Function, written: &str) -> bool {
    !f.type_params.is_empty()
        && f.type_params.iter().all(|tp| tp.kind != Kind::Ctor)
        && !written.contains('$')
        && !f.is_extern
        && !f.is_intrinsic
}

/// The options of std module `m`'s own load, which writes its stored rows
/// into `session`, inside a load under `opts`. Its rows stand for the bodies
/// an importer would judge, so the load expands projections and names its
/// sites as an importer's does.
pub fn rows_writer(
    opts: &LoadOptions,
    m: &str,
    session: std::sync::Arc<crate::session::Session>,
) -> LoadOptions {
    let mut writing = opts.nest.writing.clone();
    writing.push(m.to_string());
    LoadOptions {
        std_root: opts.std_root.clone(),
        expansions: crate::project::Expansions::shared(),
        session: Some(session),
        nest: Nest {
            writing,
            ..Nest::default()
        },
        ..LoadOptions::default()
    }
}

/// Whether this load writes the rows of std module `owner`: a load under
/// [`std_given`], for its root and each module on the writers' stack.
/// Such a module is parsed whole and drops nothing.
fn writes(owner: &str, root_key: &str, opts: &LoadOptions) -> bool {
    std_given(opts) && (owner == root_key || opts.nest.writing.iter().any(|w| w == owner))
}

/// Lexes and parses module `key`, memoized in a session ([`remember`]) on its
/// `text` and its [`text_hash`]: the text is the whole input to the parse.
/// Only successes are cached.
fn module_parse(
    key: &str,
    text: &str,
    hash: &str,
    root_key: &str,
    opts: &LoadOptions,
) -> Result<(Program, Rc<Parsed>), Vec<Diagnostic>> {
    let is_root = key == root_key;
    let skim = skims(key, root_key, opts);
    // The root parses its `test` and `bench` blocks, an imported module skips
    // them, so one text loaded as both parses twice.
    let cache_key = match (is_root, skim) {
        (true, _) => hash.to_string(),
        (false, false) => format!("{hash}:imported"),
        (false, true) => format!("{hash}:skim"),
    };
    if let Some(p) = cached_parse(&cache_key) {
        return Ok(p);
    }
    let _p = crate::prof::phase("parse");
    let lex = if is_root {
        lexer::lex
    } else {
        lexer::lex_imported
    };
    let tokens = lex(text).map_err(|d| vec![in_module(d, key, root_key)])?;
    let in_key = |errors: Vec<Diagnostic>| -> Vec<Diagnostic> {
        (errors.into_iter())
            .map(|d| in_module(d, key, root_key))
            .collect()
    };
    let (mut program, errors, skimmed) = match is_root {
        true => {
            let (program, errors) = parser::parse_accum(tokens);
            (program, errors, None)
        }
        false => {
            let (program, errors, skimmed) = parser::parse_imported(tokens, skim);
            (program, errors, skim.then_some(skimmed))
        }
    };
    if !errors.is_empty() {
        return Err(in_key(errors));
    }
    let mut gen_refs = HashSet::new();
    let (bodies, mentions, refs) = match skimmed {
        Some(s) => {
            // A body that may mention a runtime builtin is parsed here, so
            // `refs` holds every mention the scan in [`load_modules`] reads.
            let rt: Vec<bool> = (program.functions.iter())
                .map(|f| s.tokens(f).is_some_and(mentions_runtime))
                .collect();
            let mentions = Mentions::of(s.idents());
            let bodies = Bodies::of(&program, s, text).map_err(|d| in_key(vec![d]))?;
            let fill = |program: &mut Program, gen: bool| -> Result<bool, Vec<Diagnostic>> {
                let mut any = false;
                for (f, _) in (program.functions.iter_mut().zip(&rt))
                    .filter(|(f, rt)| **rt && f.is_gen == gen)
                {
                    if let Some(r) = bodies.row(f) {
                        let body = bodies.parse(&r.cut, &f.type_params).map_err(in_key)?;
                        f.body = Body::Written(body);
                        any = true;
                    }
                }
                Ok(any)
            };
            fill(&mut program, false)?;
            let run = program_ref_names(&program);
            let refs = match fill(&mut program, true)? {
                true => {
                    let all = program_ref_names(&program);
                    gen_refs = all.difference(&run).cloned().collect();
                    all
                }
                false => run,
            };
            (Some(bodies), mentions, refs)
        }
        None => (None, Mentions::default(), program_ref_names(&program)),
    };
    let parsed = Parsed {
        refs: Rc::new(refs),
        gen_refs: Rc::new(gen_refs),
        bodies,
        mentions,
    };
    Ok(remember(cache_key, program, parsed, opts))
}

/// The parse [`PARSE_CACHE`] holds under `key`, as a copy the load may edit.
fn cached_parse(key: &str) -> Option<(Program, Rc<Parsed>)> {
    PARSE_CACHE.with(|c| {
        let c = c.borrow();
        let (program, parsed) = c.get(key)?;
        let _p = crate::prof::phase("parse (clone)");
        Some((program.clone(), parsed.clone()))
    })
}

/// Hands a fresh parse to its load. A load in a session also keeps a copy under
/// `key`, because an editor reloads unchanged modules on each keystroke. So does
/// a generator's own load, because most generators of one build share their
/// modules.
fn remember(
    key: String,
    program: Program,
    parsed: Parsed,
    opts: &LoadOptions,
) -> (Program, Rc<Parsed>) {
    let parsed = Rc::new(parsed);
    if opts.session.is_some() || opts.nest.depth > 0 {
        let _p = crate::prof::phase("parse (clone)");
        PARSE_CACHE.with(|c| {
            let mut c = c.borrow_mut();
            // ponytail: a keystroke leaves the old text's entry behind.
            // Cleared at 512 entries; an LRU if it ever matters.
            if c.len() > 512 {
                c.clear();
            }
            c.insert(key, (program.clone(), parsed.clone()));
        });
    }
    (program, parsed)
}

/// Whether a load takes module `key` as an imported std module, whose
/// top-level function bodies it parses only where a root reaches them
/// ([`interface_parse`]): a module of the std tree or one a std module's
/// generator import wrote, but not the root. The floor reads every body's
/// carriers at load, so a load that declares artifacts parses them all.
fn skims(key: &str, root_key: &str, opts: &LoadOptions) -> bool {
    let owner = generated_importer(key).unwrap_or(key);
    key != root_key && opts.artifacts.is_none() && in_std(owner, opts)
}

/// The format word that opens a std module's interface entry.
const INTERFACE_TAG: &str = "interface20";

/// `text` with each top-level `test` and `bench` block, its doc lines
/// and annotations included, cut out and its newlines kept. An imported module's parse skips
/// the blocks ([`parser::parse_imported`]), so its interface need not lex them.
fn cut_tests(text: String) -> Result<String, Diagnostic> {
    use lexer::Tok;
    let broken = |t: &lexer::Token| {
        let why = "internal error: a test block lies where the module has no text";
        Diagnostic::error(t.line, 0, "load", why.to_string())
    };
    let tokens = lexer::lex_imported(&text)?;
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let at = |t: &lexer::Token| -> Result<usize, Diagnostic> {
        let start = *starts
            .get(t.line.wrapping_sub(1))
            .ok_or_else(|| broken(t))?;
        let (i, _) =
            (text[start..].char_indices().nth(t.col.wrapping_sub(1))).ok_or_else(|| broken(t))?;
        Ok(start + i)
    };
    let mut cuts = Vec::new();
    let (mut depth, mut docs, mut i) = (0usize, None, 0);
    while let Some(t) = tokens.get(i) {
        match &t.tok {
            Tok::Doc(_) if depth == 0 => docs = docs.or(Some(i)),
            // An annotation: `@name`, `@ns.name`, and what its brackets hold.
            Tok::At if depth == 0 => {
                docs = docs.or(Some(i));
                let tok = |i: usize| tokens.get(i).map(|t| &t.tok);
                i += 1;
                if tok(i + 1) == Some(&Tok::Dot) {
                    i += 2;
                }
                let mut open = 0usize;
                while let Some(u) = tok(i + 1) {
                    match u {
                        Tok::LParen | Tok::LBrace | Tok::LBracket => open += 1,
                        Tok::RParen | Tok::RBrace | Tok::RBracket => open = open.saturating_sub(1),
                        _ if open == 0 => break,
                        _ => {}
                    }
                    i += 1;
                }
            }
            Tok::Ident(w) if depth == 0 && (w == "test" || w == "bench") => {
                if let Some(Tok::Str(_)) = tokens.get(i + 1).map(|t| &t.tok) {
                    let from = at(&tokens[docs.unwrap_or(i)])?;
                    // The block's braces: the first `{` after the name and its match.
                    let mut j = i + 2;
                    let mut d = 0usize;
                    while let Some(u) = tokens.get(j) {
                        match u.tok {
                            Tok::LBrace => d += 1,
                            Tok::RBrace if d == 1 => break,
                            Tok::RBrace => d = d.saturating_sub(1),
                            _ => {}
                        }
                        j += 1;
                    }
                    let close = tokens.get(j).ok_or_else(|| broken(t))?;
                    cuts.push(from..at(close)? + 1);
                    i = j;
                }
                docs = None;
            }
            Tok::LBrace => (depth, docs) = (depth + 1, None),
            Tok::RBrace => (depth, docs) = (depth.saturating_sub(1), None),
            _ => docs = None,
        }
        i += 1;
    }
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for c in cuts {
        out.push_str(&text[from..c.start]);
        out.extend(text[c.clone()].chars().filter(|c| *c == '\n'));
        from = c.end;
    }
    out.push_str(&text[from..]);
    Ok(out)
}

/// The parse of imported std module `key` as its interface ([`skims`]): its
/// declarations but each top-level function with a body, which waits as a
/// row ([`Parsed::bodies`]) for [`Bodies::settle`] and [`parse_reached`].
/// Read from the module's interface entry, beside the generator cache's
/// entries, and written there on a miss; `VYRN_NO_GEN_CACHE` reads and writes
/// none. Memoized as [`module_parse`] is.
fn interface_parse(
    key: &str,
    text: &str,
    hash: &str,
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Result<(Program, Rc<Parsed>), Vec<Diagnostic>> {
    let cache_key = format!("{hash}:interface");
    if let Some(p) = cached_parse(&cache_key) {
        return Ok(p);
    }
    let entry = (!gen_cache_off()).then(|| {
        let room = INTERFACE_TAG.len() + key.len() + hash.len() + 8;
        let mut seed = String::with_capacity(room);
        seed.push_str(INTERFACE_TAG);
        seed.push('\0');
        push_shown_key(&mut seed, key, opts.std_root.as_deref());
        seed.push('\0');
        seed.push_str(&hash);
        format!("interface-{}", crate::hash::sha256_hex(seed.as_bytes()))
    });
    let stored = (entry.as_deref())
        .and_then(|e| Some((e, resolver.gen_cache_get(e)?)))
        .and_then(|(e, t)| Interface::read(e, &t));
    let interface = match stored {
        Some(i) => i,
        None => {
            let i = Interface::of(key, text, hash, root_key, opts)?;
            if let Some(e) = &entry {
                resolver.gen_cache_put(e, &i.render(e));
            }
            i
        }
    };
    let _p = crate::prof::phase("parse");
    let in_key = |errors: Vec<Diagnostic>| -> Vec<Diagnostic> {
        (errors.into_iter())
            .map(|d| in_module(d, key, root_key))
            .collect()
    };
    let mismatch = || {
        let why = format!("internal error: the interface of `{key}` does not match the module");
        in_key(vec![Diagnostic::error(0, 0, "load", why)])
    };
    let tokens = lexer::lex_imported(&interface.text).map_err(|d| in_key(vec![d]))?;
    let (mut program, errors) = parser::parse_answered(tokens, &interface.answers, true);
    if !errors.is_empty() {
        return Err(in_key(errors));
    }
    let kept = |i: &ImportDecl| {
        (interface.imports.lines())
            .filter_map(|l| l.split_once(':'))
            .any(|(l, c)| l.parse() == Ok(i.line) && c.parse() == Ok(i.col))
    };
    program.imports.retain(kept);
    let mut rows = Row::table(&interface.rows, text).ok_or_else(mismatch)?;
    // A member row's flattened copy waits for [`parse_reached`] as every row
    // does; its impl keeps the declaration with an empty body.
    let row_at = |f: &Function| {
        rows.binary_search_by_key(&(f.line, f.col), |r| r.cut.at)
            .is_ok()
    };
    program.functions.retain(|f| !row_at(f));
    // One line per given function, rows first, then the flattened impl
    // methods the parse holds, each in source order: its name, then each name
    // its body spells, each followed by a space.
    let spells = &interface.spells;
    let mut at = 0;
    let mut next = |name: &str| -> Option<std::ops::Range<usize>> {
        let line = spells[at..].split_once('\n')?.0;
        let names = line.strip_prefix(name)?.strip_prefix(' ')?;
        let from = at + line.len() - names.len();
        at += line.len() + 1;
        Some(from..from + names.len())
    };
    // A flattened method with no line spells its module's state
    // ([`Interface::of`]).
    for r in &mut rows {
        let mut words = interface.rows[r.names.clone()].split(' ');
        let name = words.next().unwrap_or_default();
        if !r.generic || !name.contains('$') && words.all(|w| !w.ends_with(":_")) {
            r.given = next(name);
            r.stateful = interface.stateful.contains(name);
        }
    }
    let mut given = Vec::new();
    for (fi, f) in (program.functions.iter().enumerate()).filter(|(_, f)| is_given(f)) {
        given.extend(next(&f.name).map(|names| (fi, names)));
    }
    if at != spells.len() {
        return Err(mismatch());
    }
    let mut deferred = Vec::new();
    for line in interface.deferred.lines() {
        let start: usize = (line.split(' ').next())
            .and_then(|w| w.parse().ok())
            .ok_or_else(mismatch)?;
        let at: Vec<usize> = (0..rows.len())
            .filter(|&i| rows[i].head.start == start)
            .collect();
        let names = at.first().map(|&i| &interface.rows[rows[i].names.clone()]);
        let protocol = names
            .and_then(|n| n.split_once('$'))
            .ok_or_else(mismatch)?
            .0;
        deferred.push((protocol.to_string(), at));
    }
    let parsed = Parsed {
        refs: Rc::new(interface.refs),
        gen_refs: Rc::new(interface.gen_refs),
        bodies: Some(Bodies {
            source: text.into(),
            answers: interface.answers,
            table: interface.rows.into(),
            rows,
            names: spells.clone(),
            given,
            deferred,
            laws: interface.laws.into(),
        }),
        mentions: interface.mentions,
    };
    Ok(remember(cache_key, program, parsed, opts))
}

/// The member names of every prelude constructor protocol
/// ([`ProtocolDecl::is_ctor`]). A call alone reaches one, so a field of its
/// name (`bd.fold`) reaches none.
fn called() -> &'static HashSet<&'static str> {
    static CALLED: std::sync::LazyLock<HashSet<&'static str>> = std::sync::LazyLock::new(|| {
        (crate::prelude::PROTOCOLS.iter())
            .filter(|p| p.ctor)
            .flat_map(|p| p.members.iter().map(|m| m.name))
            .collect()
    });
    &CALLED
}

/// [`crate::ast::spelled`] of `body`, but a name of [`called`] only where a
/// call spells it.
fn spelled_calling<'b>(body: &'b Block, names: &mut Vec<&'b str>) {
    let from = names.len();
    crate::ast::spelled(body, names);
    calls_only(body, names, from);
}

/// Drops from `names[from..]`, the names `body` spells, each name of
/// [`called`] that no call of `body` spells.
fn calls_only(body: &Block, names: &mut Vec<&str>, from: usize) {
    let members = called();
    if names[from..].iter().any(|n| members.contains(n)) {
        let mut calls: HashSet<&str> = HashSet::new();
        crate::ast::each_expr(body, &mut |e| {
            if let Expr::Call { name, .. } = e {
                calls.extend(members.get(name.as_str()));
            }
            true
        });
        let mut tail = names.split_off(from);
        tail.retain(|n| !members.contains(n) || calls.contains(n));
        names.append(&mut tail);
    }
}

/// The impl blocks of a std module's skim `b` of `text` that its interface
/// cuts whole, each as the byte range from its `impl` through its `}`: a
/// block of a protocol no role plays ([`crate::prelude::plays_role`]) whose
/// every member is a row, with no associated type, constant or projection.
/// [`parse_reached`] reads one back where a root reaches its protocol.
fn deferred_blocks(program: &Program, b: &Bodies, text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for im in &program.impls {
        let whole = crate::prelude::plays_role(&im.protocol)
            || !(im.assoc.is_empty() && im.consts.is_empty() && im.places.is_empty())
            || im.methods.is_empty();
        if whole {
            continue;
        }
        let rows: Option<Vec<&Row>> = (im.methods.iter())
            .map(|m| {
                let name = im.member(&m.name)?;
                b.rows.iter().find(|r| b.name(r) == name)
            })
            .collect();
        let Some(rows) = rows else { continue };
        let head = rows[0].head.clone();
        let last = rows.iter().map(|r| r.to).max().unwrap_or(head.end);
        if head.is_empty() || rows.iter().any(|r| r.head != head) {
            continue;
        }
        // The block's `}` follows its last member, past blank and comment lines.
        let tail = &text[last..];
        let close = (tail.lines().scan(0, |at, l| {
            let here = *at;
            *at += l.len() + 1;
            Some((here, l.trim()))
        }))
        .find(|(_, l)| !l.is_empty() && !l.starts_with("//"));
        if let Some((at, "}")) = close {
            let end = last + at + tail[at..].find('}').unwrap_or(0) + 1;
            out.push(head.start..end);
        }
    }
    out.sort_unstable_by_key(|c| c.start);
    out
}

/// What a load reads of a std module it takes as its interface: the module's
/// text with each top-level function with a body cut out, its newlines kept,
/// so every other line stands; a row per cut function; and the names the cut
/// bodies would add to [`Parsed::refs`] and [`Parsed::mentions`].
struct Interface {
    refs: HashSet<String>,
    /// [`Parsed::gen_refs`].
    gen_refs: HashSet<String>,
    mentions: Mentions,
    /// The method-form names the module answers to ([`Bodies::answers`]),
    /// which its text, cut of its functions, may not declare.
    answers: HashSet<String>,
    /// The rows whose bodies spell their module's mutable state.
    stateful: HashSet<String>,
    /// A `line:col` line per import the module's parse keeps: the text still
    /// holds the ones only its tests use ([`parser::test_only_imports`]).
    imports: String,
    /// The names each given body spells ([`Body::Given`]), a language type's
    /// function called on a value of it as `T.f`, a line per given function: the rows', then the flattened impl methods', each in source
    /// order.
    spells: std::sync::Arc<str>,
    /// The cut functions, as [`Bodies::table`] holds them.
    rows: String,
    /// A `start end` line per impl block cut whole, as a byte range of the
    /// module text from its `impl` through its `}` ([`Bodies::deferred`]).
    deferred: String,
    /// A line per top-level theorem ([`Law`]), each cut whole.
    laws: String,
    text: String,
}

impl Interface {
    /// The interface of module `key`'s `text`, from its skimming parse.
    fn of(
        key: &str,
        text: &str,
        hash: &str,
        root_key: &str,
        opts: &LoadOptions,
    ) -> Result<Interface, Vec<Diagnostic>> {
        let (program, full) = module_parse(key, text, hash, root_key, opts)?;
        let b = (full.bodies.as_ref()).expect("an imported std module's parse skims");
        let in_key = |ds: Vec<Diagnostic>| -> Vec<Diagnostic> {
            ds.into_iter()
                .map(|d| in_module(d, key, root_key))
                .collect()
        };
        let deferred = deferred_blocks(&program, b, text);
        let mut spells = String::new();
        let state: HashSet<&str> = (program.globals.iter())
            .filter(|g| g.mutable)
            .map(|g| g.name.as_str())
            .collect();
        // The rows' functions that may be given, then the flattened methods'.
        let given = (program.functions.iter())
            .filter(|f| is_given(f) || is_given_generic(f, &f.name) && b.row(f).is_some());
        let (mut cut, flat): (Vec<&Function>, Vec<&Function>) =
            given.partition(|f| b.row(f).is_some());
        // The parse flattens impl members after the top-level functions, and
        // the rows run in source order.
        cut.sort_unstable_by_key(|f| (f.line, f.col));
        let mut stateful = HashSet::new();
        let homes = Keys::default();
        for f in cut.into_iter().chain(flat) {
            let row = b
                .row(f)
                .filter(|_| f.body.written().is_some_and(|b| b.stmts.is_empty()));
            let parsed = match row {
                Some(r) => Some(b.parse(&r.cut, &f.type_params).map_err(in_key)?),
                None => None,
            };
            let mut names: Vec<&str> = Vec::new();
            // A call on a value of a language type that has the function names
            // it `T.f`, so no other type's `f` is reached.
            let mut owned: Vec<(&str, &str)> = Vec::new();
            if let Some(body) = parsed.as_ref().or(f.body.written()) {
                crate::ast::spelled_keyed(body, &mut names, &mut |n, recv| {
                    let key = homes.receiver(&f.params, body, recv);
                    let row = key.and_then(|k| {
                        let rows = crate::prelude::TYPE_HOME_FNS;
                        rows.iter().find(|(t, g)| *t == k && *g == n)
                    });
                    owned.extend(row);
                    row.is_some()
                });
                calls_only(body, &mut names, 0);
            }
            // The program's callbacks may decide where a call ends a borrow
            // of the state, and a given body keeps its own load's verdict.
            // Only a body that names the state can hold a borrow of it,
            // because nothing may return one. Such a row is given only where
            // its module's own load found its calls closed ([`read_closed`]);
            // such a flattened method never is.
            if names.iter().any(|n| state.contains(n)) {
                if b.row(f).is_none() {
                    continue;
                }
                stateful.insert(f.name.to_string());
            }
            let body = parsed.as_ref().or(f.body.written());
            names.extend(body.filter(|b| b.writes_await()).map(|_| GivenNames::AWAIT));
            names.sort_unstable();
            names.dedup();
            spells.push_str(&f.name);
            spells.push(' ');
            for n in names {
                spells.push_str(n);
                spells.push(' ');
            }
            owned.sort_unstable();
            owned.dedup();
            for (t, g) in owned {
                spells.push_str(&crate::ast::owned_name(t, g));
                spells.push(' ');
            }
            spells.push('\n');
        }
        // A top-level function's row and each deferred impl block, in source
        // order, are cut; each keeps its newlines.
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let laws: Vec<Law> = (program.lemmas.iter())
            .filter_map(|t| Law::of(t, text, &starts))
            .collect();
        let mut cuts: Vec<std::ops::Range<usize>> = (b.rows.iter())
            .filter(|r| !b.name(r).contains('$'))
            .map(|r| r.from..r.to)
            .chain(deferred.iter().cloned())
            .chain(laws.iter().map(|l| l.span.clone()))
            .collect();
        cuts.sort_unstable_by_key(|c| c.start);
        let mut out = String::with_capacity(text.len() / 4);
        let mut from = 0;
        // An impl member's declaration stays, because its impl conforms by it,
        // and the interface's parse skims its body.
        for c in cuts {
            out.push_str(&text[from..c.start]);
            out.extend(text[c.clone()].chars().filter(|c| *c == '\n'));
            from = c.end;
        }
        out.push_str(&text[from..]);
        let out = cut_tests(out).map_err(|d| in_key(vec![d]))?;
        Ok(Interface {
            refs: (*full.refs).clone(),
            gen_refs: (*full.gen_refs).clone(),
            mentions: full.mentions.clone(),
            answers: b.answers.clone(),
            stateful,
            imports: (program.imports.iter())
                .map(|i| format!("{}:{}\n", i.line, i.col))
                .collect(),
            spells: spells.into(),
            rows: b.table.to_string(),
            deferred: (deferred.iter())
                .map(|c| format!("{} {}\n", c.start, c.end))
                .collect(),
            laws: laws.iter().map(Law::render).collect(),
            text: out,
        })
    }

    /// The entry as text: the tag line, the counted refs, gen refs, mentions, answers
    /// and stateful rows, the given bodies' names, the rows and the kept
    /// imports, each after its length in bytes, then the cut text.
    fn render(&self, key: &str) -> String {
        let mut body = String::new();
        let set = |body: &mut String, names: &HashSet<String>| {
            let mut names: Vec<&String> = names.iter().collect();
            names.sort();
            body.push_str(&format!("{}\n", names.len()));
            for n in names {
                body.push_str(n);
                body.push('\n');
            }
        };
        set(&mut body, &self.refs);
        set(&mut body, &self.gen_refs);
        body.push_str(&format!("{}\n", self.mentions.iter().count()));
        body.push_str(&self.mentions.0);
        set(&mut body, &self.answers);
        set(&mut body, &self.stateful);
        let tables = [
            &*self.spells,
            &self.rows,
            &self.imports,
            &self.deferred,
            &self.laws,
        ];
        for table in tables {
            body.push_str(&format!("{}\n", table.len()));
            body.push_str(table);
        }
        body.push_str(&self.text);
        let tag = gen_cache_tag(key, body.as_bytes());
        format!("{INTERFACE_TAG} {tag}\n{body}")
    }

    /// Reads what [`Interface::render`] wrote under `key`; `None` for a
    /// foreign, damaged or other-format entry.
    fn read(key: &str, text: &str) -> Option<Interface> {
        let (head, body) = text.split_once('\n')?;
        let tag = head.strip_prefix(INTERFACE_TAG)?.strip_prefix(' ')?;
        if gen_cache_tag(key, body.as_bytes()) != tag {
            return None;
        }
        let mut rest = body;
        let mentions = |rest: &mut &str| -> Option<Mentions> {
            let (n, tail) = rest.split_once('\n')?;
            let n: usize = n.parse().ok()?;
            let len = (tail.split_inclusive('\n').take(n))
                .map(str::len)
                .sum::<usize>();
            let text = tail.get(..len).filter(|t| t.lines().count() == n)?;
            *rest = &tail[len..];
            Some(Mentions(text.to_string()))
        };
        let names = |rest: &mut &str| -> Option<HashSet<String>> {
            let (n, tail) = rest.split_once('\n')?;
            *rest = tail;
            (0..n.parse::<usize>().ok()?)
                .map(|_| {
                    let (name, tail) = rest.split_once('\n')?;
                    *rest = tail;
                    Some(name.to_string())
                })
                .collect()
        };
        let (refs, gen_refs) = (names(&mut rest)?, names(&mut rest)?);
        let mentions = mentions(&mut rest)?;
        let (answers, stateful) = (names(&mut rest)?, names(&mut rest)?);
        let mut table = || -> Option<&str> {
            let (n, tail) = rest.split_once('\n')?;
            let n: usize = n.parse().ok()?;
            let table = tail.get(..n)?;
            rest = tail.get(n..)?;
            Some(table)
        };
        let (spells, rows, imports) = (table()?, table()?, table()?);
        let (deferred, laws) = (table()?, table()?);
        Some(Interface {
            refs,
            gen_refs,
            mentions,
            answers,
            stateful,
            imports: imports.to_string(),
            spells: spells.into(),
            rows: rows.to_string(),
            deferred: deferred.to_string(),
            laws: laws.to_string(),
            text: rest.to_string(),
        })
    }
}

/// The format word that opens a std module's closed entry.
const CLOSED_TAG: &str = "closed1";

/// The cache key of std module `owner`'s closed entry at text hash `hash`.
fn closed_key(owner: &str, hash: &str) -> String {
    let seed = format!("{CLOSED_TAG}\0{owner}\0{hash}");
    format!("closed-{}", crate::hash::sha256_hex(seed.as_bytes()))
}

/// Writes std module `owner`'s closed entry: each function of its own load,
/// by module key and written name, whose every call has one answer in every
/// program (`vyrn_lower::effects::StateUse::opens`). It records what the
/// module's rows entry records, the files the own load read with
/// `inputs` and the text hash of each module its generator imports wrote,
/// so the two go stale together. [`read_closed`] reads it.
pub fn put_closed(
    resolver: &dyn ModuleResolver,
    owner: &str,
    hash: &str,
    inputs: &Inputs,
    generated: &[(String, String)],
    closed: &[(String, String)],
) {
    let key = closed_key(owner, hash);
    let mut body = String::new();
    inputs.render(&mut body);
    for pairs in [generated, closed] {
        body.push_str(&format!("{}\n", pairs.len()));
        for (a, b) in pairs {
            body.push_str(&format!("{a} {b}\n"));
        }
    }
    let tag = gen_cache_tag(&key, body.as_bytes());
    resolver.gen_cache_put(&key, &format!("{CLOSED_TAG} {tag}\n{body}"));
}

/// The rows of module `m`, whose cut functions `b` holds, that its owner's
/// closed entry ([`put_closed`]) gives, if the entry is fresh: each file it
/// records still holds what the own load read, and `modules` holds each
/// generated module it records at the same hash. `read` keeps each file's
/// answer for the load's later entries. `None` for a missing, damaged,
/// foreign or stale entry, and under `VYRN_NO_GEN_CACHE`: then no stateful row
/// of `m` is given.
fn read_closed<'b>(
    resolver: &dyn ModuleResolver,
    m: &Module,
    b: &'b Bodies,
    modules: &[Module],
    read: &mut HashMap<String, Option<String>>,
) -> Option<HashSet<&'b str>> {
    if gen_cache_off() {
        return None;
    }
    let _p = crate::prof::phase("closed: read");
    let owner = generated_importer(&m.key).unwrap_or(&m.key);
    let hash = (modules.iter().find(|o| o.key == owner))?.hash.as_deref()?;
    let key = closed_key(owner, hash);
    let text = resolver.gen_cache_get(&key)?;
    let (head, body) = text.split_once('\n')?;
    let tag = head.strip_prefix(CLOSED_TAG)?.strip_prefix(' ')?;
    if gen_cache_tag(&key, body.as_bytes()) != tag {
        return None;
    }
    let mut lines = body.split_terminator('\n');
    let inputs = Inputs::read(&mut || lines.next())?;
    let mut pairs = || -> Option<Vec<(String, String)>> {
        let n: usize = lines.next()?.parse().ok()?;
        (0..n)
            .map(|_| {
                // A path may hold a space; a name and a hash never do.
                let (a, b) = lines.next()?.rsplit_once(' ')?;
                Some((a.to_string(), b.to_string()))
            })
            .collect()
    };
    let (generated, closed) = (pairs()?, pairs()?);
    let linked = |(k, h): &(String, String)| {
        (modules.iter()).any(|m| m.key == *k && m.hash.as_deref() == Some(h.as_str()))
    };
    let fresh = !inputs.hashes.is_empty()
        && generated.iter().all(linked)
        && all_fresh(&inputs.hashes, &inputs.stamps, resolver, read);
    let rows = (b.rows.iter().map(|r| b.name(r)))
        .filter(|n| closed.iter().any(|(k, c)| *k == m.key && c == n));
    (fresh && lines.next().is_none()).then(|| rows.collect())
}

/// Whether a type or a function of `p` holds an annotation.
fn annotated(p: &Program) -> bool {
    let types = p.type_decls.iter().map(|t| &t.annotations);
    let fns = p.functions.iter().map(|f| &f.annotations);
    types.chain(fns).any(|a| !a.is_empty())
}

/// The `gen fn` `name` that program `p` exports.
fn exported_gen<'a>(p: &'a Program, name: &str) -> Option<&'a Function> {
    (p.functions.iter()).find(|f| f.name == name && f.is_gen && f.exported)
}

/// The row of the `gen fn` `name` that module `m` exports, where its parse
/// left the declaration out ([`interface_parse`]).
fn gen_row<'a>(m: &'a Module, name: &str) -> Option<(&'a Bodies, usize)> {
    let b = m.cut.as_ref()?.bodies.as_ref()?;
    let ri = (b.rows.iter()).position(|r| r.gen && r.exported && b.name(r) == name)?;
    Some((b, ri))
}

/// The `gen fn` `name` that module `m` exports, its declaration parsed
/// from its row where the parse left it out.
fn module_gen(m: &Module, name: &str) -> Option<GenFn> {
    if let Some(f) = exported_gen(&m.program, name) {
        return Some(GenFn::of(f));
    }
    let (b, ri) = gen_row(m, name)?;
    let f = b.declarations(&[ri], &m.key, "").ok()?.0.pop()?;
    Some(GenFn::of(&f))
}

/// How many arguments a generator's call may write: all of its parameters, or
/// fewer where the last ones have defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Arity {
    least: usize,
    most: usize,
}

impl Arity {
    fn of(params: &[Param]) -> Arity {
        let defaults = params.iter().filter(|p| p.default.is_some()).count();
        Arity {
            least: params.len() - defaults,
            most: params.len(),
        }
    }

    /// The function that a call of the generator `name` with `got` arguments runs:
    /// `name` itself, or the one that passes the defaults left out
    /// ([`crate::ast::short_name`]). `skip` parameters are not the call's to write.
    fn run(self, name: &str, got: usize, skip: usize) -> Result<String, Rule> {
        let n = got + skip;
        if n == self.most {
            return Ok(name.to_string());
        }
        if self.least <= n && n < self.most {
            return Ok(crate::ast::short_name(name, n));
        }
        let (least, most) = (self.least.saturating_sub(skip), self.most - skip);
        let want = match least < most {
            true => format!("{least} to {most}"),
            false => most.to_string(),
        };
        Err(rule!(GenImportArity, name, want, got))
    }
}

/// An exported `gen fn` as a load reads it: what a generator import checks its
/// call against, and the paths its `export to` admits.
#[derive(Clone, Debug, PartialEq)]
struct GenFn {
    name: String,
    takes: Arity,
    /// The return type as a sentence spells it, when it is not `Code`.
    ret: Option<String>,
    export_to: std::sync::Arc<[String]>,
}

impl GenFn {
    fn of(f: &Function) -> GenFn {
        let code = f.ret == Type::Named("Code".into());
        GenFn {
            name: f.name.to_string(),
            takes: Arity::of(&f.params),
            ret: (!code).then(|| f.ret.to_string()),
            export_to: f.export_to.clone(),
        }
    }
}

/// A module's exported gen fns, in source order.
type GenFns = Vec<GenFn>;

fn gen_fns(p: &Program) -> GenFns {
    let gens = (p.functions.iter()).filter(|f| f.is_gen && f.exported);
    gens.map(GenFn::of).collect()
}

fn gen_fn<'a>(gens: &'a [GenFn], name: &str) -> Option<&'a GenFn> {
    gens.iter().find(|g| g.name == name)
}

/// The exported gen fns of `target` when import `imp` of the module `key` needs
/// nothing of `target` linked: each name is an admitted exported `gen fn` of the
/// std module `target`, and `key` spells it only on a generator import line. A
/// generator runs in its own load ([`checked_generator`]), and std checks its
/// modules as roots of their own loads, so the program holds nothing of `target`.
/// The gen fns are the ones a fresh cache entry of `key`'s generator import
/// recorded ([`recorded_gens`]), else `target`'s parse. Both are the gen fns of
/// the bytes `target` holds, so a hit and a miss load one module set. `None`
/// sends the import through [`load_modules`]'s ordinary path, which states every
/// refusal. A user's module always links: each of its bodies stays checked. A
/// load under a floor or an audience links it too, because both walk the
/// whole closure.
#[allow(clippy::too_many_arguments)]
fn unlinked_import(
    imp: &ImportDecl,
    target: &str,
    (key, parsed, program): (&str, &Parsed, &Program),
    hand_written: bool,
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    (real_paths, read): (
        &mut HashMap<String, Option<String>>,
        &mut HashMap<String, Option<String>>,
    ),
) -> Option<GenFns> {
    if opts.artifacts.is_some()
        || opts.audience.is_some()
        || imp.namespace.is_some()
        || imp.names.is_empty()
    {
        return None;
    }
    let bindings = |n: &str| {
        let by_name = |i: &ImportDecl| i.names.iter().filter(|x| x.local() == n).count();
        let by_ns = |i: &ImportDecl| usize::from(i.namespace.as_deref() == Some(n));
        (program.imports.iter())
            .map(|i| by_name(i) + by_ns(i))
            .sum::<usize>()
    };
    // An annotation's generator runs in its own load too ([`annotate`]).
    let on_a_generator_line = |n: &str| {
        (program.imports.iter())
            .any(|i| matches!(&i.source, ImportSource::Generator { name, .. } if name == n))
            || (program.type_decls.iter().flat_map(|t| &t.annotations)).any(|a| a.name() == n)
    };
    let only_named = imp.names.iter().all(|n| {
        let name = n.original.as_str();
        n.local() == name
            && on_a_generator_line(name)
            && bindings(name) == 1
            && !parsed.refs.contains(name)
            && !parsed.mentions.contains(name)
            && !decls(program).any(|d| d.name == name)
            && !parsed.bodies.as_ref().is_some_and(|b| b.declares(name))
    });
    if !only_named || !in_std(target, opts) {
        return None;
    }
    let gens = match recorded_gens(imp, target, (key, program), root_key, opts, resolver, read) {
        Some(gens) => gens,
        None => {
            let text = resolver.read(target).ok()?;
            let (found, _) = module_parse(target, &text, &text_hash(&text), root_key, opts).ok()?;
            gen_fns(&found)
        }
    };
    let usable = imp.names.iter().all(|n| {
        gen_fn(&gens, &n.original).is_some_and(|g| {
            g.export_to.is_empty()
                || (hand_written && admits(&g.export_to, target, Judged(key), opts, real_paths))
        })
    });
    usable.then_some(gens)
}

/// The exported gen fns of `target` that the fresh cache entry of the first
/// generator import of `program`, the module `key`, that spells a name of `imp`
/// recorded, when its arguments are constants.
fn recorded_gens(
    imp: &ImportDecl,
    target: &str,
    (key, program): (&str, &Program),
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    read: &mut HashMap<String, Option<String>>,
) -> Option<GenFns> {
    let line = |n: &crate::ast::ImportName| {
        (program.imports.iter()).find_map(|i| match &i.source {
            ImportSource::Generator { name, args, .. } if *name == n.original => Some((name, args)),
            _ => None,
        })
    };
    let (name, args) = imp
        .names
        .iter()
        .find_map(line)
        .filter(|_| !gen_cache_off())?;
    let empty = HashMap::new();
    let consts: Option<Vec<_>> = (args.iter())
        .map(|a| crate::consteval::eval(a, &empty))
        .collect();
    let consts = consts?;
    let call = gen_call(key, &consts, root_key, opts);
    let keys = generator_cache_keys(target, name, &call, opts);
    cached(&keys, target, opts, resolver, read)?.gens.clone()
}

/// A generator cache entry: its recorded `(input, hash)` pairs, the stamps
/// that vouch for some of them ([`vouched_stamps`]), the exported gen fns of
/// the generator's module when it is a std module ([`declared_gens`]), and its
/// output.
struct CacheEntry {
    inputs: GenDeps,
    stamps: Stamps,
    gens: Option<GenFns>,
    written: Written,
}

/// A settled stamp per recorded file input, by the input's path. An input with
/// none is read and hashed.
type Stamps = HashMap<String, crate::manifest::Stamp>;

/// A generation's output and what it depends on.
pub(crate) struct Generated {
    pub(crate) written: Written,
    inputs: GenDeps,
}

/// The key of a generator's path argument under `std/`, which names a file beside
/// std's modules, as an import does.
pub(crate) fn std_input(arg: &str, std_root: Option<&str>) -> Option<String> {
    let rest = arg.strip_prefix("std/")?;
    Some(normalize(&format!("{}/{rest}", std_root?)))
}

/// The target of the import of `program` that binds `name`, as far as
/// `targets` resolved them.
fn bound_target<'a>(
    program: &Program,
    targets: &'a [Option<String>],
    name: &str,
) -> Option<&'a str> {
    let binds = |i: &ImportDecl| i.names.iter().any(|n| n.local() == name);
    let at = program.imports.iter().position(binds)?;
    targets[at].as_deref()
}

/// The key of the module the generator call `name(args)` of `importer` writes.
fn written_key(name: &str, args: &str, importer: &str) -> String {
    format!("generated by {name}({args}){GEN_SEP}{importer}")
}

/// Runs a generator-call import target and returns the generated
/// module's key, with what the generator wrote, or `None` when it is already
/// synthesized.
///
/// The arguments must be constants. Identical calls share one key. On a cache
/// miss the generator is loaded, checked and run in the mediated sandbox, and
/// the output is cached under its recorded inputs.
#[allow(clippy::too_many_arguments)]
fn run_generator(
    importer: &str,
    name: &str,
    args: &[Expr],
    line: usize,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    home: Option<(&str, GenFn)>,
    states: &HashMap<String, bool>,
    identities: &mut HashMap<String, String>,
    shared: (&mut HashMap<String, Option<String>>, &mut CheckedGens),
    root_key: &str,
) -> Result<(String, Option<Generated>), Vec<Diagnostic>> {
    let err = |rule: Rule| -> Vec<Diagnostic> { vec![load_error(importer, root_key, line, rule)] };

    // Arguments must be compile-time constants.
    let empty = HashMap::new();
    let mut consts = Vec::with_capacity(args.len());
    for a in args {
        match crate::consteval::eval(a, &empty) {
            Some(c) => consts.push(c),
            None => return Err(err(rule!(GenImportConstArgs, name))),
        }
    }
    let arg_repr = args_repr(&consts);

    // Identity: the generator name, each string path argument rebased
    // onto the importer's directory, and every other argument verbatim. Two
    // imports whose paths resolve alike share one module and its state. The
    // banner anchors that module's imports at the first importer; the output is
    // a pure function of these inputs, so a later importer gets the same bytes.
    let mut ident = format!("{name}\u{0}");
    for c in &consts {
        match c {
            crate::consteval::ConstVal::Str(s) => match std_input(s, opts.std_root.as_deref()) {
                Some(key) => ident.push_str(&key),
                None => ident.push_str(&join_importer_dir(importer, s)),
            },
            other => ident.push_str(&other.to_string()),
        }
        ident.push('\u{0}');
    }
    if let Some(existing) = identities.get(&ident) {
        return Ok((existing.clone(), None));
    }

    // The module's key is its diagnostic banner: the raw spelling and importer,
    // for readable `emit-gen` output. An exact repeat short-circuits on it.
    let gen_key = written_key(name, &arg_repr, importer);
    if states.contains_key(&gen_key) {
        return Ok((gen_key, None));
    }
    identities.insert(ident, gen_key.clone());

    // The generator must be an exported `gen fn` in a module this file loaded.
    let (gen_mod_key, gen_fn) = home.ok_or_else(|| err(rule!(GenImportNotGen, name)))?;
    let run = gen_fn.takes.run(name, consts.len(), 0).map_err(err)?;
    if let Some(ret) = &gen_fn.ret {
        return Err(err(rule!(GenImportNotCode, name, ret)));
    }
    let generated = run_resolved(
        importer,
        &run,
        (&consts, &[]),
        gen_mod_key,
        Site { line, root_key },
        (true, false),
        opts,
        resolver,
        engine,
        shared,
    )?;
    Ok((gen_key, Some(generated)))
}

/// The import that binds the name annotation `a` calls or names bare, as the
/// module it reaches and the name that module declares, and the arguments. A
/// record literal is data and answers `None`.
fn annotation_import<'a>(
    a: &'a Annotation,
    imports: &[ImportDecl],
    targets: &'a [String],
) -> Option<(&'a String, String, &'a [Expr])> {
    let (ns, written, args) = match &a.expr {
        Expr::Var { name, .. } => (None, name, &[][..]),
        Expr::Call {
            name,
            args,
            form: CallForm::Plain,
            ..
        } => (None, name, &args[..]),
        Expr::Field { expr, field, .. } => match &**expr {
            Expr::Var { name: ns, .. } => (Some(ns), field, &[][..]),
            _ => return None,
        },
        Expr::Call {
            name,
            args,
            form: CallForm::Method,
            ..
        } => match args.first() {
            Some(Expr::Var { name: ns, .. }) => (Some(ns), name, &args[1..]),
            _ => return None,
        },
        _ => return None,
    };
    let (target, name) = (imports.iter().zip(targets)).find_map(|(i, target)| {
        let bound = match ns {
            Some(ns) => (i.namespace.as_ref() == Some(ns)).then(|| written.clone()),
            None => (i.names.iter())
                .find(|n| n.local() == written)
                .map(|n| n.original.clone()),
        };
        Some((target, bound?))
    })?;
    Some((target, name, args))
}

/// Runs each generator annotation of the module `key`, in source order, on its
/// declaration as written, and visits what it writes as a module that joins
/// `key` ([`Module::joins`]). An annotation whose name is no imported `gen fn`
/// is data, which the checker judges. The module's imports are loaded, so
/// each generator reads them whole and `key` as written.
#[allow(clippy::too_many_arguments)]
fn annotate(
    key: &str,
    (text, program, targets): (&str, &mut Program, &[String]),
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    w: &mut Work,
    root_key: &str,
    visit: Visit,
) -> Result<(), Vec<Diagnostic>> {
    for a in program.functions.iter().flat_map(|f| &f.annotations) {
        let found = annotation_import(a, &program.imports, targets);
        if let Some((target, name, _)) = found {
            if annotation_gen(target, &name, w, root_key, opts, resolver).is_some() {
                let d =
                    Diagnostic::refusal(a.line, a.col, "load", rule!(AnnotationGenOnMember, name));
                return Err(vec![in_module(d, key, root_key)]);
            }
        }
    }
    let mut runs = Vec::new();
    for (ti, t) in program.type_decls.iter_mut().enumerate() {
        for (ai, a) in t.annotations.iter_mut().enumerate() {
            let at = |rule: Rule| {
                let d = Diagnostic::refusal(a.line, a.col, "load", rule);
                vec![in_module(d, key, root_key)]
            };
            let found = annotation_import(a, &program.imports, targets);
            let Some((target, name, args)) = found else {
                continue;
            };
            let Some((params, ret)) = annotation_gen(target, &name, w, root_key, opts, resolver)
            else {
                continue;
            };
            if a.member.is_some() {
                return Err(at(rule!(AnnotationGenOnMember, name)));
            }
            let named =
                |p: Option<&Param>, ty: &str| p.is_some_and(|p| p.ty == Type::Named(ty.into()));
            if !(named(params.first(), "TypeCode") && named(params.get(1), "ModuleInterface")) {
                return Err(at(rule!(AnnotationGenSignature, name)));
            }
            if ret != Type::Named("Code".into()) {
                return Err(at(rule!(GenImportNotCode, name, ret = ret.to_string())));
            }
            let empty = HashMap::new();
            let consts: Option<Vec<_>> = args
                .iter()
                .map(|e| crate::consteval::eval(e, &empty))
                .collect();
            let Some(consts) = consts else {
                return Err(at(rule!(AnnotationConstArgs, name)));
            };
            let run = Arity::of(&params).run(&name, consts.len(), 2);
            let run = run.map_err(at)?;
            let params = params[2..].iter().map(|p| p.name.to_string()).collect();
            a.generator = Some(AnnotationGen {
                module: target.clone(),
                params,
            });
            runs.push((ti, ai, (name, run), consts));
        }
    }
    if runs.is_empty() {
        return Ok(());
    }
    // `types` declares each name as this module wrote it, then as the first
    // loaded module that declares it does. ponytail: a name two loaded
    // modules declare reads the first; a resolver per import scope if one
    // generator ever reads a second.
    let mut types: HashMap<String, TypeDecl> = HashMap::new();
    let loaded = w.modules.iter().map(|m| &m.program);
    for p in std::iter::once(&*program).chain(loaded) {
        for t in &p.type_decls {
            types.entry(t.name.clone()).or_insert_with(|| {
                let mut t = t.clone();
                for a in &mut t.annotations {
                    body_expr_mut(&mut a.expr, &HashSet::new(), &mut Declared(&p.imports));
                }
                t
            });
        }
    }
    let std_root = opts.std_root.as_deref();
    let mut specifiers: HashMap<Option<Name>, String> = HashMap::new();
    for t in types.values() {
        if let Some(m) = t.module.as_ref().filter(|m| *m != key) {
            let spec = || import_specifier(dir_of(key), m, std_root);
            specifiers.entry(Some(m.clone())).or_insert_with(spec);
        }
    }
    let own = (key != root_key).then(|| Name::from(key));
    let origins = crate::schema_reflect::Origins::new([(own, key, text)]);
    let mut written: Vec<(String, usize)> =
        (decls(program).map(|d| (d.name.to_string(), d.line))).collect();
    for (ti, ai, (name, run), consts) in runs {
        let t = &types[&program.type_decls[ti].name];
        // `types` holds the first declaration of a name. The checker refuses a second one.
        if t.line != program.type_decls[ti].line {
            continue;
        }
        let a = &t.annotations[ai];
        let g = a.generator.as_ref().expect("the pass above resolved it");
        let (code, iface) = crate::schema_reflect::annotated_lit(t, &types, &specifiers, &origins);
        let reflected = [code, iface];
        let site = Site {
            line: a.line,
            root_key,
        };
        let shared = (&mut w.inputs, &mut w.checked);
        let call = (consts.as_slice(), &reflected[..]);
        let g = run_resolved(
            key,
            &run,
            call,
            &g.module,
            site,
            (true, false),
            opts,
            resolver,
            engine,
            shared,
        )?;
        let banner = format!(
            "generated by @{name}({}) on {}{GEN_SEP}{key}",
            args_repr(&consts),
            t.name
        );
        let (exported, line, col) = (t.exported, a.line, a.col);
        visit(
            &banner,
            Some(&g.written.source),
            Some((&g, (line, col))),
            opts,
            resolver,
            engine,
            w,
            root_key,
        )?;
        let refuse = |rule: Rule| {
            let d = Diagnostic::refusal(line, col, "load", rule);
            vec![in_module(d, key, root_key)]
        };
        let Some(out) = w.modules.iter_mut().find(|m| m.key == banner) else {
            continue;
        };
        if decls(&out.program).any(|d| d.exported) {
            return Err(refuse(rule!(AnnotationWroteExport, name)));
        }
        if annotated(&out.program) {
            return Err(refuse(rule!(AnnotationWroteAnnotation, name)));
        }
        let mut wrote = Vec::new();
        for d in decls(&out.program) {
            if let Some((other, at_line)) = written.iter().find(|(n, _)| n == d.name) {
                let other = other.clone();
                return Err(refuse(rule!(
                    AnnotationWroteTwice,
                    name,
                    other,
                    line = at_line.to_string()
                )));
            }
            wrote.push((d.name.to_string(), line));
        }
        written.extend(wrote);
        for x in exported_mut(&mut out.program) {
            *x = exported;
        }
        // The output reads this module's names as its own and the names this
        // module imports, so it holds a copy of each import it does not make. This module
        // is judged by its own, so the copy has no line, as an import no one wrote.
        let binds: HashSet<String> = (out.program.imports.iter())
            .flat_map(|i| {
                i.names
                    .iter()
                    .map(|n| n.local().to_string())
                    .chain(i.namespace.clone())
            })
            .collect();
        for (imp, target) in program.imports.iter().zip(targets) {
            let mut imp = imp.clone();
            imp.line = 0;
            imp.names.retain(|n| !binds.contains(n.local()));
            let ns_free = imp.namespace.as_ref().is_none_or(|ns| !binds.contains(ns));
            if (imp.namespace.is_some() && ns_free) || !imp.names.is_empty() {
                out.program.imports.push(imp);
                out.import_targets.push(target.clone());
            }
        }
        out.joins = Some(key.to_string());
    }
    Ok(())
}

/// Spells each name an unlinked module's imports bind as its own module
/// declares it: `O` of `import { Opt as O }`, and `ns.Opt`.
struct Declared<'a>(&'a [ImportDecl]);

impl Declared<'_> {
    fn is_ns(&self, e: &Expr) -> bool {
        matches!(e, Expr::Var { name, .. }
            if self.0.iter().any(|i| i.namespace.as_deref() == Some(name)))
    }

    fn own(&self, name: &mut String) {
        if let Some((ns, n)) = name.split_once('.') {
            if self.0.iter().any(|i| i.namespace.as_deref() == Some(ns)) {
                *name = n.to_string();
                return;
            }
        }
        let bound = self.0.iter().flat_map(|i| &i.names);
        if let Some(n) = bound.into_iter().find(|n| n.local() == *name) {
            name.clone_from(&n.original);
        }
    }
}

impl BodyVisitMut for Declared<'_> {
    fn expr(&mut self, e: &mut Expr, _: &HashSet<String>) -> bool {
        match e {
            Expr::Field {
                expr, field, line, ..
            } if self.is_ns(expr) => *e = Expr::var(std::mem::take(field), *line),
            Expr::Call {
                name, args, form, ..
            } => {
                if *form == CallForm::Method && args.first().is_some_and(|a| self.is_ns(a)) {
                    args.remove(0);
                    *form = CallForm::Plain;
                } else {
                    self.own(name);
                }
            }
            Expr::Var { name, .. } | Expr::StructLit { name, .. } => self.own(name),
            _ => {}
        }
        true
    }
}

/// [`load_modules`]'s walk, which enters one module and what it imports.
type Visit = fn(
    &str,
    Option<&str>,
    Option<(&Generated, (usize, usize))>,
    &LoadOptions,
    &dyn ModuleResolver,
    Option<&crate::gen::GenEngine>,
    &mut Work,
    &str,
) -> Result<(), Vec<Diagnostic>>;

/// The `exported` flag of each declaration of `p` that has one.
fn exported_mut(p: &mut Program) -> impl Iterator<Item = &mut bool> {
    (p.functions.iter_mut().map(|f| &mut f.exported))
        .chain(p.type_decls.iter_mut().map(|t| &mut t.exported))
        .chain(p.protocols.iter_mut().map(|x| &mut x.exported))
        .chain(p.contracts.iter_mut().map(|c| &mut c.exported))
        .chain((p.theorems.iter_mut().chain(&mut p.lemmas)).map(|t| &mut t.exported))
}

/// [`gen_signature`] of `name` in the module `target`, linked or not.
fn annotation_gen(
    target: &str,
    name: &str,
    w: &Work,
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Option<(Vec<Param>, Type)> {
    match w.modules.iter().find(|m| m.key == target) {
        Some(m) => gen_signature(m, name),
        None => unlinked_signature(target, name, root_key, opts, resolver),
    }
}

/// The parameters and the result of the `gen fn` `name` that module `m`
/// exports, its declaration parsed from its row where the parse left it out.
fn gen_signature(m: &Module, name: &str) -> Option<(Vec<Param>, Type)> {
    if let Some(f) = exported_gen(&m.program, name) {
        return Some((f.params.clone(), f.ret.clone()));
    }
    let (b, ri) = gen_row(m, name)?;
    let f = b.declarations(&[ri], &m.key, "").ok()?.0.pop()?;
    Some((f.params, f.ret))
}

/// [`gen_signature`] of the std module `target` that [`unlinked_import`] left
/// out of the load, read from its parse.
fn unlinked_signature(
    target: &str,
    name: &str,
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Option<(Vec<Param>, Type)> {
    let text = resolver.read(target).ok()?;
    let (found, _) = module_parse(target, &text, &text_hash(&text), root_key, opts).ok()?;
    let f = exported_gen(&found, name)?;
    Some((f.params.clone(), f.ret.clone()))
}

/// The constants of a generator call as its banner spells them.
fn args_repr(consts: &[crate::consteval::ConstVal]) -> String {
    consts
        .iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// `s` joined to the directory of the file that wrote a generator call. A
/// generator imported by a generated module resolves its path arguments against
/// the real importing file, not the banner key, as `resolve_spec` does.
fn join_importer_dir(importer: &str, s: &str) -> String {
    joined(dir_of(generated_importer(importer).unwrap_or(importer)), s)
}

/// Runs the exported `gen fn` whose name starts with `prefix` that the editor
/// companion of the module `spec` names, or of a module it imports, declares,
/// as an import `from <name>(args)` written in `importer` would, and returns
/// what it wrote unparsed. `None` when no such function takes `args.len()`
/// parameters.
///
/// A module's editor companion is `<stem>.editor.vyrn` beside it; no program
/// links it, so its functions cost a program nothing. The search takes the
/// module's companion first, then those of the modules it imports, depth first
/// in import order. A name is program-wide, so the prefix lets two companions
/// carry their own slug (`vyrnCompleteVyx`) and link into one program, as
/// `symbolMap` does. With `cache` false the generation cache is neither read
/// nor written: a call per cursor position would fill it with entries nothing
/// reads again. The checked generator program is reused while its sources are
/// unchanged.
#[allow(clippy::too_many_arguments)]
pub fn call_generator(
    importer: &str,
    spec: &str,
    prefix: &str,
    args: &[crate::consteval::ConstVal],
    cache: bool,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Option<Result<crate::gen::Written, Vec<Diagnostic>>> {
    let key = resolve_spec(spec, importer, opts).ok()?;
    let memo_key = (key.clone(), prefix.to_string(), args.len());
    let held = GEN_EXPORTS.with(|m| m.borrow().get(&memo_key).cloned());
    let held = held.filter(|(texts, _)| texts.iter().all(|(p, t)| resolver.read(p).ok() == *t));
    let (module, name) = match held {
        Some((_, found)) => found?,
        None => {
            let (mut seen, mut texts) = (HashSet::new(), Vec::new());
            let found = gen_export(
                &key,
                prefix,
                args.len(),
                opts,
                resolver,
                &mut seen,
                &mut texts,
            );
            GEN_EXPORTS.with(|m| m.borrow_mut().insert(memo_key, (texts, found.clone())));
            found?
        }
    };
    Some(run_gen_fn(
        importer, &module, &name, args, cache, opts, resolver, engine,
    ))
}

/// Runs the `gen fn` `name` of the module at resolver key `module` on `args`, as
/// [`call_generator`] runs what it finds: a function of the module, or one a
/// module written by one of its generator imports exports, such as a written
/// `syntaxReport` module's `report<Start>` ([`vyrn_syntax::Grammar::report_fn`]).
#[allow(clippy::too_many_arguments)]
pub fn run_gen_fn(
    importer: &str,
    module: &str,
    name: &str,
    args: &[crate::consteval::ConstVal],
    cache: bool,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
) -> Result<crate::gen::Written, Vec<Diagnostic>> {
    let site = Site {
        line: 0,
        root_key: importer,
    };
    let generated = run_resolved(
        importer,
        name,
        (args, &[]),
        module,
        site,
        (cache, true),
        opts,
        resolver,
        engine,
        (&mut HashMap::new(), &mut Vec::new()),
    );
    generated.map(|g| g.written)
}

/// What [`gen_export`] answered: the companion and the function, or none, and
/// every text the search read, `None` for a file it could not read.
type GenExport = (Vec<(String, Option<String>)>, Option<(String, String)>);

thread_local! {
    /// [`gen_export`]'s answers by module, prefix and arity, for the editor's
    /// per-keystroke calls; an answer stands while every text it read reads the
    /// same.
    static GEN_EXPORTS: std::cell::RefCell<HashMap<(String, String, usize), GenExport>> =
        std::cell::RefCell::new(HashMap::new());
}

/// The companion and name of the first exported `gen fn` of `arity`
/// parameters whose name starts with `prefix`, beside `key` or a module it
/// imports; see [`call_generator`]. `seen` holds the modules already searched,
/// and `texts` receives each file the search read.
fn gen_export(
    key: &str,
    prefix: &str,
    arity: usize,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    seen: &mut HashSet<String>,
    texts: &mut Vec<(String, Option<String>)>,
) -> Option<(String, String)> {
    if !seen.insert(key.to_string()) {
        return None;
    }
    let mut parse = |k: &str| {
        let text = resolver.read(k).ok();
        texts.push((k.to_string(), text.clone()));
        let tokens = crate::lexer::lex(&text?).ok()?;
        Some(crate::parser::parse_accum(tokens).0)
    };
    let companion = format!("{}.editor.vyrn", key.strip_suffix(".vyrn").unwrap_or(key));
    let own = parse(&companion).and_then(|p| {
        p.functions.into_iter().find(|f| {
            f.is_gen && f.exported && f.name.starts_with(prefix) && f.params.len() == arity
        })
    });
    if let Some(f) = own {
        return Some((companion, f.name.into()));
    }
    let program = parse(key)?;
    program.imports.iter().find_map(|imp| match &imp.source {
        ImportSource::Path(spec) => {
            let next = resolve_spec(spec, key, opts).ok()?;
            gen_export(&next, prefix, arity, opts, resolver, seen, texts)
        }
        ImportSource::Generator { .. } => None,
    })
}

/// Where a generator call stands, for its diagnostics.
#[derive(Clone, Copy)]
struct Site<'a> {
    line: usize,
    root_key: &'a str,
}

/// Runs `name` of the generator module `gen_mod_key` on `consts` after the
/// `reflected` values, as a call written in `importer` ([`generation`]), with
/// the sandbox's input roots its path arguments name. Returns the output text,
/// or the diagnostics at the call. `(cache, memo)` is [`generation`]'s.
#[allow(clippy::too_many_arguments)]
fn run_resolved(
    importer: &str,
    name: &str,
    (consts, reflected): (&[crate::consteval::ConstVal], &[Expr]),
    gen_mod_key: &str,
    site: Site<'_>,
    (cache, memo): (bool, bool),
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    shared: (&mut HashMap<String, Option<String>>, &mut CheckedGens),
) -> Result<Generated, Vec<Diagnostic>> {
    let Site { line, root_key } = site;
    let err = |rule: Rule| -> Vec<Diagnostic> { vec![load_error(importer, root_key, line, rule)] };
    let declared = crate::ast::full_name(name).unwrap_or(name);
    let mut call = gen_call(importer, consts, root_key, opts);
    let arg_repr = call.arg_repr.clone();
    if !reflected.is_empty() {
        call.reflected = reflected;
        call.arg_repr = format!("{arg_repr}\u{0}{reflected:?}");
    }
    let inner = generator_opts(opts, importer).map_err(err)?;
    generation(
        &gen_mod_key,
        name,
        call,
        (cache, memo),
        &inner,
        resolver,
        engine,
        shared,
    )
    .map_err(|f| match f {
        GenFault::Reread(why) => {
            let module = spoken(importer, &gen_mod_key, opts);
            err(rule!(GenModuleReread, module, why))
        }
        // The generator's module is the root of its own load, so a refusal
        // there carries no file; in this load it names the module.
        GenFault::Load(ds) | GenFault::Run(crate::gen::GenError::Refused(ds)) => ds
            .into_iter()
            .map(|d| match d.file {
                Some(_) => d,
                None => in_module(d, &gen_mod_key, root_key),
            })
            .collect(),
        GenFault::Run(crate::gen::GenError::Failed(trap)) => {
            err(rule!(GenFailed, name = declared, args = arg_repr, trap))
        }
        GenFault::Run(crate::gen::GenError::Unchecked) => err(rule!(
            GenFailed,
            name = declared,
            args = arg_repr,
            trap = "the engine asked to check a checked program"
        )),
    })
}

/// The project a load of `root_key` stands in: the manifest's directory, or
/// without a manifest the entry file's directory. A bound at the filesystem
/// root made a refusal depend on the project's depth.
pub(crate) fn project_dir<'a>(opts: &'a LoadOptions, root_key: &'a str) -> &'a str {
    match opts.alias_base.as_deref() {
        Some(base) => base,
        None => dir_of(root_key),
    }
}

/// What the generator import of `consts` written in `importer`, in the load of
/// `root_key`, runs on.
fn gen_call<'a>(
    importer: &str,
    consts: &'a [crate::consteval::ConstVal],
    root_key: &str,
    opts: &LoadOptions,
) -> GenCall<'a> {
    let importer_dir = dir_of(generated_importer(importer).unwrap_or(importer)).to_string();
    let join_dir = |s: &str| join_importer_dir(importer, s);
    // Each constant string path argument is an allowed input root; a path with
    // no extension also admits its `.vyrn` file. A path that names a manifest
    // dependency also admits the key the import map resolves it to,
    // and the pair goes to the sandbox, which cannot resolve aliases. The
    // resolved key joins the cache key, so re-pinning the dependency misses.
    let mut allowed: Vec<String> = Vec::new();
    let mut aliased: Vec<(String, String)> = Vec::new();
    for c in consts {
        if let crate::consteval::ConstVal::Str(s) = c {
            // Empty text names no path, and its key would be the importer's directory.
            if s.is_empty() {
                continue;
            }
            allowed.push(join_dir(s));
            if !s.ends_with(".vyrn") && !s.ends_with(".json") {
                allowed.push(join_dir(&format!("{s}.vyrn")));
            }
            // An alias `resolve_spec` refuses adds no pair, so the read fails as a
            // plain path. The module import of that alias already reports the
            // manifest's fault.
            if opts.aliases.contains_key(s.as_str()) {
                if let Ok(key) = resolve_spec(s, importer, opts) {
                    allowed.push(key.clone());
                    aliased.push((s.clone(), key));
                }
            }
        }
    }
    let project = project_dir(opts, root_key).to_string();
    let held = held_in(&importer_dir, &project, opts);
    GenCall {
        consts,
        reflected: &[],
        arg_repr: args_repr(consts),
        project,
        scope: crate::gen::Scope {
            importer_dir,
            allowed,
            aliased,
            held,
        },
    }
}

/// The folders a module in `dir` may have a generator read in: its pinned tree where it is
/// remote, and its own folder, its manifest's and the project's where it is a dependency on
/// the disk. Empty for a module of the project or of std, whose arguments are the limit.
fn held_in(dir: &str, project: &str, opts: &LoadOptions) -> Vec<String> {
    if let Some(base) = remote_base(&format!("{dir}/")) {
        return vec![base];
    }
    let own = |root: &str| {
        let root = normalize(root);
        let real = |p: &str| DiskResolver.real(p);
        crate::gen::under(&root, dir)
            || (real(&root).zip(real(dir)))
                .is_some_and(|(root, dir)| crate::gen::under(&root, &dir))
    };
    if own(project) || opts.std_root.as_deref().is_some_and(own) {
        return Vec::new();
    }
    // Above `..` stands the working directory, so the walk goes up the real path.
    let at = DiskResolver.real(dir);
    let package = at.and_then(|d| crate::manifest::nearest_manifest_dir(std::path::Path::new(&d)));
    (package.map(|d| crate::manifest::dos_to_slash(&d.to_string_lossy())))
        .into_iter()
        .chain([dir.to_string(), normalize(project)])
        .collect()
}

/// What one generation runs on ([`generation`]): an import line's constants,
/// a `toJson` or `fromJson` site's `TypeArg`, or an annotation's reflected declaration and
/// constants.
pub(crate) struct GenCall<'a> {
    pub(crate) consts: &'a [crate::consteval::ConstVal],
    /// [`crate::gen::GenInputs::reflected`].
    pub(crate) reflected: &'a [Expr],
    /// The arguments as the cache key spells them: the constants, then the
    /// reflected literals.
    pub(crate) arg_repr: String,
    /// [`crate::gen::GenInputs::scope`].
    pub(crate) scope: crate::gen::Scope,
    /// The directory `appPath` answers relative to ([`project_dir`]).
    pub(crate) project: String,
}

/// Why a generation wrote nothing ([`generation`]).
pub(crate) enum GenFault {
    /// The generator's own load refused; a diagnostic with no file is its module's.
    Load(Vec<Diagnostic>),
    /// The generator's module could not be read again.
    Reread(String),
    /// The run failed.
    Run(crate::gen::GenError),
}

/// Runs gen fn `name` of the module `gen_mod_key` on `call`, under `inner`
/// ([`generator_opts`]): the cache, the load and check of the generator's
/// program, and the run. An import line's generator, an annotation's and a
/// `toJson` generator share this path and its cache. The key names the module,
/// the gen fn, the arguments and the input roots ([`generator_cache_keys`]); the
/// entry records every input the run read and the generator's sources, and a
/// hit checks each one by its stamp or its hash. `(cache, memo)`: with `cache`
/// false the output is neither looked up nor stored; with `memo` a checked
/// generator program is reused while its sources are unchanged, which the
/// editor's and the tools' calls ask for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn generation(
    gen_mod_key: &str,
    name: &str,
    call: GenCall<'_>,
    (cache, memo): (bool, bool),
    inner: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    (read, checked): (&mut HashMap<String, Option<String>>, &mut CheckedGens),
) -> Result<Generated, GenFault> {
    let keys =
        (cache && !gen_cache_off()).then(|| generator_cache_keys(gen_mod_key, name, &call, inner));
    let hit = (keys.as_ref()).and_then(|k| cached(k, gen_mod_key, inner, resolver, read));
    if let Some(entry) = hit {
        return Ok(Generated {
            written: entry.written.clone(),
            inputs: entry.inputs.clone(),
        });
    }

    // Cache miss: load and check the generator as a runnable program. Skipping
    // this on a hit is sound: an entry is written only after a run that passed
    // this check, and an edit to the generator's sources misses.
    // Run the generator in the mediated sandbox. The engine judges its
    // program with the lowering's judgments first. A generator runs unchecked
    // while the engine holds its compiled module ([`checked_generator`] says why
    // that is sound); the engine answers `Unchecked` when it holds none, and the
    // second turn checks. The first turn with `check` set is the last.
    let mut check = false;
    let (checked, out) = loop {
        let checked = checked_generator(
            gen_mod_key,
            name,
            (memo, check),
            inner,
            resolver,
            engine,
            (&mut *read, &mut *checked),
        )
        .map_err(|e| match e {
            Ok(ds) => GenFault::Load(ds),
            Err(why) => GenFault::Reread(why),
        })?;
        let full = crate::ast::full_name(name).unwrap_or(name);
        let linked =
            own_gen(&checked.program, full).unwrap_or(full).to_string() + &name[full.len()..];
        let out = crate::gen::generate(
            &checked.program,
            &linked,
            call.consts,
            crate::gen::GenInputs {
                engine,
                resolver,
                opts: inner,
                module: gen_mod_key.to_string(),
                scope: call.scope.clone(),
                project: call.project.clone(),
                fuel: GEN_FUEL_OVERRIDE.with(|c| c.get()).unwrap_or(GEN_FUEL),
                max_output: GEN_MAX_OUTPUT_OVERRIDE
                    .with(|c| c.get())
                    .unwrap_or(GEN_MAX_OUTPUT),
                sources_fingerprint: checked.fingerprint.clone(),
                reflected: call.reflected.to_vec(),
                checked: checked.checked,
            },
        );
        match out {
            Err(crate::gen::GenError::Unchecked) if !checked.checked => check = true,
            out => break (checked, out),
        }
    };
    let out = out.map_err(GenFault::Run)?;
    bump_gen_runs();

    let mut inputs: Vec<(String, String)> = out
        .reads
        .iter()
        .map(|(p, bytes)| {
            let h = match bytes {
                Some(b) => crate::hash::sha256_hex(b),
                None => ABSENT.to_string(),
            };
            (p.clone(), h)
        })
        .collect();
    // The generator's own transitive sources join the recorded inputs, so
    // the entry carries its own validity and the lookup key stays cheap.
    inputs.extend(checked.sources.iter().cloned());
    // Recorded unconditionally: a hit is validated against the generator
    // module the call site named.
    if !inputs.iter().any(|(p, _)| p == gen_mod_key) {
        if let Some(h) = current_input_hash(resolver, gen_mod_key, read) {
            inputs.push((gen_mod_key.to_string(), h));
        }
    }
    // Cache the output under its recorded inputs, for the next load and the
    // LSP's per-keystroke re-analysis.
    if let Some(keys) = keys.filter(|_| checked.describable) {
        let stamps = vouched_stamps(&inputs, resolver);
        let gens = in_std(gen_mod_key, inner)
            .then(|| declared_gens(gen_mod_key, &inputs, inner, resolver))
            .flatten();
        keys.put(resolver, &inputs, &stamps, gens.as_deref(), &out.written);
    }
    Ok(Generated {
        written: out.written,
        inputs: Rc::from(inputs),
    })
}

/// Whether `VYRN_NO_GEN_CACHE` turns the generator cache off, and the std
/// rows stored beside its entries (`vyrn_lower::stdrows`).
pub fn gen_cache_off() -> bool {
    std::env::var("VYRN_NO_GEN_CACHE").is_ok()
}

/// The entry under `key` of a generation of the module `gen_mod_key`, when this
/// compiler wrote it for the key, it records `gen_mod_key`, and every input it
/// records still has its stamp or hashes the same. An input recorded as absent
/// must still be absent. A hit is the thread's entry for the key from then on.
fn cached(
    keys: &EntryKeys<'_>,
    gen_mod_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    read: &mut HashMap<String, Option<String>>,
) -> Option<Rc<CacheEntry>> {
    // `inputs` comes from the entry and so agrees with itself: an empty or
    // forged list passes `all`. The call site decides first: an entry that
    // does not record `gen_mod_key` is not this generation.
    let valid = |e: &CacheEntry, read: &mut HashMap<String, Option<String>>| {
        e.inputs.iter().any(|(path, _)| path == gen_mod_key)
            && all_fresh(&e.inputs, &e.stamps, resolver, read)
    };
    // The entry this thread last read for the key, then the resolver's. A
    // remembered entry is validated like a read one, and skips the read and
    // the tag check, the cost of a warm keystroke's generator import.
    let remembered = GEN_ENTRIES.with(|m| m.borrow().get(&keys.own).cloned());
    let hit = remembered.filter(|e| valid(e, read)).or_else(|| {
        keys.each().find_map(|(key, roots)| {
            let text = resolver.gen_cache_get(key)?;
            let entry = read_cache_entry(key, &text, roots, opts.session.as_deref())?;
            valid(&entry, read).then(|| Rc::new(entry))
        })
    })?;
    GEN_ENTRIES.with(|m| {
        let mut m = m.borrow_mut();
        // ponytail: an edited generator input leaves its old entry
        // behind. Cleared at 512 entries, like the parse cache.
        if m.len() > 512 {
            m.clear();
        }
        m.insert(keys.own.clone(), hit.clone());
    });
    Some(hit)
}

/// The exported gen fns of the std module `gen_mod_key` that its bytes declare
/// when they still hash as `inputs` records them, for an entry to hold. `None`
/// when they do not, or when a path its `export to` names holds a tab or a line
/// break, which the entry's lines cannot hold.
fn declared_gens(
    gen_mod_key: &str,
    inputs: &[(String, String)],
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Option<GenFns> {
    let (_, recorded) = inputs.iter().find(|(p, _)| p == gen_mod_key)?;
    let text = resolver.read(gen_mod_key).ok()?;
    let (found, _) = module_parse(gen_mod_key, &text, &text_hash(&text), "", opts).ok()?;
    let gens = gen_fns(&found);
    let plain = |g: &GenFn| g.export_to.iter().all(|t| !t.contains(['\t', '\n']));
    (content_hash(gen_mod_key, Some(text.into_bytes()))? == *recorded && gens.iter().all(plain))
        .then_some(gens)
}

/// Whether each recorded input still has its stamp in `stamps`, or else still
/// hashes the same. An input recorded as absent must still be absent. A stamp
/// that holds vouches for the recorded hash, which `read` keeps for the rest of
/// the load, so a second entry that records the input stats nothing.
fn all_fresh(
    inputs: &[(String, String)],
    stamps: &Stamps,
    resolver: &dyn ModuleResolver,
    read: &mut HashMap<String, Option<String>>,
) -> bool {
    inputs.iter().all(|(path, hash)| {
        let unchanged = !read.contains_key(path)
            && (stamps.get(path)).is_some_and(|s| resolver.stamp(path).as_ref() == Some(s));
        if unchanged {
            read.insert(path.clone(), Some(hash.clone()));
        }
        unchanged
            || current_input_hash(resolver, path, read).unwrap_or_else(|| ABSENT.to_string())
                == *hash
    })
}

/// The settled stamp of each recorded input that has one, each taken before a
/// read whose bytes hash as recorded. A write after that stat moves the stamp,
/// so a stamp never stands for bytes other than the hashed ones, though the
/// generator read its inputs before the stat. An input changed since the
/// generator read it gets no stamp, and the next load hashes it.
fn vouched_stamps(inputs: &[(String, String)], resolver: &dyn ModuleResolver) -> Stamps {
    (inputs.iter())
        .filter_map(|(path, hash)| {
            let stamp = resolver.stamp(path)?;
            let bytes = resolver.read_bytes(path).ok()?;
            (content_hash(path, Some(bytes))? == *hash).then(|| (path.clone(), stamp))
        })
        .collect()
}

/// The generator programs one load checked: the generator module, the gen fn
/// and its program.
pub(crate) type CheckedGens = Vec<(String, String, Rc<CheckedGen>)>;

/// A generator module loaded and checked as a runnable program, with its
/// transitive sources and the fingerprint the engine keys its artifact on.
#[derive(Clone)]
pub(crate) struct CheckedGen {
    program: Program,
    /// The contracts as their modules declare them, which the check reads; empty
    /// once it has ([`restamp_contracts`]).
    contracts: Vec<ContractDecl>,
    /// Each source of the generator's closure with its content hash.
    sources: Vec<(String, String)>,
    /// Whether every source has a readable file, or is a generated module whose
    /// inputs stand for the file its banner key does not have. A closure with any
    /// other source has no fingerprint: no cache entry, since an unverifiable input
    /// is worse than a miss, and no artifact key.
    describable: bool,
    fingerprint: Option<String>,
    /// Whether `program` passed its check; see [`checked_generator`].
    checked: bool,
}

thread_local! {
    /// Checked generator programs for [`call_generator`], by module and load
    /// context; an entry stands while every source hashes the same.
    static CHECKED_GENS: std::cell::RefCell<HashMap<String, Rc<CheckedGen>>> =
        std::cell::RefCell::new(HashMap::new());
}

/// The options of a generator's load and of every load its run makes, when
/// the module `caller` calls it under a load with `opts`: one deeper, and with
/// no [`Nest::gen`].
///
/// # Errors
///
/// Refuses a call whose depth reaches [`GEN_DEPTH_MAX`]. The depth counts the
/// loads that enclose it and the generator outputs that wrote `caller`: a
/// written module's imports run in the load that imported it, so a generator
/// whose output calls it with a growing argument nests no load.
pub(crate) fn generator_opts(opts: &LoadOptions, caller: &str) -> Result<LoadOptions, Rule> {
    let outputs = written_chain(caller).map_or(0, |(_, n)| n);
    if opts.nest.depth + 1 + outputs >= GEN_DEPTH_MAX {
        return Err(rule!(GenImportsDeep, max = GEN_DEPTH_MAX));
    }
    let mut inner = opts.clone();
    inner.root_spans = None;
    inner.doors = None;
    inner.runs = Runs::Engine;
    inner.nest.depth += 1;
    inner.nest.gen = None;
    inner.nest.importers.push(caller.to_string());
    // `proved` asks the project's program to prove its checks, the generator's
    // module included; the generator's program also runs the main `vyrn-genwasm`
    // writes, whose `args()` reads no source can prove. The cache key omits it.
    inner.proved = Default::default();
    // A generator program's node ids repeat the importer's, so its sites
    // expand in a table of their own. It is shared under every importer, the
    // editor and `vyrn routes` included, because the program is compiled.
    inner.expansions = crate::project::Expansions::shared();
    Ok(inner)
}

/// Loads the generator module `gen_mod_key` as its own root, keeping what its
/// gen fn `name` reaches, and checks it, under `inner` ([`generator_opts`]).
/// An import line's generator, an annotation's and a `toJson` generator load here. A
/// program in `held` is reused: the calls of one load share `inner`, so each
/// call of a gen fn checks the same program. With `memo`, a program checked
/// before under the same context is reused while its sources are unchanged.
/// The error is the loader's diagnostics, or the reason the module could not
/// be read again.
fn checked_generator(
    gen_mod_key: &str,
    name: &str,
    (memo, check): (bool, bool),
    inner: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    (read, held): (&mut HashMap<String, Option<String>>, &mut CheckedGens),
) -> Result<Rc<CheckedGen>, Result<Vec<Diagnostic>, String>> {
    // The gen fn the program serves: `name`, or for a std module every gen fn
    // it exports, written as the empty name ([`keep_reached`]).
    let serves = match in_std(gen_mod_key, inner) {
        true => "",
        false => name,
    };
    let this = |(m, n, c): &&(String, String, Rc<CheckedGen>)| {
        m == gen_mod_key && n == serves && (c.checked || !check)
    };
    if let Some((_, _, c)) = held.iter().find(this) {
        return Ok(c.clone());
    }
    let std_root = inner.std_root.as_deref();
    let memo_key = memo.then(|| {
        let mut aliases: Vec<_> = inner.aliases.iter().collect();
        aliases.sort();
        let n = &inner.nest;
        format!(
            "{gen_mod_key}\u{0}{serves}\u{0}{std_root:?}\u{0}{}\u{0}{aliases:?}",
            n.depth
        )
    });
    if let Some(k) = &memo_key {
        let hit = CHECKED_GENS.with(|m| m.borrow().get(k).cloned());
        let mut fresh = |c: &CheckedGen| all_fresh(&c.sources, &Stamps::new(), resolver, read);
        if let Some(c) = hit.filter(|c| c.describable && (c.checked || !check) && fresh(c)) {
            return Ok(c);
        }
    }
    // The turn before loaded this program and the engine held no module for it.
    let loaded = |(m, n, _): &(String, String, Rc<CheckedGen>)| m == gen_mod_key && n == serves;
    if let Some(at) = held.iter().position(loaded) {
        let (_, _, c) = held.swap_remove(at);
        let c = Rc::try_unwrap(c).unwrap_or_else(|c| (*c).clone());
        return check_loaded(
            c,
            gen_mod_key,
            serves,
            memo_key,
            inner,
            resolver,
            engine,
            held,
        );
    }
    let gen_source = resolver.read(gen_mod_key).map_err(Err)?;
    let mut own = inner.clone();
    own.nest.gen = Some(name.to_string());
    let (loaded, _, _, gen_graph, _) =
        load_with_origins(&gen_source, gen_mod_key, &own, resolver, engine);
    let program = loaded.map_err(Ok)?;

    // The generator's transitive sources, hashed: the cache entry records them
    // as inputs, and the wasm engine keys its compiled artifact on them.
    let mut gen_sources: Vec<(String, String)> = Vec::new();
    let mut describable = true;
    for (key, _, generated) in &gen_graph {
        if let Some(g) = generated {
            for input in g.inputs.iter() {
                if !gen_sources.contains(input) {
                    gen_sources.push(input.clone());
                }
            }
            continue;
        }
        match current_input_hash(resolver, key, read) {
            Some(h) => gen_sources.push((key.clone(), h)),
            None => {
                describable = false;
                break;
            }
        }
    }
    // The fingerprint names every input of the check, so an artifact the engine
    // holds for it was compiled from a program that passed this check: the
    // closure's keys and content hashes (`gen_graph` holds the generator, its
    // imports and the runtime modules the load links), the gen fns the link
    // keeps, the std root the contract restamping resolves against, and the
    // depth, because a `toJson` in the check runs its own loads one deeper.
    // The engine adds the
    // compiler's identity (`vyrn_genwasm::artifact_key`).
    let fingerprint = describable.then(|| {
        let n = &inner.nest;
        let mut fp = format!(
            "{gen_mod_key}\u{0}{serves}\u{0}{}\u{0}{}\u{0}",
            std_root.unwrap_or(""),
            n.depth
        );
        for (k, h) in &gen_sources {
            fp.push_str(k);
            fp.push('\u{0}');
            fp.push_str(h);
            fp.push('\u{0}');
        }
        fp
    });
    // A caller may skip the check only for a program with a fingerprint: the
    // engine then runs it from a module compiled for that fingerprint or answers
    // `Unchecked`, so no unchecked program compiles.
    let mut loaded = CheckedGen {
        contracts: program.contracts.clone(),
        program,
        sources: gen_sources,
        describable,
        fingerprint,
        checked: false,
    };
    if check || loaded.fingerprint.is_none() {
        return check_loaded(
            loaded,
            gen_mod_key,
            serves,
            memo_key,
            inner,
            resolver,
            engine,
            held,
        );
    }
    restamp_contracts(&mut loaded.program, gen_mod_key, std_root);
    Ok(hold(loaded, gen_mod_key, serves, memo_key, held))
}

/// Checks a generator program [`checked_generator`] loaded. A generator is a
/// runnable program compiled to wasm, so it gets the check and synthesis a root
/// gets.
#[allow(clippy::too_many_arguments)]
fn check_loaded(
    mut gen: CheckedGen,
    gen_mod_key: &str,
    serves: &str,
    memo_key: Option<String>,
    inner: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    held: &mut CheckedGens,
) -> Result<Rc<CheckedGen>, Result<Vec<Diagnostic>, String>> {
    // The check reads each contract as its module declared it.
    gen.program.contracts = std::mem::take(&mut gen.contracts);
    let linker = (gen_mod_key, inner, resolver);
    let (diags, _, _, _) = crate::check_and_synthesize(&mut gen.program, engine, Some(linker));
    if !diags.is_empty() {
        return Err(Ok(diags));
    }
    restamp_contracts(&mut gen.program, gen_mod_key, inner.std_root.as_deref());
    gen.checked = true;
    Ok(hold(gen, gen_mod_key, serves, memo_key, held))
}

/// Keeps a generator program for the load's next call, and for the thread's
/// under `memo_key`.
fn hold(
    gen: CheckedGen,
    gen_mod_key: &str,
    serves: &str,
    memo_key: Option<String>,
    held: &mut CheckedGens,
) -> Rc<CheckedGen> {
    let gen = Rc::new(gen);
    held.push((gen_mod_key.to_string(), serves.to_string(), gen.clone()));
    if let Some(k) = memo_key {
        CHECKED_GENS.with(|m| {
            let mut m = m.borrow_mut();
            // ponytail: an edited generator leaves its old entry behind. Cleared
            // at 64 entries, a few per generator module.
            if m.len() > 64 {
                m.clear();
            }
            m.insert(k, gen.clone());
        });
    }
    gen
}

/// Contract provenance. A generator is re-loaded as its own root, so a
/// contract declared in it would carry `module: None` and its diagnostics would
/// not say which library demanded it. Restamps each contract with its module's
/// import specifier (`std/web/pages`, `./contract`), which a reader can type. Only the
/// generator's private copy changes, after its check.
fn restamp_contracts(program: &mut Program, gen_mod_key: &str, std_root: Option<&str>) {
    let gen_dir = dir_of(gen_mod_key).to_string();
    for c in &mut program.contracts {
        let key = c.module.as_deref().unwrap_or(gen_mod_key).to_string();
        c.module = Some(import_specifier(&gen_dir, &key, std_root).into());
    }
}

/// The cache lookup key: `sha256(generator module ++ name ++ args ++ resolved
/// input roots ++ dependency aliases)`. It omits the compiler, whose build
/// directory ([`crate::manifest::gen_build_dir`]) holds the entry. The aliases
/// decide what the generator's own imports resolve to, and its recorded
/// sources still hash alike after a re-pin.
///
/// The key omits the generator's sources: finding them means parsing the whole
/// generator graph on every hit. The entry records them among its inputs, so a
/// hit checks them and misses if any changed. Two versions of a generator
/// share one key and take turns owning the entry.
fn generator_cache_keys<'a>(
    gen_mod_key: &str,
    name: &str,
    call: &'a GenCall<'_>,
    opts: &'a LoadOptions,
) -> EntryKeys<'a> {
    // One entry for the call and what it runs ([`Arity::run`]): `call` holds the
    // arguments the call writes.
    let name = crate::ast::full_name(name).unwrap_or(name);
    let mut aliases: Vec<_> = opts.aliases.iter().collect();
    aliases.sort();
    let mut inputs: Vec<&String> = (call.scope.allowed.iter())
        .chain(&call.scope.held)
        .collect();
    inputs.sort();
    inputs.dedup();
    let count = inputs.len().to_string();
    let std_root = normal(opts.std_root.as_deref().unwrap_or(""));
    let project = normal(&call.project);
    // A folder ends in its slash, so that `hide` finds it as it finds a path.
    let slash = |d: &str| if d.is_empty() { "" } else { "/" };
    let parts = [
        [gen_mod_key, ""],
        [name, ""],
        [&call.arg_repr, ""],
        [&project, slash(&project)],
        [&std_root, slash(&std_root)],
        [&count, ""],
    ]
    .into_iter()
    .chain(inputs.iter().map(|i| [i.as_str(), ""]))
    .chain(
        aliases
            .iter()
            .flat_map(|(a, t)| [[a.as_str(), ""], [t.as_str(), ""]]),
    );
    let mut blob = String::with_capacity(1024);
    for [part, end] in parts {
        blob.push_str(part);
        blob.push_str(end);
        blob.push('\0');
    }
    let roots = Roots::of(opts, &call.project);
    let key = |blob: &str| crate::hash::sha256_hex(blob.as_bytes());
    EntryKeys {
        own: key(&blob),
        shared: roots.hide(&blob).map(|b| key(&b)),
        roots,
    }
}

/// The absolute folders a load's paths start with, each without its last slash:
/// the std tree, then the project. A shared cache entry names them by number, so
/// two worktrees read one entry.
#[derive(Default)]
struct Roots<'a>([Option<Cow<'a, str>>; 2]);

/// Opens a root's number in a shared entry. No path and no key holds it.
const ROOT_MARK: char = '\u{1}';

impl<'a> Roots<'a> {
    fn of(opts: &'a LoadOptions, project: &'a str) -> Roots<'a> {
        Roots([opts.std_root.as_deref(), Some(project)].map(|d| {
            d.filter(|d| std::path::Path::new(d).is_absolute())
                .map(normal)
        }))
    }

    /// The folders with their numbers.
    fn each(&self) -> impl Iterator<Item = (char, &str)> {
        ('0'..)
            .zip(&self.0)
            .filter_map(|(i, d)| Some((i, d.as_deref()?)))
    }

    /// `text` with each root that starts a path replaced by its number. `None`
    /// where no path starts with one, or the text holds the mark itself. A path
    /// starts a line, a field or a quoted text; elsewhere the match is the tail
    /// of another path.
    fn hide(&self, text: &str) -> Option<String> {
        if text.contains(ROOT_MARK) {
            return None;
        }
        let mut out = String::new();
        let mut from = 0;
        let starts = text.match_indices(['\0', '\n', '\t', ':', '"', '\u{1f}']);
        for at in std::iter::once(0).chain(starts.map(|(at, _)| at + 1)) {
            // A folder whose own name holds such a mark covers starts of its own.
            if at < from {
                continue;
            }
            let path = &text[at..];
            let Some((i, rest)) = self.each().find_map(|(i, d)| Some((i, under(path, d)?))) else {
                continue;
            };
            if out.is_empty() {
                out.reserve(text.len());
            }
            out.push_str(&text[from..at]);
            out.extend([ROOT_MARK, i, '/']);
            from = text.len() - rest.len();
        }
        (from > 0).then(|| out + &text[from..])
    }

    /// Inverse of [`Roots::hide`] under this load's roots.
    fn show<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let mut parts = text.split(ROOT_MARK);
        let first = parts.next().unwrap_or_default();
        if first.len() == text.len() {
            return Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(2 * text.len());
        out.push_str(first);
        for part in parts {
            let root = self.each().find(|(i, _)| part.starts_with(*i));
            out.push_str(root.map_or("", |(_, d)| d));
            out.push_str(root.map_or(part, |_| &part[1..]));
        }
        Cow::Owned(out)
    }
}

/// Where a generation's entry lies. `own` names the load's folders. `shared`
/// has them hidden ([`Roots`]) and is `None` where the call names none.
struct EntryKeys<'a> {
    own: String,
    shared: Option<String>,
    roots: Roots<'a>,
}

impl EntryKeys<'_> {
    /// The keys a lookup tries, each with the roots its entry hides. The own one
    /// goes first: a worktree whose std or input differs from another's keeps
    /// its entry, however often the other writes the shared one.
    fn each(&self) -> impl Iterator<Item = (&str, &Roots<'_>)> {
        const NONE: &Roots = &Roots([None, None]);
        let shared = self.shared.as_deref().map(|k| (k, &self.roots));
        std::iter::once((self.own.as_str(), NONE)).chain(shared)
    }

    /// Stores a generation: under the shared key, and under the own one where a
    /// shared entry existed that this load could not use. An output that spells
    /// one of the folders is this worktree's alone, because the generator read
    /// the folder's name, so it goes under the own key only.
    fn put(
        &self,
        resolver: &dyn ModuleResolver,
        inputs: &[(String, String)],
        stamps: &Stamps,
        gens: Option<&[GenFn]>,
        output: &Written,
    ) {
        let entry = |key: &str, roots: &Roots| {
            let text = render_cache_entry(key, inputs, stamps, gens, output, roots)?;
            Some(resolver.gen_cache_put(key, &text))
        };
        let taken = |k: &str| resolver.gen_cache_get(k).is_some();
        let own = self.shared.as_deref().is_none_or(taken);
        let shared = (self.shared.as_deref()).and_then(|k| entry(k, &self.roots));
        if own || shared.is_none() {
            entry(&self.own, &Roots::default());
        }
    }
}

/// The current hash of a recorded generation input: a file (`resolver.read_bytes`) or
/// a directory listing (a `dir/` marker, `resolver.list_kinds`). `None` when it
/// cannot be read; validation reads that as [`ABSENT`].
///
/// Read once per load into `inputs`, because a root that imports several
/// generators validates the same std modules once each, and files do not change
/// during a load. A later load reads the input again, and hashes it only when
/// its content changed ([`HASHES`]).
fn current_input_hash(
    resolver: &dyn ModuleResolver,
    path: &str,
    inputs: &mut HashMap<String, Option<String>>,
) -> Option<String> {
    if let Some(hit) = inputs.get(path) {
        return hit.clone();
    }
    // A file's bytes, or a directory's sorted listing, one name per line.
    let content = match path.strip_suffix('/') {
        Some(dir) => resolver.list_kinds(dir).ok().map(|mut names| {
            names.sort();
            names.join("\n").into_bytes()
        }),
        None => resolver.read_bytes(path).ok(),
    };
    let hash = content_hash(path, content);
    inputs.insert(path.to_string(), hash.clone());
    hash
}

/// The sha256 of `content`, read from `path`, or the one [`HASHES`] keeps for
/// the same content there; `None` for no content.
fn content_hash(path: &str, content: Option<Vec<u8>>) -> Option<String> {
    HASHES.with(|m| {
        let mut m = m.borrow_mut();
        let hash = match m.get(path).filter(|e| e.content == content) {
            Some(e) => e.hash.clone(),
            None => content.as_ref().map(|c| crate::hash::sha256_hex(c)),
        };
        let entry = InputHash {
            content,
            hash: hash.clone(),
        };
        m.insert(path.to_string(), entry);
        hash
    })
}

/// A generation input's content and its hash, as [`current_input_hash`] last
/// read it.
struct InputHash {
    /// The file's bytes or the directory's listing; `None` when unreadable.
    content: Option<Vec<u8>>,
    /// The sha256 of `content`.
    hash: Option<String>,
}

/// The recorded hash of an input that was absent when the generator looked. Not
/// a sha256, so it never equals the hash of any content.
const ABSENT: &str = "absent";

/// The cache entry format tag, bumped when an entry's meaning changes.
/// [`read_cache_entry`] rejects any other tag as a miss, so the generator re-runs
/// and overwrites the entry.
const CACHE_ENTRY_TAG: &str = "v10";

/// Formats this compiler wrote before [`CACHE_ENTRY_TAG`]. Such an entry is
/// stale, not foreign, so it is ignored without a warning.
const SUPERSEDED_ENTRY_TAGS: &[&str] = &["v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9"];

/// Serializes a cache entry: `v10 <tag> <N>`, then `path<TAB>hash` lines, each
/// with `<TAB>stamp` where `stamps` holds one; then `-`, or the count of `gens`
/// and one `name<TAB>params<TAB>ret` line per gen fn, `ret` `-` for `Code`, each
/// `export to` path after another tab; then the span table and the reports
/// ([`written_table`]), then the generated source verbatim. The tag
/// authenticates everything after it, and [`entry_tag`] binds the lookup key
/// into it. The lines before the source name `roots` by number; `None` where
/// the source spells one of them or a line cannot be written so.
fn render_cache_entry(
    key: &str,
    inputs: &[(String, String)],
    stamps: &Stamps,
    gens: Option<&[GenFn]>,
    output: &Written,
    roots: &Roots<'_>,
) -> Option<String> {
    let mut body = format!("{}\n", inputs.len());
    for (p, h) in inputs {
        input_line(&mut body, p, h, stamps);
    }
    match gens {
        Some(gens) => body.push_str(&format!("{}\n", gens.len())),
        None => body.push_str("-\n"),
    }
    for g in gens.unwrap_or_default() {
        let ret = g.ret.as_deref().unwrap_or("-");
        body.push_str(&format!(
            "{}\t{}\t{}\t{ret}",
            g.name, g.takes.least, g.takes.most
        ));
        g.export_to
            .iter()
            .for_each(|t| body.push_str(&format!("\t{t}")));
        body.push('\n');
    }
    body.push_str(&written_table(output));
    if roots.each().next().is_some() {
        body = roots.hide(&body)?;
        let spells = |(_, dir): (char, &str)| output.source.contains(dir) || body.contains(dir);
        if roots.each().any(spells) || output.source.contains(ROOT_MARK) {
            return None;
        }
    }
    body.push_str(&output.source);
    Some(format!(
        "{CACHE_ENTRY_TAG} {} {body}",
        entry_tag(key, &body)
    ))
}

/// A span table, the reports, the grammars and the islands as cache lines: the row
/// count, then one `offset<TAB>author<TAB>shown` line per row; then the report
/// count, then one `offset<TAB>line` line per report; then the grammar count, then
/// one key per line; then the island count, then per island a
/// `ty<TAB>start<TAB>grammar` line, a line of its names split by tabs, the
/// count of its declarations' lines and those lines. An author is `-` for the call site or
/// `line:col:key`; a shown position is `-` or `line:col:path`. The key, the
/// path and the report's line come last, so a colon or a tab in them splits
/// nothing.
fn written_table(w: &Written) -> String {
    let mut out = format!("{}\n", w.spans.len());
    for r in &w.spans {
        let author = match &r.author {
            Author::File { key, at } => format!("{}:{}:{key}", at.line, at.col),
            Author::CallSite => "-".to_string(),
        };
        let shown = match &r.shown {
            Some(s) => format!("{}:{}:{}", s.at.line, s.at.col, s.path),
            None => "-".to_string(),
        };
        out.push_str(&format!("{}\t{author}\t{shown}\n", r.offset));
    }
    out.push_str(&format!("{}\n", w.reports.len()));
    for r in &w.reports {
        out.push_str(&format!("{}\t{}\n", r.offset, r.line));
    }
    out.push_str(&format!("{}\n", w.grammars.len()));
    for g in &w.grammars {
        out.push_str(&format!("{g}\n"));
    }
    out.push_str(&format!("{}\n", w.islands.len()));
    for i in &w.islands {
        out.push_str(&format!("{}\t{}\t{}\n", i.ty, i.start, i.grammar));
        out.push_str(&format!(
            "{}\n{}\n",
            i.names.join("\t"),
            i.decls.lines().count()
        ));
        i.decls
            .lines()
            .for_each(|l| out.push_str(&format!("{l}\n")));
    }
    out
}

/// Inverse of [`written_table`], read from `next`.
fn read_written_table<'a>(
    mut next: impl FnMut() -> Option<&'a str>,
) -> Option<(Vec<SpanRow>, Vec<Report>, Vec<String>, Vec<Island>)> {
    // `line:col:rest`, the rest keeping any colon. Rows repeat one key and one
    // path, so a rest equal to `last` shares it.
    let placed = |field: &str,
                  last: &mut Option<std::sync::Arc<str>>|
     -> Option<(Pos, std::sync::Arc<str>)> {
        let mut f = field.splitn(3, ':');
        let (line, col) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
        let rest = f.next()?;
        let shared = match last.take() {
            Some(l) if *l == *rest => l,
            _ => std::sync::Arc::from(rest),
        };
        *last = Some(shared.clone());
        Some((Pos { line, col }, shared))
    };
    let (mut last_key, mut last_path) = (None, None);
    // No `with_capacity`: the counts come from the file.
    let mut rows = Vec::new();
    for _ in 0..next()?.parse::<usize>().ok()? {
        let mut cols = next()?.splitn(3, '\t');
        let (offset, author, shown) = (cols.next()?, cols.next()?, cols.next()?);
        let author = match author {
            "-" => Author::CallSite,
            a => {
                let (at, key) = placed(a, &mut last_key)?;
                Author::File { key, at }
            }
        };
        let shown = match shown {
            "-" => None,
            s => {
                let (at, path) = placed(s, &mut last_path)?;
                Some(Shown { path, at })
            }
        };
        let offset = offset.parse().ok()?;
        rows.push(SpanRow {
            offset,
            author,
            shown,
        });
    }
    let mut reports = Vec::new();
    for _ in 0..next()?.parse::<usize>().ok()? {
        let (offset, line) = next()?.split_once('\t')?;
        let offset = offset.parse().ok()?;
        let line = line.to_string();
        reports.push(Report { offset, line });
    }
    let mut grammars = Vec::new();
    for _ in 0..next()?.parse::<usize>().ok()? {
        grammars.push(next()?.to_string());
    }
    let mut islands = Vec::new();
    for _ in 0..next()?.parse::<usize>().ok()? {
        let mut cols = next()?.splitn(3, '\t');
        let (ty, start) = (cols.next()?.to_string(), cols.next()?.to_string());
        let grammar = cols.next()?.to_string();
        let names = next()?.split('\t').map(str::to_string).collect();
        let mut decls = String::new();
        for _ in 0..next()?.parse::<usize>().ok()? {
            decls.push_str(next()?);
            decls.push('\n');
        }
        let island = Island {
            ty,
            grammar,
            start,
            names,
            decls,
        };
        islands.push(island);
    }
    Some((rows, reports, grammars, islands))
}

/// Inverse of [`render_cache_entry`], for an entry this compiler wrote.
///
/// The generator cache holds compiler input: a hit is linked as a module and
/// never re-runs the generator. A generated module has no trusted hash to check
/// against (as `vyrn.lock` is for a remote module), so each entry carries a tag
/// under a per-user key kept outside the cache directory
/// ([`gen_cache_secret`]). An entry this user's compiler did not write is
/// refused: a restored CI cache, a shared `~/.vyrn/cache/gen`, a redirected
/// `VYRN_GEN_CACHE_DIR`, an entry moved between keys. A process running as this
/// user can still read the key.
///
/// A superseded format is a silent miss. Anything else that fails, including a
/// `v3` entry with a bad tag, is a miss with a warning, once per key in a
/// `session`.
fn read_cache_entry(
    key: &str,
    text: &str,
    roots: &Roots<'_>,
    session: Option<&crate::session::Session>,
) -> Option<CacheEntry> {
    let warn = || warn_foreign_entry(key, session);
    let Some(first_nl) = text.find('\n') else {
        warn();
        return None;
    };
    let header = &text[..first_nl];
    // Every format ends its header with the input count, so read it before the
    // format. A generation always reads the generator's own module, so an entry
    // that records nothing describes no generation, authentic or not: an empty
    // list satisfies `all` vacuously.
    let count = header.rsplit(' ').next().unwrap_or("");
    if count.parse::<usize>() == Ok(0) {
        warn();
        return None;
    }
    let Some(rest) = header
        .strip_prefix(CACHE_ENTRY_TAG)
        .and_then(|r| r.strip_prefix(' '))
    else {
        // `v1` and `v2` are this compiler's own earlier formats.
        if !SUPERSEDED_ENTRY_TAGS
            .iter()
            .any(|t| header.starts_with(&format!("{t} ")))
        {
            warn();
        }
        return None;
    };
    let Some((tag, count)) = rest.split_once(' ') else {
        warn();
        return None;
    };
    let Ok(n) = count.parse::<usize>() else {
        warn();
        return None;
    };
    // `count` is the tail of the header line, so the body starts where it does.
    let body = &text[first_nl - count.len()..];
    if entry_tag(key, body) != tag {
        warn();
        return None;
    }
    let text = roots.show(&text[first_nl + 1..]);
    let mut idx = 0;
    let mut line = || {
        let nl = text[idx..].find('\n')? + idx;
        let l = &text[idx..nl];
        idx = nl + 1;
        Some(l)
    };
    // No `with_capacity(n)`: `n` comes from the file, and a truncated write can
    // make it `usize::MAX`, which aborts on the allocation.
    let mut inputs = Vec::new();
    let mut stamps = Stamps::new();
    for _ in 0..n {
        read_input_line(line()?, &mut inputs, &mut stamps)?;
    }
    let gens = match line()? {
        "-" => None,
        count => {
            let mut gens = Vec::new();
            for _ in 0..count.parse::<usize>().ok()? {
                let mut field = line()?.split('\t');
                let name = field.next()?.to_string();
                let takes = Arity {
                    least: field.next()?.parse().ok()?,
                    most: field.next()?.parse().ok()?,
                };
                let ret = Some(field.next()?)
                    .filter(|r| *r != "-")
                    .map(str::to_string);
                let export_to = field.map(str::to_string).collect();
                gens.push(GenFn {
                    name,
                    takes,
                    ret,
                    export_to,
                });
            }
            Some(gens)
        }
    };
    let (spans, reports, grammars, islands) = read_written_table(&mut line)?;
    Some(CacheEntry {
        inputs: Rc::from(inputs),
        stamps,
        gens,
        written: Written {
            source: text[idx..].to_string(),
            spans,
            reports,
            grammars,
            islands,
        },
    })
}

/// Warns of a foreign entry. The LSP validates the same entry on every
/// keystroke, so a session warns once per key.
fn warn_foreign_entry(key: &str, session: Option<&crate::session::Session>) {
    if session.is_some_and(|s| !s.first_warning(key)) {
        return;
    }
    eprintln!("warning: ignoring generator cache entry `{key}`: this compiler did not write it");
    eprintln!(
        "  note: the generator ran instead, so this build is correct \u{2014} but something \
         other than `vyrn` is writing to the generator cache (`VYRN_GEN_CACHE_DIR`, \
         else `~/.vyrn/cache/gen`)"
    );
}

/// Writes one input of a cache entry: `path<TAB>hash`, then `<TAB>stamp` where
/// `stamps` holds one.
fn input_line(out: &mut String, path: &str, hash: &str, stamps: &Stamps) {
    match stamps.get(path) {
        Some(s) => out.push_str(&format!("{path}\t{hash}\t{}\n", s.0)),
        None => out.push_str(&format!("{path}\t{hash}\n")),
    }
}

/// Reads one line [`input_line`] wrote into `inputs` and `stamps`.
fn read_input_line(l: &str, inputs: &mut Vec<(String, String)>, stamps: &mut Stamps) -> Option<()> {
    let (p, rest) = l.split_once('\t')?;
    let h = match rest.split_once('\t') {
        Some((h, stamp)) => {
            stamps.insert(p.to_string(), crate::manifest::Stamp(stamp.to_string()));
            h
        }
        None => rest,
    };
    inputs.push((p.to_string(), h.to_string()));
    Some(())
}

/// What one load found of each file a cache entry records: the hash its
/// settled stamp vouched for or its bytes gave, by path, `None` for an
/// absent file. The load owns it: it fills it from its first generator entry
/// on, and the program it links carries it ([`Program::seen`]) to the last
/// entry its check validates, a rows entry or a `derive` generation's, so no
/// file is stat-ed or read twice for one load. Every copy of the program
/// shares it, and two compare equal and print alike, as
/// [`crate::session::SessionRef`]s do.
#[derive(Clone, Default)]
pub struct Seen(Option<std::sync::Arc<std::sync::Mutex<HashMap<String, Option<String>>>>>);

impl Seen {
    fn of(found: HashMap<String, Option<String>>) -> Seen {
        Seen(Some(std::sync::Arc::new(std::sync::Mutex::new(found))))
    }

    /// Runs `f` on the table; on an empty one where no load filled it.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut HashMap<String, Option<String>>) -> R) -> R {
        match &self.0 {
            Some(m) => f(&mut m.lock().unwrap_or_else(|e| e.into_inner())),
            None => f(&mut HashMap::new()),
        }
    }
}

impl std::fmt::Debug for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seen")
    }
}

impl PartialEq for Seen {
    fn eq(&self, _: &Seen) -> bool {
        true
    }
}

/// The files a cache entry other than a generation's was made from, each with
/// its content hash and its settled stamp where it has one, recorded and
/// validated as a generation's inputs are ([`all_fresh`]).
pub struct Inputs {
    hashes: Vec<(String, String)>,
    stamps: Stamps,
}

impl Inputs {
    /// The files `paths` as `resolver` serves them now; `None` if one cannot
    /// be read.
    pub fn now(
        paths: impl IntoIterator<Item = String>,
        resolver: &dyn ModuleResolver,
    ) -> Option<Inputs> {
        let hash = |p: String| Some((content_hash(&p, Some(resolver.read_bytes(&p).ok()?))?, p));
        let hashes = (paths.into_iter())
            .map(|p| hash(p).map(|(h, p)| (p, h)))
            .collect::<Option<Vec<_>>>()?;
        let stamps = vouched_stamps(&hashes, resolver);
        Some(Inputs { hashes, stamps })
    }

    /// Whether every file still has its stamp, or else still hashes the same.
    /// An entry that records no file describes nothing, so it is never fresh.
    /// `seen` keeps each file's answer for the next entry the load validates.
    pub fn fresh(&self, resolver: &dyn ModuleResolver, seen: &Seen) -> bool {
        let fresh = |read: &mut _| all_fresh(&self.hashes, &self.stamps, resolver, read);
        !self.hashes.is_empty() && seen.with(fresh)
    }

    /// Appends the count, then one [`input_line`] per file.
    pub fn render(&self, out: &mut String) {
        out.push_str(&format!("{}\n", self.hashes.len()));
        for (p, h) in &self.hashes {
            input_line(out, p, h, &self.stamps);
        }
    }

    /// Reads what [`Inputs::render`] wrote, a line at a time from `line`.
    pub fn read<'t>(line: &mut impl FnMut() -> Option<&'t str>) -> Option<Inputs> {
        let n: usize = line()?.parse().ok()?;
        let (mut hashes, mut stamps) = (Vec::new(), Stamps::new());
        for _ in 0..n {
            read_input_line(line()?, &mut hashes, &mut stamps)?;
        }
        Some(Inputs { hashes, stamps })
    }
}

fn entry_tag(key: &str, body: &str) -> String {
    gen_cache_tag(key, body.as_bytes())
}

/// Authenticates `body` under `key`: `H(secret || H(secret || key || body))`.
///
/// The key is inside the tag, so an entry cannot move to another lookup key.
/// Nested rather than prefixed, because SHA-256 extends and the outer hash is
/// over a fixed-length digest. Public because `vyrn-genwasm` writes a cranelift
/// artifact beside the entries and maps it in as native code; one secret
/// authenticates both.
pub fn gen_cache_tag(key: &str, body: &[u8]) -> String {
    let secret = gen_cache_secret();
    let inner = crate::hash::sha256_hex_of(&[secret, b"\0", key.as_bytes(), b"\0", body]);
    crate::hash::sha256_hex_of(&[secret, b"\0", inner.as_bytes()])
}

static GEN_CACHE_SECRET: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// The per-user key that tells entries this compiler wrote from files something
/// else left in the cache directory. Read from `~/.vyrn/gen-cache.key`, created
/// on first use.
///
/// It sits outside `~/.vyrn/cache`, and `VYRN_GEN_CACHE_DIR` does not move it,
/// so a copied or redirected cache never carries the key. Without a home
/// directory or a writable file the process keeps its own key, and the next
/// process misses on every entry.
fn gen_cache_secret() -> &'static [u8] {
    GEN_CACHE_SECRET
        .get_or_init(|| {
            let path = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .ok()
                .map(|home| {
                    std::path::Path::new(&home)
                        .join(".vyrn")
                        .join("gen-cache.key")
                });
            let Some(path) = path else {
                return fresh_secret();
            };
            if let Some(k) = read_secret(&path) {
                return k;
            }
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // `create_new`, so two compilers starting together agree on one key.
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            if let Ok(mut f) = opts.open(&path) {
                use std::io::Write;
                let _ = f.write_all(&fresh_secret());
                let _ = f.flush();
            }
            read_secret(&path).unwrap_or_else(fresh_secret)
        })
        .as_slice()
}

/// The key file's bytes, if it holds a whole key: the 64 hex digits
/// [`fresh_secret`] writes. A short read is a file caught mid-creation by
/// another process; this run keeps its own key and misses.
fn read_secret(path: &std::path::Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    (bytes.len() == 64).then_some(bytes)
}

/// A fresh key. `RandomState` is seeded from the operating system's randomness;
/// the process id and clock join it so two keys minted in one process differ.
fn fresh_secret() -> Vec<u8> {
    use std::hash::{BuildHasher, Hasher};
    let state = std::collections::hash_map::RandomState::new();
    let mut seed: Vec<u8> = Vec::new();
    for i in 0..4u64 {
        let mut h = state.build_hasher();
        h.write_u64(i);
        seed.extend_from_slice(&h.finish().to_le_bytes());
    }
    // A page has neither a process id nor a clock (`vyrn-play`), and its
    // entries never leave it.
    if !cfg!(target_os = "unknown") {
        seed.extend_from_slice(&std::process::id().to_le_bytes());
        if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            seed.extend_from_slice(&d.as_nanos().to_le_bytes());
        }
    }
    crate::hash::sha256_hex(&seed).into_bytes()
}

/// Whether a type decl is one of the parser-injected builtins (`Value`,
/// `Template`, and others). Every parsed file has them; the linker keeps only
/// the root's copies.
fn is_injected(t: &TypeDecl) -> bool {
    t.line == 0
}

/// Which of a module's declaration lists a row came from. A shared `extern fn`
/// name is skipped only as a function.
#[derive(Clone, Copy, PartialEq)]
enum DeclKind {
    Type,
    Fn,
    Protocol,
    Contract,
    Global,
}

/// One top-level declaration of a module.
struct Decl<'a> {
    name: &'a str,
    kind: DeclKind,
    /// Always `false` for a global: module state is module-private,
    /// and another module reaches it through an accessor function.
    exported: bool,
    /// The `export to` paths ([`Function::export_to`]).
    export_to: &'a [String],
    line: usize,
    /// A parser-injected builtin type ([`is_injected`]), present in the root.
    injected: bool,
    /// An `extern fn`: a host-ABI contract under its source spelling,
    /// so no rule here may rename it.
    is_extern: bool,
}

/// Every top-level declaration a module states, types first and globals last.
/// Every reader in this file asks this one function, so a new declaration form
/// is added once.
fn decls(p: &Program) -> impl Iterator<Item = Decl<'_>> {
    fn d<'a>(
        name: &'a str,
        kind: DeclKind,
        exported: bool,
        to: &'a [String],
        line: usize,
    ) -> Decl<'a> {
        Decl {
            name,
            kind,
            exported,
            export_to: to,
            line,
            injected: false,
            is_extern: false,
        }
    }
    p.type_decls
        .iter()
        .map(|t| Decl {
            injected: is_injected(t),
            ..d(&t.name, DeclKind::Type, t.exported, &t.export_to, t.line)
        })
        // A short function follows the function whose defaults it passes.
        .chain(
            (p.functions
                .iter()
                .filter(|f| crate::ast::full_name(&f.name).is_none()))
            .map(|f| Decl {
                is_extern: f.is_host_import(),
                ..d(&f.name, DeclKind::Fn, f.exported, &f.export_to, f.line)
            }),
        )
        .chain(p.protocols.iter().map(|pr| {
            d(
                &pr.name,
                DeclKind::Protocol,
                pr.exported,
                &pr.export_to,
                pr.line,
            )
        }))
        .chain(p.contracts.iter().map(|c| {
            d(
                &c.name,
                DeclKind::Contract,
                c.exported,
                &c.export_to,
                c.line,
            )
        }))
        .chain(
            p.globals
                .iter()
                .map(|g| d(&g.name, DeclKind::Global, false, &[], g.line)),
        )
}

/// The owning-module slot of everything a module holds, impl members included.
/// A contract's names the library a diagnostic blames, a global's carries the
/// same-module initializer rule, and an impl member's keeps the editor's root
/// index to the root. Separate from [`decls`] because the borrow is unique.
fn decl_modules_mut(p: &mut Program) -> impl Iterator<Item = &mut Option<Name>> {
    let impls = (p.impls.iter_mut()).flat_map(|i| {
        let members = i.methods.iter_mut().chain(&mut i.places);
        std::iter::once(&mut i.module).chain(members.map(|f| &mut f.module))
    });
    (p.type_decls.iter_mut().map(|t| &mut t.module))
        .chain(p.functions.iter_mut().map(|f| &mut f.module))
        .chain(impls)
        .chain(p.protocols.iter_mut().map(|pr| &mut pr.module))
        .chain(p.contracts.iter_mut().map(|c| &mut c.module))
        .chain(p.globals.iter_mut().map(|g| &mut g.module))
}

/// Takes each theorem an import names out of `modules`' imports, and answers
/// what each binds. A theorem is no declaration of the flat namespace: only a
/// tactic names one, by its module's own names and these, so the link renames
/// none. An import of any other name stays, for [`resolve_aliases`].
fn theorem_imports(
    modules: &mut [Module],
    errors: &mut Vec<Diagnostic>,
    root_key: &str,
    opts: &LoadOptions,
) -> Vec<crate::ast::TheoremImport> {
    fn stated(m: &Module) -> impl Iterator<Item = &crate::ast::Theorem> {
        m.program.theorems.iter().chain(&m.program.lemmas)
    }
    let module = |key: &str| (key != root_key).then(|| Name::from(key));
    let mut real_paths = HashMap::new();
    let mut out = Vec::new();
    // Each name that is a theorem's, by its module, import and place there.
    // Most imports name none, so nothing is built for them.
    let mut taken = Vec::new();
    for (mi, m) in modules.iter().enumerate() {
        let edges = m.program.imports.iter().zip(&m.import_targets);
        for (at, (imp, target)) in edges.enumerate() {
            let Some(from) =
                (modules.iter()).find(|t| t.key == *target && stated(t).next().is_some())
            else {
                continue;
            };
            let bind = |local: String, name: &str| crate::ast::TheoremImport {
                into: module(&m.key),
                local,
                from: module(target),
                name: name.to_string(),
            };
            let mut admitted = |to: &[String]| {
                let author = author_of(m, imp.line, imp.col);
                admits(to, target, author, opts, &mut real_paths)
            };
            if let Some(ns) = &imp.namespace {
                for t in stated(from).filter(|t| t.exported) {
                    if admitted(&t.export_to) {
                        out.push(bind(format!("{ns}.{}", t.name), &t.name));
                    }
                }
            }
            for (i, n) in imp.names.iter().enumerate() {
                let Some(t) = stated(from).find(|t| t.name.as_str() == n.original) else {
                    continue;
                };
                taken.push((mi, at, i));
                let (name, local) = (t.name.as_str(), n.local());
                let names = m.program.imports.iter().flat_map(|i| &i.names);
                let own = || {
                    decls(&m.program).any(|d| d.name == local)
                        || stated(m).any(|t| t.name.as_str() == local)
                };
                let of = |key: &str| spoken(&m.key, key, opts);
                let refused = if !t.exported {
                    rule!(NotExported, name, target = of(target))
                } else if !admitted(&t.export_to) {
                    exported_only_to(name, &t.export_to, target, &m.key, opts)
                } else if names.filter(|n| n.local() == local).count() > 1 {
                    rule!(ImportedTwice, local)
                } else if !own() {
                    out.push(bind(local.to_string(), name));
                    continue;
                } else if n.alias.is_some() {
                    rule!(AliasClashes, local)
                } else {
                    rule!(
                        DeclaredByBoth,
                        name,
                        first = of(target),
                        second = of(&m.key)
                    )
                };
                let d = Diagnostic::refusal(imp.line, n.col, "load", refused);
                errors.push(in_module(d, &m.key, root_key));
            }
        }
    }
    for (mi, at, i) in taken.into_iter().rev() {
        modules[mi].program.imports[at].names.remove(i);
    }
    out
}

/// Resolves import aliases into the flat namespace, before the
/// alias-unaware registration, visibility and merge steps.
///
/// For each `import { X as Y } from M`: `Y` must not collide with the importing
/// module's decls or other imports; references to `Y` become the decl they
/// name; and if the importing module also defines `X` (the RPC stub pattern),
/// `M`'s `X` is renamed to a fresh symbol program-wide, so the local keeps `X`.
///
/// Afterwards every import is a bare import of a unique decl name. The LSP
/// indexes a separate parse of the root, which keeps its aliases.
fn resolve_aliases(
    modules: &mut [Module],
    errors: &mut Vec<Diagnostic>,
    root_key: &str,
    opts: &LoadOptions,
    homes: &BTreeMap<&'static str, String>,
    theorem_imports: &[crate::ast::TheoremImport],
) -> Spellings {
    // By module key, the theorems its imports bind.
    let mut theorems: HashMap<String, HashSet<String>> = HashMap::new();
    for i in theorem_imports {
        let into = i.into.as_deref().unwrap_or(root_key).to_string();
        theorems.entry(into).or_default().insert(i.local.clone());
    }
    let no_theorems = HashSet::new();
    let theorems = |key: &str| theorems.get(key).unwrap_or(&no_theorems);
    // Top-level decl names per module.
    let mut module_decls: HashMap<&str, HashSet<&str>> = HashMap::new();
    let (no_names, no_exports) = (HashSet::new(), HashSet::new());
    // The declarations and binders that spell a `__from`, which only a minted
    // name may equal: `rename_apart` mints one no other name spells. Most
    // programs never rename, so it fills on first use.
    let mut minted: Option<HashSet<String>> = None;
    for m in modules.iter() {
        (module_decls.entry(&m.key).or_default()).extend(decls(&m.program).map(|d| d.name));
    }

    // Each intrinsic and the module that declares it under its own spelling.
    let mut intrinsics: HashSet<(&str, &str)> = HashSet::new();
    let mut intrinsic_names: HashSet<&str> = HashSet::new();
    for m in modules.iter().filter(|m| m.injected.is_none()) {
        for f in m.program.functions.iter().filter(|f| f.is_intrinsic) {
            intrinsics.insert((&f.name, &m.key));
            intrinsic_names.insert(&f.name);
        }
    }

    // Exported decl names per module: what a namespace import reaches.
    // `name_module_count` counts the modules declaring each name, so a
    // namespaced export is renamed only when its name would collide.
    let mut module_exports: HashMap<String, HashSet<String>> = HashMap::new();
    // The records with no field, whose bare name is a value: `None.map(f)`.
    let mut bare_records: HashMap<String, HashSet<String>> = HashMap::new();
    let mut aliases: HashMap<String, HashSet<String>> = HashMap::new();
    let mut name_module_count: HashMap<&str, usize> = HashMap::new();
    for m in modules.iter() {
        for t in &m.program.type_decls {
            if crate::types::names(t) || crate::types::decl_name(&t.base).is_some() {
                (aliases.entry(m.key.clone()).or_default()).insert(t.name.clone());
            }
            if matches!(&t.base, Type::Record(fs) if fs.is_empty()) {
                (bare_records.entry(m.key.clone()).or_default()).insert(t.name.clone());
            }
        }
        module_exports.entry(m.key.clone()).or_default().extend(
            decls(&m.program)
                .filter(|d| d.exported && !d.injected)
                .map(|d| d.name.to_string()),
        );
        for n in module_decls.get(m.key.as_str()).into_iter().flatten() {
            *name_module_count.entry(n).or_insert(0) += 1;
        }
    }

    // Namespace bindings: module key -> [(ns name, target module)],
    // checked for collisions before any reference is reinterpreted.
    let mut ns_bindings: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for m in modules.iter() {
        let mine = module_decls.get(m.key.as_str()).unwrap_or(&no_names);
        let import_locals = import_locals(&m.program);
        let mut seen_ns: HashSet<String> = HashSet::new();
        let binds = ns_bindings.entry(m.key.clone()).or_default();
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            let Some(ns) = &imp.namespace else { continue };
            let mut ok = true;
            if !seen_ns.insert(ns.clone()) {
                errors.push(load_error(
                    &m.key,
                    root_key,
                    imp.line,
                    rule!(NamespaceBoundTwice, ns),
                ));
                ok = false;
            }
            if mine.contains(ns.as_str()) || import_locals.contains(ns.as_str()) {
                errors.push(load_error(
                    &m.key,
                    root_key,
                    imp.line,
                    rule!(NamespaceCollides, ns),
                ));
                ok = false;
            }
            if ok {
                binds.push((ns.clone(), target.clone()));
            }
        }
    }

    // (target module, original) -> fresh symbol, for every rename apart.
    let mut foreign_renames: Renames = HashMap::new();
    // Rename `name`, as `target` declares it, apart from every other name in the
    // program, once, whichever rule asks: co-naming, a namespaced
    // export or name privacy.
    let mut rename_apart = |renames: &mut Renames, target: &str, name: &str| {
        // The emitter and the fact passes know an intrinsic by its declared name.
        let intrinsic = || intrinsics.contains(&(name, target));
        if renames.get(target).is_some_and(|r| r.contains_key(name)) || intrinsic() {
            return;
        }
        let minted = minted.get_or_insert_with(|| {
            let decls = module_decls.values().flatten().copied();
            let mut out: HashSet<String> = (decls.filter(|n| n.contains(MINTED)))
                .map(str::to_string)
                .collect();
            for m in modules.iter() {
                bound_names(&m.program, &mut out);
            }
            out
        });
        let mut n = 0usize;
        let fresh = loop {
            let cand = format!("{name}{MINTED}{n}");
            if minted.insert(cand.clone()) {
                break cand;
            }
            n += 1;
        };
        (renames.entry(target.to_string()).or_default()).insert(name.to_string(), fresh);
    };

    // The passes after the link know a builtin, an intrinsic and a projection by its name
    // alone, so every other declaration of such a name is renamed apart from it. An extern
    // keeps its spelling, the host's, and the checker refuses it (`checker::reserved`).
    let projections: HashSet<&str> = (modules.iter().flat_map(|m| m.program.impls.iter()))
        .flat_map(|i| i.places.iter().map(|f| f.name.as_str()))
        .collect();
    for m in modules.iter().filter(|m| m.injected.is_none()) {
        for d in decls(&m.program).filter(|d| !d.injected && !d.is_extern) {
            let projection = || d.kind == DeclKind::Fn && projections.contains(d.name);
            if crate::prelude::builtin(d.name).is_some()
                || intrinsic_names.contains(d.name)
                || projection()
            {
                rename_apart(&mut foreign_renames, &m.key, d.name);
            }
        }
    }

    // Every declaration of an injected module takes its reserved spelling,
    // unconditionally. So `link`'s uniqueness check never names a module the
    // user did not import, and a desugar's call (`json$emit`) is never captured
    // by a user's `emit`.
    let injected: Vec<(String, &'static str)> = modules
        .iter()
        .filter_map(|m| m.injected.map(|p| (m.key.clone(), p)))
        .collect();
    for (key, prefix) in &injected {
        let m = modules
            .iter()
            .find(|m| &m.key == key)
            .expect("injected module");
        // Parser-injected builtins are in every module and keep their spelling.
        let names: Vec<String> = decls(&m.program)
            .filter(|d| !d.injected)
            .map(|d| d.name.to_string())
            .collect();
        // A protocol starts the flattened names of its members, which end it at
        // their first `$` (`types::impl_method_name`), so it is renamed as
        // another module's would be.
        for p in m
            .program
            .protocols
            .iter()
            .filter(|p| names.contains(&p.name))
        {
            rename_apart(&mut foreign_renames, key, &p.name);
        }
        // No `minted` entry: `rename_apart` mints only `x__fromN`, which has
        // no `$`, and touching `minted` here would defeat its lazy fill.
        let into = foreign_renames.entry(key.clone()).or_default();
        for n in names {
            let linked = format!("{prefix}{n}");
            into.entry(n).or_insert(linked);
        }
    }

    // Protocol method names across every module. A method call dispatches to an
    // impl before a free function, so an argument-bearing call to one of these
    // names is method sugar, not a direct use of an aliased import's original.
    let method_surface: HashSet<String> = modules
        .iter()
        .flat_map(|m| m.program.protocols.iter())
        .flat_map(|p| p.methods.iter().map(|sig| sig.name.clone()))
        .collect();

    // Pass 1: alias collision checks, and the co-naming renames.
    for m in modules.iter() {
        let mine = module_decls.get(m.key.as_str()).unwrap_or(&no_names);
        // local name -> (target module, original name) of the import that bound it.
        let mut locals_seen: HashMap<&str, (&str, &str)> = HashMap::new();
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            for n in &imp.names {
                let local = n.local();
                // The local name must not clash with another import's, nor, as an
                // alias, with a top-level decl of this module.
                let here = (target.as_str(), n.original.as_str());
                if let Some(prev) = locals_seen.insert(local, here) {
                    // One name from two modules is those modules sharing a
                    // top-level name, which `link` reports once with the namespace
                    // fix. A repeat from one module, or two names aliased to one
                    // local, errors here.
                    let one_name_two_modules = prev.0 != here.0 && prev.1 == here.1;
                    if !one_name_two_modules {
                        errors.push(load_error(
                            &m.key,
                            root_key,
                            imp.line,
                            rule!(ImportedTwice, local),
                        ));
                    }
                }
                if n.alias.is_some() && mine.contains(local) {
                    errors.push(load_error(
                        &m.key,
                        root_key,
                        imp.line,
                        rule!(AliasClashes, local),
                    ));
                }
            }
        }
        // Co-naming: an aliased import whose original name is also defined here.
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            for n in &imp.names {
                if n.alias.is_some() && mine.contains(n.original.as_str()) {
                    rename_apart(&mut foreign_renames, target, &n.original);
                }
            }
        }
        // An aliased import hides the original name unless the module also
        // defines or bare-imports it, or a builtin has it: the name means the
        // builtin beside another module's declaration of it. Caught before the reference rewrite fuses
        // alias and original.
        let bare_imported: HashSet<&str> = m
            .program
            .imports
            .iter()
            .flat_map(|imp| imp.names.iter())
            .filter(|n| n.alias.is_none())
            .map(|n| n.original.as_str())
            .collect();
        // Walked only for a module with an aliased import.
        let mut kinds = None;
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            for n in &imp.names {
                if let Some(_alias) = &n.alias {
                    let (refs, ambiguous_only) =
                        kinds.get_or_insert_with(|| program_ref_kinds(&m.program, true));
                    let orig = &n.original;
                    let builtin = || {
                        crate::prelude::builtin(orig).is_some()
                            && (module_decls.get(target.as_str()))
                                .is_some_and(|d| d.contains(orig.as_str()))
                    };
                    if !mine.contains(orig.as_str())
                        && !bare_imported.contains(orig.as_str())
                        && !builtin()
                        && (refs.contains(orig) || proofs_name(&m.program, orig))
                        // An argument-bearing call to a protocol method name may
                        // be `widget.render()`, which dispatches to impls before
                        // any free function, so it is not a direct use.
                        && !(ambiguous_only.contains(orig) && method_surface.contains(orig))
                    {
                        errors.push(load_error(
                            &m.key,
                            root_key,
                            imp.line,
                            rule!(ImportedUnderAlias, orig, local = n.local()),
                        ));
                    }
                }
            }
        }
    }

    // The host finds an `export extern fn` by the name its module wrote, however the
    // link names it, so two of one name leave it one it can't reach.
    let mut to_host: HashMap<&str, &Module> = HashMap::new();
    let root_last = |m: &&Module| m.key == root_key;
    let (root, others): (Vec<&Module>, Vec<&Module>) = modules.iter().partition(root_last);
    for m in others.into_iter().chain(root) {
        for f in m.program.functions.iter().filter(|f| f.is_export_extern) {
            let first = *to_host.entry(&f.name).or_insert(m);
            if crate::guard!(ExportedToHostTwice, home(first) != home(m)) {
                let rule = rule!(ExportedToHostTwice, name = f.name, first = first.key);
                errors.push(load_error(&m.key, root_key, f.line, rule));
            }
        }
    }

    // Namespace renames: a namespaced module's exports stay out of the
    // flat namespace, so an export whose name another module also declares is
    // renamed to a fresh symbol. `ns.member` and a selective importer both
    // resolve to it; a unique name keeps its spelling.
    let namespaced_targets: HashSet<String> = ns_bindings
        .values()
        .flatten()
        .map(|(_, t)| t.clone())
        .collect();
    // Sorted at both levels: `namespaced_targets` is a `HashSet`, and the order
    // decides which module gets `__from0`, so the linked program must not
    // depend on it.
    let mut namespaced_targets: Vec<String> = namespaced_targets.into_iter().collect();
    namespaced_targets.sort();
    for target in &namespaced_targets {
        let exports = module_exports.get(target).unwrap_or(&no_exports);
        let mut names: Vec<&String> = exports.iter().collect();
        names.sort();
        for name in names {
            if name_module_count.get(name.as_str()).copied().unwrap_or(0) >= 2 {
                rename_apart(&mut foreign_renames, target, name);
            }
        }
    }

    // A declaration a module reaches as `ns.name` or by an alias, under a local of its
    // name, is renamed too, or the local would capture the reference.
    for m in modules.iter() {
        let ns = ns_bindings.get(&m.key).map_or(&[][..], Vec::as_slice);
        let aliases = |i: &ImportDecl| i.names.iter().any(|n| n.alias.is_some());
        if ns.is_empty() && !m.program.imports.iter().any(aliases) {
            continue;
        }
        for (target, name) in captured(m, ns, &module_exports) {
            if (module_exports.get(target)).is_some_and(|x| x.contains(name)) {
                rename_apart(&mut foreign_renames, target, name);
            }
        }
    }

    // The root's `main` is the entry point, which every backend reaches by that
    // spelling. An imported module's is an ordinary function, so it is renamed
    // even where the root declares none: a `test` host adds its own, and a root
    // without a `main` is no program.
    for m in modules.iter().filter(|m| m.key != root_key) {
        let declares = |f: &Function| f.name == ENTRY && !f.is_extern;
        if m.program.functions.iter().any(declares) && !import_locals(&m.program).contains(ENTRY) {
            rename_apart(&mut foreign_renames, &m.key, ENTRY);
        }
    }

    // Name privacy: a non-exported decl is invisible outside its
    // module, so it never forces a consumer to rename. If its name also appears
    // in another module, it is renamed to a fresh symbol; nothing can import it
    // by name, and its module's references follow in pass 3. Sorted, so the
    // minted suffixes are stable.
    let mut priv_targets: Vec<&Module> = modules.iter().collect();
    priv_targets.sort_by(|a, b| a.key.cmp(&b.key));
    for m in priv_targets {
        let exported = module_exports.get(&m.key).unwrap_or(&no_exports);
        // A private decl whose name an import also brings into scope is a real
        // clash the user must resolve; renaming it would hide the clash.
        let imported = import_locals(&m.program);
        // Non-exported decl names. A parser-injected type is the same everywhere
        // and never renamed. An `extern fn` is a host-ABI contract emitted under
        // its source spelling, even when several modules restate it (std/web/rpc's
        // client stubs do). A global is never exported.
        let mut privates: Vec<&str> = decls(&m.program)
            .filter(|d| {
                !d.injected
                    && !d.is_extern
                    && (d.kind == DeclKind::Global || !exported.contains(d.name))
            })
            .map(|d| d.name)
            .collect();
        privates.sort();
        privates.dedup();
        for name in privates {
            if imported.contains(name) {
                continue;
            }
            // The root's never renames, and any other already has.
            if name == ENTRY {
                continue;
            }
            if name_module_count.get(name).copied().unwrap_or(0) >= 2 {
                rename_apart(&mut foreign_renames, &m.key, name);
            }
        }
    }

    // Shared exports: two modules may export one name while no module sees
    // both flat (its own and bare imports). Every home but the first, sorted,
    // is renamed apart; a module that sees two is `link`'s DeclaredByBothLinked.
    // An extern keeps its spelling, because a rename severs the host ABI.
    let home_of: HashMap<&str, &str> = modules.iter().map(|m| (m.key.as_str(), home(m))).collect();
    let renamed: HashSet<(&str, &str)> = (foreign_renames.iter())
        .flat_map(|(k, r)| r.keys().map(move |n| (k.as_str(), n.as_str())))
        .collect();
    let mut rows: Vec<(&str, &str, &str)> = Vec::new();
    for m in modules.iter().filter(|m| m.injected.is_none()) {
        for d in decls(&m.program) {
            if d.exported
                && !d.injected
                && !d.is_extern
                && !d.name.contains('$')
                && !renamed.contains(&(m.key.as_str(), d.name))
            {
                rows.push((d.name, home(m), &m.key));
            }
        }
    }
    drop(renamed);
    rows.sort_by_key(|&(name, h, _)| (name, h));
    let mut exporters: BTreeMap<&str, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        if group.iter().any(|r| r.1 != group[0].1) {
            let homes = exporters.entry(group[0].0).or_default();
            for &(_, h, key) in group {
                homes.entry(h).or_default().push(key);
            }
        }
    }
    for m in modules.iter() {
        if exporters.is_empty() {
            break;
        }
        let mut seen: HashMap<&str, BTreeSet<&str>> = HashMap::new();
        for d in decls(&m.program).filter(|d| exporters.contains_key(d.name)) {
            seen.entry(d.name).or_default().insert(home(m));
        }
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            let flat = imp.names.iter().filter(|n| n.alias.is_none());
            for n in flat.filter(|n| exporters.contains_key(n.original.as_str())) {
                let at = home_of
                    .get(target.as_str())
                    .copied()
                    .unwrap_or(target.as_str());
                seen.entry(&n.original).or_default().insert(at);
            }
            if let ImportSource::Generator { name, .. } = &imp.source {
                exporters.remove(name.as_str());
            }
        }
        exporters.retain(|name, homes| {
            let seen = seen.get(name).into_iter().flatten();
            seen.filter(|h| homes.contains_key(*h)).count() < 2
        });
    }
    for (name, homes) in &exporters {
        for key in homes.values().skip(1).flatten() {
            rename_apart(&mut foreign_renames, key, name);
        }
    }

    // Every module names a prelude type without an import, and only the root's
    // parse holds the declarations. A module that declares the name means its
    // own by it, as for two modules' types. A generation type has no
    // declaration, and a protocol is no type, so a type of such a name is
    // renamed apart only where another module means the compiler's by it.
    // Its own module does so where a bound or an impl names it.
    // `no_protocols` holds the linked names of those no bound may name: a bound
    // means the protocol in any module.
    let mut no_protocols: HashSet<String> = HashSet::new();
    for m in modules.iter().filter(|m| m.injected.is_none()) {
        for d in decls(&m.program).filter(|d| !d.injected && !d.is_extern) {
            let means_compilers = |o: &&Module| {
                o.key != m.key
                    && (o.spells(d.name) || bounds_by(o, d.name))
                    && !decls(&o.program).any(|x| x.name == d.name)
                    && !import_locals(&o.program).contains(d.name)
            };
            let asked = || bounds_by(m, d.name) || modules.iter().any(|o| means_compilers(&o));
            let bound = d.kind != DeclKind::Protocol
                && crate::prelude::PROTOCOLS.iter().any(|p| p.name == d.name)
                && asked();
            let generation =
                || crate::ast::is_gen_handle(d.name) || crate::prelude::is_gen_record(d.name);
            if bound
                || (crate::prelude::type_decls().iter()).any(|t| t.name == d.name)
                || (generation() && asked())
            {
                rename_apart(&mut foreign_renames, &m.key, d.name);
            }
            if bound && crate::ctor::kind_of(&m.program.type_decls, d.name).is_none() {
                no_protocols.insert(resolved_name(&foreign_renames, &m.key, d.name));
            }
        }
    }

    // Pass 2: per-module reference-rewrite maps (alias or local -> resolved decl).
    let mut rewrites: HashMap<String, HashMap<String, String>> = HashMap::new();
    for m in modules.iter() {
        let mut mine: HashMap<String, String> = HashMap::new();
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            for n in &imp.names {
                let renamed = foreign_renames.get(target).and_then(|r| r.get(&n.original));
                if n.alias.is_some() {
                    // The alias resolves to the decl, renamed or not.
                    let resolved = renamed.map_or_else(|| n.original.clone(), String::clone);
                    mine.insert(n.local().to_string(), resolved);
                } else if let Some(resolved) = renamed.filter(|r| **r != n.original) {
                    // A bare importer of a co-named decl follows the rename.
                    mine.insert(n.original.clone(), resolved.clone());
                }
            }
        }
        // A name of its importer's that the call site wrote into a generated
        // module needs no import there (`the_importers`), and follows its rename.
        let importer = generated_importer(&m.key).map(normalize);
        if let Some(renamed) = importer.and_then(|k| foreign_renames.get(&k)) {
            let own = module_decls.get(m.key.as_str()).unwrap_or(&no_names);
            for n in call_site_spans(m).filter(|n| !own.contains(n)) {
                if let Some(linked) = renamed.get(n) {
                    mine.entry(n.to_string()).or_insert_with(|| linked.clone());
                }
            }
        }
        if !mine.is_empty() {
            rewrites.insert(m.key.clone(), mine);
        }
    }

    // An impl method's linked name is the flattening of its protocol and type
    // key as its module links them, because the checker mangles the names it
    // sees: `Copy$json$Json$copy`, not `json$Copy$Json$copy`. So an impl method
    // follows every rename of its protocol or type, and never renames apart on
    // its own. Overwrites what the passes above wrote, so it runs after them.
    let mut flattened = Vec::new();
    for m in modules.iter() {
        let renames = [rewrites.get(&m.key), foreign_renames.get(&m.key)];
        let links = Links {
            binds: ns_bindings.get(&m.key).map_or(&[][..], Vec::as_slice),
            all: &foreign_renames,
            renames,
        };
        for im in &m.program.impls {
            let Some(k) = crate::types::type_key(&im.ty) else {
                continue;
            };
            let p = links.name(&im.protocol);
            let p = if no_protocols.contains(p) {
                &im.protocol
            } else {
                p
            };
            let k_linked = links.name(&k);
            for me in &im.methods {
                // Both keys the name holds follow their types' renames.
                let by = im.selector(&me.name);
                let by_linked = im.selector_as(&me.name, |key| links.key(key));
                let name = crate::types::member_name;
                let old = name(&im.protocol, &k, by.as_deref(), &me.name);
                let new = name(p, k_linked, by_linked.as_deref(), &me.name);
                flattened.push((m.key.clone(), old, new));
            }
        }
    }
    for (key, old, new) in flattened {
        if old == new {
            if let Some(r) = foreign_renames.get_mut(&key) {
                r.remove(&old);
            }
        } else {
            foreign_renames.entry(key).or_default().insert(old, new);
        }
    }

    let spellings = spellings(modules, &foreign_renames, &name_module_count, root_key);
    // The type heads of each module's `T.f(..)` calls, as written: passes 3 and
    // 4 leave such a call's name to pass 5, as they leave a namespace's.
    let written_heads: Vec<HashMap<String, String>> = modules
        .iter()
        .map(|m| type_heads_of(m, modules, homes))
        .collect();
    let guarded = |i: usize, key: &str| {
        let mut ns = ns_names_of(&ns_bindings, key);
        ns.extend(written_heads[i].keys().cloned());
        ns
    };

    let arms = Arms::of(modules, &rewrites, &foreign_renames, no_protocols);

    // Pass 3: apply the foreign-decl renames to the definition and its module's
    // references. The module's own namespace bindings keep its `ns.member(..)`
    // sugar out of the plain-name rewrite; pass 5 owns those.
    for (i, tm) in modules.iter_mut().enumerate() {
        let Some(map) = foreign_renames
            .get(tm.key.as_str())
            .filter(|r| !r.is_empty())
        else {
            continue;
        };
        let ns_names = guarded(i, &tm.key);
        rename_decls_in_module(&mut tm.program, map, &ns_names, &arms, theorems(&tm.key));
    }

    // Pass 4: apply the per-module reference rewrites, and turn each import into
    // a bare import of the resolved decl, so registration and visibility need
    // no alias logic.
    for (i, m) in modules.iter_mut().enumerate() {
        if let Some(map) = rewrites.get(&m.key) {
            let ns_names = guarded(i, &m.key);
            let rn = &mut Renamer {
                map,
                ns: &ns_names,
                arms: Some(&arms),
                theorems: theorems(&m.key),
            };
            rewrite_module_refs(&mut m.program, rn);
        }
        for (imp, target) in m.program.imports.iter_mut().zip(&m.import_targets) {
            for n in &mut imp.names {
                if let Some(r) = foreign_renames.get(target).and_then(|r| r.get(&n.original)) {
                    n.original = r.clone();
                }
                n.alias = None;
            }
        }
    }

    // Pass 5: resolve `ns.member` and `T.f(..)` uses in each module to the
    // program-wide symbol. After the alias rewrites, which touch only plain
    // names. The walk is scope-aware: a local shadows a namespace.
    let type_heads: Vec<HashMap<String, String>> = modules
        .iter()
        .map(|m| type_heads_of(m, modules, homes))
        .collect();
    // The functions of each module's `impl T { .. }` blocks, as `T.f`, with the module that
    // writes them: itself, or one an annotation wrote that joins it.
    let mut module_owned: HashMap<String, Vec<(String, HashSet<String>)>> = HashMap::new();
    for m in modules.iter() {
        let owned = m.program.functions.iter().map(|f| &f.name);
        let owned: HashSet<String> = owned
            .filter(|n| crate::ast::owner_of(n).is_some())
            .map(Name::to_string)
            .collect();
        if !owned.is_empty() {
            let home = m.joins.as_ref().unwrap_or(&m.key);
            let of = module_owned.entry(home.clone()).or_default();
            of.push((m.key.clone(), owned));
        }
    }
    // The names of protocol members with no receiver: `T.wrap(x)` may call one.
    let statics: HashSet<String> = (modules.iter())
        .flat_map(|m| m.program.protocols.iter().flat_map(|p| &p.methods))
        .filter(|s| s.recv.is_none())
        .map(|s| s.name.clone())
        .collect();
    for (m, types) in modules.iter_mut().zip(type_heads) {
        let binds: HashMap<String, String> = match ns_bindings.get(&m.key) {
            Some(b) if !b.is_empty() => b.iter().cloned().collect(),
            _ if !types.is_empty() => HashMap::new(),
            _ => continue,
        };
        let mut nr = NsResolver {
            ns: binds,
            foreign_renames: &foreign_renames,
            spellings: &spellings,
            module_exports: &module_exports,
            module_owned: &module_owned,
            bare_records: &bare_records,
            aliases: &aliases,
            statics: &statics,
            types,
            type_calls: HashSet::new(),
            theorems: theorems(&m.key),
            module_key: m.key.clone(),
            root_key: root_key.to_string(),
            opts,
            errors,
        };
        nr.resolve_program(&mut m.program);
        m.type_calls = nr.type_calls;
    }
    spellings
}

/// The module key of each [`crate::prelude::TYPE_HOMES`] home `modules` holds,
/// by type key. A home that is the root's file reads as `root_key`.
fn linked_homes(
    modules: &[Module],
    root_key: &str,
    opts: &LoadOptions,
) -> BTreeMap<&'static str, String> {
    // The load's record of each module's specifier: an import names it, or
    // the load linked it by `Module::linked_by`.
    let imported = (modules.iter())
        .flat_map(|m| (m.program.imports.iter()).zip(&m.import_targets))
        .filter_map(|(i, k)| match &i.source {
            crate::ast::ImportSource::Path(p) => Some((p.strip_suffix(".vyrn").unwrap_or(p), k)),
            crate::ast::ImportSource::Generator { .. } => None,
        });
    let linked = (modules.iter()).filter_map(|m| Some((m.linked_by?, &m.key)));
    let mut real_paths = HashMap::new();
    fn name(k: &str) -> Option<&std::ffi::OsStr> {
        std::path::Path::new(k).file_stem()
    }
    // A root that is a home links under the root's key, which no import
    // names; `same_file` reads the disk, so only a file of the home's name
    // pays for it.
    let mut root = |spec: &str| {
        let home = name(spec) == name(root_key)
            && (resolve_spec(spec, root_key, opts).ok())
                .is_some_and(|k| same_file(root_key, &k, opts, &mut real_paths));
        home.then(|| root_key.to_string())
    };
    (crate::prelude::TYPE_HOMES.iter())
        .filter_map(|&(t, spec)| {
            let key = (imported.clone().chain(linked.clone()))
                .find(|(s, _)| *s == spec)
                .map(|(_, k)| k.clone());
            Some((t, key.or_else(|| root(spec))?))
        })
        .collect()
}

/// The types `m` writes as the head of a `T.f(..)` call, by linked name,
/// each with its home module key: `m` itself, the module an import names it
/// from, or its [`linked_homes`] entry in `homes`. A namespace or a local of
/// that name is the walk's to tell apart.
fn type_heads_of(
    m: &Module,
    modules: &[Module],
    homes: &BTreeMap<&str, String>,
) -> HashMap<String, String> {
    let p = &m.program;
    let declares =
        |m: &Module, t: &str| (m.program.type_decls.iter()).any(|d| d.line != 0 && d.name == t);
    // What an annotation wrote sees what its module declares and imports.
    let joined = (m.joins.as_ref()).and_then(|k| modules.iter().find(|o| o.key == *k));
    let home = |t: &str| {
        for m in std::iter::once(m).chain(joined) {
            if declares(m, t) {
                return Some(m.key.clone());
            }
            let imported = m.program.imports.iter().zip(&m.import_targets);
            let from = imported.filter(|(i, _)| i.names.iter().any(|n| n.original == t));
            for (_, target) in from {
                if modules.iter().any(|o| &o.key == target && declares(o, t)) {
                    return Some(target.clone());
                }
            }
        }
        homes.get(t).cloned()
    };
    let mut out = HashMap::new();
    let bodies = (p.functions.iter())
        .chain(
            p.impls
                .iter()
                .flat_map(|i| i.methods.iter().chain(&i.places)),
        )
        .filter_map(|f| f.body.written())
        .chain(p.tests.iter().chain(&p.benches).map(|t| &t.body));
    let mut head = |e: &Expr| {
        if let Expr::Call {
            form: CallForm::Method,
            args,
            ..
        } = e
        {
            if let Some(Expr::Var { name: t, .. }) = args.first() {
                if !out.contains_key(t) {
                    if let Some(k) = home(t) {
                        out.insert(t.clone(), k);
                    }
                }
            }
        }
        true
    };
    bodies.for_each(|b| crate::ast::each_expr(b, &mut head));
    let state = p.globals.iter().map(|g| &g.init);
    for e in crate::movecheck::proof_exprs(p).into_iter().chain(state) {
        crate::ast::each_expr_in(e, &mut head);
    }
    out
}

/// The [`Spellings`] of a load: each declaration of a name two modules
/// declare or `renames` moves, by the name it links under, and the path of each
/// import. Read before `renames` is applied. Every declaration and variant of
/// an injected module is in, under its reserved spelling (`json$Json`), so a
/// sentence reads it as the module wrote it.
fn spellings(
    modules: &[Module],
    renames: &Renames,
    name_module_count: &HashMap<&str, usize>,
    root_key: &str,
) -> Spellings {
    let mut out = Spellings {
        root: root_key.to_string(),
        ..Spellings::default()
    };
    for m in modules {
        for d in decls(&m.program).filter(|d| !d.injected) {
            let moved = renames.get(&m.key).is_some_and(|r| r.contains_key(d.name));
            let shared = name_module_count.get(d.name).is_some_and(|&n| n >= 2);
            if m.injected.is_some() || shared || moved {
                let linked = resolved_name(renames, &m.key, d.name);
                out.decls
                    .insert(linked, (d.name.to_string(), m.key.clone()));
            }
        }
        if m.injected.is_some() {
            continue;
        }
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            if let ImportSource::Path(p) = &imp.source {
                let key = (m.key.clone(), target.clone());
                out.paths.insert(key, p.clone());
            }
        }
    }
    // An impl method's linked name follows its type's rename even where no
    // other module declares the method, and a std module's stored rows name it
    // as written: its own load may not rename the type. The first row by
    // module key and written name wins, never the hash maps' order.
    let mut rows: Vec<_> = (renames.iter())
        .flat_map(|(k, r)| r.iter().map(move |(w, l)| (k, w, l)))
        .filter(|(_, written, linked)| written.contains('$') && written != linked)
        .collect();
    rows.sort_unstable();
    for (key, written, linked) in rows {
        (out.decls.entry(linked.clone())).or_insert_with(|| (written.clone(), key.clone()));
    }
    out
}

/// Hands every head name in `ty` to `f`, outermost first. `Named` and `App`
/// are the two constructors that carry one, and `any P` names `P`.
pub fn type_heads(ty: &Type, f: &mut impl FnMut(&Name)) {
    crate::types::walk_type(ty, &mut |t| {
        if let Type::Named(n) | Type::App(Head::Decl(n), _) = t {
            match crate::any::protocol(n) {
                Some(p) => f(&p.into()),
                None => f(n),
            }
        }
    });
}

pub(crate) fn type_heads_mut(ty: &mut Type, f: &mut impl FnMut(&mut Name)) {
    crate::types::walk_type_mut(ty, &mut |t| {
        if let Type::Named(n) | Type::App(Head::Decl(n), _) = t {
            match crate::any::protocol(n) {
                Some(p) => {
                    let mut p = p.into();
                    f(&mut p);
                    *n = crate::any::name(&p).into();
                }
                None => f(n),
            }
        }
    });
}

// The scope-aware descent over a body is `ast::body_scope_descent!`.

/// The infix of a name `rename_apart` mints in [`resolve_aliases`]:
/// `{name}__from{n}`.
const MINTED: &str = "__from";

/// Adds every name a body of `p` binds that spells [`MINTED`] to `out`:
/// parameters, `let`s, loop variables, pattern binders and lambda parameters.
/// A renamed reference must not resolve to one of them.
fn bound_names(p: &Program, out: &mut HashSet<String>) {
    struct Binders<'a>(&'a mut HashSet<String>);

    impl BodyVisit<'_> for Binders<'_> {
        fn bind(&mut self, name: &str, _: usize, _: usize, _: LocalKind, _: Option<&Type>) {
            if name.contains(MINTED) {
                self.0.insert(name.to_string());
            }
        }
    }

    for f in written_fns(p) {
        let params = f.params.iter().filter(|q| q.name.contains(MINTED));
        out.extend(params.map(|q| q.name.to_string()));
    }
    each_body(p, &mut Binders(out));
}

/// The functions of `p`, its impls' methods and projections included.
fn written_fns(p: &Program) -> impl Iterator<Item = &Function> {
    let impls = (p.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
    p.functions.iter().chain(impls)
}

/// Walks every body `p` writes and every global's value with `v`.
fn each_body<'a>(p: &'a Program, v: &mut impl BodyVisit<'a>) {
    let blocks = (written_fns(p).filter_map(|f| f.body.written()))
        .chain(p.tests.iter().map(|t| &t.body))
        .chain(p.benches.iter().map(|b| &b.body));
    for b in blocks {
        body_block(b, &mut HashSet::new(), v);
    }
    for g in &p.globals {
        body_expr(&g.init, &HashSet::new(), v);
    }
}

/// Walks every body of `p` with `v`, its parameters in scope.
fn walk_bodies<'a, V: BodyVisit<'a>>(p: &'a Program, v: &mut V) {
    let methods = (p.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
    for f in p.functions.iter().chain(methods) {
        if let Some(b) = f.body.written() {
            let params = f.params.iter().filter(|q| V::SCOPED && v.shadows(&q.name));
            let mut locals = params.map(|q| q.name.to_string()).collect();
            body_block(b, &mut locals, v);
        }
    }
    let tests = p.tests.iter().map(|t| &t.body);
    for b in tests.chain(p.benches.iter().map(|b| &b.body)) {
        body_block(b, &mut HashSet::new(), v);
    }
    for g in &p.globals {
        body_expr(&g.init, &HashSet::new(), v);
    }
}

/// What a module calls by another name than its declaration: the members of its
/// namespaces `ns`, and its aliased imports, each as the alias, the name and the target.
struct Foreign<'a> {
    ns: &'a [(String, String)],
    aliased: Vec<(&'a str, &'a str, &'a str)>,
}

impl<'a> Foreign<'a> {
    fn of(m: &'a Module, ns: &'a [(String, String)]) -> Self {
        let imports = m.program.imports.iter().zip(&m.import_targets);
        let aliased = imports.flat_map(|(i, target)| {
            (i.names.iter())
                .filter(|n| n.alias.is_some())
                .map(move |n| (n.local(), n.original.as_str(), target.as_str()))
        });
        Foreign {
            ns,
            aliased: aliased.collect(),
        }
    }

    /// The name `e` starts with, and the declaration it reaches: the target and the name.
    fn reached(&self, e: &'a Expr) -> Option<(&'a str, &'a str, &'a str)> {
        let dotted = match e {
            Expr::Call {
                form: CallForm::Method,
                name,
                args,
                ..
            } => (args.first()).map(|a| (a, crate::prelude::method_surface(name))),
            Expr::Field { expr, field, .. } => Some((expr.as_ref(), field.as_str())),
            _ => None,
        };
        if let Some((Expr::Var { name: head, .. }, member)) = dotted {
            if let Some((_, target)) = self.ns.iter().find(|(n, _)| n == head) {
                return Some((head, target, member));
            }
        }
        let (Expr::Call { name, .. } | Expr::Var { name, .. }) = e else {
            return None;
        };
        let (alias, original, target) = self.aliased.iter().find(|(a, ..)| a == name)?;
        Some((alias, target, original))
    }
}

/// The declarations, each as its target and name, that a body of `m` reaches by another
/// name where a local has the declaration's. The reference becomes that bare name, so the
/// declaration needs one no local has.
fn captured<'a>(
    m: &'a Module,
    ns: &'a [(String, String)],
    exports: &HashMap<String, HashSet<String>>,
) -> BTreeSet<(&'a str, &'a str)> {
    /// Whether a body binds a name that `exports` hold.
    struct Shares<'a, F: Fn(&str) -> bool>(&'a F, bool);
    impl<F: Fn(&str) -> bool> BodyVisit<'_> for Shares<'_, F> {
        const SCOPED: bool = false;

        fn bind(&mut self, name: &str, _: usize, _: usize, _: LocalKind, _: Option<&Type>) {
            self.1 = self.1 || (self.0)(name);
        }
    }

    struct Captured<'a, F: Fn(&str) -> bool> {
        foreign: Foreign<'a>,
        exported: F,
        out: BTreeSet<(&'a str, &'a str)>,
    }
    impl<'a, F: Fn(&str) -> bool> BodyVisit<'a> for Captured<'a, F> {
        fn shadows(&self, name: &str) -> bool {
            (self.exported)(name)
                || self.foreign.ns.iter().any(|(n, _)| n == name)
                || self.foreign.aliased.iter().any(|(a, ..)| *a == name)
        }

        fn expr(&mut self, e: &'a Expr, locals: &HashSet<String>) -> bool {
            if locals.is_empty() {
                return true;
            }
            if let Some((head, target, name)) = self.foreign.reached(e) {
                if locals.contains(name) && !locals.contains(head) {
                    self.out.insert((target, name));
                }
            }
            true
        }
    }

    let foreign = Foreign::of(m, ns);
    let targets =
        || (foreign.ns.iter().map(|(_, t)| t.as_str())).chain(foreign.aliased.iter().map(|a| a.2));
    let exported = |n: &str| targets().any(|t| exports.get(t).is_some_and(|x| x.contains(n)));
    // Most modules bind no such name, and this first walk copies nothing.
    let methods = (m.program.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
    let mut fns = m.program.functions.iter().chain(methods);
    let params = fns.any(|f| f.params.iter().any(|q| exported(&q.name)));
    let mut shares = Shares(&exported, params);
    walk_bodies(&m.program, &mut shares);
    if !shares.1 {
        return BTreeSet::new();
    }
    let mut v = Captured {
        foreign: Foreign::of(m, ns),
        exported,
        out: BTreeSet::new(),
    };
    walk_bodies(&m.program, &mut v);
    v.out
}

crate::body_scope_descent!(BodyVisit, body_block, body_stmt, body_expr);
crate::body_scope_descent!(
    BodyVisitMut,
    body_block_mut,
    body_stmt_mut,
    body_expr_mut,
    mut
);

/// Writes each generic function used as a value as a lambda that calls it, `xs.map(sin)` as
/// `xs.map(x -> sin(x))`: a value has one signature, and a lambda takes its own from the context.
/// A function that reads not all its parameters stays, and the checker refuses it as a value.
fn call_generic_values(p: &mut Program) {
    let fits = |f: &&Function| {
        !(f.type_params.is_empty() || f.is_gen || f.is_extern || f.caller_line)
            && (f.params.iter()).all(|q| {
                q.capability == Capability::Read
                    && q.clause.is_none()
                    && !matches!(q.ty, Type::Fn(..))
            })
    };
    let generic: HashMap<&str, &Function> = (p.functions.iter().filter(fits))
        .map(|f| (f.name.as_str(), f))
        .collect();
    if generic.is_empty() {
        return;
    }
    // Most programs name none, and then no body is walked with its scopes.
    let mut named: HashMap<String, (usize, bool)> = HashMap::new();
    let mut look = |e: &Expr| {
        if let Expr::Var { name, .. } = e {
            if let Some(f) = generic.get(name.as_str()) {
                named.insert(name.to_string(), (f.params.len(), f.writes_await()));
            }
        }
        true
    };
    // The clause of a function about itself runs nothing and names it ([`crate::ast::claim_name`]).
    let runs = |f: &Function| crate::ast::claimed(&f.name).is_none();
    let written = (p.functions.iter().filter(|f| runs(f))).filter_map(|f| f.body.written());
    let tests = (p.tests.iter().map(|t| &t.body)).chain(p.benches.iter().map(|b| &b.body));
    written.chain(tests).for_each(|b| each_expr(b, &mut look));
    (p.globals.iter()).for_each(|g| each_expr_in(&g.init, &mut look));
    if named.is_empty() {
        return;
    }
    let mut v = GenericValues(named);
    for f in p.functions.iter_mut().filter(|f| runs(f)) {
        let params = f.params.iter().filter(|q| v.shadows(&q.name));
        let mut locals = params.map(|q| q.name.to_string()).collect();
        if let Some(b) = f.body.written_mut() {
            body_block_mut(b, &mut locals, &mut v);
        }
    }
    let tests =
        (p.tests.iter_mut().map(|t| &mut t.body)).chain(p.benches.iter_mut().map(|b| &mut b.body));
    tests.for_each(|b| body_block_mut(b, &mut HashSet::new(), &mut v));
    (p.globals.iter_mut()).for_each(|g| body_expr_mut(&mut g.init, &HashSet::new(), &mut v));
}

/// The generic functions some body uses as a value, each with its number of parameters and whether
/// it waits.
struct GenericValues(HashMap<String, (usize, bool)>);

impl BodyVisitMut for GenericValues {
    fn shadows(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn expr(&mut self, e: &mut Expr, locals: &HashSet<String>) -> bool {
        let (line, col) = (e.line(), e.col());
        let Expr::Var { name, .. } = e else {
            return true;
        };
        let Some((n, waits)) = self
            .0
            .get(name.as_str())
            .filter(|_| !locals.contains(&**name))
        else {
            return true;
        };
        let names = (0..*n).map(|i| format!("{GENERIC_VALUE}{i}"));
        let args = names.clone().map(|x| Expr::var(x, line)).collect();
        let mut call = Expr::call(name.as_str(), args, line);
        if let (Expr::Call { mark, .. }, true) = (&mut call, *waits) {
            *mark = Mark::Await;
        }
        let params = names.map(|name| LambdaParam {
            binder: Binder {
                name,
                line,
                col: 0,
                id: Id::NEW,
            },
            ty: None,
        });
        *e = Expr::Lambda {
            params: params.collect(),
            body: LambdaBody::Expr(Box::new(call)),
            line,
            col,
            id: Id::NEW,
        };
        false
    }
}

/// Resolves namespace-qualified references (`ns.member`) in one
/// importing module to program-wide decl symbols. A namespace is a compile-time
/// name, not a value: a bare use of it is an error.
struct NsResolver<'a> {
    /// The module's in-scope namespaces: `ns` name -> target module key.
    ns: HashMap<String, String>,
    foreign_renames: &'a Renames,
    /// The written name of each renamed declaration: a `T.f(..)` head reads
    /// as its module wrote it.
    spellings: &'a Spellings,
    /// Exported decl names (originals) per module: the namespace-reachable surface.
    module_exports: &'a HashMap<String, HashSet<String>>,
    /// The functions of each module's `impl T { .. }` blocks, as `T.f`.
    module_owned: &'a HashMap<String, Vec<(String, HashSet<String>)>>,
    bare_records: &'a HashMap<String, HashSet<String>>,
    /// By module, the types that name another type, whose functions the
    /// checker finds (`ctor::name_unions`).
    aliases: &'a HashMap<String, HashSet<String>>,
    /// The names of protocol members with no receiver, which `T.name(..)`
    /// calls through `T`'s impls ([`CallForm::Static`]).
    statics: &'a HashSet<String>,
    /// The types the module sees, by linked name, each with its home module
    /// key: `T.f(..)` calls `f` of that module's `impl T { .. }`.
    types: HashMap<String, String>,
    /// The linked names the `T.f(..)` calls resolved to ([`Module::type_calls`]).
    type_calls: HashSet<String>,
    /// The theorems the module's imports bind, `ns.name` among them, which a
    /// tactic cites as written ([`Program::theorem_imports`]).
    theorems: &'a HashSet<String>,
    module_key: String,
    root_key: String,
    opts: &'a LoadOptions,
    errors: &'a mut Vec<Diagnostic>,
}

impl NsResolver<'_> {
    /// Refuses at `line`, on column `col` (0 for the whole line).
    fn err(&mut self, line: usize, col: usize, rule: Rule) {
        let d = load_error(&self.module_key, &self.root_key, line, rule);
        self.errors.push(Diagnostic { col, ..d });
    }

    /// The program-wide symbol a namespace member resolves to, after any
    /// collision rename, or an error if the target does not export it.
    fn resolve_member(
        &mut self,
        ns: &str,
        member: &str,
        line: usize,
        col: usize,
    ) -> Option<String> {
        let target = self.ns.get(ns).cloned()?;
        let exported = self
            .module_exports
            .get(&target)
            .is_some_and(|s| s.contains(member));
        if !exported {
            let target = spoken(&self.module_key, &target, self.opts);
            self.err(line, col, rule!(NamespaceNoMember, ns, target, member));
            return None;
        }
        Some(resolved_name(self.foreign_renames, &target, member))
    }

    fn resolve_program(&mut self, p: &mut Program) {
        // `T.f(..)` in a theorem may be a law `T`'s impl proves, which no
        // module declares: the logic reads it as written.
        let types = std::mem::take(&mut self.types);
        theorems_mut(p, self.theorems, self);
        self.types = types;
        for f in &mut p.functions {
            for a in &mut f.annotations {
                body_expr_mut(&mut a.expr, &HashSet::new(), self);
            }
            let mut locals: HashSet<String> =
                f.params.iter().map(|pm| pm.name.to_string()).collect();
            self.walk_type_positions_fn(f, &locals.clone());
            if let Some(b) = f.body.written_mut() {
                body_block_mut(b, &mut locals, self);
            }
        }
        for im in &mut p.impls {
            im.types_mut().for_each(|t| self.rewrite_type(t));
            for m in &mut im.methods {
                let mut locals: HashSet<String> =
                    m.params.iter().map(|pm| pm.name.to_string()).collect();
                self.walk_type_positions_fn(m, &locals.clone());
                if let Some(b) = m.body.written_mut() {
                    body_block_mut(b, &mut locals, self);
                }
            }
            // A projection is an ordinary body the loader never flattened, so
            // its `ns.member` uses resolve like any other.
            for pl in &mut im.places {
                let mut locals: HashSet<String> =
                    pl.params.iter().map(|pm| pm.name.to_string()).collect();
                self.walk_type_positions_fn(pl, &locals.clone());
                if let Some(b) = pl.body.written_mut() {
                    body_block_mut(b, &mut locals, self);
                }
            }
        }
        for t in &mut p.type_decls {
            if t.line == 0 {
                continue;
            }
            t.types_mut().for_each(|t| self.rewrite_type(t));
            for b in t.type_bounds.values_mut().flatten() {
                self.resolve_bound(&mut b.protocol, t.line);
            }
            for pred in t.predicate.as_deref_mut().into_iter().chain(&mut t.limit) {
                let locals: HashSet<String> = std::iter::once("value".to_string()).collect();
                body_expr_mut(pred, &locals, self);
            }
            for a in &mut t.annotations {
                body_expr_mut(&mut a.expr, &HashSet::new(), self);
            }
        }
        for pr in &mut p.protocols {
            let line = pr.line;
            (pr.bounds_mut()).for_each(|b| self.resolve_bound(b, line));
            pr.types_mut().for_each(|t| self.rewrite_type(t));
        }
        for g in &mut p.globals {
            if let Some(ty) = &mut g.ty {
                self.rewrite_type(ty);
            }
            let locals = HashSet::new();
            body_expr_mut(&mut g.init, &locals, self);
        }
        for t in &mut p.tests {
            let mut locals = HashSet::new();
            body_block_mut(&mut t.body, &mut locals, self);
        }
        for b in &mut p.benches {
            let mut locals = HashSet::new();
            body_block_mut(&mut b.body, &mut locals, self);
        }
    }

    /// Rewrites namespace-qualified types in a function's signature: parameters,
    /// return type and bounds.
    fn walk_type_positions_fn(&mut self, f: &mut Function, _locals: &HashSet<String>) {
        for pm in &mut f.params {
            self.rewrite_type(&mut pm.ty);
        }
        self.rewrite_type(&mut f.ret);
        for bounds in f.type_bounds.values_mut() {
            for b in bounds.iter_mut() {
                self.resolve_bound(&mut b.protocol, f.line);
                for t in b.fixes.iter_mut().filter_map(|(_, t)| t.ty_mut()) {
                    self.rewrite_type(t);
                }
            }
        }
    }

    /// A bound is a plain string; a dotted `ns.Show` resolves like a type.
    fn resolve_bound(&mut self, b: &mut String, line: usize) {
        if let Some((ns, member)) = b.split_once('.') {
            if let Some(sym) = self.resolve_member(ns, member, line, 0) {
                *b = sym;
            }
        }
    }

    /// Whether `ns.name` is a theorem an import binds.
    fn is_theorem(&self, ns: &str, name: &str) -> bool {
        !self.theorems.is_empty() && self.theorems.contains(&format!("{ns}.{name}"))
    }

    /// Rewrites every namespace-qualified head (`ns.User`, `ns.Box<T>`) in a type
    /// to its resolved decl name.
    fn rewrite_type(&mut self, ty: &mut Type) {
        let mut visit = |n: &mut Name| {
            let head = n.clone();
            if let Some((ns, member)) = head.split_once('.') {
                if self.ns.contains_key(ns) {
                    if let Some(sym) = self.resolve_member(ns, member, 0, 0) {
                        *n = sym.into();
                    }
                }
            }
        };
        type_heads_mut(ty, &mut visit);
    }

    /// Whether `ns` is an in-scope namespace here, not shadowed by a local.
    fn is_ns(&self, ns: &str, locals: &HashSet<String>) -> bool {
        self.ns.contains_key(ns) && !locals.contains(ns)
    }
}

/// The namespace pass at each site of [`body_scope_descent`]: it deletes the
/// namespace receiver.
impl BodyVisitMut for NsResolver<'_> {
    fn stmt(&mut self, s: &mut Stmt, _locals: &HashSet<String>) {
        if let Stmt::Let { ty: Some(t), .. } = s {
            self.rewrite_type(t);
        }
    }

    fn expr(&mut self, e: &mut Expr, locals: &HashSet<String>) -> bool {
        let col = e.col();
        // A type argument resolves like any other type spelling:
        // `fromJson<shapes.Point>(s)`.
        for t in e.types_mut() {
            self.rewrite_type(t);
        }
        match e {
            // `ns.fn(args)` arrives as method
            // sugar with the namespace as the first argument, which goes.
            Expr::Call {
                form,
                given: _,
                mark: _,
                name,
                args,
                type_args: _,
                line,
                id: _,
            } => {
                let l = *line;
                // `ns.member(rest)`: the first argument is the bare namespace. The
                // parser wrote `ns.remove(k)` as `@remove`; the member is `remove`.
                // `recv::P.name(..)` names a protocol member, never a module's.
                if matches!(form, CallForm::Protocol(_)) {
                    return true;
                }
                // `print(ns)` passes the namespace as a value, which it is not.
                if let Some(Expr::Var { name: head, .. }) = args.first() {
                    if *form == CallForm::Method && self.is_ns(head, locals) {
                        let head = head.clone();
                        let member = crate::prelude::method_surface(name);
                        if self.is_theorem(&head, member) {
                            for a in &mut args[1..] {
                                body_expr_mut(a, locals, self);
                            }
                            return false;
                        }
                        if let Some(sym) = self.resolve_member(&head, member, l, col) {
                            *name = sym;
                        }
                        args.remove(0);
                        *form = CallForm::Plain;
                        return true;
                    }
                    let home = self.types.get(head).filter(|_| !locals.contains(head));
                    if let (CallForm::Method, Some(home)) = (&form, home) {
                        let member = crate::prelude::method_surface(name);
                        let written = self.spellings.written(head);
                        let owned = crate::ast::owned_name(written, member);
                        let mut writers = self.module_owned.get(home).into_iter().flatten();
                        let linked = writers.find_map(|(key, s)| {
                            let linked = resolved_name(self.foreign_renames, key, &owned);
                            (s.contains(&owned) || s.contains(&linked)).then_some(linked)
                        });
                        if let Some(linked) = linked {
                            *name = linked;
                            self.type_calls.insert(name.clone());
                            args.remove(0);
                            *form = CallForm::Plain;
                            return true;
                        }
                        let alias = self.aliases.get(home);
                        if self.statics.contains(member)
                            || alias.is_some_and(|a| a.contains(written))
                        {
                            *form = CallForm::Static(head.clone());
                            if member != name {
                                *name = member.to_string();
                            }
                            args.remove(0);
                            return true;
                        }
                        let bare = self.bare_records.get(home);
                        if bare.is_some_and(|b| b.contains(written)) {
                            return true;
                        }
                        let rule = rule!(
                            TypeLacksFunction,
                            ty = written,
                            name = member,
                            module = spoken(&self.module_key, home, self.opts)
                        );
                        self.err(l, col, rule);
                    }
                }
            }
            Expr::TryConstruct { name, line, .. } | Expr::StructLit { name, line, .. } => {
                // `ns.Type?(..)` and `ns.Type { .. }`: the parser folds the
                // qualifier into the name.
                if let Some((ns, member)) = name.clone().split_once('.') {
                    if self.is_ns(ns, locals) {
                        if let Some(sym) = self.resolve_member(ns, member, *line, col) {
                            *name = sym;
                        }
                    } else {
                        let (ns, line) = (ns.to_string(), *line);
                        self.err(line, col, rule!(NotNamespace, ns));
                    }
                }
            }
            Expr::Field {
                expr,
                field,
                line,
                id: _,
            } => {
                let l = *line;
                // `ns.member`: a type name, a function value or a nullary access.
                if let Expr::Var { name: head, .. } = expr.as_ref() {
                    if self.is_ns(head, locals) {
                        let head = head.clone();
                        if self.is_theorem(&head, field) {
                            return false;
                        }
                        if let Some(sym) = self.resolve_member(&head, field, l, col) {
                            *e = Expr::var(sym, l);
                        }
                        return false;
                    }
                }
                // `ns.a.b`: a namespace holds declarations, and nothing inside one.
                if let Expr::Field {
                    expr: inner,
                    field: outer,
                    ..
                } = expr.as_ref()
                {
                    if let Expr::Var { name: head, .. } = inner.as_ref() {
                        if self.is_ns(head, locals) {
                            let path = format!("{head}.{outer}.{field}");
                            self.err(l, col, rule!(NamespaceDepth, path));
                            return false;
                        }
                    }
                }
            }
            Expr::Var { name, line, id: _ } => {
                if self.is_ns(name, locals) {
                    let (name, line) = (name.clone(), *line);
                    self.err(line, col, rule!(NamespaceNotValue, name));
                }
            }
            _ => {}
        }
        true
    }

    fn arm(&mut self, a: &mut MatchArm, line: usize, _locals: &HashSet<String>) {
        // `ns.Ring` names a union's member, by its linked spelling.
        if let Some(v) = a.pattern.case_mut() {
            if let Some((ns, member)) = v.clone().split_once('.') {
                if member.contains('.') && self.ns.contains_key(ns) {
                    self.err(line, 0, rule!(NamespaceDepth, path = v.as_str()));
                } else if self.ns.contains_key(ns) {
                    let linked = self.resolve_member(ns, member, line, 0);
                    *v = linked.unwrap_or_else(|| member.to_string());
                }
            }
        }
    }
}

fn link(
    mut modules: Vec<Module>,
    root_key: &str,
    lazy: &HashSet<String>,
    opts: &LoadOptions,
) -> Result<Program, Vec<Diagnostic>> {
    let mut errors: Vec<Diagnostic> = Vec::new();
    // A builtin's declaration states what its row's calls assume, read from the
    // compiler's table ([`crate::prelude::resizes`]); no program calls it by name.
    for m in &mut modules {
        (m.program.functions).retain(|f| !crate::prelude::declares_method(f));
    }
    // An import whose target no edge loaded ([`unlinked_import`]) holds nothing
    // the link reads. The module graph keeps it, because a host zips the graph's
    // targets with the imports of its own parse.
    let unlinked: HashSet<String> = {
        let loaded: HashSet<&str> = modules.iter().map(|m| m.key.as_str()).collect();
        (modules.iter().flat_map(|m| &m.import_targets))
            .filter(|t| !loaded.contains(t.as_str()))
            .cloned()
            .collect()
    };
    for m in modules.iter_mut().filter(|_| !unlinked.is_empty()) {
        let mut kept = m.import_targets.iter().map(|t| !unlinked.contains(t));
        m.program.imports.retain(|_| kept.next().unwrap_or(true));
        m.import_targets.retain(|t| !unlinked.contains(t));
    }
    // The keys of `std/sorting` and `std/option`, whose declarations the
    // compiler reads. The root's key may spell a file another way
    // (`std/sorting.vyrn` run as the root of its own tests); only a root of that
    // file name pays the path lookup.
    let std_key = |spec: &str| {
        resolve_spec(spec, root_key, opts).ok().map(|k| {
            let file = |p: &str| {
                std::path::Path::new(p)
                    .file_name()
                    .map(|f| f.to_os_string())
            };
            let named = file(root_key) == file(&k);
            match named && same_file(root_key, &k, opts, &mut HashMap::new()) {
                true => root_key.to_string(),
                false => k,
            }
        })
    };
    let known_keys = [std_key(crate::order::SPEC)];
    // std/logic's key, where a module of its file name is linked: the root's
    // where the root is that file.
    let logic_file = LOGIC_SPEC.rsplit('/').next().unwrap_or(LOGIC_SPEC);
    let logic_stem = |k: &str| {
        k.strip_suffix(".vyrn")
            .is_some_and(|k| k.ends_with(logic_file))
    };
    // Only an annotation asks who reflects.
    let annotated = modules.iter().any(|m| annotated(&m.program));
    let reflectors = (modules.iter())
        .filter(|m| annotated && m.reflects())
        .map(|m| Name::from(m.key.as_str()))
        .collect();
    let instance_state = (INSTANCE_STATE.iter().filter_map(|s| std_key(s)))
        .filter(|k| k != root_key && modules.iter().any(|m| m.key == *k))
        .map(|k| Name::from(k.as_str()))
        .collect();
    let logic_key = (modules.iter().any(|m| logic_stem(&m.key)))
        .then(|| std_key(LOGIC_SPEC))
        .flatten();
    // Fold import aliases into the flat namespace first.
    let alias_span = crate::prof::phase("link: resolve_aliases");
    let homes = linked_homes(&modules, root_key, opts);
    let theorem_imports = theorem_imports(&mut modules, &mut errors, root_key, opts);
    let mut spellings = resolve_aliases(
        &mut modules,
        &mut errors,
        root_key,
        opts,
        &homes,
        &theorem_imports,
    );
    drop(alias_span);
    let index_span = crate::prof::phase("link: index");

    // top-level name -> (module key, exported)
    let mut owner: HashMap<&str, (&str, bool)> = HashMap::new();
    // protocol method name -> every protocol declaring it, as (protocol,
    // module). Lists, because two modules may each declare a `render` method,
    // and a single owner made the answer depend on import order.
    let mut method_protocol: HashMap<String, Vec<(String, String)>> = HashMap::new();

    // Flat-namespace collisions, as `(name, first owner, second owner)`.
    // `clash_diagnostics` turns them into one diagnostic per module pair, at an
    // import site in a real file.
    let mut clashes: Vec<(String, String, String)> = Vec::new();
    // `(module, name)` -> the `export to` paths of every qualified export.
    let mut qualified: HashMap<(&str, &str), &[String]> = HashMap::new();
    // The paths of each module's `module to`, which its exports without their own share.
    let mut narrowed: Vec<(&str, &std::sync::Arc<[String]>)> = Vec::new();

    // Names whose every declaration is a non-exported `extern fn` of one
    // signature, in two or more modules: one host-ABI contract restated per
    // module (std/web/rpc plants `extern fn vyrnRpcCall` in every client stub).
    // Renaming would sever the ABI, so they neither clash nor take part in the
    // foreign-reference check, and the merge keeps one copy. Two signatures
    // are two contracts, which clash.
    let mut extern_totals: HashMap<String, (usize, usize)> = HashMap::new();
    let mut extern_sigs: HashMap<String, (Vec<&Type>, &Type)> = HashMap::new();
    let mut two_sigs: HashSet<String> = HashSet::new();
    let extern_names: HashSet<&str> = (modules.iter())
        .flat_map(|m| &m.program.functions)
        .filter(|f| f.is_host_import() && !f.exported)
        .map(|f| f.name.as_str())
        .collect();
    for m in &modules {
        for f in &m.program.functions {
            if !f.exported && extern_names.contains(f.name.as_str()) {
                let e = extern_totals.entry(f.name.to_string()).or_default();
                e.0 += 1;
                if f.is_host_import() {
                    e.1 += 1;
                    let sig = (f.params.iter().map(|p| &p.ty).collect(), &f.ret);
                    if *extern_sigs
                        .entry(f.name.to_string())
                        .or_insert_with(|| sig.clone())
                        != sig
                    {
                        two_sigs.insert(f.name.to_string());
                    }
                }
            }
        }
    }
    let shared_externs: HashSet<String> = extern_totals
        .into_iter()
        .filter(|(name, (total, ext))| *ext == *total && *total >= 2 && !two_sigs.contains(name))
        .map(|(name, _)| name)
        .collect();

    // Only std declares an `intrinsic fn` or `intrinsic type`, or implements
    // `Num` (whose operators only the numeric types have), and each word
    // of an `effects` clause names an effect. A linked home declares its own
    // type, so only a module the home rows do not name pays for the std test.
    // An impl lives in the package that declares its protocol or its type
    // ([`package_of`]); a prelude protocol and a built-in type are std's.
    let prelude = |name: &str| {
        (crate::prelude::PROTOCOLS.iter()).any(|p| p.name == name)
            && !(modules.iter()).any(|m| m.program.protocols.iter().any(|p| p.name == name))
    };
    let std_tree = StdTree::new(opts);
    // Each module's package, found once and only for a module an impl asks
    // about, because `package_of` may read the disk.
    let packages: Vec<std::cell::OnceCell<Package>> =
        modules.iter().map(|_| Default::default()).collect();
    let package =
        |i: usize| packages[i].get_or_init(|| package_of(&modules[i].key, &std_tree, opts));
    // Whether some module declares the protocol or the type, and whether one
    // in the package `here` does; a prelude protocol and a built-in type are std's.
    let protocol_in = |name: &str, here: &Package| {
        let declares =
            |(_, m): &(usize, &Module)| m.program.protocols.iter().any(|p| p.name == name);
        let mut by = modules
            .iter()
            .enumerate()
            .filter(declares)
            .map(|(i, _)| package(i));
        let known = by.clone().next().is_some();
        (
            known,
            prelude(name) && *here == Package::Std || by.any(|p| p == here),
        )
    };
    let type_in = |ty: &Type, here: &Package| {
        let Some(key) = crate::types::home_key(ty) else {
            return (false, false);
        };
        let std = crate::types::built_in_key(ty).is_some() || homes.contains_key(&*key);
        let declares = |(_, m): &(usize, &Module)| {
            (m.program.type_decls.iter()).any(|d| d.line != 0 && d.name == key)
        };
        let mut by = modules
            .iter()
            .enumerate()
            .filter(declares)
            .map(|(i, _)| package(i));
        let known = std || by.clone().next().is_some();
        (known, std && *here == Package::Std || by.any(|p| p == here))
    };
    let mut intrinsic_names: HashSet<&str> = HashSet::new();
    // Each `impl FromNat` outside std: refused below unless its type exists
    // only in proofs, which the merged program says.
    let mut from_nats: Vec<(Option<Name>, Diagnostic)> = Vec::new();
    for (mi, m) in modules.iter().enumerate() {
        let mut in_std_tree = None;
        let mut outside_std = || {
            !*in_std_tree
                .get_or_insert_with(|| std_tree.holds(&m.key) || std_module(&m.key, opts).is_some())
        };
        for p in (m.program.protocols.iter()).filter(|p| !p.operators.is_empty()) {
            let rule = rule!(OperatorStated, protocol = p.name);
            let mut d = load_error(&m.key, root_key, p.line, rule);
            d.speak(&spellings);
            errors.push(d);
        }
        for imp in m.program.impls.iter().filter(|i| !i.is_own()) {
            let (protocol, ty) = (&imp.protocol, &imp.ty);
            // A module that declares the protocol or the type is in its package.
            let own_type = |k: std::borrow::Cow<str>| {
                (m.program.type_decls.iter()).any(|d| d.line != 0 && d.name == k)
            };
            let local = || {
                m.program.protocols.iter().any(|p| p.name == *protocol)
                    || crate::types::home_key(ty).is_some_and(own_type)
            };
            let away = !local() && *package(mi) != Package::Std && {
                let here = package(mi);
                let (p_known, p_here) = protocol_in(protocol, here);
                let (t_known, t_here) = type_in(ty, here);
                // An operand's type that picks the impl counts as its target
                // does: `impl Mul for Float64` by a `Vec3` lives with `Vec3`.
                let operand_here = || {
                    let picks = |f: &Function| {
                        let mut on = f.operands().iter();
                        imp.selector(&f.name).is_some() && on.any(|p| type_in(&p.ty, here).1)
                    };
                    !imp.methods.is_empty() && imp.methods.iter().all(picks)
                };
                let known = (p_known || prelude(protocol)) && t_known;
                known && !p_here && !t_here && !operand_here()
            };
            let from_nat = protocol == crate::prelude::Role::FromNat.name() && prelude(protocol);
            let rule = match away {
                true => rule!(ImplAwayFromPackages, protocol, ty),
                false if from_nat && outside_std() => rule!(ImplOfFromNat, ty),
                false => continue,
            };
            let mut d = load_error(&m.key, root_key, imp.line, rule);
            d.speak(&spellings);
            let d = Diagnostic { col: imp.col, ..d };
            match !away && from_nat {
                true => {
                    let module = (m.key != root_key).then(|| Name::from(m.key.as_str()));
                    from_nats.push((module, d));
                }
                false => errors.push(d),
            }
        }
        for t in &m.program.intrinsic_types {
            if homes.get(t.name.as_str()) != Some(&m.key) && outside_std() {
                let rule = rule!(IntrinsicTypeOutsideStd, name = t.name);
                errors.push(load_error(&m.key, root_key, t.line, rule));
            }
        }
        for t in (m.program.theorems.iter().chain(&m.program.lemmas)).filter(|t| t.is_intrinsic) {
            if outside_std() {
                let rule = rule!(IntrinsicTheoremOutsideStd, name = t.name);
                errors.push(load_error(&m.key, root_key, t.line, rule));
            }
        }
        let members = (m.program.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
        for f in members.filter(|f| f.is_intrinsic) {
            if outside_std() {
                let rule = rule!(IntrinsicOutsideStd, name = f.name);
                errors.push(load_error(&m.key, root_key, f.line, rule));
            }
        }
        let methods = (m.program.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places));
        for f in m.program.functions.iter().chain(methods) {
            if let (true, Some(p)) = (f.is_intrinsic, f.params.iter().find(|p| p.clause.is_some()))
            {
                let name = crate::rules::DeclName(&f.name);
                let why = "the compiler writes its body at the call and checks no clause";
                let rule = rule!(ClauseEntry, name, why);
                errors.push(load_error(&m.key, root_key, p.line, rule));
            }
            let clauses = f.params.iter().filter_map(|p| p.effects.as_ref());
            for words in clauses.chain([&f.effects]) {
                if let Some(word) = crate::effects::unknown_word(words) {
                    let rule = rule!(UnknownEffect, name = f.name, word);
                    errors.push(load_error(&m.key, root_key, f.line, rule));
                }
            }
        }
        for sig in m.program.protocols.iter().flat_map(|p| &p.methods) {
            for words in sig.param_effects.iter().flatten().chain([&sig.effects]) {
                if let Some(word) = crate::effects::unknown_word(words) {
                    let rule = rule!(UnknownEffect, name = sig.name, word);
                    errors.push(load_error(&m.key, root_key, sig.line, rule));
                }
            }
        }
        for f in &m.program.functions {
            let Some(c) = &f.foreign else { continue };
            // std's own are in its manifest, which the build reads.
            let named = !outside_std() || opts.libraries.contains(&c.library);
            if crate::guard!(ForeignLibrary, !named) {
                let rule = rule!(ForeignLibrary, library = c.library);
                errors.push(load_error(&m.key, root_key, f.line, rule));
            }
        }
        for f in (m.program.functions.iter()).filter(|f| f.is_intrinsic) {
            if outside_std() {
                let rule = rule!(IntrinsicOutsideStd, name = f.name);
                errors.push(load_error(&m.key, root_key, f.line, rule));
            }
            intrinsic_names.insert(&f.name);
        }
    }
    fn register<'a>(
        owner: &mut HashMap<&'a str, (&'a str, bool)>,
        intrinsic_names: &HashSet<&str>,
        (name, module, exported): (&'a str, &'a str, bool),
        clashes: &mut Vec<(String, String, String)>,
    ) {
        // Two declarations of one intrinsic name one machine operation:
        // a std file checked as its own root is also its imported module.
        if let Some((prev, _)) = owner.get(name) {
            if *prev != module && !intrinsic_names.contains(name) {
                clashes.push((name.to_string(), prev.to_string(), module.to_string()));
            }
            return;
        }
        owner.insert(name, (module, exported));
    }

    // Every declaration form joins one top-level namespace: a contract name is
    // what `contractOf(Name)` resolves, and a module-state binding
    // shares no name with another declaration. A flattened impl method
    // (`types::impl_method_name`) stays out: no user identifier spells it, and
    // the checker refuses two impls of one protocol for one type.
    let impl_methods: HashSet<String> = (modules.iter())
        .flat_map(|m| &m.program.impls)
        .flat_map(|im| im.methods.iter().filter_map(|me| im.member(&me.name)))
        .collect();
    let unresolved = |to: &[String], line: usize, m: &Module, errors: &mut Vec<Diagnostic>| {
        for spec in to {
            if let Err(e) = resolve_spec(spec, &m.key, opts) {
                let d = Diagnostic::error(line, 0, "load", e);
                errors.push(in_module(d, &m.key, root_key));
            }
        }
    };
    for m in &modules {
        let shared = &m.program.module_to;
        if !shared.is_empty() {
            narrowed.push((&m.key, shared));
            unresolved(shared, m.program.module_to_line, m, &mut errors);
        }
        for d in decls(&m.program) {
            if d.injected
                || impl_methods.contains(d.name)
                || (d.kind == DeclKind::Fn && shared_externs.contains(d.name))
                // A built-in type's name stands for the type in each module, so a function of
                // that name, which the checker refuses, answers no use of it.
                || (d.kind == DeclKind::Fn && crate::spelled::is_built_in(d.name))
            {
                continue;
            }
            register(
                &mut owner,
                &intrinsic_names,
                (d.name, home(m), d.exported),
                &mut clashes,
            );
            if d.export_to.is_empty() || std::ptr::eq(d.export_to, &**shared) {
                continue;
            }
            qualified.insert((&m.key, d.name), d.export_to);
            unresolved(d.export_to, d.line, m, &mut errors);
        }
        for p in &m.program.protocols {
            for sig in &p.methods {
                method_protocol
                    .entry(sig.name.clone())
                    .or_default()
                    .push((p.name.clone(), home(m).to_string()));
            }
        }
    }
    errors.extend(clash_diagnostics(&clashes, &modules, root_key));
    // `owner` keeps only the first module of each collision. The checks below
    // must not report that half as its own error: `map` is defined in
    // `std/stream` even when it lost the flat namespace to `std/arrays`.
    let clashed: HashSet<&str> = clashes.iter().map(|(n, _, _)| n.as_str()).collect();
    errors.extend(foreign_kernel_impls(
        &modules, &owner, &clashed, &spellings, opts,
    ));
    drop(index_span);
    let visible_span = crate::prof::phase("link: visibility");

    // Per-module import and visibility checks.
    let keyed = (modules.iter()).any(|m| m.program.keyed && m.cut.is_none());
    // The `export to` paths of `def_module`'s `name` when they leave out
    // `importer`. Every refusal of a qualified export asks this one function.
    let real_paths = std::cell::RefCell::new(HashMap::new());
    let admitted = |to: &[String], def_module: &str, m: &Module, (line, col)| {
        // `foreign::expand` writes the import of `std/runtime/c`, at no line.
        let author = author_of(m, line, col);
        line == 0 || admits(to, def_module, author, opts, &mut real_paths.borrow_mut())
    };
    let shut_out = |name: &str, def_module: &str, m: &Module, at| {
        let to: &[String] = qualified.get(&(def_module, name))?;
        (!admitted(to, def_module, m, at)).then_some(to)
    };
    // As `shut_out`, where no import of `def_module` was judged.
    let unimported = |name: &str, def_module: &str, m: &Module, at| {
        let own = qualified.get(&(def_module, name)).copied();
        let shared = || Some(&**narrowed.iter().find(|(key, _)| *key == def_module)?.1);
        let to = own.or_else(shared)?;
        (!admitted(to, def_module, m, at)).then_some(to)
    };
    // A refusal of an import a generator wrote shows at the line its author
    // wrote the `import` keyword on, as an error in copied input shows in the
    // input; the note names the generated module and its generator call.
    let refused_import = |m: &Module, imp: &ImportDecl, line: usize, rule: Rule| {
        let d = load_error(&m.key, root_key, line, rule);
        let Some((Author::File { key, .. }, at)) = author_at(m, imp.line, imp.col) else {
            return d;
        };
        let note = format!(
            "in generated code {}:{line} (see `vyrn emit-gen`)",
            shown_key(&m.key, None)
        );
        let mut d = in_module(Diagnostic { line: at, ..d }, key, root_key).with_note(note);
        d.from_generated = true;
        d
    };
    let requires: BTreeMap<&str, &Vec<String>> = (modules.iter())
        .flat_map(|m| &m.program.protocols)
        .filter(|p| !p.requires.is_empty())
        .map(|p| (p.name.as_str(), &p.requires))
        .collect();
    let declares_intrinsic = |m: &Module, name: &str| {
        (m.program.functions.iter()).any(|f| f.is_intrinsic && f.name == name)
    };
    let is_function = |key: &str, name: &str| {
        let of = modules.iter().filter(|m| m.key == key);
        of.flat_map(|m| &m.program.functions)
            .any(|f| f.name == name)
    };
    // The names `x.f()` spells that a type's own function answers. Two modules' functions of
    // one name are linked as `F.g__from0` and `F.g__from1`, and a call spells `g`.
    let owned_short: HashSet<&str> = (modules.iter())
        .flat_map(|m| &m.program.functions)
        .filter_map(|f| Some(crate::ast::owner_of(spellings.written(&f.name))?.1))
        .collect();
    for m in &modules {
        // Foreign names imported here, and what its `T.f(..)` calls name.
        let mut visible: HashSet<String> = m.type_calls.clone();
        for (imp, target) in m.program.imports.iter().zip(&m.import_targets) {
            let at = (imp.line, imp.col);
            let to = narrowed.iter().find(|(key, _)| *key == target);
            // An export's own list wins over its module's.
            let own = |name: &str| qualified.contains_key(&(target.as_str(), name));
            let reaches = || match imp.namespace {
                Some(_) => (qualified.iter())
                    .any(|((key, _), to)| *key == target && admitted(to, target, m, at)),
                None => imp.names.iter().all(|n| own(&n.original)),
            };
            if let Some((_, to)) = to.filter(|(_, to)| !admitted(to, target, m, at) && !reaches()) {
                let importers = importers(to, target, &m.key, opts);
                let rule = rule!(
                    ModuleOnlyTo,
                    target = spoken(&m.key, target, opts),
                    importers
                );
                errors.push(refused_import(m, imp, imp.line, rule));
                // One refusal is enough, so what the import names is not judged again.
                visible.extend(imp.names.iter().map(|n| n.original.clone()));
                if imp.namespace.is_some() {
                    let all = owner.iter().filter(|(_, (key, _))| key == target);
                    visible.extend(all.map(|(n, _)| n.to_string()));
                }
                continue;
            }
            // A namespace import reaches every exported decl of the
            // target that admits this module, and its `ns.member` uses already
            // name those symbols, so they are visible.
            if imp.namespace.is_some() {
                for (name, (def_module, exported)) in &owner {
                    let at = (imp.line, imp.col);
                    // A hash set reserves before it finds a duplicate, so an
                    // insert of one would tie allocations to the walk's order.
                    if def_module == target
                        && *exported
                        && !visible.contains(*name)
                        && unimported(name, target, m, at).is_none()
                    {
                        visible.insert(name.to_string());
                    }
                }
            }
            // A generator runs at load, so the name it is called by is
            // checked here, with its owner's `export to` paths.
            if let ImportSource::Generator { name, line, .. } = &imp.source {
                if let Some((def_module, _)) = owner.get(name.as_str()) {
                    if let Some(to) = unimported(name, def_module, m, (imp.line, imp.col)) {
                        let rule = exported_only_to(name, to, def_module, &m.key, opts);
                        errors.push(refused_import(m, imp, *line, rule));
                    }
                }
            }
            for imp_name in &imp.names {
                // `resolve_aliases` made every import a bare import of a real
                // decl name.
                let name = &imp_name.original;
                // At the name as written: a prefixed module's import names
                // carry its prefix (`task$First`).
                let at_name = |rule: Rule| {
                    let d = Diagnostic::refusal(imp.line, imp_name.col, "load", rule);
                    in_module(d, &m.key, root_key)
                };
                let written = unprefixed(name);
                match owner.get(name.as_str()) {
                    Some((def_module, exported)) if def_module == target => {
                        if !exported {
                            let from = modules.iter().find(|m| m.key == *target);
                            let mut lets = from.iter().flat_map(|m| &m.program.globals);
                            let setting = lets.any(|g| g.setting && g.name == *name);
                            let target = spoken(&m.key, target, opts);
                            errors.push(at_name(match setting {
                                true => rule!(SettingImported, name = written, target),
                                false => rule!(NotExported, name = written, target),
                            }));
                        } else if let Some(to) = shut_out(name, target, m, (imp.line, imp.col)) {
                            let rule = exported_only_to(name, to, target, &m.key, opts);
                            errors.push(refused_import(m, imp, imp.line, rule));
                        } else if imp.types && is_function(target, name) {
                            errors.push(at_name(rule!(ImportTypeFunction, name = written)));
                        }
                        // Importing a protocol brings its methods; the check below resolves them through this name.
                        visible.insert(name.clone());
                    }
                    // An intrinsic keeps its name in each module that declares it, and
                    // a std file checked as its own root is also its imported module.
                    Some((def_module, _))
                        if !clashed.contains(name.as_str())
                            && !(modules.iter())
                                .any(|t| t.key == *target && declares_intrinsic(t, name)) =>
                    {
                        errors.push(at_name(rule!(
                            NotDefinedIn,
                            name = written,
                            target = spoken(&m.key, target, opts),
                            def_module = spoken(&m.key, def_module, opts)
                        )));
                    }
                    // A clashed name: `clash_diagnostics` reported the pair. It
                    // stays visible, so the check below does not blame the module
                    // that merely won the name.
                    Some(_) => {
                        visible.insert(name.clone());
                    }
                    None => {
                        let target = spoken(&m.key, target, opts);
                        errors.push(at_name(rule!(TargetLacks, target, name = written)));
                    }
                }
            }
        }

        // Visibility: every foreign name this module references must be imported.
        // A name defined nowhere is the checker's to report. Protocol methods map
        // to their protocol.
        let own: HashSet<&str> = owner
            .iter()
            .filter(|(_, (module, _))| *module == home(m))
            .map(|(n, _)| *n)
            .collect();
        // A name the call site wrote into a generated module is the importer's
        // (an RPC dispatcher calling the user's `onGetUser`): it resolves there
        // without an import, because the importer cannot import the generated
        // module's names in reverse.
        let gen_importer: Option<String> = generated_importer(&m.key).map(normalize);
        let the_importers = |name: &str, line: usize, def_module: &str| {
            gen_importer.as_deref() == Some(def_module) && call_site_wrote(m, name, line)
        };
        // Every module this file imports anything from is present for the
        // candidate maps: the checker resolves same-named candidates by
        // receiver type. Sorted and deduplicated, not a hash set: a set's
        // allocations would follow the order duplicates arrive in.
        let mut imported_modules: Vec<&str> = (visible.iter())
            .filter_map(|d| owner.get(d.as_str()).map(|(md, _)| *md))
            .collect();
        imported_modules.sort_unstable();
        imported_modules.dedup();
        // This module's own `extern fn`s. A shared one never entered
        // the flat namespace, so without this set a stub calling its own
        // `vyrnRpcCall` would read as unimported.
        let my_externs: HashSet<&str> = m
            .program
            .functions
            .iter()
            .filter(|f| f.is_host_import() && !f.exported)
            .map(|f| f.name.as_str())
            .collect();
        // A protocol this module sees brings the members of each one it requires.
        let mut granted: HashSet<&str> = HashSet::new();
        let mut sees: Vec<&str> = (requires.keys())
            .filter(|p| own.contains(**p) || visible.contains(**p))
            .copied()
            .collect();
        while let Some(p) = sees.pop() {
            for r in requires.get(p).into_iter().copied().flatten() {
                if granted.insert(r) {
                    sees.push(r);
                }
            }
        }
        let check_name = |name: &str, line: usize, what: &str, errors: &mut Vec<Diagnostic>| {
            // The type, which the module sees, names the member, and a type parameter's
            // bound does: neither needs the protocol.
            if what == STATIC {
                return;
            }
            let dot = what == "method";
            let what = if dot { "function" } else { what };
            // Resolve methods to their owning declarations. Same-named methods
            // in different modules are ordinary,
            // so every candidate is tried before the use is called foreign.
            let mut candidates: Vec<&(String, String)> = Vec::new();
            // A private `extern fn` of this module resolves to its own copy.
            if my_externs.contains(name) {
                return;
            }
            if let Some(ps) = method_protocol.get(name) {
                candidates.extend(ps);
            }
            let in_scope = |decl: &str| {
                own.contains(decl)
                    || visible.contains(decl)
                    || intrinsic_names.contains(decl) && declares_intrinsic(m, decl)
            };
            // A declaration this module owns or imports resolves the use,
            // whatever a method elsewhere is called.
            if in_scope(name) {
                return;
            }
            // A std module's bound names the language's protocol, which a
            // program's protocol of that name replaces everywhere
            // (`prelude::protocols`), so the program's needs no import there.
            if what == "protocol"
                && std_tree.holds(&m.key)
                && crate::prelude::protocol_named(&[], name).is_some()
            {
                return;
            }
            // No declaration is linked under a builtin's name, so the use means the
            // builtin.
            if crate::prelude::builtin(name).is_some() {
                return;
            }
            // Every module names an ambient type or sum without an import.
            if crate::sums::homing(name).is_some()
                || what == "type" && crate::prelude::ambient_type(name).is_some()
            {
                return;
            }
            // A desugar that writes its call in a reserved spelling needs no
            // import: `load` reads with `FS_READ_FILE`. A source cannot spell one.
            if name.contains('$') && RT_MODULES.iter().any(|rt| rt.desugared.contains(&name)) {
                return;
            }
            // A dot call reaches no plain function, and the checker picks a
            // type's own function by the receiver's type. A prelude
            // protocol's member is in scope everywhere, so `G.wrap` in std
            // needs no import where a program declares another `wrap`.
            let prelude_member = || {
                (crate::prelude::PROTOCOLS.iter()).any(|p| p.members.iter().any(|m| m.name == name))
            };
            if dot && (candidates.is_empty() || owned_short.contains(name) || prelude_member()) {
                return;
            }
            if candidates.is_empty() {
                // A plain reference to a top-level decl.
                if let Some((def_module, _)) = owner.get(name) {
                    if *def_module != home(m) {
                        if the_importers(name, line, def_module) {
                            return;
                        }
                        // The use's column is unknown; the start of its line
                        // only picks the sentence, since the use is refused
                        // either way.
                        let to = unimported(name, def_module, m, (line, 1));
                        let name = spellings.written(name);
                        let rule = match to {
                            Some(to) => exported_only_to(name, to, def_module, &m.key, opts),
                            None => {
                                let def_module = spoken(&m.key, def_module, opts);
                                rule!(NotImported, what, name, def_module)
                            }
                        };
                        errors.push(load_error(&m.key, root_key, line, rule));
                    }
                }
                return;
            }
            // Any candidate this module can see resolves the use: the checker
            // picks between same-named declarations by type. A protocol's
            // member answers a dot call only where the protocol is declared
            // or imported.
            if candidates.iter().any(|(decl, def_module)| {
                in_scope(decl)
                    || dot && granted.contains(decl.as_str())
                    || def_module == home(m)
                    || the_importers(name, line, def_module)
                    || !dot && imported_modules.binary_search(&def_module.as_str()).is_ok()
            }) {
                return;
            }
            // No candidate is imported. One is named with its import and the rest
            // after it, since choosing would be a guess. A protocol that requires
            // the member's own brings it too, with the rest the type has.
            let mut from: Vec<(&str, String)> = (candidates.iter())
                .map(|(decl, md)| {
                    let wider = (requires.iter())
                        .find(|(p, rs)| {
                            rs.contains(decl) && owner.get(**p) == Some(&(md.as_str(), true))
                        })
                        .map_or(decl.as_str(), |(p, _)| p);
                    (
                        unprefixed(spellings.written(wider)),
                        spoken(&m.key, md, opts),
                    )
                })
                .collect();
            from.sort_unstable();
            from.dedup();
            let others: String = (from.iter().skip(1))
                .map(|(p, md)| format!(", or `{p}` from `{md}`"))
                .collect();
            let (protocol, module) = from.swap_remove(0);
            errors.push(load_error(
                &m.key,
                root_key,
                line,
                rule!(MemberNotImported, name, protocol, module, others),
            ));
        };

        for f in &m.program.functions {
            // Scope-aware: a local (param, `let`, loop or lambda variable, match
            // bind) shadows a like-named foreign export.
            for c in fn_body_ref_names(f) {
                check_name(&c.0, c.1, c.2, &mut errors);
            }
            // A clause calls its predicate by import too: `sorted<O>(value)`.
            let clauses = (f.params.iter()).filter_map(|p| p.clause.as_ref());
            for c in clauses.chain(&f.ret_clause) {
                let mut called = Called(|n| check_name(n, f.line, "function", &mut errors));
                body_expr(c, &mut HashSet::new(), &mut called);
            }
            for p in &f.params {
                type_heads(&p.ty, &mut |n| check_name(n, f.line, "type", &mut errors));
            }
            type_heads(&f.ret, &mut |n| check_name(n, f.line, "type", &mut errors));
            for a in &f.annotations {
                check_name(a.name(), a.line, "annotation", &mut errors);
            }
            for bounds in f.type_bounds.values() {
                for b in bounds {
                    check_name(&b.protocol, f.line, "protocol", &mut errors);
                    for t in b.fixes.iter().filter_map(|(_, t)| t.ty()) {
                        type_heads(t, &mut |n| check_name(n, f.line, "type", &mut errors));
                    }
                }
            }
        }
        for t in &m.program.type_decls {
            if is_injected(t) {
                continue;
            }
            for n in t.types() {
                type_heads(n, &mut |n| check_name(n, t.line, "type", &mut errors));
            }
            for b in t.type_bounds.values().flatten() {
                check_name(&b.protocol, t.line, "protocol", &mut errors);
            }
            for a in &t.annotations {
                check_name(a.name(), a.line, "annotation", &mut errors);
            }
        }
        for imp in &m.program.impls {
            if !imp.is_own() {
                check_name(&imp.protocol, imp.line, "protocol", &mut errors);
            }
            type_heads(&imp.ty, &mut |n| {
                check_name(n, imp.line, "type", &mut errors)
            });
            // A projection's body is checked like a function's.
            for pl in &imp.places {
                for c in fn_body_ref_names(pl) {
                    check_name(&c.0, c.1, c.2, &mut errors);
                }
                for p in &pl.params {
                    type_heads(&p.ty, &mut |n| check_name(n, pl.line, "type", &mut errors));
                }
                type_heads(&pl.ret, &mut |n| {
                    check_name(n, pl.line, "type", &mut errors)
                });
            }
        }
    }

    drop(visible_span);
    if !errors.is_empty() {
        return Err(errors);
    }

    let _merge = crate::prof::phase("link: merge");
    // An imported name is a root: the editor's hover and completion read the
    // declarations the root imports from the linked program.
    let mut named: Vec<String> = opts.host_calls.iter().map(|n| n.to_string()).collect();
    for m in modules.iter().filter(|m| !lazy.contains(&m.key)) {
        let imports = m.program.imports.iter().flat_map(|imp| &imp.names);
        named.extend(imports.map(|n| n.original.clone()));
    }
    let generators = generators(&modules);
    // An island type keeps its tag under the name the link gave it.
    let linked = |key: &str, ty: &str| {
        let renamed = spellings
            .decls
            .iter()
            .find(|(_, (w, k))| w == ty && k == key);
        renamed.map_or(ty.to_string(), |(l, _)| l.clone())
    };
    let mut islands: Vec<Island> = (modules.iter())
        .flat_map(|m| {
            m.generated
                .iter()
                .flat_map(|g| &g.islands)
                .map(|i| (&m.key, i))
        })
        .map(|(key, i)| Island {
            ty: linked(key, &i.ty),
            ..i.clone()
        })
        .collect();
    // Merge. The root goes last so its injected builtins and log config win;
    // imported modules' injected decls are dropped.
    let mut merged: Option<Program> = None;
    let mut extra_types = Vec::new();
    let mut extra_fns = Vec::new();
    let mut extra_protocols = Vec::new();
    let mut extra_contracts = Vec::new();
    let mut extra_impls = Vec::new();
    let mut extra_lemmas = Vec::new();
    // Every module's state joins the linked program and initializes before
    // `main` in linker order: dependencies first.
    let mut extra_globals = Vec::new();
    let mut module_hashes = BTreeMap::new();
    let mut unclosed = BTreeSet::new();
    let json_form = (opts.std_root.as_deref()).map(|root| normalize(root) + "/" + JSON_FORM);
    for mut m in modules {
        if json_form.as_deref() == Some(m.key.as_str()) {
            (m.program.protocols.iter_mut()).for_each(|p| p.json = true);
        }
        unclosed.extend(
            m.unclosed
                .then(|| generated_importer(&m.key).unwrap_or(&m.key).to_string()),
        );
        if m.key == root_key {
            merged = Some(m.program);
        } else {
            if let Some(h) = m.hash {
                module_hashes.insert(m.key.clone(), h);
            }
            let p = m.program;
            extra_types.extend(p.type_decls);
            extra_fns.extend(p.functions);
            extra_protocols.extend(p.protocols);
            extra_contracts.extend(p.contracts);
            extra_impls.extend(p.impls.into_iter().filter(|i| !i.is_built_in()));
            let key = Name::from(m.key.as_str());
            extra_lemmas.extend((p.lemmas.into_iter()).map(|mut t| {
                t.module = Some(key.clone());
                t
            }));
            extra_globals.extend(p.globals);
        }
    }
    let mut program = merged.expect("root module was loaded");
    program.type_decls.extend(extra_types);
    program.logic = (logic_key.as_deref()).map(|k| (k != root_key).then(|| Name::from(k)));
    let proofs_only = |module: &Option<Name>, d: &Diagnostic| {
        let mut impls = program.impls.iter().chain(&extra_impls);
        let own = |i: &&ImplBlock| (i.line, i.col, &i.module) == (d.line, d.col, module);
        (impls.find(own)).is_some_and(|i| program.logic_type(&i.ty).is_some())
    };
    from_nats.retain(|(module, d)| !proofs_only(module, d));
    if !from_nats.is_empty() {
        return Err(from_nats.into_iter().map(|(_, d)| d).collect());
    }
    program.instance_state = instance_state;
    program.reflectors = reflectors;
    islands.extend(opts.std_root.as_deref().map(crate::gen::regex_island));
    program.islands = islands.into();
    program.keyed = keyed;
    // One declaration per shared-extern name: the copies are identical, and a
    // second wasm import is waste. One per impl method name too, as in one
    // module: the checker refuses the second impl. The root's copy, or the
    // first imported, wins.
    let once = |f: &Function| {
        (f.is_host_import() && !f.exported) || impl_methods.contains(f.name.as_str())
    };
    let mut seen: HashSet<String> = (program.functions.iter())
        .filter(|f| once(f))
        .map(|f| f.name.to_string())
        .collect();
    program.functions.extend(
        extra_fns
            .into_iter()
            .filter(|f| !(once(f) && !seen.insert(f.name.to_string()))),
    );
    // An intrinsic's declaration types its calls; no pass lowers it.
    let (intrinsics, functions) = (program.functions.drain(..)).partition(|f| f.is_intrinsic);
    (program.intrinsics, program.functions) = (Some(intrinsics), functions);
    for f in &mut program.functions {
        let last = f.params.last();
        f.caller_line = last
            .is_some_and(|p| p.name == crate::ast::CALLER_LINE && p.ty == Type::Int)
            && f.module.as_deref().is_some_and(|k| in_std(k, opts));
    }
    program.protocols.extend(extra_protocols);
    program.contracts.extend(extra_contracts);
    program.impls.retain(|i| !i.is_built_in());
    program.impls.extend(extra_impls);
    program.lemmas = extra_lemmas;
    program.theorem_imports = theorem_imports.into();
    // Init order: `modules` pushes each module after its imports and
    // the root last, so `extra_globals` is already post-order over the import
    // graph, and the root's globals go last.
    let mut ordered = extra_globals;
    ordered.append(&mut program.globals);
    program.globals = ordered;
    program.imports.clear(); // consumed
    program.module_hashes = module_hashes;
    program.unclosed = unclosed;
    crate::mock::weave(&mut program, &mut spellings)?;
    // After the mocks, which name a function and take no value.
    call_generic_values(&mut program);
    program.spellings = std::sync::Arc::new(spellings);
    program.homes = (homes.into_iter())
        .map(|(t, k)| (t.to_string(), k))
        .collect();
    // An ambient type's or sum's home states it for every program, linked or
    // not, so no pass reads the home's own declarations
    // (`prelude::ambient_type`, `crate::sums`).
    let ambient = |t: &TypeDecl| match crate::sums::homing(&t.name) {
        Some(s) => Some(s.name),
        None => crate::prelude::ambient_type(&t.name).map(|d| d.name.as_str()),
    };
    let home_of = |t: &TypeDecl, of: &str| {
        program.homes.get(of).map(String::as_str) == Some(t.module.as_deref().unwrap_or(root_key))
    };
    (program.type_decls).retain(|t| !ambient(t).is_some_and(|of| home_of(t, of)));
    let ours = |m: &Option<Name>| {
        let key = Some(m.as_deref().unwrap_or(root_key));
        known_keys.iter().any(|k| k.as_deref() == key)
    };
    program.orders = crate::order::Names::of(&program, &ours);
    if !opts.proved.is_empty() {
        let keys: BTreeSet<&Option<Name>> = (program.functions.iter().map(|f| &f.module))
            .chain(program.globals.iter().map(|g| &g.module))
            .chain(program.type_decls.iter().map(|d| &d.module))
            .collect();
        program.proved = (keys.into_iter())
            .filter(|m| opts.proved.holds(m.as_deref().unwrap_or(root_key)))
            .cloned()
            .collect();
        let text = std::fs::read_to_string(opts.proved.book().path).unwrap_or_default();
        let rel = |m: &Option<Name>| opts.proved.relative(m.as_deref().unwrap_or(root_key));
        program.proved_impls = crate::proved::project_impls(&program, &text, &rel);
    }
    match &opts.nest.gen {
        Some(gen) => keep_reached(&mut program, gen, in_std(root_key, opts)),
        None => drop_unreached(&mut program, lazy, named, &generators, !std_given(opts)),
    }
    program.number();
    Ok(program)
}

/// The [`crate::prelude::TYPE_HOMES`] types whose home links on a mention
/// ([`crate::prelude::home_links_on_mention`]) that `modules` write as the head of a
/// `T.f(..)` call or whose `impl T { .. }` answers a name a dot call spells
/// or a cut body holds ([`crate::prelude::TYPE_HOME_FNS`]). A dot call whose
/// receiver's syntax fixes another home's type ([`Keys::receiver`]) links
/// only that home, because a home implements only its own types.
fn home_mentions(modules: &[Module]) -> Vec<&'static str> {
    let mut heads = Vec::new();
    let keys = Keys::declared(modules);
    let homed = |k: &str| crate::prelude::TYPE_HOMES.iter().any(|(t, _)| *t == k);
    for m in modules {
        let p = &m.program;
        let fns = (p.functions.iter())
            .chain(
                p.impls
                    .iter()
                    .flat_map(|i| i.methods.iter().chain(&i.places)),
            )
            .filter_map(|f| Some((Some(f), f.body.written()?)));
        let tests = (p.tests.iter().chain(&p.benches)).map(|t| (None, &t.body));
        let mut visit = |f: Option<(&Function, &Block)>, e: &Expr| {
            let Expr::Call {
                form: CallForm::Method | CallForm::Protocol(_),
                name,
                args,
                ..
            } = e
            else {
                return true;
            };
            let name = crate::prelude::method_surface(name);
            let head = match args.first() {
                Some(Expr::Var { name, .. }) => Some(name.as_str()),
                _ => None,
            };
            // `ns.f(..)` calls a namespace's `f`, which no home answers.
            let namespace = |h: &str| p.imports.iter().any(|i| i.namespace.as_deref() == Some(h));
            if head.is_some_and(namespace) {
                return true;
            }
            // `Some(None)` where no home answers the receiver, `Some(k)`
            // where its syntax fixes home `k`.
            let key = std::cell::OnceCell::new();
            let other = |t: &str| {
                let k = key.get_or_init(|| {
                    let ((f, b), recv) = (f?, args.first()?);
                    match own_bound(m, f, recv) {
                        true => Some(None),
                        false => keys
                            .receiver(&f.params, b, recv)
                            .filter(|k| homed(k))
                            .map(Some),
                    }
                });
                k.as_ref().map(|k| k.as_deref() != Some(t))
            };
            for (t, _) in crate::prelude::TYPE_HOMES {
                let owns = || {
                    crate::prelude::TYPE_HOME_FNS
                        .binary_search(&(t, name))
                        .is_ok()
                        && other(t) != Some(true)
                };
                if !heads.contains(t) && (head == Some(*t) || owns()) {
                    heads.push(*t);
                }
            }
            for asked in crate::prelude::asked_members(name) {
                let fns = crate::prelude::TYPE_HOME_FNS.iter();
                for (t, _) in fns.filter(|(_, f)| *f == asked) {
                    if !heads.contains(t) {
                        heads.push(*t);
                    }
                }
            }
            true
        };
        for (f, b) in fns.chain(tests) {
            crate::ast::each_expr(b, &mut |e| visit(f.map(|f| (f, b)), e));
        }
        for g in &p.globals {
            crate::ast::each_expr_in(&g.init, &mut |e| visit(None, e));
        }
        // A cut body is not parsed yet: a home's function it spells after a
        // `.` may be a dot call of it.
        let dotted =
            (m.cut.iter()).flat_map(|c| c.mentions.iter().filter_map(|n| n.split_once('.')));
        for (of, f) in dotted {
            let answers = |(t, g): &&(&str, &str)| *g == f && (of.is_empty() || *t == of);
            for (t, _) in crate::prelude::TYPE_HOME_FNS.iter().filter(answers) {
                if !heads.contains(t) {
                    heads.push(*t);
                }
            }
        }
    }
    heads.retain(|t| crate::prelude::home_links_on_mention(t));
    heads
}

/// Whether `recv`, in `f` of `m`, a module no interface cuts, is a parameter
/// of a type parameter every bound of which `m` declares (`F<_>: Mappable`
/// under the program's own `Mappable`). No home implements such a protocol,
/// because std imports no program module, so no home answers a call on it.
fn own_bound(m: &Module, f: &Function, recv: &Expr) -> bool {
    let Expr::Var { name: v, .. } = recv else {
        return false;
    };
    let Some(p) = f.params.iter().find(|p| p.name == *v) else {
        return false;
    };
    let (Type::Param(tp) | Type::App(Head::Param(tp), _)) = &p.ty else {
        return false;
    };
    let mut rebound = false;
    if let Some(b) = f.body.written() {
        crate::ast::each_binding_of(b, v, &mut |_, _| rebound = true);
    }
    let declared = |b: &Bounded| m.program.protocols.iter().any(|d| d.name == b.protocol);
    let bounds = f.type_bounds.get(tp).filter(|bs| !bs.is_empty());
    m.cut.is_none() && !rebound && bounds.is_some_and(|bs| bs.iter().all(declared))
}

/// Whether a skimmed body's tokens can mention a builtin whose mention links a
/// runtime module ([`RT_MODULES`]): its name, or a template, which the
/// parser desugars to `@str` (`Build::template`). A code quote `vyrn"..."`
/// desugars to host calls, so it mentions only what its holes mention: a
/// runtime name, or a template.
fn mentions_runtime(tokens: &[lexer::Token]) -> bool {
    static NAMES: std::sync::OnceLock<HashSet<&'static str>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let linking = RT_MODULES.iter().filter(|rt| !rt.always);
        linking.flat_map(|rt| rt.desugared).copied().collect()
    });
    let quote = |at: usize| match (at.checked_sub(1)).map(|i| &tokens[i]) {
        Some(t) => t.tok == lexer::Tok::Ident("vyrn".into()) && t.line == tokens[at].line,
        None => false,
    };
    tokens.iter().enumerate().any(|(at, t)| match &t.tok {
        lexer::Tok::Ident(n) => names.contains(n.as_str()),
        lexer::Tok::TildeMatch => matches!(
            tokens.get(at + 1).map(|t| &t.tok),
            Some(lexer::Tok::Str(p)) if crate::regex::backtracks(p)
        ),
        lexer::Tok::TemplateStr { exprs, .. } if quote(at) => exprs.iter().any(|h| {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            h.src.contains("\\{") || h.src.split(|c| !word(c)).any(|w| names.contains(w))
        }),
        lexer::Tok::TemplateStr { .. } => true,
        _ => false,
    })
}

/// Every name of `modules` that only a generator's own load runs, by its
/// declared name: each `gen fn` an import line calls (`from g(..)`), and each
/// exported `gen fn`, which an import may name for an annotation (`@cli`).
fn generators(modules: &[Module]) -> HashSet<String> {
    let calls =
        (modules.iter().flat_map(|m| &m.program.imports)).filter_map(|imp| match &imp.source {
            ImportSource::Generator { name, .. } => Some(name.as_str()),
            ImportSource::Path(_) => None,
        });
    let own = (modules.iter().flat_map(|m| &m.program.functions))
        .filter(|f| f.is_gen && f.exported)
        .map(|f| f.name.as_str());
    calls.chain(own).map(str::to_string).collect()
}

/// The rows no spelling reached yet: each name's range of the rows, a module
/// and a row each, sorted by name.
type Waiting<'a> = (
    HashMap<&'a str, std::ops::Range<usize>>,
    Vec<(usize, usize)>,
);

/// The functions the emitter calls only for what some names spell, each with the prefix of its
/// runtime module, its name there and those names ([`RUNTIME_CALLS_FOR`], [`CALLED_FOR`]).
fn called_for() -> impl Iterator<Item = (&'static str, &'static str, &'static [&'static str])> {
    let runtime = (RUNTIME_CALLS_FOR.iter()).map(|(n, of)| (RUNTIME_PREFIX, *n, *of));
    runtime.chain(CALLED_FOR.iter().map(|(p, n, of)| (*p, unprefixed(n), *of)))
}

/// Whether the name `n` brings a function of [`called_for`].
pub(crate) fn brings(n: &str) -> bool {
    called_for().any(|(_, _, of)| of.contains(&n))
}

/// Moves each function `n` names, or that the builtin `n` routes to, from
/// `waiting` to `work`.
fn reach(n: &str, (waiting, rows): &mut Waiting, work: &mut Vec<(usize, usize)>) {
    let mut take = |n: &str| work.extend(waiting.remove(n).map_or(&[][..], |at| &rows[at]));
    take(n);
    for r in routes_of(n) {
        take(unprefixed(r));
    }
}

/// Moves to `work` each function `n` names, as [`reach`] does, but an impl
/// member whose impl key is a nominal type that shares no value with `key`
/// ([`Keys::meet`]). The rows stay waiting, because a later spelling may reach the others.
fn reach_keyed(
    key: &str,
    n: &str,
    (waiting, rows): &Waiting,
    keys: &Keys,
    work: &mut Vec<(usize, usize)>,
) {
    let mut take = |n: &str| {
        let at = waiting.get(n).map_or(&[][..], |r| &rows[r.clone()]);
        let meets = |at: &&(usize, usize)| keys.rows.get(at).map(|k| keys.meet(k, key));
        // No row of `key` has the name, so the call is of another type's.
        let every = !at.iter().any(|at| meets(&at) == Some(true));
        work.extend(at.iter().filter(|at| every || meets(at) != Some(false)));
    };
    take(n);
    for r in routes_of(n) {
        take(unprefixed(r));
    }
}

/// What reaching an impl member by its receiver's type needs. A key is
/// nominal where it names one type under every spelling: a built-in type, or a
/// name every module declares only as a record, or only as one union of such
/// records. An alias, an import's new name and a type parameter are not,
/// so a call on one reaches by name.
#[derive(Default)]
struct Keys<'a> {
    /// The member names that impls of two nominal keys declare. A call of
    /// any other name reaches by the name alone.
    contested: HashSet<&'a str>,
    /// Each member row of a contested name, by module and row, and its
    /// nominal impl key.
    rows: HashMap<(usize, usize), &'a str>,
    /// Each declared type name, and whether it is nominal.
    nominal: HashMap<&'a str, bool>,
    /// The cases of each nominal union.
    unions: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Keys<'a> {
    /// The keys `modules` and the prelude declare: [`Keys::nominal`], all
    /// [`Keys::receiver`] reads.
    fn declared(modules: &'a [Module]) -> Keys<'a> {
        let mut keys = Keys::default();
        keys.declare(modules);
        keys
    }

    fn declare(&mut self, modules: &'a [Module]) {
        let decls = modules.iter().flat_map(|m| &m.program.type_decls);
        for d in decls.chain(crate::prelude::type_decls()) {
            let n = d.name.as_str();
            let seen = self.nominal.contains_key(n);
            *self.nominal.entry(n).or_insert(true) &= matches!(d.base, Type::Record(_));
            // A member that is no declared type stands as `n`, no record.
            let case = |m| crate::types::decl_name(m).unwrap_or(n);
            match (&d.base, self.unions.get(n)) {
                (Type::Union(ms), Some(cs)) if ms.iter().map(case).eq(cs.iter().copied()) => {}
                (Type::Union(ms), None) if !seen => {
                    self.unions.insert(n, ms.iter().map(case).collect());
                }
                _ if seen => drop(self.unions.remove(n)),
                _ => {}
            }
        }
        let record = |n: &&str| self.nominal.get(n) == Some(&true);
        self.unions.retain(|_, cases| cases.iter().all(record));
        for n in self.unions.keys() {
            self.nominal.insert(n, true);
        }
    }

    /// Whether a value may be of both nominal keys: they are one, or have a
    /// case in common, a record being its own. An impl of a union serves its
    /// cases and any union of some of them, and each case's impl the union's
    /// own that has no body.
    fn meet(&self, a: &str, b: &str) -> bool {
        let has = |n: &str, c: &str| (self.unions.get(n)).map_or(n == c, |cs| cs.contains(&c));
        a == b
            || match self.unions.get(a) {
                Some(cs) => cs.iter().any(|c| has(b, c)),
                None => has(b, a),
            }
    }

    fn of(modules: &'a [Module], bodies: &[Option<&'a Bodies>]) -> Keys<'a> {
        let mut keys = Keys::default();
        let member = |b: &'a Bodies, r: &Row| -> Option<(&'a str, &'a str)> {
            if let Some(own) = crate::ast::owner_of(b.name(r)) {
                return Some(own);
            }
            let (rest, f) = b.name(r).rsplit_once('$')?;
            Some((rest.rsplit_once('$')?.1, f))
        };
        // By member name, the first key a row of it has, and whether a row
        // has another.
        let mut first: HashMap<&str, (&str, bool)> = HashMap::new();
        let note = |first: &mut HashMap<&'a str, (&'a str, bool)>, k: &'a str, f: &'a str| {
            let seen = first.entry(f).or_insert((k, false));
            seen.1 |= seen.0 != k;
        };
        for b in bodies.iter().flatten() {
            for (k, f) in b.rows.iter().filter_map(|r| member(b, r)) {
                note(&mut first, k, f);
            }
        }
        if !first.values().any(|&(_, two)| two) {
            return keys;
        }
        first.clear();
        keys.declare(modules);
        for (mi, m) in modules.iter().enumerate() {
            let Some(b) = bodies[mi] else { continue };
            for im in &m.program.impls {
                let Some(k) = keys.key(&im.ty) else { continue };
                for (ri, r) in b.rows.iter().enumerate() {
                    let Some((rk, f)) = member(b, r).filter(|&(rk, _)| rk == k) else {
                        continue;
                    };
                    if im.methods.iter().any(|m| m.name == f) {
                        keys.rows.insert((mi, ri), rk);
                        note(&mut first, rk, f);
                    }
                }
            }
        }
        // A type's own function, and a row of a block the interface cut
        // whole, is keyed by its name.
        for (mi, b) in bodies.iter().enumerate() {
            let Some(b) = b else { continue };
            let own = (0..b.rows.len()).filter(|&ri| {
                let owner = crate::ast::owner_of(b.name(&b.rows[ri]));
                owner.is_some_and(|(k, _)| crate::prelude::TYPE_HOMES.iter().any(|(t, _)| *t == k))
            });
            for ri in b
                .deferred
                .iter()
                .flat_map(|(_, at)| at.iter().copied())
                .chain(own)
            {
                let Some((rk, f)) = member(b, &b.rows[ri]) else {
                    continue;
                };
                if keys.nominal.get(rk) != Some(&false)
                    || crate::prelude::ambient_type(rk).is_some()
                {
                    keys.rows.insert((mi, ri), rk);
                    note(&mut first, rk, f);
                }
            }
        }
        keys.contested = (first.into_iter())
            .filter_map(|(f, (_, two))| two.then_some(f))
            .collect();
        let contested = &keys.contested;
        keys.rows.retain(|&(mi, ri), _| {
            let b = bodies[mi].expect("a keyed row's module has rows");
            member(b, &b.rows[ri]).is_some_and(|(_, f)| contested.contains(f))
        });
        keys
    }

    /// Spells `f`'s body into `names` as [`Body::spelled`] does, but a method
    /// call of a contested name on a local of a nominal key goes to `pairs`
    /// with that key, for [`reach_keyed`].
    fn spell<'f>(
        &self,
        f: &'f Function,
        names: &mut Vec<&'f str>,
        pairs: &mut Vec<(String, &'f str)>,
    ) {
        let Some(b) = f.body.written() else {
            return f.body.spelled(names);
        };
        let from = names.len();
        if self.contested.is_empty() {
            crate::ast::spelled(b, names);
            return calls_only(b, names, from);
        }
        crate::ast::spelled_keyed(b, names, &mut |n, recv| {
            if !self.contested.contains(n) {
                return false;
            }
            let Some(k) = self.receiver(&f.params, b, recv) else {
                return false;
            };
            pairs.push((k, n));
            true
        });
        calls_only(b, names, from);
    }

    /// The nominal key of the receiver `recv` in the body `b` of a function of
    /// `params` where its syntax decides
    /// its type: a local ([`Keys::local`]), a type's name (`T.f(..)`) or a
    /// literal ([`Keys::literal`]).
    fn receiver(&self, params: &[Param], b: &Block, recv: &Expr) -> Option<String> {
        match recv {
            Expr::Var { name: v, .. } if binds(params, b, v) => self.local(params, b, v),
            Expr::Var { name: t, .. } => self.key(&Type::Named(t.clone().into())),
            e => self.literal(e),
        }
    }

    /// The nominal key of the type of the literal `e`. An array literal is the
    /// growable array, as the checker types it.
    fn literal(&self, e: &Expr) -> Option<String> {
        let ty = match e {
            Expr::Int(..) => Type::Int,
            Expr::Bool(..) => Type::Bool,
            Expr::Str(..) => Type::string(),
            Expr::StructLit { name, .. } => Type::Named(name.clone().into()),
            Expr::ArrayLit { .. } => Type::array(Type::Param("_".into())),
            Expr::MapLit { .. } => Type::map(Type::Param("_".into()), Type::Param("_".into())),
            _ => return None,
        };
        self.key(&ty)
    }

    /// The impl key of `ty` where it is nominal.
    fn key(&self, ty: &Type) -> Option<String> {
        match ty {
            Type::Named(n) | Type::App(Head::Decl(n), _) => {
                let known = self.nominal.get(n.as_str()) == Some(&true)
                    || crate::spelled::is_built_in(n)
                    || crate::prelude::ambient_type(n).is_some();
                known.then(|| n.to_string())
            }
            _ => crate::types::type_key(ty).map(std::borrow::Cow::into_owned),
        }
    }

    /// The nominal key of the type of local `v` in `b`, where every binding of
    /// `v` names the same one: a parameter's type, a `let`'s annotation or the
    /// literal a `let` holds.
    fn local(&self, params: &[Param], b: &Block, v: &str) -> Option<String> {
        // `None` before a binding, `Some(None)` after one names no key or
        // another key.
        let mut key: Option<Option<String>> = None;
        let mut saw = |k: Option<String>| {
            key = Some(match key.take() {
                None => k,
                Some(prev) => prev.filter(|p| k.as_ref() == Some(p)),
            });
        };
        for p in params.iter().filter(|p| p.name == v) {
            saw(self.key(&p.ty));
        }
        crate::ast::each_binding_of(b, v, &mut |declared, value| {
            saw(match (declared, value) {
                (Some(t), _) => self.key(t),
                (None, Some(e)) => self.literal(e),
                (None, None) => None,
            })
        });
        key.flatten()
    }
}

/// Whether one of `params` or a `let` of `b` binds `v`.
fn binds(params: &[Param], b: &Block, v: &str) -> bool {
    let mut bound = params.iter().any(|p| p.name == v);
    if !bound {
        crate::ast::each_binding_of(b, v, &mut |_, _| bound = true);
    }
    bound
}

/// Whether `text` holds `name` as a word.
fn spells(text: &str, name: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|w| w == name)
}

/// Parses each theorem of a std module's interface that an import names or a
/// proof cites: one the root or an imported module writes, an impl's or a
/// protocol's, and in turn one a theorem read here holds. An imported theorem
/// serves only the proofs that spell it, so any other is never lexed.
fn cite(modules: &mut [Module]) -> Result<(), Vec<Diagnostic>> {
    let cuts: Vec<Option<Rc<Parsed>>> = modules.iter().map(|m| m.cut.clone()).collect();
    let laws = |mi: usize| {
        cuts[mi]
            .as_deref()?
            .bodies
            .as_ref()
            .filter(|b| !b.laws.is_empty())
    };
    if (0..modules.len()).all(|mi| laws(mi).is_none()) {
        return Ok(());
    }
    let mut cited: HashSet<String> = HashSet::new();
    for m in modules.iter() {
        let p = &m.program;
        let stated = p.protocols.iter().flat_map(|p| &p.theorems);
        for t in p.theorems.iter().chain(&p.lemmas).chain(stated) {
            cited.extend(crate::movecheck::theorem_names(t));
        }
        for q in p.impls.iter().flat_map(|i| &i.proofs) {
            cited.extend(crate::movecheck::proof_names(None, &q.tactics));
        }
        // An alias hides the name its proofs cite.
        for (imp, target) in p.imports.iter().zip(&m.import_targets) {
            let at = modules.iter().position(|t| t.key == *target);
            let Some(b) = at.and_then(&laws) else {
                continue;
            };
            let stated = |n: &str| b.laws.lines().any(|l| l.split(' ').nth(3) == Some(n));
            let names = imp.names.iter().map(|n| &n.original);
            cited.extend(names.filter(|n| stated(n)).cloned());
            // A clause calls a function to `Prop` for what its module's
            // theorems show of it.
            let claims = |n: &str| {
                let functions = at.map_or(&[][..], |t| &modules[t].program.functions);
                (functions.iter()).any(|f| f.name == n && f.ret == Type::PROP)
            };
            for n in imp.names.iter().filter(|n| claims(&n.original)) {
                let laws = b.laws.lines().filter_map(|l| Law::read(l, &b.source));
                let of = laws.filter(|l| {
                    let text = &b.source[l.span.clone()];
                    text.starts_with("export ") && spells(text, &n.original)
                });
                cited.extend(of.map(|l| l.name.to_string()));
            }
        }
    }
    let mut read: HashSet<(usize, String)> = HashSet::new();
    while !cited.is_empty() {
        let mut next = HashSet::new();
        for (mi, m) in modules.iter_mut().enumerate() {
            let Some(b) = laws(mi) else { continue };
            let wants = |n: &str| cited.contains(n) && !read.contains(&(mi, n.to_string()));
            let found = b.laws(&m.key, &wants)?;
            for t in &found {
                next.extend(crate::movecheck::theorem_names(t));
                read.insert((mi, t.name.to_string()));
            }
            m.program.lemmas.extend(found);
            m.program.lemmas.sort_by_key(|t| t.line);
        }
        cited = next;
    }
    Ok(())
}

/// Parses the declaration and the cut body ([`Parsed::bodies`]) of each
/// function a root can reach by its spelling, in its module's source order. A
/// function no spelling reaches is never lexed, so the link spends no work on
/// it. A given body ([`Body::Given`]) is not parsed: its names are its
/// spellings.
///
/// The spellings a root reaches are [`crate::ast::spelled`] of every body but a
/// cut one, every imported name and every name in
/// [`LoadOptions::host_calls`]. A reached function's spellings are reached too.
/// They are taken before `link` renames, so a spelling reaches every function
/// that declares it, and a namespace member `ns.f` is the field `f`: the
/// link's walk ([`drop_unreached`]) drops every function left out here.
///
/// What given bodies spell reaches after what written ones do, so a generic
/// function only given bodies reach is given too ([`is_given_generic`]): their
/// modules' entries hold a row for each instance they call.
///
/// Under a build ([`gives_unrun`]) gen fns and their bodies reach last,
/// because a gen fn runs in no run: a function only they reach takes its
/// stored row ([`Body::Given`]) where it may ([`is_given`]), unparsed. A
/// runtime module's functions stay written, because the emitter calls them
/// by name.
fn parse_reached(
    modules: &mut [Module],
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    read: &mut HashMap<String, Option<String>>,
) -> Result<(), Vec<Diagnostic>> {
    let audited = audit_build(opts.nest.gen.is_some());
    let runtime = |m: &&mut Module| !audited && m.injected == Some(RUNTIME_PREFIX);
    for m in modules.iter_mut().filter(runtime) {
        let bodies = m.program.functions.iter_mut();
        (bodies.filter_map(|f| f.body.written_mut())).for_each(drop_audit);
    }
    let generators = generators(modules);
    // Each module's cut functions, held apart from `modules`, which the end
    // writes.
    let cuts: Vec<Option<Rc<Parsed>>> = modules.iter().map(|m| m.cut.clone()).collect();
    let bodies: Vec<Option<&Bodies>> = (cuts.iter())
        .map(|p| p.as_deref().and_then(|p| p.bodies.as_ref()))
        .collect();
    // The emitter's calls reach only where a module is emitted.
    let emits = |p: &str| p != RUNTIME_PREFIX || !std_given(opts);
    // A type's own function `T.f` waits under `f`, which its calls spell, and
    // so does an impl member `P$T$f`.
    let mut by_name: Vec<(&str, (usize, usize))> = Vec::new();
    for (mi, b) in bodies.iter().enumerate() {
        let Some(b) = b else { continue };
        for (ri, r) in b.rows.iter().enumerate() {
            let n = b.name(r);
            let Some((_, f)) = n.rsplit_once('$').or_else(|| crate::ast::owner_of(n)) else {
                by_name.push((n, (mi, ri)));
                continue;
            };
            // `x.f()` spells a method-form builtin's internal name.
            for n in std::iter::once(f).chain(crate::prelude::method_builtin(f)) {
                by_name.push((n, (mi, ri)));
            }
        }
        let called = called_for().filter(|(p, ..)| emits(p) && modules[mi].injected == Some(p));
        for (_, f, of) in called {
            let rows = (b.rows.iter().enumerate()).filter(|(_, r)| b.name(r) == f);
            let spelled = || {
                (of.iter())
                    .flat_map(|n| std::iter::once(*n).chain(crate::prelude::method_builtin(n)))
            };
            by_name.extend(rows.flat_map(|(ri, _)| spelled().map(move |n| (n, (mi, ri)))));
        }
    }
    if by_name.is_empty() {
        return Ok(());
    }
    by_name.sort_by_key(|&(n, _)| n);
    let keys = Keys::of(modules, &bodies);
    let mut waiting: Waiting = (HashMap::new(), by_name.iter().map(|&(_, at)| at).collect());
    for (i, &(n, _)) in by_name.iter().enumerate() {
        waiting.0.entry(n).or_insert(i..i).end = i + 1;
    }
    let row = |mi: usize, ri: usize| -> (&Bodies, &Row) {
        let b = bodies[mi].expect("a row's module has its cut functions");
        (b, &b.rows[ri])
    };
    // A test or bench body may call a gen fn, which then runs.
    let mut tested: Vec<&str> = Vec::new();
    for t in (modules.iter()).flat_map(|m| m.program.tests.iter().chain(&m.program.benches)) {
        spelled_calling(&t.body, &mut tested);
    }
    let gives = gives_unrun(opts) && {
        let fns = modules.iter().flat_map(|m| &m.program.functions);
        let mut gens: HashSet<&str> = fns.filter(|f| f.is_gen).map(|f| f.name.as_str()).collect();
        for b in bodies.iter().flatten() {
            gens.extend(b.rows.iter().filter(|r| r.gen).map(|r| b.name(r)));
        }
        !tested.iter().any(|n| gens.contains(n))
    };
    // Per module, the stateful rows its owner's closed entry gives
    // ([`read_closed`]), read where a load that may give one first reaches
    // one: `Some(None)` where the module has no fresh entry.
    let mut closed: Vec<Option<Option<HashSet<&str>>>> = Vec::new();
    let mut names: Vec<&str> = opts.host_calls.to_vec();
    // The method calls whose receiver's key reaches them ([`Keys::spell`]).
    let mut pairs: Vec<(String, &str)> = Vec::new();
    // What the gen fn bodies outside a cut spell, under `gives`.
    let mut unrun: Vec<&str> = Vec::new();
    // What the clauses of the functions read spell: a function only they
    // name is declared, its body unread, and the link drops it after
    // `orders` names it (`sorted<O>(value)`).
    let mut clause_names: Vec<&str> = Vec::new();
    for (mi, m) in modules.iter().enumerate() {
        match runtime_module(&m.key, opts).map(|rt| &rt.entries) {
            Some(Entries::Every) => {
                let fns = m.program.functions.iter().filter(|f| !f.is_gen);
                names.extend(fns.map(|f| f.name.as_str()));
                if let Some(b) = bodies[mi] {
                    names.extend(b.rows.iter().filter(|r| !r.gen).map(|r| b.name(r)));
                }
            }
            Some(Entries::Named(entries)) => {
                let fixed = |n: &&str| !called_for().any(|(_, row, _)| row == *n);
                names.extend(entries.iter().map(|e| unprefixed(e)).filter(fixed));
            }
            None => {}
        }
        for f in &m.program.functions {
            match gives && f.is_gen {
                true => f.body.spelled(&mut unrun),
                false => keys.spell(f, &mut names, &mut pairs),
            }
            // A law's clauses reach the functions they call as a body does:
            // the law is checked by its proof, which reads their bodies.
            let clauses = (f.params.iter()).filter_map(|p| p.clause.as_ref());
            for c in clauses.chain(&f.ret_clause) {
                match f.proof.is_empty() {
                    true => crate::ast::expr_spelled(c, &mut clause_names),
                    false => crate::ast::expr_spelled(c, &mut names),
                }
            }
        }
        for f in (m.program.impls.iter()).flat_map(|im| im.methods.iter().chain(&im.places)) {
            keys.spell(f, &mut names, &mut pairs);
        }
        for g in &m.program.globals {
            crate::ast::expr_spelled(&g.init, &mut names);
        }
        for p in m
            .program
            .type_decls
            .iter()
            .filter_map(|t| t.predicate.as_ref())
        {
            crate::ast::expr_spelled(p, &mut names);
        }
        let contracts = m.program.contracts.iter().flat_map(|c| &c.members);
        for d in contracts.filter_map(|m| m.default()) {
            crate::ast::expr_spelled(d, &mut names);
        }
        for d in m.program.derivations() {
            d.spelled(&mut names);
        }
        // A cut module is std's, whose maps take their caller's keys.
        if m.program.keyed && m.cut.is_none() {
            names.push(crate::prelude::Role::Hashable.member(0));
        }
        // A proof names an import's function by itself, which the imports
        // hold, or as `ns.f`.
        for e in crate::movecheck::proof_exprs(&m.program) {
            crate::ast::expr_spelled(e, &mut names);
        }
        let imports = m.program.imports.iter().flat_map(|imp| &imp.names);
        let imported = imports.map(|n| n.original.as_str());
        names.extend(imported.filter(|n| !generators.contains(*n)));
    }
    names.append(&mut tested);
    if emits(RUNTIME_PREFIX) {
        let fixed = |n: &&str| !RUNTIME_CALLS_FOR.iter().any(|(row, _)| row == n);
        names.extend(RUNTIME_CALLS.iter().map(|(n, ..)| *n).filter(fixed));
        names.extend(audit_build(opts.nest.gen.is_some()).then_some(AUDITED));
    }
    // What a runtime module writes brings its own functions only once a module imports it: until
    // then they run from the emitter's calls alone.
    let imported = |m: &Module| (modules.iter()).any(|o| o.import_targets.contains(&m.key));
    // A session's state has its type from the session, and no module writes it.
    let mut held: HashSet<String> = HashSet::new();
    for ty in opts.held.state.values().filter_map(|s| s.ty.as_ref()) {
        crate::types::walk_type(ty, &mut |t| {
            let names = t
                .called_head()
                .into_iter()
                .chain(crate::types::decl_name(t));
            held.extend(names.map(str::to_string));
        });
    }
    // The names that bring a value of the type `n` without writing `n`.
    let holders = |n: &str| {
        let row = crate::prelude::holders().iter().find(|(h, _)| *h == n);
        row.map_or(&[][..], |(_, by)| by)
    };
    for (prefix, _, of) in called_for().filter(|(p, ..)| emits(p)) {
        let named = |n: &&&str| {
            let by = holders(n);
            let writes = |m: &Module| m.writes_type(n) || by.iter().any(|b| m.spells(b));
            held.contains(**n)
                || by.iter().any(|b| held.contains(*b))
                || (modules.iter())
                    .any(|m| writes(m) && (m.injected != Some(prefix) || imported(m)))
        };
        names.extend(of.iter().filter(named));
    }
    // A call the engine adds names a runtime function by its reserved
    // spelling, which the link gives it after this walk.
    if opts.nest.gen.is_some() {
        names.extend(GEN_HOST.calls().map(unprefixed));
    }
    let mut work: Vec<(usize, usize)> = Vec::new();
    // Each row reached, by module and row, and the body it takes: parsed here,
    // given under [`std_given`], or given here to what only gen fns reach.
    let mut parsed: Vec<(usize, usize, Block)> = Vec::new();
    let mut stored: Vec<(usize, usize, GivenNames)> = Vec::new();
    let mut given: Vec<(usize, usize, GivenNames)> = Vec::new();
    // What given bodies spell, reached once no written body reaches more; the
    // generic rows reached since, with what each spells; and the names a body
    // written since spells, which take such a row written.
    let mut soft: Vec<GivenNames> = Vec::new();
    let mut lent: Vec<(usize, usize, GivenNames)> = Vec::new();
    let mut late: Vec<String> = Vec::new();
    let mut lending = false;
    // Whether the walk reaches from `unrun`, after every run's reach, and
    // each gen fn a run's reach met: a gen fn runs in no run.
    let mut giving = false;
    let mut deferred: Vec<(usize, usize)> = Vec::new();
    for n in names {
        reach(n, &mut waiting, &mut work);
    }
    for (k, n) in &pairs {
        reach_keyed(k, n, &waiting, &keys, &mut work);
    }
    // The body of a row, parsed as its module's own load parses it.
    let written = |mi: usize, ri: usize| -> Result<Block, Vec<Diagnostic>> {
        let (m, (b, r)) = (&modules[mi], row(mi, ri));
        let in_key = |ds: Vec<Diagnostic>| -> Vec<Diagnostic> {
            ds.into_iter().map(|d| in_module(d, &m.key, "")).collect()
        };
        let mut body = b.parse(&r.cut, &b.params(r)).map_err(in_key)?;
        if !audited && m.injected == Some(RUNTIME_PREFIX) {
            drop_audit(&mut body);
        }
        let site = site_file(&m.key, "", opts.std_root.as_deref());
        let panics = panic_locals(&m.program);
        crate::project::walk_block(&mut body, &mut site_stamp(&site, &m.key, &panics));
        Ok(body)
    };
    // A row waits under two names where its short name is a method-form
    // builtin's too (`String.replace` under `replace` and `@replace`).
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    loop {
        while let Some((mi, ri)) = work.pop() {
            let (m, (b, r)) = (&modules[mi], row(mi, ri));
            if taken.contains(&(mi, ri)) {
                continue;
            }
            clause_names.extend(b.clause_words(r));
            if gives && r.gen && !giving {
                deferred.push((mi, ri));
                continue;
            }
            taken.insert((mi, ri));
            for n in b.default_words(r) {
                reach(n, &mut waiting, &mut work);
            }
            if r.stateful && (std_given(opts) || giving) {
                closed.resize_with(modules.len(), || None);
                if closed[mi].is_none() {
                    closed[mi] = Some(read_closed(resolver, m, b, modules, read));
                }
            }
            let listed = (closed.get(mi).and_then(|c| c.as_ref()?.as_ref()))
                .is_some_and(|c| c.contains(b.name(r)));
            let spelled = b.names_of(r).filter(|_| !r.stateful || listed);
            // A logic module's load stores no row for a function to be given by.
            let spelled = spelled.filter(|_| !logic_module(&m.key, &m.program.imports, opts));
            // The emitter calls a runtime module's functions by name.
            let gift = (spelled.clone().filter(|_| giving))
                .filter(|_| runtime_module(&m.key, opts).is_none());
            let kept = spelled.filter(|_| std_given(opts));
            // An instance of a body that waits is named at its calls.
            let lendable =
                |g: &GivenNames| !r.generic || lending && g.iter().all(|n| n != GivenNames::AWAIT);
            if let Some(g) = gift.or(kept).filter(lendable) {
                soft.push(g.clone());
                let list = match (r.generic, giving) {
                    (true, _) => &mut lent,
                    (false, true) => &mut given,
                    (false, false) => &mut stored,
                };
                list.push((mi, ri, g));
                continue;
            }
            let body = written(mi, ri)?;
            let mut names: Vec<&str> = Vec::new();
            spelled_calling(&body, &mut names);
            for n in names {
                reach(n, &mut waiting, &mut work);
                if lending {
                    late.push(n.to_string());
                }
            }
            parsed.push((mi, ri, body));
        }
        if !soft.is_empty() {
            lending = true;
            for g in std::mem::take(&mut soft) {
                for n in g.iter() {
                    match crate::ast::owner_of(n) {
                        Some((k, f)) => reach_keyed(k, f, &waiting, &keys, &mut work),
                        None => reach(n, &mut waiting, &mut work),
                    }
                }
            }
            continue;
        }
        if giving || (unrun.is_empty() && deferred.is_empty()) {
            break;
        }
        giving = true;
        work.append(&mut deferred);
        for n in std::mem::take(&mut unrun) {
            reach(n, &mut waiting, &mut work);
        }
    }
    let mut at = 0;
    while !lent.is_empty() && at < late.len() {
        let mut named: HashSet<&str> = HashSet::new();
        for n in &late[at..] {
            named.insert(n);
            for r in routes_of(n) {
                named.insert(unprefixed(r));
            }
        }
        let (now, rest): (Vec<_>, Vec<_>) = (lent.into_iter()).partition(|&(mi, ri, _)| {
            let (b, r) = row(mi, ri);
            let n = b.name(r);
            let f = crate::ast::owner_of(n).map_or(n, |(_, f)| f);
            named.contains(f)
                || crate::prelude::method_builtin(f).is_some_and(|f| named.contains(f))
        });
        drop(named);
        at = late.len();
        lent = rest;
        for (mi, ri, _) in now {
            let body = written(mi, ri)?;
            let mut names: Vec<&str> = Vec::new();
            spelled_calling(&body, &mut names);
            late.extend(names.into_iter().map(str::to_string));
            parsed.push((mi, ri, body));
        }
    }
    // A gen fn an import line names stays for the link to resolve the import
    // ([`drop_unreached`] drops it after), and so does a runtime module's.
    let named: HashSet<&str> = (modules.iter().flat_map(|m| &m.program.imports))
        .flat_map(|imp| &imp.names)
        .map(|n| n.original.as_str())
        .chain(generators.iter().map(String::as_str))
        .collect();
    clause_names.sort_unstable();
    // The rows the walk reached, before the declared-only ones join below.
    let reached = taken.clone();
    let (waiting, at) = waiting;
    let left = (waiting.into_values().flat_map(|r| at[r].iter().copied())).filter(|&(mi, ri)| {
        if !taken.insert((mi, ri)) {
            return false;
        }
        let (b, r) = row(mi, ri);
        let kept = || named.contains(b.name(r)) || runtime_module(&modules[mi].key, opts).is_some();
        r.gen && kept() || clause_names.binary_search(&b.name(r)).is_ok()
    });
    // By module, each row it reads and its body: `None` keeps the empty block.
    let mut read: Vec<Vec<(usize, Option<Body>)>> =
        (0..modules.len()).map(|_| Vec::new()).collect();
    for (mi, ri) in left {
        read[mi].push((ri, None));
    }
    for (mi, ri, body) in parsed {
        read[mi].push((ri, Some(Body::Written(body))));
    }
    for (mi, ri, names) in stored.into_iter().chain(given).chain(lent) {
        read[mi].push((ri, Some(Body::Given(names))));
    }
    for (mi, mut rows) in read.into_iter().enumerate() {
        let Some(b) = bodies[mi].filter(|_| !rows.is_empty()) else {
            continue;
        };
        rows.sort_unstable_by_key(|(ri, _)| *ri);
        let at: Vec<usize> = rows.iter().map(|(ri, _)| *ri).collect();
        let m = &mut modules[mi];
        let (mut fns, short) = b.declarations(&at, &m.key, "")?;
        let key = Name::from(&m.key);
        for (f, (_, body)) in fns.iter_mut().zip(rows) {
            f.module = Some(key.clone());
            match body {
                Some(body) => f.body = body,
                // Only a clause names it, so no proof of it is read either.
                None => f.proof.clear(),
            }
        }
        if !short.is_empty() {
            let site = site_file(&m.key, "", opts.std_root.as_deref());
            let panics = panic_locals(&m.program);
            for mut f in short {
                f.module = Some(key.clone());
                crate::project::walk_block(f.block_mut(), &mut site_stamp(&site, &m.key, &panics));
                fns.push(f);
            }
        }
        place(&mut m.program.functions, fns);
    }
    // An impl block the interface cut whole joins its module where the root
    // reaches its protocol: the walk reached a member's row, a bound or an
    // `any P` names the protocol, one that is reached requires it, or an impl
    // that writes no member calls the impls of a union's cases. A joined
    // block's members may name another bound.
    let mut blocks: Vec<(usize, &str, &[usize])> = (bodies.iter().enumerate())
        .filter_map(|(mi, b)| Some((mi, (*b)?)))
        .flat_map(|(mi, b)| (b.deferred.iter()).map(move |(p, at)| (mi, p.as_str(), &at[..])))
        .collect();
    let required: HashMap<String, Vec<String>> = (modules.iter())
        .flat_map(|m| &m.program.protocols)
        .filter(|p| !p.requires.is_empty() && !blocks.is_empty())
        .map(|p| (p.name.clone(), p.requires.clone()))
        .collect();
    while !blocks.is_empty() {
        let fns = (modules.iter().map(|m| &m.program)).flat_map(|p| {
            (p.functions.iter()).chain(p.impls.iter().flat_map(|i| i.methods.iter()))
        });
        let impls = modules.iter().flat_map(|m| m.program.impls.iter());
        let forwarded = (impls.clone())
            .filter(|i| i.methods.is_empty() && i.places.is_empty())
            .map(|i| i.protocol.as_str())
            .filter(|p| crate::prelude::derives(p).is_empty());
        let mut named: HashSet<&str> = (fns.map(|f| &f.type_bounds))
            .chain(impls.clone().map(|i| &i.type_bounds))
            .chain((modules.iter().flat_map(|m| &m.program.type_decls)).map(|t| &t.type_bounds))
            .flat_map(|b| b.values().flatten().map(|b| b.protocol.as_str()))
            .chain(modules.iter().flat_map(anys))
            .chain(forwarded)
            .collect();
        let mut requiring: Vec<&str> = (named.iter().copied())
            .chain(impls.map(|i| i.protocol.as_str()))
            .collect();
        while let Some(p) = requiring.pop() {
            for q in required.get(p).into_iter().flatten() {
                if named.insert(q) {
                    requiring.push(q);
                }
            }
        }
        let (now, rest): (Vec<_>, Vec<_>) = blocks.into_iter().partition(|(mi, p, at)| {
            named.contains(p) || at.iter().any(|&ri| reached.contains(&(*mi, ri)))
        });
        blocks = rest;
        if now.is_empty() {
            break;
        }
        for (mi, _, at) in now {
            let b = bodies[mi].expect("a deferred block's module has rows");
            let im = b.impl_block(at, &modules[mi].key)?;
            let impls = &mut modules[mi].program.impls;
            let i = impls.partition_point(|j| (j.line, j.col) < (im.line, im.col));
            impls.insert(i, im);
        }
    }
    for (m, c) in modules.iter_mut().zip(closed) {
        m.unclosed = matches!(c, Some(None)) && !gen_cache_off();
    }
    Ok(())
}

/// The protocols `m` writes in an `any P`, by the names their modules declare.
fn anys(m: &Module) -> impl Iterator<Item = &str> {
    m.program.anys.iter().map(|p| {
        let short = p.rsplit('.').next().unwrap_or(p);
        (m.program.imports.iter().flat_map(|i| &i.names))
            .find(|n| n.alias.as_deref() == Some(short))
            .map_or(short, |n| n.original.as_str())
    })
}

/// Whether the module keyed `key`, whose imports are `imports`, holds
/// bodies only the logic reads: std/logic, or a std module built on it,
/// such as std/logic/lawful-equality. A load parses each such body, never gives it, so a
/// program pays for a logic module's bodies only where it imports it. The
/// file name decides std/logic before the specifier allocates.
fn logic_module(key: &str, imports: &[ImportDecl], opts: &LoadOptions) -> bool {
    let file = LOGIC_SPEC.rsplit('/').next().unwrap_or(LOGIC_SPEC);
    let on_logic = |i: &ImportDecl| matches!(&i.source, ImportSource::Path(p) if p == LOGIC_SPEC);
    let logic = key.strip_suffix(".vyrn").is_some_and(|k| k.ends_with(file));
    match logic {
        true => import_specifier("", key, opts.std_root.as_deref()) == LOGIC_SPEC,
        false => imports.iter().any(on_logic) && in_std(key, opts),
    }
}

/// The runtime module ([`RT_MODULES`]) `key` is, if it is one.
fn runtime_module(key: &str, opts: &LoadOptions) -> Option<&'static RtModule> {
    let spec = import_specifier("", key, opts.std_root.as_deref());
    RT_MODULES.iter().find(|rt| rt.spec == spec)
}

/// Whether the link keeps the function `name`, as linked, though no body
/// spells it: an entry of the runtime module whose prefix it carries
/// ([`RtModule::entries`]), or a flattened impl method (`Copy$json$Json$copy`),
/// which dispatch reaches by type.
pub fn called_by_name(name: &str) -> bool {
    let own = |rt: &&RtModule| (name.strip_prefix(rt.prefix)).is_some_and(|n| !n.contains('$'));
    match RT_MODULES.iter().find(own).map(|rt| &rt.entries) {
        Some(Entries::Every) => true,
        Some(Entries::Named(entries)) => entries.contains(&name),
        None => name.contains('$'),
    }
}

/// The modules whose unreached functions, tests and benches the link drops:
/// every `std/` module but the root and a module this load writes the rows of
/// ([`writes`]). A runtime module keeps the functions the emitter and the
/// desugars call by name ([`called_by_name`]), and `std/runtime`, in a load
/// that emits, what [`RUNTIME_CALLS`] names.
/// Std checks each of its bodies as the root of its own load
/// (`tests/all/std_suite.rs`, the corpus), and a body no root reaches adds no
/// verdict to another program's.
fn lazy_modules(modules: &[Module], root_key: &str, opts: &LoadOptions) -> HashSet<String> {
    let Some(std_root) = &opts.std_root else {
        return HashSet::new();
    };
    // The test `import_specifier` spells a `std/` specifier by.
    let std_root = format!("{}/", normalize(std_root));
    (modules.iter())
        .filter(|m| m.key != root_key && !is_remote(&m.key))
        .filter(|m| !writes(generated_importer(&m.key).unwrap_or(&m.key), root_key, opts))
        .filter(|m| normalize(generated_importer(&m.key).unwrap_or(&m.key)).starts_with(&std_root))
        .map(|m| m.key.clone())
        .collect()
}

/// Drops each function of a `lazy` module that no root reaches by name
/// ([`reached`]), and every test and bench of a `lazy` module.
/// The roots are every other module's functions, tests, benches and imported
/// names, `named`, every module-state initializer and `where` predicate, each
/// [`RUNTIME_CALLS`] row where the load is `emitted`, and each `extern` and
/// `export extern` function, which a host enters by name. A
/// method call `x.f()` arrives as a call named `f`, and the linked namespace is
/// flat, so a name reaches the one function it can mean.
///
/// `generators` names each `gen fn` an import may name ([`generators`]).
/// Its import is no root, so a `lazy` one is kept only where a kept body spells
/// it.
fn drop_unreached(
    program: &mut Program,
    lazy: &HashSet<String>,
    named: Vec<String>,
    generators: &HashSet<String>,
    emitted: bool,
) {
    if lazy.is_empty() {
        return;
    }
    let is_lazy = |m: &Option<Name>| m.as_ref().is_some_and(|k| lazy.contains(k.as_str()));
    program.lazy = Some(std::sync::Arc::new(lazy.iter().cloned().collect()));
    let calls: Vec<String> = (RUNTIME_CALLS.iter().filter(|_| emitted))
        .map(|(n, ..)| format!("{RUNTIME_PREFIX}{n}"))
        .collect();
    // A gen fn runs only in its own load, an import line's or a toJson's
    // (checked_generator), so neither the import nor a toJson or fromJson site
    // reaches it. Only a std one drops: std bodies are judged as their own load
    // roots, and a user module's functions are all roots.
    let named = named.iter().filter(|n| !generators.contains(*n));
    let mut roots: Vec<&str> = named.chain(&calls).map(String::as_str).collect();
    // A law is read by its shape (`vyrn_lower::laws`), and no call reaches it.
    // An importer runs no proof of a longer body, so it reads neither where
    // nothing calls it.
    for f in &program.functions {
        let own = !is_lazy(&f.module);
        if own || f.is_extern || f.is_export_extern || f.is_law() {
            roots.push(&f.name);
        }
        if f.is_law() || own && !f.proof.is_empty() {
            let clauses = (f.params.iter()).filter_map(|p| p.clause.as_ref());
            for c in clauses.chain(&f.ret_clause) {
                crate::ast::expr_spelled(c, &mut roots);
            }
        }
    }
    for t in program.tests.iter().chain(&program.benches) {
        crate::ast::spelled(&t.body, &mut roots);
    }
    for e in crate::movecheck::proof_exprs(program) {
        crate::ast::expr_spelled(e, &mut roots);
    }
    roots.extend(program.globals.iter().map(|g| g.name.as_str()));
    for p in program
        .type_decls
        .iter()
        .filter_map(|t| t.predicate.as_ref())
    {
        crate::ast::expr_spelled(p, &mut roots);
    }
    let keep = reached(program, roots);
    let kept: Vec<bool> = (program.functions.iter())
        .map(|f| !is_lazy(&f.module) || keep.contains(f.name.as_str()))
        .collect();
    let functions = std::mem::take(&mut program.functions).into_iter().zip(kept);
    program.functions = functions.filter_map(|(f, k)| k.then_some(f)).collect();
}

/// Writes each named part the checker met as the place it is, `v.parts[0]` for `v.x`: every pass
/// after it reads and stores a place it knows.
fn write_parts(p: &mut Program, record: &crate::checker::Recorded) {
    let (parts, stores) = (&record.parts, &record.part_stores);
    if parts.is_empty() && stores.is_empty() {
        return;
    }
    crate::body_scope_descent!(PartVisit, part_block, part_stmt, part_expr, mut);
    struct Parts<'a>(&'a NodeMap<Expr>, &'a NodeMap<(Vec<Step>, Step)>);
    impl PartVisit for Parts<'_> {
        const SCOPED: bool = false;
        fn stmt(&mut self, s: &mut Stmt, _: &HashSet<String>) {
            if let Stmt::Store { base, leaf, id, .. } = s {
                if let Some((b, l)) = self.1.get(&id.0) {
                    (*base, *leaf) = (b.clone(), l.clone());
                }
            }
        }
        fn expr(&mut self, e: &mut Expr, _: &HashSet<String>) -> bool {
            while let Some(place) = self.0.get(&e.id()) {
                *e = place.clone();
            }
            true
        }
    }
    let mut visit = Parts(parts, stores);
    let impls = (p.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    let bodies = (p.functions.iter_mut().chain(impls)).filter_map(|f| f.body.written_mut());
    let blocks = (p.tests.iter_mut().chain(&mut p.benches)).map(|t| &mut t.body);
    for b in bodies.chain(blocks) {
        part_block(b, &mut HashSet::new(), &mut visit);
    }
    let predicates = (p.type_decls.iter_mut()).filter_map(|t| t.predicate.as_deref_mut());
    for e in (p.globals.iter_mut().map(|g| &mut g.init)).chain(predicates) {
        part_expr(e, &HashSet::new(), &mut visit);
    }
    let nodes = parts.keys().chain(stores.keys());
    let units: HashSet<u32> =
        (nodes.map(|n| n.unit()).filter(|u| *u >= NodeId::EXPANDED)).collect();
    if !units.is_empty() {
        (p.expansions).rewrite(&units, |b| part_block(b, &mut HashSet::new(), &mut visit));
    }
}

/// Writes the callee of each call the checker resolved to another name, by
/// call node, into the call: `x.f()` calls `T.f` or `x::T.f()` does, which a
/// `Method` call then names, and `f(a)` calls `f`'s short function. Where each
/// default the call leaves to it is a scalar literal, the call passes them to
/// `f` itself, so it is the call that writes them. A statement the parser made
/// a store of the call ([`Stmt::stored_call`]) is the call.
pub(crate) fn resolve_owned_calls(p: &mut Program, record: &crate::checker::Recorded) {
    write_parts(p, record);
    let (callees, placed) = (&record.owned, &record.placed);
    if callees.is_empty() && placed.is_empty() {
        return;
    }
    let defaults: HashMap<Name, Expr> = (p.functions.iter())
        .filter_map(|f| Some((f.name.clone(), f.passes()?.clone())))
        .collect();
    // The full function of `callee` and the literals its call passes after
    // the first `n` arguments. A literal keeps its node, whose type the check
    // recorded.
    let filled = |callee: &str, mut n: usize| {
        let full = crate::ast::full_name(callee)?;
        let mut out: Vec<Expr> = Vec::new();
        while let Some(d) = defaults.get(crate::ast::short_name(full, n).as_str()) {
            out.push(d.scalar_literal(NodeId::NONE).map(|_| d.clone())?);
            n += 1;
        }
        Some((full.to_string(), out))
    };
    let mut write = |e: &mut Expr| {
        if let Expr::Call {
            form,
            given,
            name,
            id,
            args,
            ..
        } = e
        {
            if let Some(to) = placed.get(&id.0).filter(|_| !given.names().is_empty()) {
                let callee = callees.get(&id.0).unwrap_or(name);
                let full = crate::ast::full_name(callee).unwrap_or(callee);
                let mut written: Vec<Option<Expr>> = args.drain(..).map(Some).collect();
                args.extend(to.slots.iter().enumerate().map(|(k, slot)| {
                    match slot {
                        Some(i) => written[*i]
                            .take()
                            .expect("an argument goes to one parameter"),
                        None => defaults[crate::ast::short_name(full, k).as_str()].clone(),
                    }
                }));
                *given = Given::Runs(to.runs.clone().into());
            }
            if let Some(callee) = callees.get(&id.0) {
                name.clone_from(callee);
                // A refused call keeps the declaration it was checked against.
                let taken = !record.calls.contains_key(&id.0);
                if let Some((full, rest)) = taken.then(|| filled(callee, args.len())).flatten() {
                    *name = full;
                    args.extend(rest);
                }
                *form = match form {
                    CallForm::Static(_) | CallForm::Plain => CallForm::Plain,
                    _ => CallForm::Method,
                };
            }
        }
    };
    crate::body_scope_descent!(OwnedVisit, owned_block, owned_stmt, owned_expr, mut);
    struct Stored<'a, F>(&'a NodeMap<String>, &'a mut F);
    impl<F: FnMut(&mut Expr)> OwnedVisit for Stored<'_, F> {
        const SCOPED: bool = false;
        fn stmt(&mut self, s: &mut Stmt, _: &HashSet<String>) {
            if (s.stored_call()).is_some_and(|e| self.0.contains_key(&e.id())) {
                if let Stmt::Assign { value, id, .. } | Stmt::Store { value, id, .. } = s {
                    let e = std::mem::replace(value, Expr::Bool(false, Id::NEW));
                    *s = Stmt::Expr(e, *id);
                }
            }
        }
        fn after_expr(&mut self, e: &mut Expr, _: &HashSet<String>) {
            (self.1)(e)
        }
    }
    let impls = (p.impls.iter_mut()).flat_map(|i| i.methods.iter_mut().chain(&mut i.places));
    let bodies = (p.functions.iter_mut().chain(impls)).filter_map(|f| f.body.written_mut());
    let blocks = (p.tests.iter_mut().chain(&mut p.benches)).map(|t| &mut t.body);
    for b in bodies.chain(blocks) {
        let mut visit = Stored(callees, &mut write);
        owned_block(b, &mut HashSet::new(), &mut visit);
    }
    let predicates = p
        .type_decls
        .iter_mut()
        .filter_map(|t| t.predicate.as_deref_mut());
    for e in (p.globals.iter_mut().map(|g| &mut g.init)).chain(predicates) {
        crate::project::walk_bare(e, &mut write);
    }
    // A projection's body was copied to each place that reads through it.
    let units: HashSet<u32> = (callees.keys().chain(placed.keys()).map(|n| n.unit()))
        .filter(|u| *u >= NodeId::EXPANDED)
        .collect();
    if !units.is_empty() {
        p.expansions.rewrite(&units, |b| {
            let mut visit = Stored(callees, &mut write);
            owned_block(b, &mut HashSet::new(), &mut visit);
        });
    }
}

/// Keeps what the gen fn `gen` reaches ([`reached`]) in every module and drops
/// each other function and module-state binding, and every test and bench: a
/// generator's own load ([`Nest::gen`]). The roots are `gen`, every gen fn
/// the root exports where `std` says it is a std module, so one program and
/// one artifact serve each of them ([`checked_generator`]), each
/// `std/runtime` function the emitter calls by name ([`RUNTIME_CALLS`]), each
/// call the engine adds after the load ([`GEN_HOST`]) and each name a `where`
/// predicate spells.
fn keep_reached(program: &mut Program, gen: &str, std: bool) {
    let calls: Vec<String> = (RUNTIME_CALLS.iter())
        .map(|(n, ..)| format!("{RUNTIME_PREFIX}{n}"))
        .collect();
    // What passes a gen fn's defaults is kept beside it ([`reached`]).
    let declared = crate::ast::full_name(gen).unwrap_or(gen);
    let mut roots: Vec<&str> = own_gen(program, declared).into_iter().collect();
    if std {
        let gens = program.functions.iter().filter(|f| f.module.is_none());
        roots.extend(
            gens.filter(|f| f.is_gen && f.exported)
                .map(|f| f.name.as_str()),
        );
    }
    roots.extend(calls.iter().map(String::as_str));
    roots.extend(GEN_HOST.calls());
    for p in program
        .type_decls
        .iter()
        .filter_map(|t| t.predicate.as_ref())
    {
        crate::ast::expr_spelled(p, &mut roots);
    }
    let keep = reached(program, roots);
    let fns: Vec<bool> = (program.functions.iter())
        .map(|f| keep.contains(f.name.as_str()))
        .collect();
    let state: Vec<bool> = (program.globals.iter())
        .map(|g| keep.contains(g.name.as_str()))
        .collect();
    let functions = std::mem::take(&mut program.functions).into_iter().zip(fns);
    program.functions = functions.filter_map(|(f, k)| k.then_some(f)).collect();
    let globals = std::mem::take(&mut program.globals).into_iter().zip(state);
    program.globals = globals.filter_map(|(g, k)| k.then_some(g)).collect();
    program.tests.clear();
    program.benches.clear();
}

/// The name the root's gen fn `declared` links as in `program`: its own, or
/// its reserved spelling where the root is an injected module (`std/json`'s
/// `json$jsonEncoders`); else an exported gen fn of a module a generator import
/// of the root wrote ([`run_gen_fn`]).
fn own_gen<'a>(program: &'a Program, declared: &str) -> Option<&'a str> {
    let named = |f: &&Function| program.spellings.written(&f.name) == declared;
    let written = |f: &&Function| {
        f.is_gen
            && f.exported
            && f.module
                .as_deref()
                .is_some_and(|m| written_chain(m).is_some())
    };
    let mut fns = program.functions.iter();
    (fns.clone().filter(|f| f.module.is_none()).find(named))
        .or_else(|| fns.find(|f| written(f) && named(f)))
        .map(|f| f.name.as_str())
}

/// Returns every name `roots` reach in `program`: its functions and module
/// state, each other name their bodies spell, a builtin's included, and the
/// functions a reached builtin routes to. A local that shares a function's
/// name reaches the function. A given body's names reach by their written
/// name too ([`Body::Given`]). Its implicit roots are each function but a gen
/// fn that is [`called_by_name`], and every name a contract default, an impl
/// method or a projection spells.
fn reached<'a>(program: &'a Program, mut work: Vec<&'a str>) -> HashSet<&'a str> {
    let by_name: HashMap<&str, &Function> = (program.functions.iter())
        .map(|f| (f.name.as_str(), f))
        .collect();
    // A type's own functions by the name `x.f()` spells, which the checker
    // resolves by the receiver's type, and the short functions of each name.
    let mut owned: HashMap<&str, Vec<&str>> = HashMap::new();
    for f in &program.functions {
        if let Some((_, short)) = crate::ast::owner_of(program.spellings.written(&f.name)) {
            owned.entry(short).or_default().push(&f.name);
        }
        if let Some(full) = crate::ast::full_name(&f.name) {
            owned.entry(full).or_default().push(&f.name);
        }
    }
    let state: HashMap<&str, &Expr> = (program.globals.iter())
        .map(|s| (s.name.as_str(), &s.init))
        .collect();
    // By written name, each declaration the link may have renamed
    // ([`Spellings::decls`]), for a given body's names.
    let mut written: Vec<(&str, &str)> = Vec::new();
    if (program.functions.iter()).any(|f| matches!(f.body, Body::Given(_))) {
        let decls = program.spellings.decls.iter();
        written.extend(decls.map(|(linked, (w, _))| (w.as_str(), linked.as_str())));
        written.sort_unstable();
    }
    work.extend(
        (program.functions.iter())
            .filter(|f| !f.is_gen && called_by_name(&f.name))
            .map(|f| f.name.as_str()),
    );
    let defaults = (program.contracts.iter().flat_map(|c| &c.members)).filter_map(|m| m.default());
    for d in defaults {
        crate::ast::expr_spelled(d, &mut work);
    }
    for d in program.derivations() {
        d.spelled(&mut work);
    }
    if program.keyed {
        work.push(crate::prelude::Role::Hashable.member(0));
    }
    for m in (program.impls.iter()).flat_map(|i| i.methods.iter().chain(&i.places)) {
        if let Some(b) = m.body.written() {
            crate::ast::spelled(b, &mut work);
        }
    }
    let mut keep: HashSet<&str> = HashSet::new();
    while let Some(n) = work.pop() {
        if !keep.insert(n) {
            continue;
        }
        for r in routes_of(n) {
            work.push(r);
        }
        work.extend(
            owned
                .get(crate::prelude::method_surface(n))
                .into_iter()
                .flatten(),
        );
        if let Some(f) = by_name.get(n) {
            f.body.spelled(&mut work);
            // A given body's names are its module's spellings, which the
            // link may have renamed apart.
            if let Body::Given(names) = &f.body {
                for n in names.iter() {
                    let from = written.partition_point(|(w, _)| *w < n);
                    let same = written[from..].iter().take_while(|(w, _)| *w == n);
                    work.extend(same.map(|(_, linked)| *linked));
                }
            }
        } else if let Some(init) = state.get(n) {
            crate::ast::expr_spelled(init, &mut work);
        }
    }
    keep
}

/// Attaches `key` to a diagnostic as its file, unless `key` is the root: a root
/// diagnostic renders without one, as a single-file program's does. Every load
/// diagnostic learns its file here.
pub(crate) fn in_module(mut d: Diagnostic, key: &str, root_key: &str) -> Diagnostic {
    if key != root_key {
        d.file = Some(key.to_string());
    }
    d
}

/// A load error at `line` of `key`, located by [`in_module`].
fn load_error(key: &str, root_key: &str, line: usize, rule: Rule) -> Diagnostic {
    in_module(Diagnostic::refusal(line, 0, "load", rule), key, root_key)
}

/// The import of `target` a diagnostic should point at, with its module.
/// Prefers an import that names one of `names`, the line the user must edit.
fn import_site<'a>(
    modules: &'a [Module],
    target: &str,
    names: &[&str],
) -> Option<(&'a Module, &'a ImportDecl)> {
    let mut fallback = None;
    for m in modules {
        for (imp, t) in m.program.imports.iter().zip(&m.import_targets) {
            if t != target {
                continue;
            }
            if imp
                .names
                .iter()
                .any(|n| names.contains(&n.original.as_str()))
            {
                return Some((m, imp));
            }
            fallback.get_or_insert((m, imp));
        }
    }
    fallback
}

/// A plausible namespace binding for `spec`: its last path segment, minus the
/// extension and anything that is not an identifier character.
fn ns_suggestion(spec: &str) -> String {
    let tail = spec.rsplit(['/', '\\', ':']).next().unwrap_or(spec);
    let stem = tail.strip_suffix(".vyrn").unwrap_or(tail);
    let n: String = stem
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if n.is_empty() || n.starts_with(|c: char| c.is_ascii_digit()) {
        "ns".to_string()
    } else {
        n
    }
}

/// Turns the flat-namespace collisions into one diagnostic per module pair, at an
/// import of one of them.
///
/// A pair of modules sharing several names is one problem, and the fix is a
/// namespace import. So the names are grouped, and the diagnostic sits at an
/// import site in a real file, not at a foreign declaration's line.
fn clash_diagnostics(
    clashes: &[(String, String, String)],
    modules: &[Module],
    root_key: &str,
) -> Vec<Diagnostic> {
    let mut pairs: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for (name, first, second) in clashes {
        pairs
            .entry((first.as_str(), second.as_str()))
            .or_default()
            .insert(name.as_str());
    }
    let mut out = Vec::new();
    for ((first, second), names) in pairs {
        let mut names: Vec<&str> = names.into_iter().collect();
        // Prefer an import of the second module: its names lost, and dropping it
        // is the smaller edit. The root is imported by nobody, so fall back to
        // the first.
        let (m, imp) = match import_site(modules, second, &names)
            .or_else(|| import_site(modules, first, &names))
        {
            Some(site) => site,
            // A linked module was imported, so a site exists; the diagnostic
            // survives even if it does not.
            None => {
                out.push(refuse!(
                    "load",
                    0,
                    0,
                    DeclaredByBoth,
                    name = names[0],
                    first,
                    second
                ));
                continue;
            }
        };
        // Lead with a name the user wrote at this line; the rest go to the
        // note, sorted.
        if let Some(i) = names
            .iter()
            .position(|n| imp.names.iter().any(|x| x.original == *n))
        {
            names.swap(0, i);
            names[1..].sort();
        }
        let spec = match &imp.source {
            ImportSource::Path(p) => Some(p.as_str()),
            ImportSource::Generator { .. } => None,
        };
        let line = imp.line;
        let d = refuse!(
            "load",
            line,
            0,
            DeclaredByBothLinked,
            name = names[0],
            first,
            second
        );
        let fix = match spec {
            Some(s) => format!(
                "import one of them as a namespace instead \u{2014} `import * as {ns} from \"{s}\"` \
                 reaches its exports as `{ns}.{}` and keeps them out of the flat namespace",
                names[0],
                ns = ns_suggestion(s)
            ),
            None => "import one of them as a namespace (`import * as ns from ..`) instead \u{2014} a \
                     namespace keeps its exports out of the flat namespace"
                .to_string(),
        };
        let rest = &names[1..];
        let note = if rest.is_empty() {
            fix
        } else {
            let list: Vec<String> = rest.iter().map(|n| format!("`{n}`")).collect();
            format!(
                "{fix}; {} collide{} the same way",
                list.join(", "),
                if rest.len() == 1 { "s" } else { "" }
            )
        };
        out.push(in_module(d.with_note(note), &m.key, root_key));
    }
    out
}

/// Every name a function references that could name a program-level
/// declaration, with its line, minus names bound by a local in scope. A local
/// shadows a like-named foreign export. Type-position names are always kept,
/// since a value local never shadows a type. The scope starts with the
/// function's params.
/// Each name `f`'s body references, with its line and the noun a refusal
/// calls it by.
fn fn_body_ref_names(f: &Function) -> Vec<(Cow<'_, str>, usize, &'static str)> {
    let mut v = RefNames {
        out: Vec::new(),
        ns: &HashSet::new(),
        amb: None,
    };
    if let Some(b) = f.body.written() {
        let mut locals: HashSet<String> = f.params.iter().map(|p| p.name.to_string()).collect();
        body_block(b, &mut locals, &mut v);
    }
    v.out
}

/// Each callee an expression names, to a sink.
struct Called<F>(F);

impl<'a, F: FnMut(&'a str)> BodyVisit<'a> for Called<F> {
    const SCOPED: bool = false;

    fn expr(&mut self, e: &'a Expr, _: &HashSet<String>) -> bool {
        if let Expr::Call { name, .. } = e {
            (self.0)(name);
        }
        true
    }
}

/// The four variant names of the built-in sums. They are patterns
/// but name no declaration, so a walk that collects free names skips them.
fn is_sum_arm(name: &str) -> bool {
    crate::sums::of_variant(name).is_some()
}

/// Whether every module may match `name` without an import: a case of a
/// built-in sum, or of a union the prelude declares (`Valid`).
fn is_ambient_arm(name: &str) -> bool {
    is_sum_arm(name)
        || (crate::prelude::type_decls().iter()).any(|t| match &t.base {
            Type::Union(ms) => ms
                .iter()
                .any(|m| crate::types::decl_name(m).is_some_and(|n| n == name)),
            _ => false,
        })
}

/// What [`RefNames`] calls `m` in `T.m(..)`.
const STATIC: &str = "static member";

/// The reference collector at each site of [`body_scope_descent`].
struct RefNames<'a, 'b> {
    out: Vec<(Cow<'a, str>, usize, &'static str)>,
    /// The module's namespace bindings, so method sugar `ns.f(x)` is recorded
    /// qualified and a flat call of the same spelling bare.
    ns: &'b HashSet<String>,
    /// Each argument-bearing call callee with its occurrence count, for
    /// [`program_ref_kinds`]. `f(x)` may be method sugar for `x.f()`, so it
    /// alone cannot prove a flat use of `f`.
    amb: Option<&'b mut HashMap<String, usize>>,
}

impl<'a> BodyVisit<'a> for RefNames<'a, '_> {
    fn stmt(&mut self, s: &'a Stmt, _locals: &HashSet<String>) {
        // A `let x: T` annotation is a reference: a value local never shadows a
        // type.
        if let Stmt::Let {
            ty: Some(t), line, ..
        } = s
        {
            type_heads(t, &mut |n| {
                self.out.push((n.to_string().into(), *line, "type"));
            });
        }
    }

    fn expr(&mut self, e: &'a Expr, locals: &HashSet<String>) -> bool {
        match e {
            // A parameter's type is a reference, as an annotation is.
            Expr::Lambda { params, .. } => {
                for p in params {
                    if let Some(t) = &p.ty {
                        type_heads(t, &mut |n| {
                            self.out.push((n.to_string().into(), p.line, "type"));
                        });
                    }
                }
            }
            // Method sugar `ns.f(x)` parses as callee `f` with the namespace as
            // first argument. When the receiver names one of the module's
            // namespaces, record the dotted spelling, not a bare `f`.
            Expr::Call {
                form,
                given: _,
                mark: _,
                name,
                args,
                line,
                type_args: _,
                id: _,
            } => {
                if let CallForm::Protocol(p) = form {
                    self.out.push((p.as_str().into(), *line, "protocol"));
                }
                let mut sugar = false;
                if let Some(Expr::Var { name: recv, .. }) = args.first() {
                    sugar = !locals.contains(recv) && self.ns.contains(recv);
                }
                if sugar {
                    if let Some(Expr::Var { name: recv, .. }) = args.first() {
                        self.out
                            .push((format!("{recv}.{name}").into(), *line, "function"));
                    }
                } else if !locals.contains(name) {
                    let noun = match form {
                        CallForm::Method => "method",
                        CallForm::Static(_) => STATIC,
                        _ => "function",
                    };
                    self.out.push((name.into(), *line, noun));
                    // `f(x)` is also how method sugar `x.f()` arrives. For
                    // `program_ref_kinds`, count it, so a name seen only here is
                    // told apart from one also used as a variable, a type or a
                    // zero-argument call, none of which can be method dispatch.
                    if let Some(amb) = self.amb.as_mut().filter(|_| !args.is_empty()) {
                        *amb.entry(name.clone()).or_default() += 1;
                    }
                }
            }
            Expr::StructLit { name, line, .. } | Expr::TryConstruct { name, line, .. } => {
                if !locals.contains(name) && name != TUPLE {
                    self.out.push((name.into(), *line, "type"));
                }
            }
            Expr::Var { name, line, id: _ } => {
                if !locals.contains(name) {
                    self.out.push((name.into(), *line, "name"));
                }
            }
            Expr::Binary {
                op: BinOp::Match,
                rhs,
                line,
                ..
            } if backtracking(rhs) => {
                self.out
                    .push((crate::gen::REGEX_ISLAND.into(), *line, "operator"));
            }
            _ => {}
        }
        true
    }

    fn arm(&mut self, a: &'a MatchArm, line: usize, locals: &HashSet<String>) {
        // The variant constructor is a reference; its binds are new locals. The
        // four built-in sum names have no declaration.
        if let Some(v) = a.pattern.case() {
            if !locals.contains(v) && !is_sum_arm(v) && v != TUPLE {
                self.out.push((v.into(), line, "variant"));
            }
        }
    }
}

/// Whether `e` is a pattern literal that [`crate::regex::backtracks`].
fn backtracking(e: &Expr) -> bool {
    matches!(e, Expr::Str(p, _) if crate::regex::backtracks(p))
}

// Alias reference rewriting: every reference to an alias `Y` becomes
// the decl name it stands for, in each module's copy before flattening, so the
// passes after the link never see aliases. The LSP indexes the unlinked root,
// so hover still sees `Y`.

/// The program-wide symbol `original` names in module `target` once every
/// rename apart is decided; `original` itself when no rule renamed it.
fn resolved_name(renames: &Renames, target: &str, original: &str) -> String {
    let linked = renames.get(target).and_then(|r| r.get(original));
    linked.map_or_else(|| original.to_string(), String::clone)
}

/// The name `n` has after the first of `renames` that holds it.
fn linked<'a>(renames: [Option<&'a HashMap<String, String>>; 2], n: &'a str) -> &'a str {
    let mut held = renames.into_iter().flatten().filter_map(|r| r.get(n));
    held.next().map_or(n, String::as_str)
}

/// What the names a module writes become once linked.
struct Links<'a> {
    /// The module's namespaces, by the module each names.
    binds: &'a [(String, String)],
    all: &'a Renames,
    /// The module's own [`linked`] renames.
    renames: [Option<&'a HashMap<String, String>>; 2],
}

impl<'a> Links<'a> {
    /// The linked name of `n`. One a namespace leads, `lib.Meter`, is what its
    /// module's declaration is renamed to.
    fn name<'n>(&self, n: &'n str) -> &'n str
    where
        'a: 'n,
    {
        let through = n.split_once('.').and_then(|(ns, member)| {
            let (_, target) = self.binds.iter().find(|(b, _)| b == ns)?;
            Some(linked([self.all.get(target), None], member))
        });
        through.unwrap_or_else(|| linked(self.renames, n))
    }

    /// [`Links::name`] of a type key.
    fn key<'n>(&self, key: Cow<'n, str>) -> Cow<'n, str>
    where
        'a: 'n,
    {
        match key {
            Cow::Borrowed(k) => self.name(k).into(),
            Cow::Owned(k) => self.name(&k).to_string().into(),
        }
    }
}

/// The renames of the link, by declaring module: original name -> linked name.
/// Keyed by module first, so a lookup allocates no key.
type Renames = HashMap<String, HashMap<String, String>>;

/// Every name a module's imports bring into scope: the alias where one is
/// written, the declaration's own name otherwise.
fn import_locals(p: &Program) -> HashSet<&str> {
    p.imports
        .iter()
        .flat_map(|imp| imp.names.iter())
        .map(|n| n.local())
        .collect()
}

/// The namespace names module `key` binds; passes 3 and 4 guard their
/// rewrites with them.
fn ns_names_of(binds: &HashMap<String, Vec<(String, String)>>, key: &str) -> HashSet<String> {
    binds
        .get(key)
        .into_iter()
        .flatten()
        .map(|(n, _)| n.clone())
        .collect()
}

/// Renames `n` in place through `map`. A name the map lacks keeps its spelling
/// and allocates nothing: every reference of every module passes here.
fn ren(map: &HashMap<String, String>, n: &mut String) {
    if let Some(r) = map.get(n.as_str()) {
        n.clone_from(r);
    }
}

/// Rewrites every referenced type name in `ty` through `map`.
fn rewrite_type(ty: &mut Type, map: &HashMap<String, String>) {
    type_heads_mut(ty, &mut |n| {
        if let Some(r) = map.get(n.as_str()) {
            *n = crate::lexer::shared(r);
        }
    });
}

/// Rewrites every reference to a declaration name in `p` through `map`.
///
/// Generated source spells the injected module's reserved names as `VyrnRt_`
/// placeholders, because a `$` does not lex, and this pass folds them back.
pub(crate) fn rewrite_names(p: &mut Program, map: &HashMap<String, String>) {
    let none = &HashSet::new();
    let rn = &mut Renamer {
        map,
        ns: none,
        arms: None,
        theorems: none,
    };
    rewrite_module_refs(p, rn);
}

/// What decides whether a pattern or a bound follows a rename. A
/// pattern names a union's record or a case of a union every module sees
/// ([`is_ambient_arm`]), and its module may see a type of a case's name that no
/// union holds.
struct Arms {
    /// The linked names of the types the declared unions name, where a map
    /// renames a type named like a case every module sees.
    members: HashSet<String>,
    /// The linked names of the declarations that share a prelude protocol's name
    /// and are neither a protocol nor a constant's kind: a bound of that name
    /// means the prelude's.
    no_protocols: HashSet<String>,
}

impl Arms {
    fn of(
        modules: &[Module],
        rewrites: &HashMap<String, HashMap<String, String>>,
        foreign_renames: &Renames,
        no_protocols: HashSet<String>,
    ) -> Arms {
        let mut names = (rewrites.values().chain(foreign_renames.values())).flat_map(HashMap::keys);
        let asked = names.any(|n| is_ambient_arm(n));
        let mut members = HashSet::new();
        for m in modules.iter().filter(|_| asked) {
            let renames = [rewrites.get(&m.key), foreign_renames.get(&m.key)];
            let linked_name = |n: &str| match n.split_once('.') {
                Some((ns, member)) => {
                    let mut imports = m.program.imports.iter().zip(&m.import_targets);
                    let of = imports.find(|(i, _)| i.namespace.as_deref() == Some(ns));
                    let target = of.map_or("", |(_, target)| target.as_str());
                    resolved_name(foreign_renames, target, member)
                }
                None => linked(renames, n).to_string(),
            };
            for t in m.program.type_decls.iter().filter(|t| !is_injected(t)) {
                crate::types::walk_type(&t.base, &mut |t| {
                    if let Type::Union(ms) = t {
                        let names = ms.iter().filter_map(crate::types::decl_name);
                        members.extend(names.map(linked_name));
                    }
                });
            }
        }
        Arms {
            members,
            no_protocols,
        }
    }

    /// Whether a pattern written `name` follows its rename to `linked`.
    fn follows(&self, name: &str, linked: &str) -> bool {
        self.members.contains(linked) || !is_ambient_arm(name)
    }
}

/// The reference renamer at each site of [`body_scope_descent`].
struct Renamer<'a> {
    map: &'a HashMap<String, String>,
    /// The module's namespace-binding names. A call whose receiver is
    /// a bare namespace (`ns.member(..)`) is a namespace member reference that
    /// pass 5 owns, so its call name is left alone; renaming it would turn
    /// `ns.member` into `ns.renamed` before pass 5 resolves it.
    ns: &'a HashSet<String>,
    /// The renames a pattern follows; `None` where it follows each, because the
    /// map holds no type a pattern could spell.
    arms: Option<&'a Arms>,
    /// The theorems the module's imports bind, which a tactic cites as
    /// written.
    theorems: &'a HashSet<String>,
}

/// The name `map` gives the function `name`; a short function's
/// ([`crate::ast::short_name`]) is made of its full one's.
fn renamed<'a>(map: &'a HashMap<String, String>, name: &str) -> Option<Cow<'a, str>> {
    if let Some(m) = map.get(name) {
        return Some(Cow::Borrowed(m));
    }
    let full = crate::ast::full_name(name)?;
    Some(Cow::Owned(map.get(full)?.clone() + &name[full.len()..]))
}

/// Renames the calls of a clause and their type arguments through the map,
/// as [`Renamer`] renames a body's: a clause calls a predicate by the name
/// its module wrote. Its names are parameters, `value` and locals, which no
/// map renames.
struct ClauseCalls<'a>(&'a HashMap<String, String>);

impl BodyVisitMut for ClauseCalls<'_> {
    fn expr(&mut self, e: &mut Expr, _: &HashSet<String>) -> bool {
        let map = self.0;
        let mut swap = |n: &mut Name| {
            if let Some(m) = map.get(n.as_str()) {
                *n = m.into();
            }
        };
        e.types_mut().for_each(|t| type_heads_mut(t, &mut swap));
        if let Expr::Call { name, form, .. } = e {
            if let Some(m) = map.get(name.as_str()).filter(|_| *form == CallForm::Plain) {
                name.clone_from(m);
            }
        }
        true
    }
}

impl BodyVisitMut for Renamer<'_> {
    // A local matters only where it shadows a name the map renames.
    fn shadows(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }

    fn stmt(&mut self, s: &mut Stmt, locals: &HashSet<String>) {
        if let Stmt::Let {
            clause: Some(c), ..
        }
        | Stmt::While {
            invariant: Some(c), ..
        } = s
        {
            body_expr_mut(c, locals, &mut ClauseCalls(self.map));
        }
        match s {
            Stmt::Let { ty: Some(t), .. } => rewrite_type(t, self.map),
            // An assignment target is a reference too: module state
            // is a top-level decl, so a rename reaches `g = v` as it reaches reads
            // of `g`. A local of that name is not the decl. `drop g` names a
            // binding the same way.
            Stmt::Assign { name, .. } | Stmt::Store { name, .. } | Stmt::Drop { name, .. } => {
                if !locals.contains(name) {
                    ren(self.map, name);
                }
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &mut Expr, locals: &HashSet<String>) -> bool {
        // A type argument is renamed too: `fromJson<Pt>(s)` names a type
        // this module may have renamed for privacy.
        for t in e.types_mut() {
            rewrite_type(t, self.map);
        }
        match e {
            Expr::Call {
                name, args, form, ..
            } => {
                if let CallForm::Protocol(p) = form {
                    self.protocol(p);
                }
                // `x.f(..)` and `T.f(..)` never call the function `f`, so no rename of it
                // applies.
                let ns_receiver =
                    matches!(args.first(), Some(Expr::Var { name: h, .. }) if self.ns.contains(h));
                if !ns_receiver && *form == CallForm::Plain && !locals.contains(name) {
                    if let Some(r) = renamed(self.map, name) {
                        r.as_ref().clone_into(name);
                    }
                }
            }
            Expr::TryConstruct { name, .. }
            | Expr::StructLit { name, .. }
            | Expr::Var { name, .. } => {
                if !locals.contains(name) {
                    ren(self.map, name);
                }
            }
            _ => {}
        }
        true
    }

    fn arm(&mut self, a: &mut MatchArm, _line: usize, _locals: &HashSet<String>) {
        // A `match` arm always constructs; it is never a declaration reference.
        if let Some(v) = a.pattern.case_mut() {
            self.rename_variant(v);
        }
    }
}

impl Renamer<'_> {
    /// Renames a name that stands where only a protocol may.
    fn protocol<N: AsRef<str> + From<String>>(&self, p: &mut N) {
        let linked = self.map.get(p.as_ref());
        let hidden = |r: &&String| self.arms.is_some_and(|a| a.no_protocols.contains(*r));
        if let Some(r) = linked.filter(|r| !hidden(r)) {
            *p = r.clone().into();
        }
    }

    fn rename_variant(&self, v: &mut String) {
        let renamed = self.map.get(v.as_str());
        let renamed = renamed.filter(|r| self.arms.is_none_or(|a| a.follows(v, r)));
        if let Some(r) = renamed {
            v.clone_from(r);
        }
    }
}

/// Rewrites one function's signature types and body references through `map`.
/// The params seed the local set, so a param or `let` that shadows a renamed
/// decl keeps naming the local.
fn rewrite_function(f: &mut Function, rn: &mut Renamer) {
    for p in &mut f.params {
        rewrite_type(&mut p.ty, rn.map);
    }
    rewrite_type(&mut f.ret, rn.map);
    // A `<T: P>` bound naming an aliased protocol resolves through `map` too.
    for bounds in f.type_bounds.values_mut() {
        for b in bounds.iter_mut() {
            rn.protocol(&mut b.protocol);
        }
    }
    for t in f.type_bounds.types_mut() {
        rewrite_type(t, rn.map);
    }
    let clauses = (f.params.iter_mut()).filter_map(|p| p.clause.as_mut());
    for c in clauses.chain(f.ret_clause.as_mut()) {
        body_expr_mut(c, &HashSet::new(), &mut ClauseCalls(rn.map));
    }
    for a in &mut f.annotations {
        body_expr_mut(&mut a.expr, &HashSet::new(), rn);
    }
    let mut locals: HashSet<String> = (f.params.iter())
        .filter(|p| rn.shadows(&p.name))
        .map(|p| p.name.to_string())
        .collect();
    if let Some(b) = f.body.written_mut() {
        body_block_mut(b, &mut locals, rn);
    }
}

/// Whether a claim or a tactic of `p` names `name`, which none of its
/// theorems' parameters or own names is.
fn proofs_name(p: &Program, name: &str) -> bool {
    let own = p.theorems.iter().chain(&p.lemmas);
    let mut own =
        own.flat_map(|t| std::iter::once(&t.name).chain(t.params.iter().map(|p| &p.name)));
    let mut found = false;
    for e in crate::movecheck::proof_exprs(p) {
        body_expr(e, &HashSet::new(), &mut Named(name, &mut found));
    }
    found && !own.any(|n| n.as_str() == name)
}

/// Whether an expression names a declaration `0` outside a local's scope.
struct Named<'a>(&'a str, &'a mut bool);

impl BodyVisit<'_> for Named<'_> {
    fn expr(&mut self, e: &Expr, locals: &HashSet<String>) -> bool {
        if let Expr::Var { name, .. } | Expr::Call { name, .. } = e {
            *self.1 |= name == self.0 && !locals.contains(name);
        }
        true
    }
}

/// What a pass over a module's references does at a theorem's.
trait TheoremRefs: BodyVisitMut {
    fn ty(&mut self, t: &mut Type);
    fn bound(&mut self, b: &mut String, line: usize);
    fn ctor(&mut self, c: &mut String);
}

impl TheoremRefs for Renamer<'_> {
    fn ty(&mut self, t: &mut Type) {
        rewrite_type(t, self.map);
    }

    fn bound(&mut self, b: &mut String, _line: usize) {
        self.protocol(b);
    }

    fn ctor(&mut self, c: &mut String) {
        self.rename_variant(c);
    }
}

impl TheoremRefs for NsResolver<'_> {
    fn ty(&mut self, t: &mut Type) {
        self.rewrite_type(t);
    }

    fn bound(&mut self, b: &mut String, line: usize) {
        self.resolve_bound(b, line);
    }

    fn ctor(&mut self, _: &mut String) {}
}

/// Walks the references of `p`'s theorems with `v`: each one's parameter
/// types, bounds and claim, and its tactics', an impl's proofs and a protocol's
/// statements included. A theorem is no declaration of the flat namespace, so a
/// tactic's name that is a theorem's, the module's own or one of `imported`,
/// stays as written.
fn theorems_mut<V: TheoremRefs>(p: &mut Program, imported: &HashSet<String>, v: &mut V) {
    let every = || p.theorems.iter().chain(&p.lemmas);
    let proofs = p.impls.iter().any(|i| !i.proofs.is_empty());
    let laws = p.protocols.iter().any(|p| !p.theorems.is_empty());
    if every().next().is_none() && !proofs && !laws {
        return;
    }
    let cited: HashSet<String> = (every().map(|t| t.name.to_string()))
        .chain(imported.iter().cloned())
        .collect();
    let laws = p.protocols.iter_mut().flat_map(|p| &mut p.theorems);
    for t in p.theorems.iter_mut().chain(&mut p.lemmas).chain(laws) {
        for pm in &mut t.params {
            v.ty(&mut pm.ty);
        }
        for bounds in t.type_bounds.values_mut() {
            for b in bounds.iter_mut() {
                v.bound(&mut b.protocol, t.line);
                (b.fixes.iter_mut().filter_map(|(_, t)| t.ty_mut())).for_each(|t| v.ty(t));
            }
        }
        let params: HashSet<String> = t.params.iter().map(|p| p.name.to_string()).collect();
        body_expr_mut(&mut t.claim, &params, v);
        let mut locals = cited.clone();
        locals.extend(params);
        tactics_mut(&mut t.tactics, &locals, v);
    }
    for q in p.impls.iter_mut().flat_map(|i| &mut i.proofs) {
        tactics_mut(&mut q.tactics, &cited, v);
    }
}

/// Walks what `tactics` name with `v`. A name an `intro` or an arm binds is a
/// local from there on.
fn tactics_mut<V: TheoremRefs>(
    tactics: &mut [crate::ast::TacticAt],
    locals: &HashSet<String>,
    v: &mut V,
) {
    use crate::ast::Tactic;
    let mut locals = locals.clone();
    for t in tactics {
        match &mut t.tactic {
            Tactic::Intro(names) => locals.extend(names.iter().cloned()),
            Tactic::Exact(e) | Tactic::Apply(e) => body_expr_mut(e, &locals, v),
            Tactic::Rw(es) | Tactic::Simp(es) => {
                es.iter_mut().for_each(|e| body_expr_mut(e, &locals, v))
            }
            Tactic::Cases(e, arms) => {
                body_expr_mut(e, &locals, v);
                arms_mut(arms, &locals, v);
            }
            Tactic::Induction(_, arms) => arms_mut(arms, &locals, v),
            Tactic::Ring
            | Tactic::Rfl
            | Tactic::Omega
            | Tactic::Bounds
            | Tactic::Decide
            | Tactic::Turns => {}
        }
    }
}

fn arms_mut<V: TheoremRefs>(
    arms: &mut [crate::ast::TacticArm],
    locals: &HashSet<String>,
    v: &mut V,
) {
    for a in arms {
        v.ctor(&mut a.ctor);
        let mut inner = locals.clone();
        inner.extend(a.names.iter().cloned());
        tactics_mut(&mut a.tactics, &inner, v);
    }
}

/// Rewrites every reference (types, calls, variables, bounds) in one module
/// through `map`. Declaration names stay; [`rename_decls_in_module`] renames
/// those. `ns` is the module's namespace-binding names (see [`Renamer`]).
fn rewrite_module_refs(p: &mut Program, rn: &mut Renamer) {
    let map = rn.map;
    if map.is_empty() {
        return;
    }
    theorems_mut(p, rn.theorems, rn);
    for f in &mut p.functions {
        rewrite_function(f, rn);
    }
    for im in &mut p.impls {
        im.protocols_mut().for_each(|p| rn.protocol(p));
        im.types_mut().for_each(|t| rewrite_type(t, map));
        for m in &mut im.methods {
            rewrite_function(m, rn);
        }
        // A `place` projection is never flattened into `Program::functions`, so
        // its body needs its own walk.
        for pl in &mut im.places {
            rewrite_function(pl, rn);
        }
    }
    // The prelude's types name each other, whatever the module calls its own.
    for t in p.type_decls.iter_mut().filter(|t| !is_injected(t)) {
        t.types_mut().for_each(|t| rewrite_type(t, map));
        for b in t.type_bounds.values_mut().flatten() {
            rn.protocol(&mut b.protocol);
        }
        for tp in &mut t.type_params {
            if let Some(kind) = &mut tp.refined {
                rn.protocol(kind);
            }
            if let Kind::Value(ty) = &mut tp.kind {
                rewrite_type(ty, map);
            }
        }
        // A refinement predicate and an annotation have no locals of their own.
        let anns = t.annotations.iter_mut().map(|a| &mut a.expr);
        for e in t
            .predicate
            .as_deref_mut()
            .into_iter()
            .chain(&mut t.limit)
            .chain(anns)
        {
            body_expr_mut(e, &HashSet::new(), rn);
        }
    }
    for g in &mut p.globals {
        if let Some(t) = &mut g.ty {
            rewrite_type(t, map);
        }
        // A global initializer runs at module-state init: no locals in scope.
        body_expr_mut(&mut g.init, &HashSet::new(), rn);
    }
    for pr in &mut p.protocols {
        pr.bounds_mut().for_each(|b| {
            rn.protocol(b);
        });
        pr.types_mut().for_each(|t| rewrite_type(t, map));
    }
    // A contract member's types name declarations too.
    for c in &mut p.contracts {
        for m in &mut c.members {
            match &mut m.kind {
                crate::ast::ContractMemberKind::Value { ty, default } => {
                    rewrite_type(ty, map);
                    if let Some(d) = default {
                        body_expr_mut(d, &HashSet::new(), rn);
                    }
                }
                crate::ast::ContractMemberKind::Fn {
                    params,
                    ret,
                    default,
                    ..
                } => {
                    for t in params {
                        rewrite_type(t, map);
                    }
                    rewrite_type(ret, map);
                    if let Some(d) = default {
                        body_expr_mut(d, &HashSet::new(), rn);
                    }
                }
            }
        }
    }
    for t in &mut p.tests {
        body_block_mut(&mut t.body, &mut HashSet::new(), rn);
    }
    for b in &mut p.benches {
        body_block_mut(&mut b.body, &mut HashSet::new(), rn);
    }
}

// Every reference name (types, callees, variables, variants) in a module's
// declarations, for the check that an aliased import's original is not
// used directly. Bodies are scanned scope-aware, so a local does not count as a
// reference; type positions always count.
fn program_ref_names(p: &Program) -> HashSet<String> {
    program_ref_kinds(p, false).0
}

/// [`program_ref_names`], plus the names whose every occurrence is an
/// argument-bearing call callee (only with `split_ambiguous`): those may be
/// method dispatch, and nothing else about them proves otherwise.
fn program_ref_kinds(p: &Program, split_ambiguous: bool) -> (HashSet<String>, HashSet<String>) {
    enum Scoped<'a> {
        Block(&'a Block),
        Expr(&'a Expr),
    }
    // Only the first mention of a name allocates.
    fn mention(n: &str, out: &mut HashSet<String>, totals: &mut HashMap<String, usize>) {
        match totals.get_mut(n) {
            Some(count) => *count += 1,
            None => {
                totals.insert(n.to_string(), 1);
                out.insert(n.to_string());
            }
        }
    }
    let mut out: HashSet<String> = HashSet::new();
    let mut totals: HashMap<String, usize> = HashMap::new();
    let ns: HashSet<String> = p
        .imports
        .iter()
        .filter_map(|i| i.namespace.clone())
        .collect();
    let mut amb: HashMap<String, usize> = HashMap::new();
    let mut add_scoped = |b: Scoped,
                          params: &mut dyn Iterator<Item = String>,
                          out: &mut HashSet<String>,
                          totals: &mut HashMap<String, usize>| {
        let mut locals: HashSet<String> = params.collect();
        let mut v = RefNames {
            out: Vec::new(),
            ns: &ns,
            amb: split_ambiguous.then_some(&mut amb),
        };
        match b {
            Scoped::Block(b) => body_block(b, &mut locals, &mut v),
            Scoped::Expr(e) => body_expr(e, &locals, &mut v),
        }
        for (n, ..) in v.out {
            mention(&n, out, totals);
        }
    };
    let add_type = |t: &Type, out: &mut HashSet<String>, totals: &mut HashMap<String, usize>| {
        type_heads(t, &mut |n| mention(n, out, totals));
    };
    for f in &p.functions {
        for pm in &f.params {
            add_type(&pm.ty, &mut out, &mut totals);
        }
        add_type(&f.ret, &mut out, &mut totals);
        for t in f.type_bounds.types() {
            add_type(t, &mut out, &mut totals);
        }
        if let Some(b) = f.body.written() {
            add_scoped(
                Scoped::Block(b),
                &mut f.params.iter().map(|p| p.name.to_string()),
                &mut out,
                &mut totals,
            );
        }
    }
    for im in &p.impls {
        *totals.entry(im.protocol.clone()).or_default() += 1;
        out.insert(im.protocol.clone());
        add_type(&im.ty, &mut out, &mut totals);
        for m in &im.methods {
            for pm in &m.params {
                add_type(&pm.ty, &mut out, &mut totals);
            }
            add_type(&m.ret, &mut out, &mut totals);
            add_scoped(
                Scoped::Block(m.body.written().expect("an impl method is written")),
                &mut m.params.iter().map(|p| p.name.to_string()),
                &mut out,
                &mut totals,
            );
        }
        // A `place` projection is never flattened, so its references need their
        // own walk.
        for pl in &im.places {
            for pm in &pl.params {
                add_type(&pm.ty, &mut out, &mut totals);
            }
            add_type(&pl.ret, &mut out, &mut totals);
            add_scoped(
                Scoped::Block(pl.body.written().expect("a projection is written")),
                &mut pl.params.iter().map(|p| p.name.to_string()),
                &mut out,
                &mut totals,
            );
        }
    }
    for t in &p.type_decls {
        add_type(&t.base, &mut out, &mut totals);
        if let Some(holds) = t.predicate.as_deref() {
            let binds = crate::types::predicate_binds(t).into_iter();
            add_scoped(
                Scoped::Expr(holds),
                &mut binds.map(|(n, ..)| n),
                &mut out,
                &mut totals,
            );
        }
    }
    for g in &p.globals {
        if let Some(t) = &g.ty {
            add_type(t, &mut out, &mut totals);
        }
        add_scoped(
            Scoped::Expr(&g.init),
            &mut std::iter::empty(),
            &mut out,
            &mut totals,
        );
    }
    for t in &p.tests {
        add_scoped(
            Scoped::Block(&t.body),
            &mut std::iter::empty(),
            &mut out,
            &mut totals,
        );
    }
    for b in &p.benches {
        add_scoped(
            Scoped::Block(&b.body),
            &mut std::iter::empty(),
            &mut out,
            &mut totals,
        );
    }
    // Ambiguity-only names stay in `out`: the hidden-original check
    // must still fire for a name that is not a protocol method. The one caller
    // with the method surface applies the narrower skip itself.
    let mut ambiguous_only = HashSet::new();
    if split_ambiguous {
        for (n, c) in amb {
            if totals.get(&n).copied() == Some(c) {
                ambiguous_only.insert(n);
            }
        }
    }
    (out, ambiguous_only)
}

/// Applies every rename in `map` to module `p`: its top-level declarations and
/// its own references to them. It frees a foreign name for a co-naming
/// importer's stub and gives an injected runtime module its reserved
/// spellings.
///
/// One walk per module, not per rename: `std/runtime` is in every program, and a
/// walk per declaration is quadratic in it. One walk gives the same answer
/// because renames cannot chain: a reserved spelling holds a `$` and a minted
/// one a `__fromN`, and no declared name holds either.
fn rename_decls_in_module(
    p: &mut Program,
    map: &HashMap<String, String>,
    ns: &HashSet<String>,
    arms: &Arms,
    theorems: &HashSet<String>,
) {
    for t in p.type_decls.iter_mut().filter(|t| !is_injected(t)) {
        if let Some(r) = map.get(&t.name) {
            t.written = Some(std::mem::replace(&mut t.name, r.clone()));
        }
    }
    for f in &mut p.functions {
        if let Some(r) = renamed(map, &f.name) {
            f.name = r.as_ref().into();
        }
    }
    for pr in &mut p.protocols {
        ren(map, &mut pr.name);
    }
    for c in &mut p.contracts {
        ren(map, &mut c.name);
    }
    for g in &mut p.globals {
        ren(map, &mut g.name);
    }
    let rn = &mut Renamer {
        map,
        ns,
        arms: Some(arms),
        theorems,
    };
    rewrite_module_refs(p, rn);
}

mod ahead;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_normalizes_lexically() {
        for (path, want) in [
            ("a/./b//c", "a/b/c"),
            ("a/b/../../c", "c"),
            ("a/../../b", "../b"),
            ("/a/../..", "/.."),
            ("N:\\x\\..\\y", "N:/y"),
            ("//?/D:/x/", "D:/x"),
            ("", ""),
        ] {
            assert_eq!(normalize(path), want, "{path}");
        }
    }

    // Tests of this module's internals only. A test that runs a linked program
    // needs the driver's engine, and a dev-dependency on `vyrn-cli` would build a
    // second copy of this crate, so those tests live in `tests/loader_run.rs`.

    /// A verbatim path, as `canonicalize` spells one on Windows, keys the
    /// same module as its plain spelling, so a std module under it keeps its
    /// `std/` specifier.
    #[test]
    fn a_verbatim_path_keys_its_plain_module() {
        let key = r"\\?\D:\a\vyrn\std\logic.vyrn";
        assert_eq!(normalize(key), "D:/a/vyrn/std/logic.vyrn");
        assert_eq!(
            import_specifier("", key, Some("D:/a/vyrn/std")),
            "std/logic"
        );
        let root = r"\\?\D:\a\vyrn\std";
        assert_eq!(
            import_specifier("", "D:/a/vyrn/std/logic/lawful-equality.vyrn", Some(root)),
            "std/logic/lawful-equality"
        );
    }

    /// The walk of [`drop_audit`] lists the statements that hold a block, so a call of a hook in
    /// another place would stay and be emitted in every program.
    #[test]
    fn no_body_of_the_runtime_keeps_an_audit_call() {
        let source = include_str!("../../../std/runtime.vyrn");
        let mut program = crate::parser::parse(lexer::lex(source).unwrap()).unwrap();
        let hooks = |b: &Block| {
            let mut n = 0;
            crate::ast::each_expr(b, &mut |e| {
                n += usize::from(
                    matches!(e, Expr::Call { name, .. } if name.starts_with(AUDIT_HOOKS)),
                );
                true
            });
            n
        };
        let bodies = program.functions.iter_mut();
        let (mut before, mut after) = (0, 0);
        for b in bodies.filter_map(|f| f.body.written_mut()) {
            before += hooks(b);
            drop_audit(b);
            after += hooks(b);
        }
        assert!(before > 0, "std/runtime calls no audit hook");
        assert_eq!(after, 0);
    }

    /// A torn key would tag entries no other process trusts, for this process's life.
    #[test]
    fn a_key_file_caught_mid_write_is_not_a_key() {
        let path = std::env::temp_dir().join(format!("vyrn-key-{}", std::process::id()));
        let key = fresh_secret();
        std::fs::write(&path, &key[..40]).unwrap();
        assert_eq!(read_secret(&path), None);
        std::fs::write(&path, &key).unwrap();
        assert_eq!(read_secret(&path), Some(key));
        let _ = std::fs::remove_file(&path);
    }

    fn opts() -> LoadOptions {
        LoadOptions {
            std_root: Some("std".into()),
            ..Default::default()
        }
    }

    /// `Int64.parse(s)` names its type, so it links no other home that has a
    /// `parse`. A local of the name is a value of its own type.
    #[test]
    fn a_call_on_a_type_word_reaches_that_type() {
        let key = |body: &str| {
            let text = format!("fn f(s: String) {{ {body} }}");
            let (program, errors) = parser::parse_accum(crate::lexer::lex(&text).unwrap());
            assert!(errors.is_empty(), "{body}");
            let f = &program.functions[0];
            let b = f.body.written().unwrap();
            let mut key = None;
            crate::ast::each_expr(b, &mut |e| {
                if let Expr::Call { args, .. } = e {
                    key = Keys::default().receiver(&f.params, b, &args[0]);
                }
                true
            });
            key
        };
        assert_eq!(key("Int64.parse(s)").as_deref(), Some("Int64"));
        assert_eq!(key("Float32.parse(s)").as_deref(), Some("Float32"));
        assert_eq!(
            key("let Int64 = \"\" Int64.parse()").as_deref(),
            Some("String")
        );
        assert_eq!(key("Other.parse(s)"), None);
    }

    #[test]
    fn a_call_past_the_cap_counts_the_outputs_that_wrote_its_caller() {
        let deep = |depth| LoadOptions {
            nest: Nest {
                depth,
                ..Nest::default()
            },
            ..opts()
        };
        let caller = "generated by g(1)\u{1f}generated by g(0)\u{1f}main.vyrn";
        assert!(generator_opts(&deep(GEN_DEPTH_MAX - 4), caller).is_ok());
        let Err(refused) = generator_opts(&deep(GEN_DEPTH_MAX - 3), caller) else {
            panic!("a call at the cap was let through")
        };
        assert!(refused.render().contains("nest more than 32 deep"));
    }

    #[test]
    fn a_cut_test_takes_its_annotations_along() {
        let cut = |src: &str| cut_tests(src.to_string()).unwrap();
        let src = "@Kept\ntype A = Int64\n/// Why.\n@Fails\n@t.Slow({ n: [1] })\n/// More.\n\
            test \"x\" { f({ }) }\n@Bare test \"y\" {}\nfn g() {}\n";
        assert_eq!(cut(src), "@Kept\ntype A = Int64\n\n\n\n\n\n\nfn g() {}\n");
    }

    /// A code quote in an unreached body costs no parse at load; a template
    /// in its hole still does, because it desugars to `@str`.
    #[test]
    fn a_code_quote_mentions_only_what_its_holes_mention() {
        let mentions = |src: &str| mentions_runtime(&lexer::lex(src).unwrap());
        assert!(!mentions(r#"return vyrn"let \{a} = f(\{b})""#));
        assert!(mentions(r#"return vyrn"let \{a} = \{toJson(b)}""#));
        assert!(mentions(r#"return vyrn"let x = \{name("v\{n}")}""#));
        assert!(mentions(r#"return "let \{a}""#));
    }

    /// A result of `source` alone, as a cache entry holds it.
    fn text(source: &str) -> Written {
        Written {
            source: source.to_string(),
            ..Written::default()
        }
    }

    #[test]
    fn a_cache_entry_from_an_older_format_misses_instead_of_being_misread() {
        // A `v1` entry cannot say whether a missing file has since appeared, a
        // `v2` entry is not authenticated, a `v3` entry has no span table, and a
        // `v5` entry has no stamps. All miss.
        let key = "k";
        let inputs = [("data/a.txt".to_string(), "deadbeef".to_string())];
        let output = text("export fn n() -> Int64 { return 1 }");
        let current = render_cache_entry(
            key,
            &inputs,
            &Stamps::new(),
            None,
            &output,
            &Roots::default(),
        )
        .unwrap();
        assert!(read_cache_entry(key, &current, &Roots::default(), None).is_some());
        let body = "1\ndata/a.txt\tdeadbeef\n0\n0\nx";
        let v5 = format!("v5 {} {body}", entry_tag(key, body));
        for older in [
            v5.as_str(),
            "v4 tag 1\ndata/a.txt\tdeadbeef\n-\nx",
            "v3 tag 1\ndata/a.txt\tdeadbeef\nx",
            "v2 1\ndata/a.txt\tdeadbeef\nx",
            "v1\ndata/a.txt\tdeadbeef\nx",
        ] {
            assert!(
                read_cache_entry(key, older, &Roots::default(), None).is_none(),
                "an entry in an older format must not parse: {older:?}"
            );
        }
    }

    /// A span table, its reports, its grammars, the stamps and the gen fns survive
    /// the cache, a colon in a key or a path and a tab in a report included.
    #[test]
    fn a_cache_entry_keeps_its_span_table() {
        let inputs = [
            ("g.vyrn".to_string(), "deadbeef".to_string()),
            ("d/".to_string(), "feed".to_string()),
        ];
        let stamp = crate::manifest::Stamp("4:1:2:0".to_string());
        let stamps = Stamps::from([("g.vyrn".to_string(), stamp)]);
        let pos = |line, col| Pos { line, col };
        let written = Written {
            source: "import { a } from \"./a\"\nfn f() {}\n".to_string(),
            spans: vec![
                SpanRow {
                    offset: 0,
                    author: Author::File {
                        key: "C:/p/g.vyrn".into(),
                        at: pos(3, 9),
                    },
                    shown: None,
                },
                SpanRow {
                    offset: 24,
                    author: Author::CallSite,
                    shown: Some(Shown {
                        path: "C:/p/in.txt".into(),
                        at: pos(1, 1),
                    }),
                },
            ],
            reports: vec![Report {
                offset: 24,
                line: "warning C:/p/in.txt:1:1 a\tb".to_string(),
            }],
            grammars: vec!["C:/p/a:b.syntax".to_string()],
            islands: vec![Island {
                ty: "FileText".to_string(),
                grammar: "C:/p/a:b.syntax".to_string(),
                start: "file".to_string(),
                names: vec!["FileText".to_string(), "isFile".to_string()],
                decls: "\nexport type FileText = String where isFile(value)\n".to_string(),
            }],
        };
        let gens = vec![
            GenFn {
                name: "mk".into(),
                takes: Arity { least: 0, most: 1 },
                ret: None,
                export_to: ["./a:b.vyrn".into(), "./c.vyrn".into()].into(),
            },
            GenFn {
                name: "bad".into(),
                takes: Arity { least: 0, most: 0 },
                ret: Some("Array<String>".into()),
                export_to: Default::default(),
            },
        ];
        let entry = render_cache_entry(
            "k",
            &inputs,
            &stamps,
            Some(&gens),
            &written,
            &Roots::default(),
        )
        .unwrap();
        let read = read_cache_entry("k", &entry, &Roots::default(), None).unwrap();
        assert_eq!(*read.inputs, inputs);
        assert_eq!(read.stamps, stamps);
        assert_eq!(read.gens, Some(gens));
        assert_eq!(read.written, written);
    }

    /// Two worktrees share a generation: its key and its entry name the std tree
    /// and the project by number, and each load reads its own folders back.
    #[test]
    fn a_shared_entry_reads_back_under_another_folder() {
        let consts = [crate::consteval::ConstVal::Str("./in".into())];
        let opts = DIRS.map(|dir| LoadOptions {
            std_root: Some(format!("{dir}/std")),
            alias_base: Some(format!("{dir}/app")),
            ..Default::default()
        });
        let calls = [0, 1].map(|i| {
            let importer = format!("{}/app/m.vyrn", DIRS[i]);
            gen_call(&importer, &consts, &importer, &opts[i])
        });
        let [one, two] = [0, 1].map(|i| {
            let module = format!("{}/std/g.vyrn", DIRS[i]);
            generator_cache_keys(&module, "mk", &calls[i], &opts[i])
        });
        assert_ne!(one.own, two.own);
        assert_eq!(one.shared, two.shared);
        let key = one.shared.as_deref().unwrap();

        let written = |dir: &str| Written {
            spans: vec![SpanRow {
                offset: 0,
                author: Author::File {
                    key: format!("{dir}/std/g.vyrn").into(),
                    at: Pos { line: 1, col: 1 },
                },
                shown: None,
            }],
            grammars: vec![format!("{dir}/app/a.syntax")],
            ..text("export fn n() -> Int64 { return 1 }")
        };
        let inputs = |dir: &str| [(format!("{dir}/std/g.vyrn"), "deadbeef".to_string())];
        let render = |w: &Written| {
            render_cache_entry(key, &inputs(DIRS[0]), &Stamps::new(), None, w, &one.roots)
        };
        let entry = render(&written(DIRS[0])).unwrap();
        assert!(!entry.contains(DIRS[0]));
        let read = read_cache_entry(key, &entry, &two.roots, None).unwrap();
        assert_eq!(*read.inputs, inputs(DIRS[1]));
        assert_eq!(read.written, written(DIRS[1]));

        // An output or a report that spells the folder is not shared.
        let mut spelled = written(DIRS[0]);
        spelled.source = format!("// {}/app\n", DIRS[0]);
        assert!(render(&spelled).is_none());
        let mut reported = written(DIRS[0]);
        let line = format!("warning {}/app/a.txt:1:1 x", DIRS[0]);
        reported.reports = vec![Report { offset: 0, line }];
        assert!(render(&reported).is_none());
    }

    /// A folder's own name may hold a mark a path starts after.
    #[test]
    fn a_folder_inside_another_folders_name_is_hidden_once() {
        let roots = Roots([Some("/w2".into()), Some("/w:/w2".into())]);
        let hidden = roots.hide("/w:/w2/f:/w2/g").unwrap();
        assert_eq!(hidden, "\u{1}1/f:\u{1}0/g");
        assert_eq!(roots.show(&hidden), "/w:/w2/f:/w2/g");
    }

    /// Two absolute folders of this host.
    const DIRS: [&str; 2] = match cfg!(windows) {
        true => ["C:/w/one", "D:/two"],
        false => ["/w/one", "/two"],
    };

    /// A torn write or a flipped byte reads as a miss, with no panic.
    #[test]
    fn a_damaged_cache_entry_reads_as_a_miss() {
        let inputs = [("data/a.txt".to_string(), "deadbeef".to_string())];
        let output = text("export fn n() -> Int64 { return 1 }");
        let entry = render_cache_entry(
            "k",
            &inputs,
            &Stamps::new(),
            None,
            &output,
            &Roots::default(),
        )
        .unwrap();
        for cut in 0..entry.len() {
            assert!(
                read_cache_entry("k", &entry[..cut], &Roots::default(), None).is_none(),
                "cut at {cut}"
            );
        }
        for at in 0..entry.len() {
            let mut bytes = entry.clone().into_bytes();
            bytes[at] ^= 1;
            let flipped = String::from_utf8(bytes).expect("an ASCII entry");
            assert!(
                read_cache_entry("k", &flipped, &Roots::default(), None).is_none(),
                "byte {at}"
            );
        }
    }

    /// A hit is linked without re-running the generator, so an entry written by
    /// anything but this compiler must not be read back.
    #[test]
    fn a_cache_entry_this_compiler_did_not_write_is_refused() {
        let key = "k";
        let inputs = [("data/a.txt".to_string(), "deadbeef".to_string())];
        let output = text("export fn n() -> Int64 { return 1 }");
        let honest = render_cache_entry(
            key,
            &inputs,
            &Stamps::new(),
            None,
            &output,
            &Roots::default(),
        )
        .unwrap();
        assert!(
            read_cache_entry(key, &honest, &Roots::default(), None).is_some(),
            "the control"
        );

        // An entry declaring zero inputs satisfies `all` vacuously.
        let vacuous = format!(
            "{CACHE_ENTRY_TAG} {} 0\nexport fn n() -> Int64 {{ return 999 }}",
            {
                let body = "0\nexport fn n() -> Int64 { return 999 }";
                entry_tag(key, body)
            }
        );
        assert!(
            read_cache_entry(key, &vacuous, &Roots::default(), None).is_none(),
            "an entry recording no inputs describes no generation"
        );

        // The output swapped under an otherwise honest record.
        let swapped = honest.replace("return 1", "return 999");
        assert!(
            read_cache_entry(key, &swapped, &Roots::default(), None).is_none(),
            "the tag covers the generated source"
        );

        // The recorded inputs rewritten to files that happen to match.
        let relabelled = honest.replace("data/a.txt", "data/z.txt");
        assert!(
            read_cache_entry(key, &relabelled, &Roots::default(), None).is_none(),
            "the tag covers the recorded inputs"
        );

        // A valid entry moved to another lookup key.
        assert!(
            read_cache_entry("other-key", &honest, &Roots::default(), None).is_none(),
            "the tag covers the lookup key"
        );

        // A file in no format at all.
        for junk in ["", "\n", "v3\n", "v3 x y\n", "not an entry at all\n"] {
            assert!(
                read_cache_entry(key, junk, &Roots::default(), None).is_none(),
                "junk: {junk:?}"
            );
        }
    }

    /// An input count off the first line of the file must not size a `Vec`: a
    /// truncated write can make it `usize::MAX`.
    #[test]
    fn an_impossible_input_count_is_a_miss_not_an_abort() {
        let key = "k";
        let body = format!("{}\ndata/a.txt\tdeadbeef\nout", u64::MAX);
        let entry = format!("{CACHE_ENTRY_TAG} {} {body}", entry_tag(key, &body));
        assert!(read_cache_entry(key, &entry, &Roots::default(), None).is_none());
    }

    /// A re-pinned dependency alias misses: the generator's recorded sources
    /// still hash alike, but its imports resolve to another module.
    #[test]
    fn a_repinned_alias_misses_the_generator_output() {
        let pinned = |target: &str| LoadOptions {
            aliases: [("pad".to_string(), target.to_string())].into(),
            ..Default::default()
        };
        let call = gen_call("m.vyrn", &[], "m.vyrn", &LoadOptions::default());
        let key = |o: &LoadOptions| generator_cache_keys("g.vyrn", "mk", &call, o).own;
        assert_ne!(key(&pinned("./a.vyrn")), key(&pinned("./b.vyrn")));
    }
}
