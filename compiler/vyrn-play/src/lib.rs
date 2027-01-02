//! The Vyrn front end as a wasm module for the website's playground:
//! [`play_tokens`] (highlighting with the compiler's classifier, or a grammar's
//! with `syntax.syntax`), [`play_check`] (diagnostics from the real loader, or the
//! grammar loader's) and [`play_compile`] (the bytes
//! `vyrn build --target wasm` writes). [`play_names`], [`play_complete`],
//! [`play_hover`] and [`play_signature`] answer the editor from the analysis
//! `vyrn-lsp` serves, the last three at a 1-based line and char column. [`play_std_exports`],
//! [`play_exports`] and [`play_import`] are what it could import and how, and
//! [`play_references`], [`play_definition`],
//! [`play_rename`], [`play_format`], [`play_main`], [`play_tests`], [`play_test`] and
//! [`play_why`] are its find references, go to definition and rename, `vyrn fmt`, `vyrn test`
//! and `vyrn why`. `site/public/play-worker.js` runs the
//! module with `web/wasi-min.js`; this crate cannot, because it is one. `std/`
//! is embedded by `build.rs`; a relative import reads the project's other tabs
//! ([`Project`]).
//!
//! Calling convention: `input_ptr(n)` reserves `n` bytes to write; an entry
//! point takes the length and returns the result length, and [`play_tokens`] and
//! [`play_check`] take the tab's kind, which [`play_files`] gives, before the text, and
//! every call but [`play_tokens`] and [`play_tests`] takes the [`Project`] after it;
//! `result_ptr()` says where the result is. The result is UTF-8 JSON, or from
//! [`play_compile`] and [`play_test`] a wasm module, told apart by the first byte (`\0asm` against `{`). A memory
//! growth detaches `memory.buffer`, so the page re-reads both pointers after
//! every call.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use vyrn_frontend::ast::Program;
use vyrn_frontend::bodies::{self, Doors};
use vyrn_frontend::classify::{code_runs, Class};
use vyrn_frontend::diagnostics::{Diagnostic, Severity};
use vyrn_frontend::document::{self, Value};
use vyrn_frontend::glyphs;
use vyrn_frontend::hash::sha256_hex;
use vyrn_frontend::imports::{self, Export};
use vyrn_frontend::lexer::{self, Tok};
use vyrn_frontend::loader::{
    import_specifier, is_remote, normalize, LoadOptions, MapResolver, ModuleResolver,
};
use vyrn_frontend::manifest::{
    document_of, language_entry, language_of, languages_of, libraries_of, Language, Lock,
};
use vyrn_frontend::rules::{IntoHole, Rule};
use vyrn_frontend::runs::Act;
use vyrn_frontend::schema::Json;
use vyrn_frontend::symbolmap::same_file;
use vyrn_frontend::symbols::{After, RunNote, ShownGoal};
use vyrn_frontend::{analyze_judged, fmt, parser, prelude, prelude_document, rename};
use vyrn_frontend::{
    analyze_linked, inlay_hints, member_completions, member_context, open_record,
    record_completions, resolve, scope_completions, semantic_tokens, string_context,
    string_literal_completions, type_hint_label, Analysis, Completion, Resolution, SemKind,
    SemToken, Symbol, SymbolKind,
};

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// What each project file said, by its path and its text.
    static PROJECT_FILES: RefCell<HashMap<(String, String), Value>> = RefCell::new(HashMap::new());
}

/// The value of the project file `text` at `path`, read once.
fn project_file(path: &str, text: &str, files: &dyn ModuleResolver) -> Result<Value, String> {
    let key = (path.to_string(), text.to_string());
    if let Some(v) = PROJECT_FILES.with(|all| all.borrow().get(&key).cloned()) {
        return Ok(v);
    }
    vyrn_lower::read_documents();
    let v = document_of(text, path, &options(Default::default()), files)?;
    PROJECT_FILES.with(|all| all.borrow_mut().insert(key, v.clone()));
    Ok(v)
}

/// Reserves `len` bytes of input and returns where to write them.
#[no_mangle]
pub extern "C" fn input_ptr(len: usize) -> *mut u8 {
    INPUT.with(|i| {
        let mut b = i.borrow_mut();
        b.clear();
        b.resize(len, 0);
        b.as_mut_ptr()
    })
}

/// Where the last call's result begins; its length was that call's return value.
#[no_mangle]
pub extern "C" fn result_ptr() -> *const u8 {
    RESULT.with(|r| r.borrow().as_ptr())
}

/// The coloured runs of a tab's text, read as its kind.
#[no_mangle]
pub extern "C" fn play_tokens(kind_len: usize, src_len: usize) -> usize {
    with_kind(kind_len, src_len, 0, |kind, src, _| match kind {
        Kind::Vyrn => tokens_json(src),
        Kind::Syntax => grammar_tokens_json(src),
    })
}

/// The diagnostics of a tab's text, read as its kind in its project.
#[no_mangle]
pub extern "C" fn play_check(kind_len: usize, src_len: usize, project_len: usize) -> usize {
    with_kind(
        kind_len,
        src_len,
        project_len,
        |kind, src, project| match kind {
            Kind::Vyrn => check_json(src, &Project::of(project)),
            Kind::Syntax => grammar_check_json(src),
        },
    )
}

/// The playground's open project: the path of the tab being read and each
/// tab's text by its path, which a relative import or a generator's read
/// resolves to. The page sends it as JSON, `{"path": "a/main.vyrn", "files":
/// {"a/x.syntax": "..."}}`; an empty or malformed one is the one tab
/// `play.vyrn`. `absent` lists the files of a repository whose text the page has
/// not loaded: a call that reads one answers `{"needs": [path]}`, and the page
/// asks again with those texts ([`with_input`]). `packages` holds the remote
/// modules the page fetched, by the sha256 their `vyrn.lock` pins: the text,
/// whose hash the page checked, or `{"error"}`. A call that reads another
/// answers it under `"packages"`, beside `"needs"`; a page that sends no
/// `packages` is not asked.
#[derive(Default, Clone)]
struct Project {
    path: String,
    files: Vec<(String, String)>,
    absent: Vec<String>,
    packages: Option<HashMap<String, Result<String, String>>>,
}

thread_local! {
    /// The absent files this call has read.
    static NEEDS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    /// The packages this call has read and the page has not sent: the URL and
    /// the sha256 of each.
    static UNFETCHED: RefCell<BTreeSet<(String, String)>> = const { RefCell::new(BTreeSet::new()) };
}

/// The project's tabs and `std/`, where an absent file has no text, and the
/// remote modules the lock pins.
struct Files {
    texts: MapResolver,
    absent: HashSet<String>,
    packages: Option<HashMap<String, Result<String, String>>>,
    /// The directory of the root's `vyrn.von`, if it has one.
    project_dir: Option<String>,
}

impl Files {
    /// The text of the remote module `spec`, found as the command line finds it:
    /// the pin, then the vendored copy, then the network, which is the page.
    fn read_remote(&self, spec: &str) -> Result<String, String> {
        let dir = (self.project_dir.as_deref())
            .ok_or_else(|| "remote import outside a vyrn.von project".to_string())?;
        let holds = |path: &str| self.absent.contains(path) || self.texts.0.contains_key(path);
        let path = in_dir(dir, "vyrn.lock");
        let text = match holds(&path) {
            true => self.read(&path)?,
            false => String::new(),
        };
        let lock = Lock::parse(path.into(), &text)?;
        let (url, sha) = lock.pin(spec)?;
        let vendored = in_dir(dir, &format!("vyrn_vendor/sha256/{sha}"));
        if holds(&vendored) {
            let text = self.read(&vendored)?;
            return match sha256_hex(text.as_bytes()) == *sha {
                true => Ok(text),
                false => Err(format!("`{vendored}` does not match its sha256")),
            };
        }
        let Some(packages) = &self.packages else {
            return Err(format!("not loaded: {spec}"));
        };
        packages.get(sha).cloned().unwrap_or_else(|| {
            UNFETCHED.with(|u| u.borrow_mut().insert((url.clone(), sha.clone())));
            Err(format!("not loaded: {spec}"))
        })
    }
}

/// The key of `name` in the project's directory `dir`, empty for its root.
fn in_dir(dir: &str, name: &str) -> String {
    match dir.is_empty() {
        true => name.to_string(),
        false => format!("{dir}/{name}"),
    }
}

impl ModuleResolver for Files {
    fn read(&self, resolved: &str) -> Result<String, String> {
        if self.absent.contains(resolved) {
            NEEDS.with(|n| n.borrow_mut().insert(resolved.to_string()));
            return Err(format!("not loaded: {resolved}"));
        }
        if is_remote(resolved) {
            return self.read_remote(resolved);
        }
        self.texts.read(resolved)
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        self.texts.list_kinds(resolved)
    }
}

impl Project {
    fn of(json: &str) -> Project {
        let Ok(doc) = vyrn_frontend::schema::parse_json(json) else {
            return Project::default();
        };
        let path = match doc.get("path") {
            Some(Json::Str(p)) => p.clone(),
            _ => String::new(),
        };
        let files = match doc.get("files") {
            Some(Json::Obj(fs)) => (fs.iter())
                .filter_map(|(k, v)| match v {
                    Json::Str(t) => Some((k.clone(), t.clone())),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let absent = strings(&doc, "absent");
        let packages = match doc.get("packages") {
            Some(Json::Obj(ps)) => Some(
                (ps.iter())
                    .filter_map(|(sha, p)| match (p, p.get("error")) {
                        (Json::Str(text), _) => Some((sha.clone(), Ok(text.clone()))),
                        (_, Some(Json::Str(why))) => Some((sha.clone(), Err(why.clone()))),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        };
        Project {
            path,
            files,
            absent,
            packages,
        }
    }

    /// The resolver key of the tab being read.
    fn root(&self) -> &str {
        match self.path.is_empty() {
            true => "play.vyrn",
            false => &self.path,
        }
    }

    /// `std/` and the project's tabs; a tab never shadows a std module.
    fn resolver(&self) -> Files {
        let own = |path: &str| !path.starts_with("std/");
        let absent: HashSet<String> = (self.absent.iter()).filter(|k| own(k)).cloned().collect();
        let tabs = self.files.iter().filter(|(k, _)| own(k));
        let std = std_modules::STD
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()));
        let unread = absent.iter().map(|k| (k.clone(), String::new()));
        let texts = MapResolver(unread.chain(tabs.cloned()).chain(std).collect());
        Files {
            texts,
            absent,
            packages: self.packages.clone(),
            project_dir: self.manifest().map(|(dir, _)| dir),
        }
    }

    /// The `vyrn.von` nearest the root: its directory and its text.
    fn manifest(&self) -> Option<(String, &str)> {
        nearest_manifest(
            self.root(),
            |path| self.absent.iter().any(|a| a == path),
            |path| (self.files.iter().find(|(k, _)| k == path)).map(|(_, text)| text.as_str()),
        )
    }

    /// What a load of the project reads: `std/` and the manifest's
    /// dependencies. A manifest that cannot be read declares none.
    fn options(
        &self,
        expansions: std::sync::Arc<vyrn_frontend::project::Expansions>,
    ) -> LoadOptions {
        let mut opts = options(expansions);
        if let Some((dir, text)) = self.manifest() {
            let read = project_file(&in_dir(&dir, "vyrn.von"), text, &self.resolver());
            let of = read.map_or_else(|_| Vec::new(), |v| v.pairs("dependencies"));
            opts.aliases = of.into_iter().collect();
            opts.alias_base = Some(dir);
        }
        opts
    }

    /// `src`, the text of the tab being read, as the module the checker reads: a `.von` document
    /// is one that returns its value.
    fn module<'a>(&self, src: &'a str) -> Result<Cow<'a, str>, Diagnostic> {
        if !self.root().ends_with(".von") {
            return Ok(Cow::Borrowed(src));
        }
        let (opts, files) = (options(Default::default()), self.resolver());
        document::module_text(src, self.root(), &opts, &files).map(Cow::Owned)
    }
}

/// The nearest `vyrn.von` above `path`, its directory and what `text` gives
/// for it. One that is `absent` has none, and the call needs it.
fn nearest_manifest<'a>(
    path: &str,
    absent: impl Fn(&str) -> bool,
    text: impl Fn(&str) -> Option<&'a str>,
) -> Option<(String, &'a str)> {
    let mut dir = path;
    loop {
        dir = dir.rfind('/').map_or("", |i| &dir[..i]);
        let manifest = in_dir(dir, "vyrn.von");
        if absent(&manifest) {
            NEEDS.with(|n| n.borrow_mut().insert(manifest));
            return None;
        }
        if let Some(text) = text(&manifest) {
            return Some((dir.to_string(), text));
        }
        if dir.is_empty() {
            return None;
        }
    }
}

/// The strings of the array `key` of `doc`.
fn strings(doc: &Json, key: &str) -> Vec<String> {
    match doc.get(key) {
        Some(Json::Arr(items)) => (items.iter())
            .filter_map(|v| match v {
                Json::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// What a tab holds, by the name the page gives it: Vyrn source, or a grammar.
#[derive(Clone, Copy)]
enum Kind {
    Vyrn,
    Syntax,
}

impl Kind {
    fn of(name: &str) -> Option<Kind> {
        match name {
            "vyrn" => Some(Kind::Vyrn),
            SYNTAX => Some(Kind::Syntax),
            _ => None,
        }
    }
}

/// The languages the VS Code extension registers: each one's id, display name
/// and extensions.
const EDITOR: &str = include_str!("../../../editor/vscode/package.json");

/// What the page shows and asks for each tab of the project, by path:
/// `{"kind","name","icon","editing"}`. `kind` is what [`play_tokens`] and
/// [`play_check`] read it as, empty for neither; `icon` is the path of the tab
/// holding its svg, or null; `editing` is the language configuration the VS Code
/// extension gives an editor (its brackets, pairs and comment), or null.
#[no_mangle]
pub extern "C" fn play_files(project_len: usize) -> usize {
    with_project(0, project_len, |_, project| {
        files_json(project).into_bytes()
    })
}

fn files_json(project: &Project) -> String {
    let editor = vyrn_frontend::schema::parse_json(EDITOR).unwrap_or(Json::Null);
    let texts: HashMap<&str, &str> = (project.files.iter())
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let absent: HashSet<&str> = project.absent.iter().map(String::as_str).collect();
    let files = project.resolver();
    let mut read = HashMap::new();
    let rows = project.files.iter().map(|(path, _)| {
        let own = own_language(&texts, &absent, path, &files, &mut read);
        let id = match &own {
            Some((_, l)) if l.module.is_none() => None,
            Some((_, l)) if !is_default(path, l) => Some(CUSTOM.to_string()),
            _ => language_id(&editor, path),
        };
        let kind = match id.as_deref() {
            Some("vyrn" | "von") => "vyrn",
            Some(SYNTAX) => SYNTAX,
            _ => "",
        };
        let editing = id.as_deref().and_then(|id| configuration(&editor, id));
        let name = id.and_then(|id| language_name(&editor, &id));
        let icon = own.and_then(|(dir, l)| {
            let icon = normalize(&format!("{dir}/{}", l.icon?));
            Some(icon.trim_start_matches('/').to_string())
        });
        format!(
            "{}:{{\"kind\":\"{kind}\",\"name\":{},\"icon\":{},\"editing\":{}}}",
            json_str(path),
            name.map_or("null".to_string(), |n| json_str(&n)),
            icon.map_or("null".to_string(), |i| json_str(&i)),
            editing.unwrap_or("null"),
        )
    });
    format!("{{\"files\":{{{}}}}}", rows.collect::<Vec<_>>().join(","))
}

/// The kind of a `.syntax` tab, and the editor's id for its language.
const SYNTAX: &str = "syntax";

/// The editor's id for a file a project's own language module reads.
const CUSTOM: &str = "vyrn-dsl";

/// The `languages` entry of the nearest `vyrn.von` above `path` that names
/// it, with that manifest's directory. A manifest that cannot be read has none. `read` holds the
/// languages of each directory.
fn own_language(
    texts: &HashMap<&str, &str>,
    absent: &HashSet<&str>,
    path: &str,
    files: &Files,
    read: &mut HashMap<String, Vec<Language>>,
) -> Option<(String, Language)> {
    let (dir, text) = nearest_manifest(path, |m| absent.contains(m), |m| texts.get(m).copied())?;
    let exists = |f: &str| {
        let f = normalize(f);
        let f = f.trim_start_matches('/');
        texts.contains_key(f) || absent.contains(f)
    };
    let languages = read.entry(dir.clone()).or_insert_with(|| {
        let of = project_file(&in_dir(&dir, "vyrn.von"), text, files);
        of.and_then(|v| languages_of(&v, &dir, &exists))
            .unwrap_or_default()
    });
    let rel = path[dir.len()..].trim_start_matches('/');
    let entry = language_entry(languages, rel)?.clone();
    Some((dir, entry))
}

/// Whether `entry` reads `path` with the module the toolchain itself would.
fn is_default(path: &str, entry: &Language) -> bool {
    language_of(None, path).is_some_and(|(_, module)| module == entry.module)
}

/// The languages of `editor`, the extension's manifest, as `(id, entry)`.
fn editor_languages(editor: &Json) -> impl Iterator<Item = (&str, &Json)> {
    let list = match editor.get("contributes").and_then(|c| c.get("languages")) {
        Some(Json::Arr(items)) => items.as_slice(),
        _ => &[],
    };
    list.iter().filter_map(|l| match l.get("id") {
        Some(Json::Str(id)) => Some((id.as_str(), l)),
        _ => None,
    })
}

/// The id of the language that registers the extension of `path`.
fn language_id(editor: &Json, path: &str) -> Option<String> {
    let named = |l: &Json| match l.get("extensions") {
        Some(Json::Arr(xs)) => {
            (xs.iter()).any(|x| matches!(x, Json::Str(x) if path.ends_with(x.as_str())))
        }
        _ => false,
    };
    (editor_languages(editor).find(|(_, l)| named(l))).map(|(id, _)| id.to_string())
}

/// The text of the language configuration the extension registers for `id`.
fn configuration(editor: &Json, id: &str) -> Option<&'static str> {
    let (_, l) = editor_languages(editor).find(|(i, _)| *i == id)?;
    let Some(Json::Str(path)) = l.get("configuration") else {
        return None;
    };
    (std_modules::CONFIGURATIONS.iter())
        .find(|(name, _)| name == path)
        .map(|(_, text)| *text)
}

/// The first alias of language `id`, which an editor shows as its name.
fn language_name(editor: &Json, id: &str) -> Option<String> {
    let (_, l) = editor_languages(editor).find(|(i, _)| *i == id)?;
    match l.get("aliases") {
        Some(Json::Arr(names)) => names.iter().find_map(|n| match n {
            Json::Str(n) => Some(n.clone()),
            _ => None,
        }),
        _ => None,
    }
}

/// Reads the input as a kind of `kind_len` bytes, a text of `src_len` and a
/// project of `project_len`, and publishes `f`'s answer. A kind this module does
/// not read answers `{}`.
fn with_kind(
    kind_len: usize,
    src_len: usize,
    project_len: usize,
    f: impl FnOnce(Kind, &str, &str) -> String,
) -> usize {
    let len = kind_len.saturating_add(src_len);
    with_input(len.saturating_add(project_len), |all| {
        let kind = all.get(..kind_len).and_then(Kind::of);
        match (kind, all.get(kind_len..len), all.get(len..)) {
            (Some(kind), Some(src), Some(project)) => f(kind, src, project),
            _ => "{}".to_string(),
        }
        .into_bytes()
    })
}

/// Compiles `input[..src_len]` in the project after it to module bytes, or the
/// JSON diagnostics of a program that did not compile.
#[no_mangle]
pub extern "C" fn play_compile(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, compile_result)
}

/// Reads the input as a text of `src_len` bytes and a project of `project_len`,
/// and publishes `f`'s answer.
fn with_project(
    src_len: usize,
    project_len: usize,
    f: impl FnOnce(&str, &Project) -> Vec<u8>,
) -> usize {
    with_input(src_len.saturating_add(project_len), |all| {
        match (all.get(..src_len), all.get(src_len..)) {
            (Some(src), Some(project)) => f(src, &Project::of(project)),
            _ => b"{}".to_vec(),
        }
    })
}

/// Decodes the input as UTF-8, hands it to `f`, and publishes the result.
///
/// Invalid UTF-8 and a `src_len` past the reserved buffer answer a diagnostic,
/// because a panic on this target aborts the instance silently. A call that read
/// an absent file or a package that is not fetched answers `{"needs","packages"}`
/// in place of the result.
fn with_input(src_len: usize, f: impl FnOnce(&str) -> Vec<u8>) -> usize {
    let too_long = INPUT.with(|i| src_len > i.borrow().len());
    if too_long {
        let d = Diagnostic::refusal(
            0,
            0,
            "host",
            Rule::SourceTooLong {
                src_len: src_len.hole(),
            },
        );
        return publish_json(format!("{{\"diagnostics\":[{}]}}", diag_json(&d, "[]")));
    }
    let bytes = INPUT.with(|i| i.borrow()[..src_len].to_vec());
    NEEDS.with(|n| n.borrow_mut().clear());
    UNFETCHED.with(|u| u.borrow_mut().clear());
    let result = match std::str::from_utf8(&bytes) {
        Ok(src) => f(src),
        Err(_) => {
            let d = Diagnostic::refusal(0, 0, "lex", Rule::NotUtf8 {});
            format!("{{\"diagnostics\":[{}]}}", diag_json(&d, "[]")).into_bytes()
        }
    };
    let needs = NEEDS.with(|n| std::mem::take(&mut *n.borrow_mut()));
    let unfetched = UNFETCHED.with(|u| std::mem::take(&mut *u.borrow_mut()));
    if needs.is_empty() && unfetched.is_empty() {
        return publish(result);
    }
    let needs: Vec<String> = needs.iter().map(|path| json_str(path)).collect();
    let unfetched: Vec<String> = (unfetched.iter())
        .map(|(url, sha)| format!("{{\"url\":{},\"sha256\":{}}}", json_str(url), json_str(sha)))
        .collect();
    publish_json(format!(
        "{{\"needs\":[{}],\"packages\":[{}]}}",
        needs.join(","),
        unfetched.join(",")
    ))
}

fn publish(bytes: Vec<u8>) -> usize {
    RESULT.with(|r| {
        let mut b = r.borrow_mut();
        *b = bytes;
        b.len()
    })
}

fn publish_json(json: String) -> usize {
    publish(json.into_bytes())
}

/// The coloured runs: `[start, length, class]` in UTF-16 code units, because that
/// is what a JavaScript string index counts. Mid-keystroke the source is often not
/// lexable; the page shows plain text for that frame.
fn tokens_json(src: &str) -> String {
    match code_runs(src) {
        Ok(runs) => spans_json(src, runs.iter().map(|r| (r.start, r.stop, r.class.css()))),
        Err(d) => format!("{{\"error\":{}}}", json_str(&d.message)),
    }
}

/// The coloured runs of a grammar, read by `syntax.syntax`. Past a refusal the text
/// has no colour.
fn grammar_tokens_json(src: &str) -> String {
    let (format, file) = vyrn_syntax::colour::format();
    let runs = vyrn_syntax::colour::runs(&format, file, src);
    spans_json(src, runs.iter().map(|r| (r.start, r.stop, css(r.scope))))
}

/// The class of the site's token palette, in `site/public/css/05-code.css`, that
/// paints `scope`.
fn css(scope: vyrn_syntax::Scope) -> &'static str {
    use vyrn_syntax::Scope as S;
    match scope {
        S::Keyword | S::SupportFunction => "k",
        S::String | S::Char | S::CharClass => "s",
        S::Number | S::Escape | S::Label => "n",
        S::Doc | S::Comment => "c",
        S::TypeName | S::SupportType => "t",
        S::Function | S::Parameter | S::Variable => "f",
        S::Operator
        | S::Group
        | S::Quantifier
        | S::Alternation
        | S::Lookaround
        | S::Anchor
        | S::Backref => "i",
    }
}

/// `[start, length, class]` for each byte range of `src`, in source order.
fn spans_json<'a>(src: &str, runs: impl Iterator<Item = (usize, usize, &'a str)>) -> String {
    let (mut byte_at, mut u16_at) = (0, 0);
    let mut spans = Vec::new();
    for (start, stop, class) in runs {
        u16_at += src[byte_at..start].encode_utf16().count();
        let len = src[start..stop].encode_utf16().count();
        spans.push(format!("[{u16_at},{len},\"{class}\"]"));
        u16_at += len;
        byte_at = stop;
    }
    format!("{{\"spans\":[{}]}}", spans.join(","))
}

/// The standard library and the extension's language configurations, as
/// `build.rs` walked them out of `std/` and `editor/vscode/`.
mod std_modules {
    include!(concat!(env!("OUT_DIR"), "/std_modules.rs"));
}

thread_local! {
    /// The page's answer to [`run_generator`]: the module's stdout, or why it
    /// did not run.
    static GEN_OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// The `Code` values of the generator the page is running: the page serves
    /// its code imports through [`code_call`].
    static CODE: RefCell<vyrn_genwasm::Arena> = RefCell::default();
    /// A [`code_call`] request, then its answer.
    static CODE_IO: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Reserves `len` bytes for a [`code_call`] request and returns where to write
/// them.
#[no_mangle]
pub extern "C" fn code_request(len: usize) -> *mut u8 {
    CODE_IO.with(|o| {
        let mut b = o.borrow_mut();
        b.clear();
        b.resize(len, 0);
        b.as_mut_ptr()
    })
}

/// Where the last [`code_call`]'s answer begins; its length was that call's
/// return value.
#[no_mangle]
pub extern "C" fn code_answer() -> *const u8 {
    CODE_IO.with(|o| o.borrow().as_ptr())
}

/// Serves one code import of the generator the page is running, while
/// [`run_generator`] waits. The request is the import's name (`u32` length,
/// bytes), then its arguments as [`gen_request`] writes atoms, a guest
/// `String` as its bytes. The answer is 0, the `i64` result and the text
/// `render` leaves for `fetch`; or 1 and why the run ends.
#[no_mangle]
pub extern "C" fn code_call(len: usize) -> usize {
    let req = CODE_IO.with(|o| std::mem::take(&mut *o.borrow_mut()));
    let answer = match decode_call(&req[..len.min(req.len())]) {
        Some((name, args)) => CODE.with(|c| code_import(&mut c.borrow_mut(), &name, args)),
        None => Err("a code import's request does not decode".to_string()),
    };
    let bytes = match answer {
        Ok((v, text)) => [&[0], &v.to_le_bytes()[..], &text].concat(),
        Err(why) => [&[1], why.as_bytes()].concat(),
    };
    CODE_IO.with(|o| {
        *o.borrow_mut() = bytes;
        o.borrow().len()
    })
}

/// A `code_call` argument.
enum Arg {
    Int(i64),
    Str(String),
}

fn decode_call(b: &[u8]) -> Option<(String, Vec<Arg>)> {
    let mut r = Reader(b);
    let name = String::from_utf8(r.bytes()?.to_vec()).ok()?;
    let args = (0..r.u32()?)
        .map(|_| match r.take(1)?[0] {
            0 => Some(Arg::Int(i64::from_le_bytes(r.take(8)?.try_into().ok()?))),
            _ => Some(Arg::Str(String::from_utf8_lossy(r.bytes()?).into_owned())),
        })
        .collect::<Option<_>>()?;
    r.0.is_empty().then_some((name, args))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = (self.0.len() >= n).then(|| self.0.split_at(n))?;
        self.0 = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

/// Runs code import `name` in `code`, as the native linker does: the result,
/// and the text `render` leaves for `fetch`. A null `String` pointer, which
/// `splice` sends for a value that is no `String`, arrives as `0`.
fn code_import(
    code: &mut vyrn_genwasm::Arena,
    name: &str,
    mut args: Vec<Arg>,
) -> Result<(i64, Vec<u8>), String> {
    use std::mem::take;
    use Arg::{Int, Str};
    let v = match (name, args.as_mut_slice()) {
        ("text", [Str(s), Str(key), Int(line), Int(col)]) => {
            code.text(take(s), take(key), *line, *col)
        }
        ("data", [Str(s)]) => code.data(take(s)),
        ("name", [Str(s)]) => code.name(s)?,
        ("diag", [Str(sev), Str(anchor), Str(msg)]) => code.diag(sev, anchor, msg)?,
        ("at", [Int(h), Str(path), Int(line), Int(col)]) => code.at(*h, path, *line, *col)?,
        ("splice", [Int(tag), Int(bits), text, Str(indent)]) => {
            let text = match text {
                Str(s) => Some(take(s)),
                Int(_) => None,
            };
            code.splice(*tag as i32, *bits, text, indent)?
        }
        ("concat", [Int(a), Int(b)]) => code.concat(*a, *b)?,
        ("result", [Int(h)]) => code.result(*h).map(|()| 0)?,
        ("read", [Str(path), Int(mode)]) => return code.page_read(path, *mode as i32),
        ("syntaxParser", [Str(path)]) => return code.page_read(path, vyrn_genwasm::MODE_SYNTAX),
        ("syntaxReporter", [Str(path)]) => return code.page_read(path, vyrn_genwasm::MODE_REPORT),
        ("render", [Int(h)]) => {
            let text = code.render(*h)?.into_bytes();
            return Ok((text.len() as i64, text));
        }
        _ => {
            return Err(format!(
                "`vyrn_gen.{name}` was called with arguments of another shape"
            ))
        }
    };
    Ok((v, Vec::new()))
}

/// Reserves `len` bytes for the page's answer to `run_generator` and returns
/// where to write them.
#[no_mangle]
pub extern "C" fn gen_output_ptr(len: usize) -> *mut u8 {
    GEN_OUT.with(|o| {
        let mut b = o.borrow_mut();
        b.clear();
        b.resize(len, 0);
        b.as_mut_ptr()
    })
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "vyrn_play")]
extern "C" {
    /// Runs a generator module in the page. The request is [`gen_request`]'s
    /// bytes; the page writes stdout, or the error, through [`gen_output_ptr`]
    /// and answers 0 for stdout, 1 for an error.
    #[link_name = "run_generator"]
    fn page_run_generator(req: *const u8, len: usize) -> u32;
}

/// Runs a generator module in the page and answers its stdout and the `Code`
/// values its code imports made.
fn run_generator(
    module: &[u8],
    argv: &[String],
    atoms: &[vyrn_genwasm::Atom],
    arena: vyrn_genwasm::Arena,
) -> Result<(Vec<u8>, vyrn_genwasm::Arena), String> {
    CODE.with(|c| *c.borrow_mut() = arena);
    let status = page_run(&gen_request(module, argv, atoms));
    let code = CODE.with(|c| c.take());
    let status = status?;
    let out = GEN_OUT.with(|o| std::mem::take(&mut *o.borrow_mut()));
    match status {
        0 => Ok((out, code)),
        _ => Err(String::from_utf8_lossy(&out).into_owned()),
    }
}

#[cfg(target_arch = "wasm32")]
fn page_run(req: &[u8]) -> Result<u32, String> {
    // SAFETY: the page reads `len` bytes at `req`, which stay borrowed for the
    // call, and writes only through `gen_output_ptr`.
    Ok(unsafe { page_run_generator(req.as_ptr(), req.len()) })
}

/// The C libraries of std whose functions the page gives.
fn given_by_page() -> Vec<String> {
    let text = include_str!("../../../std/c/vyrn.von");
    let of = project_file("std/c/vyrn.von", text, &Project::default().resolver());
    let std = of.and_then(|v| libraries_of(&v));
    let given = std.unwrap_or_default().into_iter().filter(|l| l.page);
    given.map(|l| l.name).collect()
}

/// On the host (`cargo test`) there is no page to run a module.
#[cfg(not(target_arch = "wasm32"))]
fn page_run(_: &[u8]) -> Result<u32, String> {
    Err("a generator runs only in the page".to_string())
}

/// The request `run_generator` hands the page, little-endian: the module
/// (`u32` length, bytes), argv (`u32` count, then `u32` length and bytes
/// each) and the atoms (`u32` count, then a tag byte each: 0 and an `i64`, or
/// 1 and a `u32` length and bytes).
fn gen_request(module: &[u8], argv: &[String], atoms: &[vyrn_genwasm::Atom]) -> Vec<u8> {
    let mut out = Vec::new();
    let bytes = |out: &mut Vec<u8>, b: &[u8]| {
        out.extend((b.len() as u32).to_le_bytes());
        out.extend(b);
    };
    bytes(&mut out, module);
    out.extend((argv.len() as u32).to_le_bytes());
    for a in argv {
        bytes(&mut out, a.as_bytes());
    }
    out.extend((atoms.len() as u32).to_le_bytes());
    for a in atoms {
        match a {
            vyrn_genwasm::Atom::Int(n) => {
                out.push(0);
                out.extend(n.to_le_bytes());
            }
            vyrn_genwasm::Atom::Str(s) => {
                out.push(1);
                bytes(&mut out, s.as_bytes());
            }
        }
    }
    out
}

/// The playground's generation engine: each generator runs in the page and
/// reads the files `files` holds, the project's tabs and `std/`.
fn engine(files: std::sync::Arc<Files>) -> Box<vyrn_frontend::gen::GenEngine> {
    vyrn_lower::gen_engine(move |p, f, a, i| {
        vyrn_genwasm::run_pure(p, f, a, i, files.clone(), run_generator)
    })
}

fn options(expansions: std::sync::Arc<vyrn_frontend::project::Expansions>) -> LoadOptions {
    LoadOptions {
        std_root: Some("std".into()),
        expansions,
        runs: vyrn_frontend::loader::Runs::Page,
        ..Default::default()
    }
}

/// Loads `src` as a one-file program through `load_warned`, the CLI's entry
/// point.
fn load(
    src: &str,
    project: &Project,
    opts: &LoadOptions,
) -> (
    Result<(Program, std::sync::Arc<vyrn_lower::World>), Vec<Diagnostic>>,
    Vec<Diagnostic>,
) {
    let src = match project.module(src) {
        Ok(src) => src,
        Err(d) => return (Err(vec![d]), Vec::new()),
    };
    let files = std::sync::Arc::new(project.resolver());
    let engine = engine(files.clone());
    vyrn_lower::load_warned(&src, project.root(), opts, &*files, Some(&*engine))
}

fn check_json(src: &str, project: &Project) -> String {
    let (result, warnings) = load(src, project, &project.options(Default::default()));
    let mut all = match result {
        Ok((program, _)) if vyrn_codegen::fncode::claims(&program) => unsettled(src, project),
        Ok(_) => Vec::new(),
        Err(diags) => diags,
    };
    all.extend(warnings);
    let rows = (all.iter()).map(|d| diag_json(d, &fixes_json(d, src, || importable(project))));
    format!(
        "{{\"diagnostics\":[{}]}}",
        rows.collect::<Vec<_>>().join(",")
    )
}

/// The quick fixes of `d` in the tab `src`: `[{"title","edits":[[line,col,endCol,new]]}]`.
fn fixes_json(d: &Diagnostic, src: &str, exports: impl FnOnce() -> Vec<Export>) -> String {
    let fixes = imports::quick_fixes(d, src, exports)
        .into_iter()
        .map(|fix| {
            let edits = (fix.edits.iter())
                .map(|(line, col, end, new)| format!("[{line},{col},{end},{}]", json_str(new)));
            format!(
                "{{\"title\":{},\"edits\":[{}]}}",
                json_str(&fix.title),
                edits.collect::<Vec<_>>().join(",")
            )
        });
    format!("[{}]", fixes.collect::<Vec<_>>().join(","))
}

thread_local! {
    /// What `std/` exports, read once: it is embedded, so it never changes.
    static STD_EXPORTS: std::cell::OnceCell<Vec<Export>> = const { std::cell::OnceCell::new() };
}

fn std_exports() -> Vec<Export> {
    STD_EXPORTS.with(|known| {
        known
            .get_or_init(|| {
                let std = Project::default().resolver();
                imports::std_exports(&options(Default::default()), &std)
            })
            .clone()
    })
}

/// What the tab `project` reads could import from the other tabs.
fn tab_exports(project: &Project) -> Vec<Export> {
    let root = project.root();
    let dir = root.rsplit_once('/').map_or("", |(dir, _)| dir);
    (project.files.iter())
        .filter(|(path, _)| path != root && path.ends_with(".vyrn"))
        .flat_map(|(path, text)| imports::exports_of(&import_specifier(dir, path, None), text))
        .collect()
}

fn importable(project: &Project) -> Vec<Export> {
    let mut all = tab_exports(project);
    all.extend(std_exports());
    all
}

fn exports_json(exports: &[Export]) -> String {
    let rows = exports.iter().map(|e| {
        let item = item_json(&e.name, kind_name(e.kind), &e.detail, e.doc.as_deref());
        let item = &item[..item.len() - 1];
        format!("{item},\"module\":{}}}", json_str(&e.module))
    });
    format!("{{\"items\":[{}]}}", rows.collect::<Vec<_>>().join(","))
}

/// The snippets the VS Code extension offers, by name.
const SNIPPETS: &str = include_str!("../../../editor/vscode/snippets/vyrn.code-snippets");

/// What any tab can complete to: under `"items"` the names of `std/`, as
/// [`play_complete`] gives an item, each with its `"module"`, and under
/// `"snippets"` the extension's. They never change, so the page asks once.
#[no_mangle]
pub extern "C" fn play_std_exports() -> usize {
    let items = exports_json(&std_exports());
    publish_json(format!(
        "{},\"snippets\":{SNIPPETS}}}",
        &items[..items.len() - 1]
    ))
}

/// The names the tab being read can import from the other tabs.
#[no_mangle]
pub extern "C" fn play_exports(project_len: usize) -> usize {
    with_project(0, project_len, |_, project| {
        exports_json(&tab_exports(project)).into_bytes()
    })
}

/// The edit that imports a name, `{"line","col","text"}`, or `{}` for one the
/// tab imports already. `what` is `name module`, one space between.
#[no_mangle]
pub extern "C" fn play_import(what_len: usize, src_len: usize) -> usize {
    with_input(what_len.saturating_add(src_len), |all| {
        let (Some(what), Some(src)) = (all.get(..what_len), all.get(what_len..)) else {
            return b"{}".to_vec();
        };
        (what.split_once(' '))
            .and_then(|(name, module)| imports::import_edit(src, name, module))
            .map_or("{}".to_string(), |e| {
                format!(
                    "{{\"line\":{},\"col\":{},\"text\":{}}}",
                    e.line,
                    e.col,
                    json_str(&e.text)
                )
            })
            .into_bytes()
    })
}

/// What `vyrn_syntax::load` refuses in a grammar, at its line and column.
fn grammar_check_json(src: &str) -> String {
    let diags: Vec<Diagnostic> = match vyrn_syntax::load(src) {
        Ok(_) => Vec::new(),
        Err(e) => vec![Diagnostic::error(
            e.line,
            e.col,
            SYNTAX,
            e.sentence.replace('\n', " "),
        )],
    };
    format!("{{\"diagnostics\":{}}}", diags_json(&diags))
}

/// The program as a wasm module from the direct backend, or the diagnostics of
/// one that did not compile. Warnings are left to `play_check`.
/// The tab a run of the one being read starts in, `{"path"}`: itself when it
/// declares `main`, otherwise one that does, in its own folder first and then in
/// the fewest folders. `{}` when no tab declares it. A text that does not lex is
/// itself, because compiling it says why.
#[no_mangle]
pub extern "C" fn play_main(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        main_tab(src, project)
            .map_or("{}".to_string(), |path| {
                format!("{{\"path\":{}}}", json_str(path))
            })
            .into_bytes()
    })
}

fn main_tab<'a>(src: &str, project: &'a Project) -> Option<&'a str> {
    let declares = |text: &str| {
        let tokens = lexer::lex(text).ok()?;
        let program = parser::parse_accum(tokens).0;
        Some(program.functions.iter().any(|f| f.name == "main"))
    };
    let root = project.root();
    if declares(src).unwrap_or(true) {
        return Some(root);
    }
    let folder = |path: &'a str| path.rsplit_once('/').map_or("", |(dir, _)| dir);
    (project.files.iter())
        .filter(|(path, _)| path != root && path.ends_with(".vyrn"))
        .filter(|(_, text)| declares(text) == Some(true))
        .map(|(path, _)| path.as_str())
        .min_by_key(|path| {
            let away = folder(path) != folder(root);
            (away, path.matches('/').count(), *path)
        })
}

fn compile_result(src: &str, project: &Project) -> Vec<u8> {
    module_or_diags(src, project, None, |program, world| {
        if vyrn_codegen::fncode::claims(program) {
            if let Some(d) = unsettled(src, project).first() {
                return Err(d.message.clone());
            }
        }
        compiled(program, world, project)
    })
}

/// The module of `program`, whose translators run in the page as its generators do.
fn compiled(
    program: &Program,
    world: std::sync::Arc<vyrn_lower::World>,
    project: &Project,
) -> Result<Vec<u8>, String> {
    let files = std::sync::Arc::new(project.resolver());
    let engine = engine(files.clone());
    let opts = options(Default::default());
    vyrn_codegen::direct::compile(program, world, &|with, code| {
        let linker = (project.root(), &opts, &*files as _);
        vyrn_frontend::gen::translate(program, with, code, Some(&*engine), Some(linker))
    })
}

/// Where the functions of the tab `src` run. A tab that hands no function to a translator does not
/// say it: another tab that imports it does.
fn places(src: &str, project: &Project) -> Vec<RunNote> {
    let files = std::sync::Arc::new(project.resolver());
    let engine = engine(files.clone());
    let of = |text: &str, root: &str| {
        let opts = project.options(vyrn_frontend::project::Expansions::shared());
        vyrn_codegen::fncode::places(text, root, &opts, &*files, &*engine)
    };
    let root = project.root();
    let mut own = of(src, root);
    own.retain(|n| n.file.is_none());
    if !own.is_empty() {
        return own;
    }
    (project.files.iter())
        .filter(|(path, _)| path != root && path.ends_with(".vyrn"))
        .map(|(path, text)| {
            let mut found = of(text, path);
            found.retain(|n| n.file.as_ref().is_some_and(|f| same_file(f, root)));
            found
        })
        .find(|found| !found.is_empty())
        .unwrap_or_default()
}

/// The `where` clauses about a function of the tab `src` that do not hold.
fn unsettled(src: &str, project: &Project) -> Vec<Diagnostic> {
    let files = std::sync::Arc::new(project.resolver());
    let engine = engine(files.clone());
    let opts = project.options(vyrn_frontend::project::Expansions::shared());
    vyrn_codegen::fncode::unsettled(src, project.root(), &opts, &*files, &*engine)
}

/// The module `compile` makes of the checked program, whose blocks `doors` opens, or the
/// diagnostics of one that did not check or compile.
fn module_or_diags(
    src: &str,
    project: &Project,
    doors: Option<Doors>,
    compile: impl FnOnce(&Program, std::sync::Arc<vyrn_lower::World>) -> Result<Vec<u8>, String>,
) -> Vec<u8> {
    // The load and the backend must walk one expansion of each desugared site
    // (`schemaOf<T>()`, a user container's `a[i]`), or the core's rows, keyed
    // by the load's nodes, miss the backend's.
    let opts = LoadOptions {
        doors,
        ..project.options(vyrn_frontend::project::Expansions::shared())
    };
    let (mut program, world) = match load(src, project, &opts).0 {
        Ok(p) => p,
        Err(diags) => return format!("{{\"diagnostics\":{}}}", diags_json(&diags)).into_bytes(),
    };
    vyrn_lower::sends::place_in_page(&mut program, &given_by_page());
    let world = match opts.doors {
        Some(_) => vyrn_lower::without_main(&mut program, world).1,
        None => world,
    };
    match compile(&program, world) {
        Ok(bytes) => bytes,
        // A backend refusal is a diagnostic with no position.
        Err(e) => {
            let d = Diagnostic::error(0, 0, "codegen", e);
            format!("{{\"diagnostics\":[{}]}}", diag_json(&d, "[]")).into_bytes()
        }
    }
}

/// Every `test` block.
const TESTS: Doors = Doors {
    bench: false,
    named: None,
};

/// The `test` blocks of a text in declaration order, `{"tests":[{"name","line"}]}`.
/// Call `k` of the module [`play_test`] answers runs the one at index `k`.
#[no_mangle]
pub extern "C" fn play_tests(src_len: usize) -> usize {
    with_input(src_len, |src| {
        let tests = lexer::lex(src).map(|t| parser::parse_accum(t).0.tests);
        let rows = (tests.unwrap_or_default().iter())
            .map(|t| format!("{{\"name\":{},\"line\":{}}}", json_str(&t.name), t.line))
            .collect::<Vec<_>>();
        format!("{{\"tests\":[{}]}}", rows.join(",")).into_bytes()
    })
}

/// Compiles the `test` blocks of `input[..src_len]` as `vyrn test` does, one
/// export per block ([`bodies::door`]), or answers the JSON diagnostics.
#[no_mangle]
pub extern "C" fn play_test(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        module_or_diags(src, project, Some(TESTS), |program, world| {
            if let Some(t) = program.tests.iter().find(|t| t.marked) {
                return Err(format!(
                    "the test {:?} carries a mark, which only `vyrn test` reads",
                    t.name
                ));
            }
            let reach = vyrn_codegen::direct::gen_reach(program, &world);
            match (0..program.tests.len()).find(|k| reach.contains(&bodies::door(*k))) {
                Some(k) => Err(format!(
                    "the test {:?} calls a generator, which runs only under `vyrn test`",
                    program.tests[k].name
                )),
                None => compiled(program, world, project),
            }
        })
    })
}

/// The text of a project's own tab as `vyrn fmt` writes it: `{"text"}`, or
/// `{"error","line","col"}`, or `{}` for a file `vyrn fmt` leaves alone.
#[no_mangle]
pub extern "C" fn play_format(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        // A manifest that cannot be read has its own diagnostic.
        let (dir, style) = match project.manifest() {
            Some((dir, text)) => {
                let path = in_dir(&dir, "vyrn.von");
                match project_file(&path, text, &project.resolver()) {
                    Ok(v) => (dir, fmt::Style::of(v.get("format"))),
                    Err(_) => return b"{}".to_vec(),
                }
            }
            None => Default::default(),
        };
        let skipped = style.skips(Path::new(project.root()), Path::new(&dir));
        match (fmt::formats(project.root()) && !skipped).then(|| fmt::fmt(src, &style)) {
            None => "{}".to_string(),
            Some(Ok(text)) => format!("{{\"text\":{}}}", json_str(&text)),
            Some(Err(d)) => format!(
                "{{\"error\":{},\"line\":{},\"col\":{}}}",
                json_str(&d.message),
                d.line,
                d.col
            ),
        }
        .into_bytes()
    })
}

/// Where the name at the cursor is declared: `{"file","line","col","endCol"}`,
/// or `{}` for a name no source declares. A file that is no tab, of `std/` or
/// the compiler, carries its `"text"` too.
#[no_mangle]
pub extern "C" fn play_definition(
    src_len: usize,
    project_len: usize,
    line: usize,
    col: usize,
) -> usize {
    with_project(src_len, project_len, |src, project| {
        (resolve(&analysis(src, project), line, col).filter(|r| r.definition))
            .and_then(|r| definition_json(&r, project))
            .unwrap_or("{}".to_string())
            .into_bytes()
    })
}

/// The files the compiler's own declarations show as: the table of builtins and
/// the prelude's source.
const BUILTINS: &str = "vyrn/builtins.vyrn";
const PRELUDE: &str = "vyrn/prelude.vyrn";

fn definition_json(r: &Resolution, project: &Project) -> Option<String> {
    let at = (r.target_line, r.target_col, r.target_end_col);
    let (file, (line, col, end), text) = match (&r.builtin, &r.generated, &r.target_file) {
        (Some(row), ..) => {
            let doc = prelude_document(Some("std"), &project.resolver(), &|_, _| None);
            (BUILTINS, *doc.rows.get(*row)?, Some(doc.text))
        }
        (_, Some(_), _) => return None,
        (.., None) => (project.root(), at, None),
        (.., Some(f)) if f == prelude::FILE => (PRELUDE, at, Some(prelude::source().to_string())),
        (.., Some(f)) => match std_modules::STD.iter().find(|(key, _)| key == f) {
            Some((key, text)) => (*key, at, Some(text.to_string())),
            None if is_remote(f) => (f.as_str(), at, project.resolver().read(f).ok()),
            None => (f.as_str(), at, None),
        },
    };
    let text = text.map_or(String::new(), |t| format!(",\"text\":{}", json_str(&t)));
    Some(format!(
        "{{\"file\":{},\"line\":{line},\"col\":{col},\"endCol\":{end}{text}}}",
        json_str(file)
    ))
}

/// Renames the declaration the cursor names to the `new_len` bytes after the
/// project, in every `.vyrn` tab: `{"edits":{path:[[line,col,endCol,new]]}}`,
/// or `{"error"}` with why it cannot. With no new name it answers the current
/// one, `{"name"}`. The cursor may be on a use in any tab.
#[no_mangle]
pub extern "C" fn play_rename(
    src_len: usize,
    project_len: usize,
    new_len: usize,
    line: usize,
    col: usize,
) -> usize {
    let len = project_len.saturating_add(new_len);
    with_input(src_len.saturating_add(len), |all| {
        let project_end = src_len.saturating_add(project_len);
        match (
            all.get(..src_len),
            all.get(src_len..project_end),
            all.get(project_end..),
        ) {
            (Some(src), Some(project), Some(new)) => {
                rename_json(src, Project::of(project), line, col, new)
                    .unwrap_or_else(|why| format!("{{\"error\":{}}}", json_str(&why)))
            }
            _ => "{}".to_string(),
        }
        .into_bytes()
    })
}

fn rename_json(
    src: &str,
    mut project: Project,
    line: usize,
    col: usize,
    new: &str,
) -> Result<String, String> {
    let root = project.root().to_string();
    project.files.retain(|(path, _)| *path != root);
    project.files.push((root, src.to_string()));
    let mut found = analysis(src, &project);
    let mut at = (line, col);
    // A use renames the declaration it stands for, where that is.
    if let Some(r) = resolve(&found, line, col).filter(|r| r.definition) {
        if r.generated.is_some() || r.builtin.is_some() {
            return Err(format!(
                "`{}` is declared in no tab of this project",
                r.name
            ));
        }
        if let Some(file) = r.target_file {
            let tab = project.files.iter().find(|(path, _)| *path == file);
            let (_, text) = tab.ok_or_else(|| {
                format!(
                    "`{}` is declared in `{file}`, which no rename edits",
                    r.name
                )
            })?;
            let text = text.clone();
            project.path = file;
            found = analysis(&text, &project);
        }
        at = (r.target_line, r.target_col);
    }
    let target = rename::target_at(&found, project.root(), at.0, at.1)?;
    if new.is_empty() {
        return Ok(format!("{{\"name\":{}}}", json_str(&target.name)));
    }
    let maps = &found.symbol_maps;
    let names = rename::spellings(&target, maps);
    let named = (vyrn_frontend::target_at(&found, target.line, target.col))
        .ok_or("this name declares nothing")?
        .from(&target.file);
    let mut refs = Vec::new();
    for (path, text) in project.files.clone() {
        if path.ends_with(".vyrn") && names.iter().any(|n| text.contains(n)) {
            project.path = path.clone();
            let a = analysis(&text, &project);
            let here = vyrn_frontend::references_to(&a, &path, &named, &names);
            refs.push((path, here));
        }
    }
    let edits = rename::edits(&target, new, maps, &refs)?;
    let file = |(path, edits): &(String, Vec<rename::NameEdit>)| {
        let rows = (edits.iter())
            .map(|e| format!("[{},{},{},{}]", e.line, e.col, e.end_col, json_str(&e.new)));
        format!(
            "{}:[{}]",
            json_str(path),
            rows.collect::<Vec<_>>().join(",")
        )
    };
    let files = edits.iter().map(file).collect::<Vec<_>>();
    Ok(format!("{{\"edits\":{{{}}}}}", files.join(",")))
}

/// Every place the tabs name what the cursor names: `{"files":{path:[[line,col,endCol]]}}`,
/// with no file where the cursor names nothing.
#[no_mangle]
pub extern "C" fn play_references(
    src_len: usize,
    project_len: usize,
    line: usize,
    col: usize,
) -> usize {
    with_project(src_len, project_len, |src, project| {
        let files = references_in(src, project, line, col).unwrap_or_default();
        format!("{{\"files\":{{{}}}}}", files.join(",")).into_bytes()
    })
}

fn references_in(src: &str, project: &Project, line: usize, col: usize) -> Option<Vec<String>> {
    let root = project.root().to_string();
    let found = analysis(src, project);
    let target = vyrn_frontend::target_at(&found, line, col)?.from(&root);
    let named = (found.tokens.iter())
        .find(|t| t.line == line && (t.col..=t.end_col).contains(&col) && t.text != ".")?;
    let names = [named.text.as_str()];
    let mut out = Vec::new();
    let rest = project.files.iter().filter(|(path, _)| *path != root);
    let own = (root.clone(), src.to_string());
    for (path, text) in std::iter::once(&own).chain(rest) {
        if !path.ends_with(".vyrn") || !text.contains(names[0]) {
            continue;
        }
        let mut there = project.clone();
        there.path = path.clone();
        let refs = vyrn_frontend::references_to(&analysis(text, &there), path, &target, &names);
        let rows = refs
            .iter()
            .map(|r| format!("[{},{},{}]", r.line, r.col, r.end_col));
        let rows: Vec<String> = rows.collect();
        if !rows.is_empty() {
            out.push(format!("{}:[{}]", json_str(path), rows.join(",")));
        }
    }
    Some(out)
}

/// What stands above the lines of a text, in the order it is shown:
/// `{"lenses":[[line, title, act, name, [line, col], why]]}`. `act` is what a press does: `run`, `tests`,
/// `test` of that name, `theorem`, or `references` of the name declared there. The place at
/// the end is what it acts on: a theorem's first step, a declared name. `why` is what a pointer
/// over it shows, if anything. Empty for a text
/// that does not lex.
#[no_mangle]
pub extern "C" fn play_lenses(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        let lenses: Vec<String> = (lenses_of(src, project).iter())
            .map(|l| {
                let [title, name, why] = [&l.title, &l.name, &l.why].map(|s| json_str(s));
                let (line, act, (to, col)) = (l.line, l.act, l.to);
                format!("[{line},{title},\"{act}\",{name},[{to},{col}],{why}]")
            })
            .collect();
        format!("{{\"lenses\":[{}]}}", lenses.join(",")).into_bytes()
    })
}

struct Lens {
    line: usize,
    title: String,
    act: &'static str,
    name: String,
    to: (usize, usize),
    /// What a pointer over it shows, or nothing.
    why: String,
}

fn lenses_of(src: &str, project: &Project) -> Vec<Lens> {
    if lexer::lex(src).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut lens = |line, title: String, act, name: &str, to, why: &str| {
        let name = name.to_string();
        out.push(Lens {
            line,
            title,
            act,
            name,
            to,
            why: why.to_string(),
        });
    };
    let mut all = true;
    for r in vyrn_frontend::runs::runs(src) {
        match r.act {
            Act::Run => lens(r.line, "\u{25b6} Run".into(), "run", "", (r.line, 1), ""),
            Act::Test => {
                if std::mem::take(&mut all) {
                    let title = "\u{25b6} Run all tests".into();
                    lens(r.line, title, "tests", "", (r.line, 1), "");
                }
                let title = "\u{25b6} Run test".into();
                lens(r.line, title, "test", &r.name, (r.line, 1), "");
            }
            // A page has no clock fine enough to time one.
            Act::Bench => {}
        }
    }
    let found = judged(src, project, &vyrn_lower::JUDGE);
    for t in &found.theorems {
        let own = found.goals.iter().filter(|g| g.case.starts_with(&t.name));
        let steps = own.map(|g| (g.from.line, g.from.col));
        let step = steps.filter(|at| at.0 >= t.line).min();
        let to = step.unwrap_or((t.line, 1));
        lens(t.line, t.title(src), "theorem", &t.name, to, "");
    }
    let places = match found
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error)
    {
        true => Vec::new(),
        false => places(src, project),
    };
    for n in &places {
        // A press lists where the program names the function, so where it hands it over.
        let at = (found.symbols.iter())
            .find(|s| s.file.is_none() && s.line == n.line)
            .map_or((n.line, 1), |s| (s.line, s.col));
        lens(n.line, n.on.clone(), "references", &n.name, at, &n.why);
    }
    let own = |s: &&Symbol| {
        let kind = matches!(s.kind, SymbolKind::Function | SymbolKind::Type);
        kind && s.file.is_none() && s.col > 0 && s.name != "main"
    };
    let named: Vec<&Symbol> = found.symbols.iter().filter(own).collect();
    let root = project.root();
    let others: Vec<(&str, Analysis)> = (project.files.iter())
        .filter(|(path, text)| {
            let names = || named.iter().any(|s| text.contains(&s.name));
            path != root && path.ends_with(".vyrn") && names()
        })
        .map(|(path, text)| {
            let mut there = project.clone();
            there.path = path.clone();
            (path.as_str(), analysis(text, &there))
        })
        .collect();
    for s in named {
        let Some(target) = vyrn_frontend::target_at(&found, s.line, s.col) else {
            continue;
        };
        let (target, names) = (target.from(root), [s.name.as_str()]);
        let uses = std::iter::once((root, &found))
            .chain(others.iter().map(|(path, a)| (*path, a)))
            .flat_map(|(path, a)| vyrn_frontend::references_to(a, path, &target, &names))
            .filter(|r| !r.write)
            .count();
        let title = match uses {
            1 => "1 reference".to_string(),
            n => format!("{n} references"),
        };
        lens(s.line, title, "references", &s.name, (s.line, s.col), "");
    }
    out.sort_by_key(|l| l.line);
    out
}

/// What the compiler decided about a text, as `vyrn why` prints it:
///
/// - `"functions"`: `{"name","line","rows":[{"line","verb","text"}]}`, each row
///   a copy, an allocation, or a check with why it stays or goes.
/// - `"moves"`: `[line, col, label]`, where a value goes at the use that moves it.
/// - `"marks"`: `[line, col, label, hover, more]`, the glyphs an editor draws after the code
///   they are about ([`glyphs::groups`]), what each says in Markdown, where a line number links
///   to `#line=N`, and the words of its link to the rest ([`glyphs::More::title`]).
/// - `"proofs"`: `[line, text]`, the proof of each check it removed.
/// - `"goals"`: `{"case","from","to","before","after"}` per tactic and `case` arm
///   of a theorem, each goal `{"hyps","target"}`; `after` is null for an arm and
///   for a tactic that fails.
///
/// Each list is empty for a program that does not check.
#[no_mangle]
pub extern "C" fn play_why(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        why_json(src, project).into_bytes()
    })
}

/// The analysis of `src` with what `judge` says of it: its theorems, and what each line costs.
fn judged(src: &str, project: &Project, judge: &vyrn_frontend::symbols::Judge) -> Analysis {
    let src = &*project.module(src).unwrap_or(Cow::Borrowed(src));
    let files = std::sync::Arc::new(project.resolver());
    let engine = engine(files.clone());
    let opts = project.options(Default::default());
    let linked = Some((project.root(), &opts, &*files as _));
    analyze_judged(src, linked, Some(&*engine), judge)
}

fn why_json(src: &str, project: &Project) -> String {
    let a = judged(src, project, &vyrn_lower::JUDGE_ROWS);
    let list = |rows: Vec<String>| format!("[{}]", rows.join(","));
    let functions = a.cost.iter().map(|f| {
        let rows = f.lines.iter().map(|r| {
            format!(
                "{{\"line\":{},\"verb\":\"{}\",\"text\":{}}}",
                r.line,
                r.verb,
                json_str(&r.text)
            )
        });
        format!(
            "{{\"name\":{},\"line\":{},\"rows\":{}}}",
            json_str(&a.spellings.written(&f.name)),
            f.line,
            list(rows.collect())
        )
    });
    let moves = (inlay_hints(&a).into_iter()).map(|h| hint_json(h.line, h.col, &h.label));
    let link = |n: usize| format!("[line {n}](#line={n})");
    let marks = (glyphs::groups(&glyphs::rows(&a), src, &a.proofs, &link).into_iter()).map(|g| {
        let (line, col) = g.at;
        let (label, hover) = (json_str(&g.label), json_str(&g.hover));
        format!("[{line},{col},{label},{hover},\"{}\"]", g.more.title())
    });
    let proofs = (a.proofs.iter()).map(|p| format!("[{},{}]", p.line, json_str(&p.text)));
    let shown = |goals: &[ShownGoal]| {
        list(
            (goals.iter())
                .map(|g| {
                    format!(
                        "{{\"hyps\":{},\"target\":{}}}",
                        list(g.hyps.iter().map(|h| json_str(h)).collect()),
                        json_str(&g.target)
                    )
                })
                .collect(),
        )
    };
    let goals = a.goals.iter().map(|g| {
        format!(
            "{{\"case\":{},\"from\":[{},{}],\"to\":[{},{}],\"before\":{},\"after\":{}}}",
            json_str(&g.case),
            g.from.line,
            g.from.col,
            g.to.line,
            g.to.col,
            shown(&g.before),
            match &g.after {
                After::Goals(gs) => shown(gs),
                _ => "null".to_string(),
            }
        )
    });
    format!(
        "{{\"functions\":{},\"moves\":{},\"marks\":{},\"proofs\":{},\"goals\":{}}}",
        list(functions.collect()),
        list(moves.collect()),
        list(marks.collect()),
        list(proofs.collect()),
        list(goals.collect())
    )
}

/// The names of the tab by what the compiler resolves them to, as spans the page
/// paints over [`play_tokens`], and the types the text does not say, which it draws
/// in the line: `{"spans":[[start,length,class]],"hints":[[line,col,label]],
/// "symbols":[[name,kind,line,col]]}`, the last the declarations of the tab in order, or
/// `{"error":...}` for a text that does not lex. It links the project, so the page
/// asks at a pause in the typing and not on every key.
#[no_mangle]
pub extern "C" fn play_names(src_len: usize, project_len: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        names_json(src, &analysis(src, project)).into_bytes()
    })
}

fn names_json(src: &str, analysis: &Analysis) -> String {
    let lexed = match code_runs(src) {
        Ok(runs) => runs,
        Err(d) => return format!("{{\"error\":{}}}", json_str(&d.message)),
    };
    let words: Vec<_> = (lexed.iter())
        .filter(|r| r.class == Class::Keyword)
        .map(|r| r.start)
        .collect();
    let starts: Vec<usize> = std::iter::once(0)
        .chain(src.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let mut runs: Vec<(usize, usize, &str)> = (semantic_tokens(analysis).iter())
        .filter_map(|t| {
            let line = &src[*starts.get(t.line - 1)?..];
            let from = src.len() - line.len();
            let (start, stop) = (col_byte(line, t.col), col_byte(line, t.col + t.len));
            // A word of a rule stays a word, whatever else has its name.
            let written = words.binary_search(&(from + start)).is_err();
            Some((from + start, from + stop, name_css(t)?)).filter(|_| written)
        })
        .collect();
    runs.sort_unstable();
    runs.dedup_by_key(|r| r.0);
    let spans = spans_json(src, runs.into_iter());
    let lines: Vec<&str> = src.lines().collect();
    let hints = analysis
        .locals
        .iter()
        .filter(|b| b.end_col > 0)
        .filter_map(|b| {
            let line = lines.get(b.line.checked_sub(1)?)?;
            let label = type_hint_label(b, &analysis.spellings, line, b.end_col)?;
            Some(hint_json(b.line, b.end_col, &format!(": {label}")))
        });
    let mut own: Vec<_> = (analysis.symbols.iter())
        .filter(|s| s.file.is_none() && s.line > 0)
        .collect();
    own.sort_by_key(|s| (s.line, s.col));
    let symbols = own.iter().map(|s| {
        let kind = kind_name(s.kind);
        format!("[{},\"{kind}\",{},{}]", json_str(&s.name), s.line, s.col)
    });
    let symbols: Vec<String> = symbols.collect();
    format!(
        "{},\"hints\":[{}],\"symbols\":[{}]}}",
        &spans[..spans.len() - 1],
        hints.collect::<Vec<_>>().join(","),
        symbols.join(",")
    )
}

fn hint_json(line: usize, col: usize, label: &str) -> String {
    format!("[{line},{col},{}]", json_str(label))
}

/// The class of the site's token palette that paints the name `t`. A binding that
/// never changes has none: it reads as text.
fn name_css(t: &SemToken) -> Option<&'static str> {
    Some(match t.kind {
        SemKind::Namespace => "vo",
        SemKind::Type => "t",
        SemKind::Parameter => "vp",
        SemKind::Variable if t.mods.readonly => return None,
        SemKind::Variable => "vm",
        SemKind::Property => "vd",
        SemKind::Function | SemKind::Method | SemKind::Macro => "f",
    })
}

/// Completions at the 1-based `(line, col)` cursor, `col` in chars:
/// `{"items":[{"label","kind","detail","doc"}]}`, unfiltered; the page
/// filters by the typed prefix.
#[no_mangle]
pub extern "C" fn play_complete(
    src_len: usize,
    project_len: usize,
    line: usize,
    col: usize,
) -> usize {
    with_project(src_len, project_len, |src, project| {
        complete_json(src, project, line, col).into_bytes()
    })
}

/// The hover at the cursor, as `play_complete` places it:
/// `{"signature":...,"doc":...}`, or `{}` where nothing resolves. A function of the text has
/// `"at":[line,col]` too, its declaration, which a lens may say more of.
#[no_mangle]
pub extern "C" fn play_hover(src_len: usize, project_len: usize, line: usize, col: usize) -> usize {
    with_project(src_len, project_len, |src, project| {
        hover_json(resolve(&analysis(src, project), line, col), None).into_bytes()
    })
}

/// The signature of the innermost call whose parentheses hold the cursor:
/// the hover of its callee plus `"arg"`, the 0-based argument the cursor is
/// in, or `{}` outside a call.
#[no_mangle]
pub extern "C" fn play_signature(
    src_len: usize,
    project_len: usize,
    line: usize,
    col: usize,
) -> usize {
    with_project(src_len, project_len, |src, project| {
        signature_json(src, project, line, col).into_bytes()
    })
}

fn signature_json(src: &str, project: &Project, line: usize, col: usize) -> String {
    let Some((l, c, arg)) = call_at(src, line, col) else {
        return "{}".to_string();
    };
    let found = resolve(&analysis(src, project), l, c)
        .or_else(|| resolve(&analysis(&closed_call(src, l, c), project), l, c));
    hover_json(found, Some(arg))
}

/// The analysis `vyrn-lsp` answers an editor from, linked against the
/// embedded `std/` and the project's tabs.
fn analysis(src: &str, project: &Project) -> Analysis {
    let src = &*project.module(src).unwrap_or(Cow::Borrowed(src));
    let files = std::sync::Arc::new(project.resolver());
    let engine = engine(files.clone());
    analyze_linked(
        src,
        project.root(),
        &project.options(Default::default()),
        &*files,
        Some(&*engine),
    )
}

/// Routes the cursor as `vyrn-lsp` routes it: a string offers std module
/// names after `from "std/` and the keys of a finite string type, a member
/// position the receiver's members, anywhere else the names in scope and the
/// keywords.
fn complete_json(src: &str, project: &Project, line: usize, col: usize) -> String {
    let mut out = Vec::new();
    if string_context(src, line, col) {
        if let Some(prefix) = std_import_prefix(src, line, col) {
            for (key, _) in std_modules::STD {
                let Some(name) = key.strip_suffix(".vyrn") else {
                    continue;
                };
                if let Some(rest) = name.strip_prefix(prefix) {
                    out.push(item_json(rest, "module", name, None));
                }
            }
        } else {
            for c in string_literal_completions(&analysis(src, project), src, line, col) {
                out.push(completion_json(&c));
            }
        }
    } else if member_context(src, line, col) {
        for c in member_completions(
            &analysis(&with_member_name(src, line, col), project),
            line,
            col,
        ) {
            out.push(completion_json(&c));
        }
    } else if let Some(fields) = field_completions(src, project, line, col) {
        out.extend(fields.iter().map(completion_json));
    } else {
        for c in scope_completions(&analysis(src, project), line) {
            out.push(completion_json(&c));
        }
        for k in lexer::KEYWORDS.iter().chain(lexer::CONTEXTUAL) {
            out.push(item_json(k, "keyword", "keyword", None));
        }
        for t in vyrn_frontend::spelled::names() {
            out.push(item_json(t, "type", "built-in type", None));
        }
    }
    format!("{{\"items\":[{}]}}", out.join(","))
}

/// The fields that the record literal around the cursor can still give, where one starts there.
fn field_completions(
    src: &str,
    project: &Project,
    line: usize,
    col: usize,
) -> Option<Vec<Completion>> {
    let record = open_record(src, line, col)?;
    let fields = record_completions(&analysis(&record.without, project), &record);
    (!fields.is_empty()).then_some(fields)
}

/// The directory part of a `from "std/...` specifier the cursor is typing,
/// up to its last `/`, or `None` when the string is not such a specifier.
fn std_import_prefix(src: &str, line: usize, col: usize) -> Option<&str> {
    let text = src.lines().nth(line.checked_sub(1)?)?;
    let head = &text[..col_byte(text, col)];
    let quote = head.rfind('"')?;
    let spec = &head[quote + 1..];
    if !head[..quote].trim_end().ends_with("from") || !spec.starts_with("std/") {
        return None;
    }
    Some(&spec[..=spec.rfind('/')?])
}

/// `src` with a placeholder member name at a cursor right after `.`, so a
/// line still being typed parses and its receiver is typed.
fn with_member_name(src: &str, line: usize, col: usize) -> String {
    let mut out = String::with_capacity(src.len() + 1);
    for (i, text) in src.split_inclusive('\n').enumerate() {
        let at = col_byte(text, col);
        if i + 1 == line && text[..at].ends_with('.') {
            out.push_str(&text[..at]);
            out.push('x');
            out.push_str(&text[at..]);
        } else {
            out.push_str(text);
        }
    }
    out
}

/// `src` with line `line` cut to `()` after the callee at `col`, so a call
/// still being typed parses and an imported callee resolves.
fn closed_call(src: &str, line: usize, col: usize) -> String {
    let mut out = String::with_capacity(src.len());
    for (i, text) in src.split_inclusive('\n').enumerate() {
        let from = col_byte(text, col);
        match text[from..].find('(') {
            Some(p) if i + 1 == line => {
                out.push_str(&text[..from + p]);
                out.push_str("()\n");
            }
            _ => out.push_str(text),
        }
    }
    out
}

/// The byte offset of 1-based char column `col` in `text`, clamped to its end.
fn col_byte(text: &str, col: usize) -> usize {
    (text.char_indices().nth(col.saturating_sub(1))).map_or(text.len(), |(i, _)| i)
}

/// The callee token's `(line, col)` and the 0-based argument index of the
/// innermost unclosed `(` before the cursor, when an identifier names it.
fn call_at(src: &str, line: usize, col: usize) -> Option<(usize, usize, usize)> {
    let toks = lexer::lex(src).ok()?;
    // Each open bracket: its callee when it is a call's `(`, and its commas.
    let mut open: Vec<(Option<(usize, usize)>, usize)> = Vec::new();
    let mut prev: Option<&lexer::Token> = None;
    for t in toks.iter().take_while(|t| (t.line, t.col) < (line, col)) {
        match &t.tok {
            Tok::LParen => open.push((
                prev.filter(|p| matches!(p.tok, Tok::Ident(_)))
                    .map(|p| (p.line, p.col)),
                0,
            )),
            Tok::LBracket | Tok::LBrace => open.push((None, 0)),
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                open.pop();
            }
            Tok::Comma => {
                if let Some(top) = open.last_mut() {
                    top.1 += 1;
                }
            }
            _ => {}
        }
        prev = Some(t);
    }
    let (callee, arg) = open.pop()?;
    let (l, c) = callee?;
    Some((l, c, arg))
}

fn kind_name(k: SymbolKind) -> &'static str {
    match k {
        SymbolKind::Function => "function",
        SymbolKind::Type => "type",
        SymbolKind::Key => "key",
        SymbolKind::Method => "method",
        SymbolKind::Field => "field",
        SymbolKind::Param => "param",
        SymbolKind::Local => "local",
        SymbolKind::Global => "global",
    }
}

fn completion_json(c: &Completion) -> String {
    item_json(&c.label, kind_name(c.kind), &c.detail, c.doc.as_deref())
}

fn item_json(label: &str, kind: &str, detail: &str, doc: Option<&str>) -> String {
    format!(
        "{{\"label\":{},\"kind\":\"{kind}\",\"detail\":{},\"doc\":{}}}",
        json_str(label),
        json_str(detail),
        doc.map_or("null".to_string(), json_str)
    )
}

fn hover_json(r: Option<Resolution>, arg: Option<usize>) -> String {
    let Some(r) = r else {
        return "{}".to_string();
    };
    let arg = arg.map_or(String::new(), |a| format!(",\"arg\":{a}"));
    let at = match r.kind == SymbolKind::Function && r.target_file.is_none() && r.target_col > 0 {
        true => format!(",\"at\":[{},{}]", r.target_line, r.target_col),
        false => String::new(),
    };
    format!(
        "{{\"signature\":{},\"doc\":{}{arg}{at}}}",
        r.signature.as_deref().map_or("null".to_string(), json_str),
        json_str(&r.doc)
    )
}

/// `s` as a JSON string literal, quotes included, escaped by the canonical
/// table in [`vyrn_frontend::codec::escape_into`].
fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    vyrn_frontend::codec::escape_into(s, &mut out);
    out.push('"');
    out
}

/// `fixes` is the JSON of [`fixes_json`].
fn diag_json(d: &Diagnostic, fixes: &str) -> String {
    let note = match &d.note {
        Some(n) => json_str(n),
        None => "null".to_string(),
    };
    // A diagnostic in another tab, such as a grammar a generator reads, names it.
    let file = match &d.file {
        Some(f) => json_str(f),
        None => "null".to_string(),
    };
    format!(
        "{{\"file\":{file},\"line\":{},\"col\":{},\"endCol\":{},\"severity\":\"{}\",\"stage\":\"{}\",\"message\":{},\"note\":{},\"fixes\":{fixes}}}",
        d.line,
        d.col,
        d.end_col,
        match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        },
        d.stage,
        json_str(&d.message),
        note
    )
}

fn diags_json(ds: &[Diagnostic]) -> String {
    let mut out = String::from("[");
    for (i, d) in ds.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&diag_json(d, "[]"));
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A span list as `(start, len, class)` triples, parsed back out of the JSON.
    fn spans(src: &str) -> Vec<(usize, usize, String)> {
        spans_of(&tokens_json(src))
    }

    fn spans_of(json: &str) -> Vec<(usize, usize, String)> {
        let body = json
            .strip_prefix("{\"spans\":[")
            .and_then(|s| Some(&s[..s.find("],\"").or(s.len().checked_sub(2))?]))
            .unwrap_or_else(|| panic!("not a span list: {json}"));
        if body.is_empty() {
            return Vec::new();
        }
        body.split("],[")
            .map(|t| {
                let t = t.trim_start_matches('[').trim_end_matches(']');
                let f: Vec<&str> = t.split(',').collect();
                (
                    f[0].parse().unwrap(),
                    f[1].parse().unwrap(),
                    f[2].trim_matches('"').to_string(),
                )
            })
            .collect()
    }

    /// A span's text, taken out of the source by the page's offsets.
    fn slice16(src: &str, start: usize, len: usize) -> String {
        let units: Vec<u16> = src.encode_utf16().collect();
        String::from_utf16(&units[start..start + len]).unwrap()
    }

    #[test]
    fn a_span_covers_exactly_its_source_text() {
        let src = "fn main() -> Int64 {\n    print(\"hi\") // go\n    return 0\n}\n";
        let got: Vec<(String, String)> = spans(src)
            .into_iter()
            .map(|(s, l, c)| (slice16(src, s, l), c))
            .collect();
        assert_eq!(
            got,
            vec![
                ("fn".to_string(), "k".to_string()),
                ("main".to_string(), "f".to_string()),
                ("Int64".to_string(), "t".to_string()),
                ("print".to_string(), "f".to_string()),
                ("\"hi\"".to_string(), "s".to_string()),
                ("// go".to_string(), "c".to_string()),
                ("return".to_string(), "k".to_string()),
                ("0".to_string(), "n".to_string()),
            ]
        );
    }

    #[test]
    fn offsets_are_utf16_code_units_not_bytes() {
        // The emoji is one character, two UTF-16 units and four bytes, so a byte
        // offset would put every span after the comment two units early.
        let src = "// \u{1f30a}\ntype T = Int64\n";
        let last = spans(src).pop().expect("the type name is coloured");
        assert_eq!(slice16(src, last.0, last.1), "Int64");
    }

    #[test]
    fn a_capability_word_is_a_keyword_and_an_ordinary_name_is_not() {
        let classes = |src: &str| -> Vec<String> { spans(src).into_iter().map(|s| s.2).collect() };
        assert_eq!(classes("let x = consume y\n"), vec!["k", "k"]);
        assert_eq!(classes("let consumer = 1\n"), vec!["k", "n"]);
    }

    /// The runs of a page's source: a hole, a triple-quoted string with a quote in
    /// it, a syntax error mid-file and text wider than a UTF-16 unit.
    #[test]
    fn a_page_of_every_shape_has_these_runs() {
        let src = "// \u{1f30a}\nfn f(a: read T) -> String {\n    let = 1\n    return \"\u{e9}\\{a.g(1)}\"\n}\nlet q = \"\"\"x \"y\"\"\"\n";
        let got: Vec<(String, String)> = spans(src)
            .into_iter()
            .map(|(s, l, c)| (slice16(src, s, l), c))
            .collect();
        let want = [
            ("// \u{1f30a}", "c"),
            ("fn", "k"),
            ("f", "f"),
            ("read", "k"),
            ("T", "t"),
            ("String", "t"),
            ("let", "k"),
            ("1", "n"),
            ("return", "k"),
            ("\"\u{e9}", "s"),
            ("\\{", "i"),
            ("g", "f"),
            ("1", "n"),
            ("}", "i"),
            ("\"", "s"),
            ("let", "k"),
            ("\"\"\"x \"y\"\"\"", "s"),
        ];
        let want: Vec<(String, String)> = (want.iter())
            .map(|(t, c)| (t.to_string(), c.to_string()))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn an_unlexable_source_says_so_instead_of_going_blank() {
        let json = tokens_json("let s = \"unterminated\n");
        assert!(json.starts_with("{\"error\":"), "{json}");
    }

    #[test]
    fn a_program_that_compiles_reports_nothing() {
        assert_eq!(
            check_json(
                "fn main() -> Int64 {\n    return 0\n}\n",
                &Project::default()
            ),
            "{\"diagnostics\":[]}"
        );
    }

    #[test]
    fn a_diagnostic_arrives_with_its_position_and_stage() {
        let json = check_json(
            "fn main() -> Int64 {\n    return nope\n}\n",
            &Project::default(),
        );
        assert!(json.contains("\"line\":2"), "{json}");
        assert!(json.contains("\"stage\":\"check\""), "{json}");
        assert!(json.contains("\"severity\":\"error\""), "{json}");
    }

    #[test]
    fn the_standard_library_and_the_projects_tabs_are_here() {
        let std_import = check_json(
            "import { SliceError } from \"std/strings\"\nfn main() -> Int64 { return 0 }\n",
            &Project::default(),
        );
        assert_eq!(std_import, "{\"diagnostics\":[]}");
        let project = Project::of(
            r#"{"path": "app/main.vyrn", "files": {"app/other.vyrn": "export fn f() -> Int64 { return 1 }\n"}}"#,
        );
        let main = "import { f } from \"./other\"\nfn main() -> Int64 { return f() }\n";
        assert_eq!(check_json(main, &project), "{\"diagnostics\":[]}");
        // A tab the project does not hold, in the loader's own words.
        let local = check_json(
            "import { f } from \"./gone\"\nfn main() -> Int64 { return 0 }\n",
            &project,
        );
        assert!(local.contains("module not found"), "{local}");
    }

    /// A generator the page's host cannot serve says what it reaches.
    #[test]
    fn a_declined_generator_names_what_the_page_cannot_serve() {
        let project = Project::of(
            r#"{"path": "main.vyrn", "files": {"g.vyrn": "export gen fn g(path: String) -> Code {\n    let i = moduleInterface(path)\n    return vyrn\"\"\n}\n"}}"#,
        );
        let main = "import { g } from \"./g\"\nimport * as x from g(\"./g.vyrn\")\nfn main() -> Int64 { return 0 }\n";
        let json = check_json(main, &project);
        let said = "the playground cannot run `g`: its module calls `moduleInterface`";
        assert!(json.contains(said), "{json}");
    }

    /// How the page tells a module from JSON diagnostics.
    const MAGIC: &[u8] = b"\0asm";

    #[test]
    fn a_program_that_calls_the_standard_library_compiles_to_a_module() {
        let bytes = compile_result(
            "import { print } from \"std/io\"\n\
             fn main() -> Int64 {\n    print(String.join([\"a\", \"b\"], \"-\"))\n    return 0\n}\n",
            &Project::default(),
        );
        assert_eq!(
            &bytes[..4],
            MAGIC,
            "not a module: {:?}",
            &bytes[..8.min(bytes.len())]
        );
    }

    #[test]
    fn a_program_that_does_not_compile_answers_diagnostics_and_not_a_module() {
        let bytes = compile_result(
            "fn main() -> Int64 {\n    return nope\n}\n",
            &Project::default(),
        );
        let json = String::from_utf8(bytes).expect("diagnostics are UTF-8 JSON");
        assert!(json.starts_with("{\"diagnostics\":["), "{json}");
        assert!(json.contains("\"line\":2"), "{json}");
    }

    /// A panic on wasm aborts the instance silently, so an out-of-range length
    /// answers through the JSON channel.
    #[test]
    fn play_compile_length_past_the_buffer_answers_instead_of_aborting() {
        input_ptr(8); // reserve 8 zero bytes
        let n = play_compile(usize::MAX, 0);
        let json = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(result_ptr(), n) })
            .into_owned();
        assert!(json.contains("exceeds the input buffer"), "{json}");
    }

    #[test]
    fn a_grammar_is_coloured_and_checked_as_a_grammar() {
        let src = "syntax T\nexpect ^E\nA = 'a' / B\nB = [0-9]\n";
        assert_eq!(grammar_check_json(src), "{\"diagnostics\":[]}");
        let json = grammar_tokens_json(src);
        assert!(
            json.contains("[19,1,\"f\"]") && json.contains("[29,1,\"t\"]"),
            "{json}"
        );
        let broken = grammar_check_json("syntax T\nexpect ^E\nA = 'a\n");
        assert!(
            broken.contains("\"line\":3") && broken.contains("\"col\":7"),
            "{broken}"
        );
    }

    #[test]
    fn an_interpolation_hole_is_painted_as_code() {
        assert_eq!(
            tokens_json(r#"x("a\{f(1)}b")"#),
            r#"{"spans":[[0,1,"f"],[2,2,"s"],[4,2,"i"],[6,1,"f"],[8,1,"n"],[10,1,"i"],[11,2,"s"]]}"#
        );
    }

    #[test]
    fn play_tokens_length_past_the_buffer_answers_instead_of_aborting() {
        input_ptr(4);
        let n = play_tokens(0, usize::MAX);
        let json = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(result_ptr(), n) })
            .into_owned();
        assert!(json.contains("exceeds the input buffer"), "{json}");
    }

    #[test]
    fn a_control_character_in_output_survives_the_json() {
        assert_eq!(json_str("a\u{1}b\n"), "\"a\\u0001b\\n\"");
    }

    const FIELD_PATH: &str = "import { fieldPath } from \"std/validation\"\n\nfn main() -> Int64 {\n    let parts = fieldPath(\"a,b\", \",\")\n    return 0\n}\n";

    #[test]
    fn a_dot_still_being_typed_offers_the_receivers_members() {
        let src = "fn main() -> Int64 {\n    let xs = [1, 2]; xs.\n    return 0\n}\n";
        let json = complete_json(src, &Project::default(), 2, 25);
        for m in ["at", "length"] {
            assert!(json.contains(&format!("\"label\":\"{m}\"")), "{json}");
        }
        assert!(
            !json.contains("\"label\":\"push\""),
            "a fixed-size array cannot grow: {json}"
        );
    }

    /// Each name the compiler resolves, with its class. A hole is code, and a
    /// binding that never changes has no class.
    #[test]
    fn a_name_is_painted_as_what_it_resolves_to() {
        let src = "import * as io from \"std/io\"\n\ntype P = { x: Int64 }\n\nfn go(é: P) -> Int64 {\n    let mut n = é.x\n    let k = 1\n    n = n + k\n    io.print(\"\u{1f30a}\\{n}\")\n    return n\n}\n\nfn main() -> Int64 {\n    return go(P { x: 1 })\n}\n";
        let json = names_json(src, &analysis(src, &Project::of("{}")));
        let got: Vec<(String, String)> = (spans_of(&json).into_iter())
            .map(|(s, l, c)| (slice16(src, s, l), c))
            .collect();
        let has = |name: &str, class: &str| got.iter().any(|(n, c)| n == name && c == class);
        assert!(
            has("é", "vp") && has("n", "vm") && has("x", "vd"),
            "{got:?}"
        );
        assert!(
            has("io", "vo") && has("print", "f") && has("P", "t"),
            "{got:?}"
        );
        assert!(!got.iter().any(|(n, _)| n == "k"), "{got:?}");
    }

    #[test]
    fn a_name_offers_locals_imports_and_keywords() {
        let json = complete_json(FIELD_PATH, &Project::default(), 5, 5);
        for m in ["parts", "fieldPath", "main", "return"] {
            assert!(json.contains(&format!("\"label\":\"{m}\"")), "{json}");
        }
    }

    #[test]
    fn a_std_specifier_offers_the_embedded_modules() {
        let json = complete_json("import { split } from \"std/st", &Project::default(), 1, 30);
        assert!(json.contains("\"label\":\"strings\""), "{json}");
    }

    #[test]
    fn hover_on_a_std_function_shows_its_signature_and_doc() {
        let json = hover_json(
            resolve(&analysis(FIELD_PATH, &Project::default()), 4, 17),
            None,
        );
        assert!(
            json.contains("fn fieldPath(path: String, name: String)"),
            "{json}"
        );
        assert!(json.contains("and the field `name` below it."), "{json}");
    }

    #[test]
    fn signature_help_names_the_call_and_the_argument_under_the_cursor() {
        assert_eq!(call_at(FIELD_PATH, 4, 34), Some((4, 17, 1)));
        assert_eq!(call_at(FIELD_PATH, 4, 10), None);
        assert_eq!(call_at("f(g(1), [2,", 1, 12), None);
    }

    #[test]
    fn signature_help_resolves_an_imported_callee_while_its_call_is_open() {
        let open = FIELD_PATH.replace("fieldPath(\"a,b\", \",\")", "fieldPath(\"a,b\", ");
        let json = signature_json(&open, &Project::default(), 4, 34);
        assert!(
            json.contains("fn fieldPath(path: String, name: String)"),
            "{json}"
        );
        assert!(json.contains("\"arg\":1"), "{json}");
    }

    /// A type, a field and a function another tab declares, asked for at each
    /// kind of cursor.
    #[test]
    fn the_editor_answers_from_the_projects_other_tabs() {
        let project = Project::of(
            r#"{"path": "app/main.vyrn", "files": {"app/shape.vyrn": "export type Point = { export x: Int64 }\nexport fn at(x: Int64) -> Point { return Point { x: x } }\n"}}"#,
        );
        let src = "import { at } from \"./shape\"\nfn main() -> Int64 {\n    let p = at(1)\n    return p.x\n}\n";
        let members = complete_json(src, &project, 4, 14);
        assert!(members.contains("\"label\":\"x\""), "{members}");
        let hover = hover_json(resolve(&analysis(src, &project), 3, 13), None);
        assert!(hover.contains("fn at(x: Int64) -> Point"), "{hover}");
        let call = signature_json(src, &project, 3, 16);
        assert!(call.contains("\"arg\":0"), "{call}");
    }

    /// The row [`files_json`] gives `path` in a project of `files`, with the
    /// language configuration cut to whether there is one.
    fn file_row(files: &[(&str, &str)], path: &str) -> String {
        let owned = |(p, t): &(&str, &str)| (p.to_string(), t.to_string());
        let project = Project {
            path: String::new(),
            files: files.iter().map(owned).collect(),
            ..Project::default()
        };
        let json = files_json(&project);
        let at = json.find(&json_str(path)).expect("the file has a row");
        let row = &json[at + json_str(path).len() + 1..];
        let key = ",\"editing\":";
        let (says, editing) = row.split_once(key).expect("a row says `editing`");
        format!("{says}{key}{}", !editing.starts_with("null"))
    }

    #[test]
    fn a_file_is_what_the_editor_registers_its_extension_as() {
        let row = |path| file_row(&[(path, "")], path);
        assert_eq!(
            row("a/m.vyrn"),
            r#"{"kind":"vyrn","name":"Vyrn","icon":null,"editing":true"#
        );
        assert_eq!(
            row("m.von"),
            r#"{"kind":"vyrn","name":"VON","icon":null,"editing":true"#
        );
        assert_eq!(
            row("g.syntax"),
            r#"{"kind":"syntax","name":"Vyrn Syntax","icon":null,"editing":true"#
        );
        // A component is no program of its own, so nothing here checks it.
        assert_eq!(
            row("card.vyx"),
            r#"{"kind":"","name":"Vyx","icon":null,"editing":true"#
        );
        assert_eq!(
            row("notes.md"),
            r#"{"kind":"","name":null,"icon":null,"editing":false"#
        );
    }

    #[test]
    fn a_lens_says_what_stands_on_its_line_and_what_a_press_does() {
        let src = "import { twice } from \"./b\"\nimport { List, append, Nil, Cons } from \"std/logic\"\nfn one() -> Int64 {\n    return 1\n}\n\nfn main() -> Int64 {\n    return twice(one()) + one()\n}\n\ntheorem same<T>(xs: List<T>) where append(xs, Nil) == xs {\n    induction xs {\n        Nil => simp(append),\n        Cons(h, t), ih => simp(append, ih),\n    }\n}\n\ntest \"a\" {\n}\n\ntest \"b\" {\n}\n";
        let b = "export fn twice(n: Int64) -> Int64 {\n    return n + 1\n}\n";
        let mut project = Project {
            path: "a.vyrn".into(),
            files: vec![("a.vyrn".into(), src.into()), ("b.vyrn".into(), b.into())],
            ..Project::default()
        };
        let said = |src: &str, project: &Project| -> Vec<String> {
            (lenses_of(src, project).into_iter())
                .map(|l| format!("{} {} [{} {}] {:?}", l.line, l.title, l.act, l.name, l.to))
                .collect()
        };
        assert_eq!(
            said(src, &project),
            [
                "3 2 references [references one] (3, 4)",
                "7 \u{25b6} Run [run ] (7, 1)",
                "11 \u{2713} proved [theorem same] (12, 5)",
                "18 \u{25b6} Run all tests [tests ] (18, 1)",
                "18 \u{25b6} Run test [test a] (18, 1)",
                "21 \u{25b6} Run test [test b] (21, 1)",
            ]
        );
        // The import and the call of the other tab.
        project.path = "b.vyrn".into();
        assert_eq!(
            said(b, &project),
            ["1 2 references [references twice] (1, 11)"]
        );
    }

    /// The kernel stands in one tab and the call that hands it to a GPU in another.
    #[test]
    fn a_lens_says_where_a_function_runs() {
        let kernels = "fn twice(i: Int64) -> Int64 {\n    return i * 2\n}\n\nexport fn next(i: Int64) -> Int64 {\n    return twice(i) + 1\n}\n\nexport fn plain(i: Int64) -> Int64 {\n    return i\n}\n";
        let main = "import { print } from \"std/io\"\nimport { Gpu } from \"std/gpu\"\nimport { Kernels } from \"std/gpu/kernels\"\nimport { next, plain } from \"./kernels\"\n\nfn main() -> Int64 {\n    let Some(gpu) = Gpu.open() else { return 1 }\n    let all = await gpu.fill(4, next)\n    print(\"\\{all[plain(0)]}\")\n    return 0\n}\n";
        let project = Project {
            path: "kernels.vyrn".into(),
            files: vec![
                ("kernels.vyrn".into(), kernels.into()),
                ("main.vyrn".into(), main.into()),
            ],
            ..Project::default()
        };
        let said: Vec<String> = (lenses_of(kernels, &project).into_iter())
            .filter(|l| !l.why.is_empty())
            .map(|l| {
                format!(
                    "{} {} [{} {}] {:?} {}",
                    l.line, l.title, l.act, l.name, l.to, l.why
                )
            })
            .collect();
        // The hover of a use names the place the lens is of.
        let read = analysis(kernels, &project);
        let over = hover_json(resolve(&read, 6, 12), None);
        assert!(over.ends_with(",\"at\":[1,4]}"), "{over}");
        assert_eq!(
            said,
            [
                "1 GPU [references twice] (1, 4) Runs on the GPU: called by `next`.",
                "5 GPU [references next] (5, 11) Runs on the GPU: as `f` of `Gpu.fill`.",
            ]
        );
    }

    /// A `.von` tab is checked as the value it holds, and its keys come from the type.
    #[test]
    fn a_project_file_is_checked_and_completed() {
        let text = "import type { Project } from \"std/project\"\nProject {\n    mian: \"a\",\n}\n";
        let p = project(&[("vyrn.von", text)], "vyrn.von");
        let said = check_json(text, &p);
        assert!(
            said.contains("record `Project` has no field `mian`"),
            "{said}"
        );
        let text = text.replace("mian: \"a\",", "ma");
        let offered = complete_json(&text, &p, 3, 7);
        assert!(
            offered.contains("\"main\"") && !offered.contains("keyword"),
            "{offered}"
        );
    }

    /// The nearest manifest's last matching entry decides, as the compiler
    /// reads it, and an unreadable manifest decides nothing.
    #[test]
    fn a_projects_languages_entry_decides_its_files() {
        let calc = r#"import type { Project } from "std/project"
Project {
    languages: [Language { files: "*.calc", module: "" }, Language { files: "**/*.calc", module: "./calc", icon: "icons/c.svg" }, Language { files: "*.syntax", module: "" }],
}
"#;
        let files = [
            ("p/vyrn.von", calc),
            ("p/calc.vyrn", ""),
            ("p/icons/c.svg", "<svg/>"),
            ("p/a.calc", ""),
            ("p/deep/b.calc", ""),
            ("p/g.syntax", ""),
            (
                "p/q/vyrn.von",
                "import type { Project } from \"std/project\"\nProject {}\n",
            ),
            ("p/q/c.calc", ""),
            ("c.calc", ""),
        ];
        let own =
            r#"{"kind":"","name":"Vyrn language file","icon":"p/icons/c.svg","editing":false"#;
        let plain = r#"{"kind":"","name":null,"icon":null,"editing":false"#;
        assert_eq!(file_row(&files, "p/a.calc"), own);
        assert_eq!(file_row(&files, "p/deep/b.calc"), own);
        for path in ["p/g.syntax", "p/q/c.calc", "c.calc"] {
            assert_eq!(file_row(&files, path), plain, "{path}");
        }
        let broken = [("vyrn.von", "Project {"), ("m.vyrn", "")];
        assert!(file_row(&broken, "m.vyrn").contains("\"kind\":\"vyrn\""));
    }

    /// An icon is a tab of the project or nothing: a path that leaves the
    /// project, an absolute one and an address of the web name no tab.
    #[test]
    fn an_icon_outside_the_project_is_refused() {
        for icon in [
            "../../x.svg",
            "/etc/x.svg",
            "C:/x.svg",
            "https://x.y/x.svg",
            "data:,x",
        ] {
            let entry = format!(r#"Language {{ files: "*.calc", module: "", icon: "{icon}" }}"#);
            let manifest = format!("import type {{ Project }} from \"std/project\"\nProject {{ languages: [{entry}] }}\n");
            let files = [("p/vyrn.von", &*manifest), ("p/a.calc", "")];
            let row = file_row(&files, "p/a.calc");
            assert!(row.contains("\"icon\":null"), "{icon}: {row}");
            let project = project(&files, "p/a.calc");
            let read =
                project_file("p/vyrn.von", &manifest, &project.resolver()).expect("it checks");
            let said = languages_of(&read, "p", &|f| {
                let f = normalize(f);
                project.files.iter().any(|(p, _)| *p == f)
            });
            assert!(said.is_err_and(|e| e.ends_with(&format!("no icon {icon}"))));
        }
    }

    fn project(tabs: &[(&str, &str)], open: &str) -> Project {
        Project {
            path: open.to_string(),
            files: (tabs.iter())
                .map(|(p, t)| (p.to_string(), t.to_string()))
                .collect(),
            ..Project::default()
        }
    }

    const SHAPE: &str = "export fn area(w: Int64) -> Int64 {\n    return w * w\n}\n";
    const USER: &str = "import { area } from \"./shape\"\nimport { print } from \"std/io\"\n\nfn main() -> Int64 {\n    print(\"\\{area(3)}\")\n    return area(2)\n}\n";

    #[test]
    fn a_definition_is_a_tab_or_carries_the_text_of_its_file() {
        let p = project(
            &[("a/shape.vyrn", SHAPE), ("a/main.vyrn", USER)],
            "a/main.vyrn",
        );
        let at = |line, col| {
            let r = resolve(&analysis(USER, &p), line, col).filter(|r| r.definition);
            r.and_then(|r| definition_json(&r, &p)).unwrap_or_default()
        };
        assert_eq!(
            at(6, 13),
            r#"{"file":"a/shape.vyrn","line":1,"col":11,"endCol":15}"#
        );
        assert!(
            at(5, 6).starts_with(r#"{"file":"std/io.vyrn","line":"#),
            "{}",
            at(5, 6)
        );
        assert!(at(5, 6).contains(r#","text":""#));
    }

    /// From a use in another tab, a rename edits the declaration, the import and
    /// each call, and nothing in `std/`.
    #[test]
    fn a_rename_from_a_use_edits_every_tab() {
        let open = || {
            project(
                &[("a/shape.vyrn", SHAPE), ("a/main.vyrn", USER)],
                "a/main.vyrn",
            )
        };
        assert_eq!(
            rename_json(USER, open(), 6, 13, "").unwrap(),
            r#"{"name":"area"}"#
        );
        assert_eq!(
            rename_json(USER, open(), 6, 13, "square").unwrap(),
            r#"{"edits":{"a/shape.vyrn":[[1,11,15,"square"]],"a/main.vyrn":[[1,10,14,"square"],[5,14,18,"square"],[6,12,16,"square"]]}}"#
        );
        let why = rename_json(USER, open(), 5, 6, "say").unwrap_err();
        assert!(why.contains("std/io.vyrn"), "{why}");
        assert!(rename_json(USER, open(), 6, 13, "two words").is_err());
    }

    #[test]
    fn tests_compile_to_one_export_each() {
        let src = "import { assertEq } from \"std/assert\"\n\nfn two() -> Int64 {\n    return 2\n}\n\ntest \"holds\" {\n    assertEq(two(), 2)\n}\n\ntest \"fails\" {\n    assertEq(two(), 3)\n}\n";
        let bytes = module_or_diags(src, &Project::default(), Some(TESTS), |p, world| {
            assert_eq!(p.tests.len(), 2);
            vyrn_codegen::direct::compile(p, world, &vyrn_codegen::direct::no_translator)
        });
        assert!(
            bytes.starts_with(b"\0asm"),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        for k in 0..2 {
            let door = bodies::door(k);
            assert!(bytes.windows(door.len()).any(|w| w == door.as_bytes()));
        }
    }

    #[test]
    fn why_says_which_checks_stay_and_shows_a_theorems_goals() {
        let src = "fn at(xs: Array<Int64>, i: Int64) -> Int64 {\n    return xs[i]\n}\n\nexport fn first(xs: Array<Int64>, i: Int64) -> Int64 {\n    return at(xs, i)\n}\n";
        let why = why_json(src, &Project::default());
        assert!(why.contains(r#""name":"at""#), "{why}");
        assert!(why.contains(r#""line":2,"verb":"check kept""#), "{why}");
        let src = include_str!("../../../examples/reverse.vyrn");
        let why = why_json(src, &Project::default());
        assert!(why.contains(r#""goals":[{"case":""#), "{why}");
        assert!(why.contains(r#""target":""#), "{why}");
    }

    #[test]
    fn a_refused_name_offers_its_import() {
        let src = "fn main() -> Int64 {\n    let s = [\"a\", \"b\"]\n    print(leftPad(\"a\", 3))\n    return area(2)\n}\n";
        let project = Project {
            path: "main.vyrn".into(),
            files: vec![(
                "lib/shape.vyrn".into(),
                "export fn area(x: Int64) -> Int64 { return x }\n".into(),
            )],
            ..Project::default()
        };
        let got = check_json(src, &project);
        assert!(
            got.contains("\"title\":\"Import `area` from \\\"./lib/shape\\\"\""),
            "{got}"
        );
        assert!(
            got.contains("import { area } from \\\"./lib/shape\\\"\\n\\n"),
            "{got}"
        );
    }

    #[test]
    fn a_binding_whose_line_hides_its_type_has_a_hint() {
        let src = "fn pick() -> Int64 { return 3 }\nfn main() -> Int64 {\n    let n = pick()\n    let m = 4\n    return n + m\n}\n";
        let got = names_json(src, &analysis(src, &Project::default()));
        assert!(got.contains("\"hints\":[[3,10,\": Int64\"]]"), "{got}");
        assert!(got.contains("[\"pick\",\"function\",1,4]"), "{got}");
    }

    #[test]
    fn references_are_found_in_every_tab() {
        let shape = "export fn area(x: Int64) -> Int64 { return x }\n";
        let src =
            "import { area } from \"./shape\"\nfn main() -> Int64 { return area(1) + area(2) }\n";
        let project = Project {
            path: "main.vyrn".into(),
            files: vec![("shape.vyrn".into(), shape.into())],
            ..Project::default()
        };
        let got = references_in(src, &project, 2, 30).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0], "\"main.vyrn\":[[1,10,14],[2,29,33],[2,39,43]]");
        assert_eq!(got[1], "\"shape.vyrn\":[[1,11,15]]");
    }

    #[test]
    fn std_offers_its_exports_once_each_with_a_module() {
        let all = std_exports();
        assert!(all
            .iter()
            .any(|e| e.name == "print" && e.module == "std/io"));
        assert!(all.iter().all(|e| !e.module.contains(".")));
    }

    /// What a call that takes a text and a project answers for `src` in `project`.
    fn answered(call: extern "C" fn(usize, usize) -> usize, src: &str, project: &str) -> String {
        let input = format!("{src}{project}");
        let at = input_ptr(input.len());
        // SAFETY: `input_ptr` reserved `input.len()` bytes at `at`.
        unsafe { std::ptr::copy_nonoverlapping(input.as_ptr(), at, input.len()) };
        call(src.len(), project.len());
        RESULT.with(|r| String::from_utf8_lossy(&r.borrow()).into_owned())
    }

    #[test]
    fn a_call_names_the_absent_files_it_read_until_it_has_them() {
        let src = "import { one } from \"./a\"\n\nfn main() -> Int64 {\n    return one()\n}\n";
        let a = r#""lib/a.vyrn":"import { two } from \"../b\"\n\nexport fn one() -> Int64 {\n    return two()\n}\n""#;
        let b = r#""b.vyrn":"export fn two() -> Int64 {\n    return 2\n}\n""#;
        let names = |files: &str, absent: &str| {
            let project =
                format!(r#"{{"path":"lib/main.vyrn","files":{{{files}}},"absent":[{absent}]}}"#);
            answered(play_names, src, &project)
        };
        let other = r#""other.vyrn""#;
        let first = names("", &format!(r#""lib/a.vyrn","b.vyrn",{other}"#));
        assert_eq!(first, r#"{"needs":["lib/a.vyrn"],"packages":[]}"#);
        assert_eq!(
            names(a, &format!(r#""b.vyrn",{other}"#)),
            r#"{"needs":["b.vyrn"],"packages":[]}"#
        );
        assert!(names(&format!("{a},{b}"), other).starts_with("{\"spans\""));
    }

    #[test]
    fn a_file_whose_manifest_is_absent_needs_it() {
        let project = r#"{"path":"","files":{"a/x.vyrn":""},"absent":["a/vyrn.von"]}"#;
        let at = input_ptr(project.len());
        // SAFETY: `input_ptr` reserved `project.len()` bytes at `at`.
        unsafe { std::ptr::copy_nonoverlapping(project.as_ptr(), at, project.len()) };
        play_files(project.len());
        let said = RESULT.with(|r| String::from_utf8_lossy(&r.borrow()).into_owned());
        assert_eq!(said, r#"{"needs":["a/vyrn.von"],"packages":[]}"#);
    }

    #[test]
    fn a_dependency_is_read_by_the_pin_of_the_projects_lock() {
        let src = "import { one } from \"pad\"\n\nfn main() -> Int64 {\n    return one()\n}\n";
        let pad =
            "import { two } from \"./two\"\n\nexport fn one() -> Int64 {\n    return two()\n}\n";
        let two = "export fn two() -> Int64 {\n    return 2\n}\n";
        let base = "github:o/r@v1";
        let manifest = format!(
            r#"import type {{ Project }} from "std/project"
Project {{ dependencies: ["pad": "{base}/pad"] }}
"#
        );
        let row = |name: &str, sha: &str| format!("{base}/{name}.vyrn\thttps://h/{name}\t{sha}\n");
        let lock = row("pad", "s1") + &row("two", "s2");
        let ask = |lock: &str, more: &str, packages: &str| {
            let manifest = json_str(&manifest);
            let lock = json_str(lock);
            let project = format!(
                r#"{{"path":"a/main.vyrn","files":{{"a/vyrn.von":{manifest},"a/vyrn.lock":{lock}{more}}}{packages}}}"#
            );
            answered(check_vyrn, src, &project)
        };
        let has = |sha: &str, text: &str| format!(r#""{sha}":{}"#, json_str(text));
        let sent = |rows: &str| format!(r#","packages":{{{rows}}}"#);
        let wants = |name: &str, sha: &str| {
            format!(r#"{{"needs":[],"packages":[{{"url":"https://h/{name}","sha256":"{sha}"}}]}}"#)
        };
        assert_eq!(ask(&lock, "", &sent("")), wants("pad", "s1"));
        assert_eq!(ask(&lock, "", &sent(&has("s1", pad))), wants("two", "s2"));
        let both = format!("{},{}", has("s1", pad), has("s2", two));
        assert_eq!(ask(&lock, "", &sent(&both)), r#"{"diagnostics":[]}"#);
        // Why one did not come is the import's error, and so is a missing pin.
        let failed = sent(r#""s1":{"error":"the host is down"}"#);
        assert!(ask(&lock, "", &failed).contains("the host is down"));
        assert!(ask("", "", &sent("")).contains("is not pinned in vyrn.lock"));
        // A page that fetches nothing is not asked to.
        assert!(ask(&lock, "", "").contains("not loaded: github:o/r@v1/pad.vyrn"));
        // A vendored copy serves once its hash is the pin's.
        let sha = sha256_hex(two.as_bytes());
        let lock = row("pad", "s1") + &row("two", &sha);
        let vendored = |text: &str| format!(r#","a/vyrn_vendor/sha256/{sha}":{}"#, json_str(text));
        let first = sent(&has("s1", pad));
        assert_eq!(ask(&lock, &vendored(two), &first), r#"{"diagnostics":[]}"#);
        assert!(ask(&lock, &vendored("other"), &first).contains("does not match its sha256"));
    }

    extern "C" fn check_vyrn(src_len: usize, project_len: usize) -> usize {
        with_project(src_len, project_len, |src, project| {
            check_json(src, project).into_bytes()
        })
    }
}
