//! A synchronous Language Server Protocol server for Vyrn, over stdio.
//!
//! A pure adapter: every answer comes from [`vyrn_frontend::analyze`] and the
//! queries over its result. One blocking `lsp-server` loop runs on a worker
//! thread with a large stack; no async runtime. Diagnostics are pushed on each
//! change; requests are answered in order.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use vyrn_frontend::loader::{import_specifier, ModuleResolver};
use vyrn_frontend::session::Session;
use vyrn_genwasm::engine;

mod contracts;
mod cost;
mod proofs;
mod references;
mod rename;

use lsp_server::{Connection, Message, Notification, Request, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument, DidOpenTextDocument,
    DidSaveTextDocument, Notification as _, PublishDiagnostics,
};
use lsp_types::request::{RegisterCapability, Request as _, UnregisterCapability};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CompletionItem, CompletionItemKind, CompletionItemLabelDetails,
    CompletionList, CompletionOptions, CompletionParams, CompletionResponse, CompletionTextEdit,
    Diagnostic as LspDiagnostic, DiagnosticSeverity, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidChangeWatchedFilesRegistrationOptions,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentFormattingParams, DocumentHighlight, DocumentHighlightKind, DocumentHighlightParams,
    DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse, Documentation, FileSystemWatcher,
    GlobPattern, GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents, HoverParams,
    InitializeResult, InlayHint, InlayHintKind, InlayHintLabel, InlayHintLabelPart,
    InlayHintOptions, InlayHintParams, InlayHintServerCapabilities, InsertTextFormat, Location,
    LocationLink, MarkupContent, MarkupKind, OneOf, Position, PrepareRenameResponse,
    PublishDiagnosticsParams, Range, Registration, RegistrationParams, RelativePattern,
    RenameOptions, RenameParams, SemanticToken, SemanticTokenModifier, SemanticTokenType,
    SemanticTokens, SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions,
    SemanticTokensParams, SemanticTokensRangeParams, SemanticTokensRangeResult,
    SemanticTokensResult, SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions, TextEdit, Url, WorkspaceEdit,
};

use vyrn_frontend::audience::ClaimKind;
use vyrn_frontend::chains;
use vyrn_frontend::imports;
use vyrn_frontend::symbolmap::{same_file, MappedSymbol};
use vyrn_frontend::symbols::FnNote;
use vyrn_frontend::{
    analyze_judged, class_completions, class_site, class_token_hover, member_completions,
    member_context, references, resolve, scope_completions, string_context,
    string_literal_completions, Analysis, Completion, RefRange, SemKind, SemMods, SymbolKind,
};

/// Whether the client asked for what each line costs ([`cost`]): its `costHints`
/// initialization option, on when it sends none.
static COST_HINTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn cost_hints() -> bool {
    COST_HINTS.get().copied().unwrap_or(true)
}

/// Whether the cost hints are glyphs ([`cost`]): the `hintStyle` initialization option is
/// `compact`, or absent. `full` draws them as words.
static COMPACT_HINTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn compact_hints() -> bool {
    COMPACT_HINTS.get().copied().unwrap_or(true)
}

/// Whether the client draws the cost rows itself from `vyrn/costRows`: the
/// `costRendering` initialization option is `decorations`. Such a client gets no cost
/// inlay hints.
static COST_DECORATIONS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn cost_decorations() -> bool {
    COST_DECORATIONS.get().copied().unwrap_or(false)
}

/// The pipeline every analysis runs. It computes the cost of each function only when a hint
/// or a lens will show it.
fn judge() -> &'static vyrn_frontend::Judge {
    if cost_hints() {
        &vyrn_lower::JUDGE_COST
    } else {
        &vyrn_lower::JUDGE
    }
}

/// Analyze `text` through the pipeline `vyrn check` runs, with the project
/// the document's path lies in, under the server's `session`; an untitled
/// buffer loads as [`analyze_judged`] says. `overlays` maps every open
/// buffer's path to its live text, read in place of the file.
fn analyze_doc(
    session: &Arc<Session>,
    uri: &Url,
    text: &str,
    overlays: &HashMap<String, String>,
) -> Analysis {
    let mut analysis = analyze_doc_with(session, uri, text, overlays, judge());
    let refused = |d: &vyrn_frontend::diagnostics::Diagnostic| {
        d.severity == vyrn_frontend::diagnostics::Severity::Error
    };
    if analysis.claims && !analysis.diagnostics.iter().any(refused) {
        let refused = built(session, uri, overlays, |path, opts, resolver| {
            vyrn_genwasm::unsettled(text, path, opts, resolver, &*engine())
        });
        analysis.diagnostics.extend(refused);
    }
    analysis
}

/// What `read` finds in the program at `uri`, given a session of its own: the editor's keeps
/// judgments, and builds no body it kept one for.
fn built<T>(
    session: &Arc<Session>,
    uri: &Url,
    overlays: &HashMap<String, String>,
    read: impl FnOnce(&str, &vyrn_frontend::loader::LoadOptions, &EditorResolver) -> Vec<T>,
) -> Vec<T> {
    static BUILT: std::sync::OnceLock<Arc<Session>> = std::sync::OnceLock::new();
    let Some((mut opts, resolver, path, _)) = load_context(session, uri, overlays) else {
        return Vec::new();
    };
    opts.session = Some(BUILT.get_or_init(|| Session::new(false)).clone());
    read(&path, &opts, &resolver)
}

/// What a build of `text`, the document `uri`, keeps and proves, read under `session`
/// ([`vyrn_genwasm::proved`]).
fn proved_by(
    session: &Arc<Session>,
    uri: &Url,
    text: &str,
    overlays: &HashMap<String, String>,
) -> Option<(Vec<vyrn_frontend::FnCost>, Vec<FnNote>)> {
    let (opts, resolver, path, _) = load_context(session, uri, overlays)?;
    vyrn_genwasm::proved(text, &path, &opts, &resolver, &*engine())
}

/// [`analyze_doc`] through `judge`.
fn analyze_doc_with(
    session: &Arc<Session>,
    uri: &Url,
    text: &str,
    overlays: &HashMap<String, String>,
    judge: &vyrn_frontend::Judge,
) -> Analysis {
    let (opts, resolver, path, manifest_error) = match load_context(session, uri, overlays) {
        Some(ctx) => ctx,
        None => {
            let opts = vyrn_frontend::loader::LoadOptions {
                std_root: std_root(),
                session: Some(session.clone()),
                ..Default::default()
            };
            let linker = Some(("untitled.vyrn", &opts, &**session as &dyn ModuleResolver));
            return analyze_judged(text, linker, Some(&*engine()), judge);
        }
    };
    let mut analysis = analyze_judged(
        text,
        Some((&path, &opts, &resolver)),
        Some(&*engine()),
        judge,
    );
    // A manifest that does not parse would drop the import map and audience
    // rules silently, so it is an error on the open document.
    if let Some(e) = manifest_error {
        analysis.diagnostics.insert(
            0,
            vyrn_frontend::diagnostics::Diagnostic::error(1, 0, "parse", e).with_note(
                "note: the project's import map and audience rules cannot be read, \
                 so this file is analyzed without them"
                    .to_string(),
            ),
        );
    }
    // `VYRN_BUILD_PROFILE=1`: the phase table of one analysis, the cost of a
    // keystroke.
    if vyrn_frontend::prof::phases_on() {
        eprint!("{}", vyrn_frontend::prof::phase_table());
    }
    analysis
}

/// Build the load options + overlay-aware resolver + slash path for `uri`
/// under `session`, or `None` for an untitled buffer with no filesystem path.
fn load_context(
    session: &Arc<Session>,
    uri: &Url,
    overlays: &HashMap<String, String>,
) -> Option<(
    vyrn_frontend::loader::LoadOptions,
    EditorResolver,
    String,
    Option<String>,
)> {
    let path = file_path(uri)?.to_string_lossy().replace('\\', "/");
    let mut opts = vyrn_frontend::loader::LoadOptions {
        std_root: std_root(),
        session: Some(session.clone()),
        ..Default::default()
    };
    let found = match std::path::Path::new(&path).parent() {
        Some(d) => manifest_of(d),
        None => Ok(None),
    };
    let mut manifest_error = None;
    let manifest_dir = match found {
        Ok(m) => m.map(|m| {
            m.load_options(&mut opts);
            m.dir
        }),
        Err(e) => {
            manifest_error = Some(e);
            None
        }
    };
    let resolver = EditorResolver {
        manifest_dir,
        overlays: overlays.clone(),
        session: session.clone(),
    };
    Some((opts, resolver, path, manifest_error))
}

// The project context is read by the build's own reader, so the editor never
// answers a different question from the build.
use vyrn_frontend::manifest::{find as find_manifest, pinned_blob, Lock};

/// The std root, found once: every request's load asks, and the search stats
/// the directories above the executable.
fn std_root() -> Option<String> {
    static ROOT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ROOT.get_or_init(vyrn_frontend::manifest::std_root).clone()
}

/// The manifest `find_manifest` reads for `dir`, read again only when the
/// nearest `vyrn.json`, or its absence, changes length or modification time:
/// every request asks, and a parse costs about 0.2 ms.
fn manifest_of(dir: &std::path::Path) -> Result<Option<vyrn_frontend::manifest::Manifest>, String> {
    type Stamp = Option<(u64, Option<std::time::SystemTime>)>;
    type Kept = (
        Stamp,
        Result<Option<vyrn_frontend::manifest::Manifest>, String>,
    );
    thread_local! {
        static MANIFESTS: RefCell<HashMap<std::path::PathBuf, Kept>> = RefCell::new(HashMap::new());
    }
    let file = vyrn_frontend::manifest::app_root(dir).join("vyrn.json");
    let stamp: Stamp = std::fs::metadata(&file)
        .ok()
        .map(|m| (m.len(), m.modified().ok()));
    MANIFESTS.with(|kept| {
        if let Some((_, m)) = kept.borrow().get(&file).filter(|(s, _)| *s == stamp) {
            return m.clone();
        }
        let m = find_manifest(dir);
        // A build that fetches a package changes what the manifest says, and not its file.
        let here = |l: &vyrn_frontend::manifest::Library| l.package.as_ref().is_none_or(|p| p.held);
        if !matches!(&m, Ok(Some(m)) if !m.libraries.iter().all(here)) {
            kept.borrow_mut().insert(file, (stamp, m.clone()));
        }
        m
    })
}

/// Read-only, offline module resolver: local paths from open buffers or disk;
/// remote specifiers from `vyrn_vendor/` or the user cache, only when
/// `vyrn.lock` pins them. Never fetches.
struct EditorResolver {
    /// Directory holding `vyrn.json` (and thus `vyrn.lock` / `vyrn_vendor/`),
    /// if the document is inside a project.
    manifest_dir: Option<String>,
    /// Live text of every open buffer (slash path -> text). Empty for a plain
    /// analysis.
    overlays: HashMap<String, String>,
    /// The disk as the server last saw it.
    session: Arc<Session>,
}

impl vyrn_frontend::loader::ModuleResolver for EditorResolver {
    fn read(&self, resolved: &str) -> Result<String, String> {
        if !vyrn_frontend::loader::is_remote(resolved) {
            // Overlay keys are normalized; `resolved` keeps the loader's case.
            if let Some(text) = self
                .overlays
                .get(&vyrn_frontend::origin::OriginMaps::norm_path_key(resolved))
            {
                return Ok(text.clone());
            }
            return self.session.read(resolved);
        }
        let dir = self
            .manifest_dir
            .as_deref()
            .ok_or_else(|| "remote import outside a vyrn.json project".to_string())?;
        let lock = Lock::in_project(dir)?;
        let (_, sha) = lock.pin(resolved)?;
        // Vendor, then the user cache, hash-verified as the build reads it.
        pinned_blob(Some(dir), sha).unwrap_or_else(|| {
            Err(format!(
                "`{resolved}` is pinned but not cached \u{2014} run `vyrn check` once to fetch it"
            ))
        })
    }

    /// A file no buffer overlays is the disk's bytes, which need not be UTF-8.
    fn read_bytes(&self, resolved: &str) -> Result<Vec<u8>, String> {
        let key = vyrn_frontend::origin::OriginMaps::norm_path_key(resolved);
        match vyrn_frontend::loader::is_remote(resolved) || self.overlays.contains_key(&key) {
            true => self.read(resolved).map(String::into_bytes),
            false => self.session.read_bytes(resolved),
        }
    }
    /// The listings and the generator cache are the disk's; only `read` differs
    /// from a build. The shared cache lets a keystroke reuse a build's generation.
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        self.session.list_kinds(resolved)
    }
    fn gen_cache_get(&self, key: &str) -> Option<String> {
        vyrn_frontend::loader::DiskResolver.gen_cache_get(key)
    }
    fn gen_cache_put(&self, key: &str, value: &str) {
        vyrn_frontend::loader::DiskResolver.gen_cache_put(key, value)
    }
}

/// Appends a line to `$VYRN_LSP_LOG`, else `%TEMP%/vyrn-lsp-debug.log`. Always
/// on, so opening a file produces a trace.
fn dbg_log(msg: &str) {
    use std::io::Write;
    let path = std::env::var("VYRN_LSP_LOG").unwrap_or_else(|_| {
        let tmp = std::env::var("TEMP")
            .or_else(|_| std::env::var("TMPDIR"))
            .unwrap_or_else(|_| ".".into());
        format!("{tmp}/vyrn-lsp-debug.log")
    });
    // One write per line: `writeln!` on a `File` writes each piece apart, and
    // two servers appending to one log split each other's lines.
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = f.write_all(format!("{msg}\n").as_bytes());
    }
}

fn main() {
    let (connection, io_threads) = Connection::stdio();
    dbg_log(&format!(
        "=== vyrn-lsp start pid={} cwd={:?} ===",
        std::process::id(),
        std::env::current_dir().ok()
    ));

    // Generator analysis recurses deeply and overflows the default 1 MB main
    // stack on Windows; 64 MB matches the CLI.
    let worker = std::thread::Builder::new()
        .name("vyrn-lsp".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let mut server = Server {
                // An unchanged body keeps last keystroke's verdict. The server
                // only reads refusals; `vyrn` emits, so it arms no memo.
                // `VYRN_NO_MEMO=1` stands it aside for measurement.
                session: Session::new(std::env::var("VYRN_NO_MEMO").is_err()),
                docs: HashMap::new(),
                versions: HashMap::new(),
                analyses: HashMap::new(),
                input_owner: HashMap::new(),
                input_ownerless: HashSet::new(),
                input_claimant: RefCell::new(HashMap::new()),
                client_caps: serde_json::Value::Null,
                inputs_registered: HashSet::new(),
                synth_cache: RefCell::new(HashMap::new()),
                css_cache: RefCell::new(HashMap::new()),
                contract_cache: RefCell::new(HashMap::new()),
                route_facts: RefCell::new(HashMap::new()),
                run_places: RefCell::new(HashMap::new()),
                proofs: proofs::Proofs::start({
                    let client = connection.sender.clone();
                    move |m| _ = client.send(m)
                }),
                watched: Vec::new(),
            };
            // An error here means the client left before `initialize`.
            if let Ok((watched, caps, folders)) = handle_initialize(&connection) {
                server.watched = watched;
                server.client_caps = caps;
                let defaults = vyrn_frontend::manifest::default_language_globs()
                    .map(|g| serde_json::json!({ "pattern": g }))
                    .collect();
                register_documents(&connection, &server, "vyrn/languages", defaults);
                for folder in folders {
                    register_inputs(&connection, &mut server, &folder);
                    for dir in module_dirs(&folder) {
                        register_inputs(&connection, &mut server, &dir);
                    }
                }
                main_loop(&connection, &mut server);
            }
            connection
        })
        .expect("spawn vyrn-lsp worker thread");
    let connection = worker.join().expect("vyrn-lsp worker thread panicked");
    // Drop before the join: the writer thread exits only once its sender,
    // owned by `connection`, is dropped.
    drop(connection);
    io_threads.join().expect("LSP io threads panicked");
}

struct Server {
    /// Source text per open URI: Vyrn documents and generator inputs.
    docs: HashMap<Url, String>,
    /// The client's version of each text in `docs`, sent with its diagnostics
    /// so a client drops a publish for a text it has since changed.
    versions: HashMap<Url, i32>,
    /// The [`Analysis`] per Vyrn document, built once per change so a request
    /// never re-parses.
    analyses: HashMap<Url, Rc<Analysis>>,
    /// A generator input (slash path) -> the Vyrn root whose analysis generated
    /// from it: the root an input's request maps through and an input's edit
    /// re-analyzes. Filled by analysis and by owner discovery.
    input_owner: HashMap<String, Url>,
    /// Generator inputs (slash path) whose owner discovery found no root. Cleared
    /// whole when a `.vyrn` opens or changes, and per file when the input opens.
    input_ownerless: HashSet<String>,
    /// A generator input (slash path) -> the claimant, claim and claimant text
    /// [`input_claim`] last answered, so a keystroke reads one `.vyrn` file and
    /// parses none. It stands while the text reads the same and the claimant is
    /// the owner or there is none; cleared whole when a `.vyrn` opens or changes.
    input_claimant: RefCell<HashMap<String, (Url, vyrn_frontend::audience::Claim, String)>>,
    /// The client's capabilities as `initialize` sent them.
    client_caps: serde_json::Value,
    /// Manifest directories whose `inputs` globs the client was asked to send.
    inputs_registered: HashSet<String>,
    /// Per owner root, its generated modules and their analyses, which input
    /// requests reuse. `RefCell` because request handlers hold `&Server`.
    synth_cache: RefCell<HashMap<Url, OwnerSynth>>,
    /// Per app root, its global stylesheets for a class token. Re-read only
    /// when the signature of the files its layouts and globs name moves.
    css_cache: RefCell<HashMap<std::path::PathBuf, CssIndex>>,
    /// Per app root, its roles and the contracts they resolve to.
    contract_cache: RefCell<HashMap<std::path::PathBuf, contracts::ContractIndex>>,
    /// Per api-module path, the mapped symbols a generating root claims for it.
    /// An empty answer is cached too. [`install_root`] is the only invalidation.
    route_facts: RefCell<HashMap<String, Rc<Vec<MappedSymbol>>>>,
    /// Per document, where its functions run, with the names its text said then ([`run_places`]).
    /// An analysis of another document drops it, because that one may be a root of this.
    run_places: RefCell<HashMap<String, (Vec<String>, Rc<Vec<FnNote>>)>>,
    /// What a build proves of each open document, as of its last save.
    proofs: proofs::Proofs,
    /// The directories whose file events the client was asked to send. The
    /// session keeps what it read under them once the client accepts.
    watched: Vec<String>,
    /// What the analyses keep between keystrokes. One thread analyses: the
    /// server's own caches are `Rc` and `RefCell`, and each analysis already
    /// runs its typing and placement on every core.
    session: Arc<Session>,
}

/// The id of the one request the server sends: the file-watcher registration.
const WATCH_REQUEST: &str = "vyrn/watchFiles";

/// One app root's global stylesheets, with the signature they were read at.
struct CssIndex {
    sig: u64,
    /// The clock before the files were read.
    read_at: std::time::SystemTime,
    /// In [`vyrn_frontend::classes::app_sheet_paths`] order.
    sheets: Vec<vyrn_frontend::classes::Sheet>,
}

/// One owner root's cached generation and per-module analyses.
struct OwnerSynth {
    /// Signature of the inputs; a mismatch invalidates the whole entry.
    sig: u64,
    /// Every generated module reachable from the owner, `(banner, gen_source, spans)`
    /// ([`vyrn_frontend::loader::generated_modules`]).
    gen_modules: Vec<(
        String,
        String,
        std::sync::Arc<[vyrn_frontend::gen::SpanRow]>,
    )>,
    /// Per banner, the module's analysis, filled on first request.
    analyzed: HashMap<String, Rc<AnalyzedSynth>>,
}

/// A generated module analyzed once and shared.
struct AnalyzedSynth {
    /// Its banner key in the owner's load.
    banner: String,
    gen_source: String,
    analysis: Rc<Analysis>,
    tokens: Vec<vyrn_frontend::SemToken>,
}

/// Answers `initialize`, and asks a client that can send file events for them
/// under its workspace folders and the std root. Returns those directories, or
/// none when the client cannot. Reads the `costHints`, `hintStyle` and `costRendering`
/// initialization options.
fn handle_initialize(
    connection: &Connection,
) -> Result<(Vec<String>, serde_json::Value, Vec<std::path::PathBuf>), ()> {
    let (id, params) = connection.initialize_start().map_err(|_| ())?;
    // Each field is read on its own: a client that omits a field the protocol
    // requires elsewhere, as a partial semanticTokens capability, must not lose
    // its workspace folders.
    let caps = params.get("capabilities").cloned().unwrap_or_default();
    let off = params.pointer("/initializationOptions/costHints");
    let _ = COST_HINTS.set(off.and_then(|o| o.as_bool()).unwrap_or(true));
    let style = params.pointer("/initializationOptions/hintStyle");
    let _ = COMPACT_HINTS.set(style.and_then(|s| s.as_str()) != Some("full"));
    let rendering = params.pointer("/initializationOptions/costRendering");
    let _ = COST_DECORATIONS.set(rendering.and_then(|s| s.as_str()) == Some("decorations"));

    let capabilities = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                save: Some(true.into()),
                ..Default::default()
            },
        )),
        hover_provider: Some(true.into()),
        definition_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            // `.` for members; the rest for a generator input's own grammar.
            trigger_characters: Some(TRIGGERS.iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        }),
        document_symbol_provider: Some(OneOf::Left(true)),
        // The one code action: rename an export a closed contract does not name
        // (`laod` -> `data`).
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        references_provider: Some(OneOf::Left(true)),
        // Scope-aware, so it replaces the client's textual word highlight.
        document_highlight_provider: Some(OneOf::Left(true)),
        // `prepare` refuses a bad cursor before the user types a new name.
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: Default::default(),
        })),
        document_formatting_provider: Some(OneOf::Left(true)),
        // The label is in the cached analysis; a proof glyph's hover is resolved on demand.
        inlay_hint_provider: Some(OneOf::Right(InlayHintServerCapabilities::Options(
            InlayHintOptions {
                resolve_provider: Some(true),
                work_done_progress_options: Default::default(),
            },
        ))),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                work_done_progress_options: Default::default(),
                legend: semantic_tokens_legend(),
                range: Some(true),
                full: Some(SemanticTokensFullOptions::Bool(true)),
            },
        )),
        // The richer layer: a client that draws the cost rows asks `vyrn/costRows`.
        experimental: Some(serde_json::json!({ "vyrn/costRows": true })),
        ..Default::default()
    };
    let result = InitializeResult {
        capabilities,
        server_info: Some(ServerInfo {
            name: "vyrn-lsp".into(),
            version: Some("0.1.0".into()),
        }),
    };
    let value = serde_json::to_value(result).unwrap();
    connection.initialize_finish(id, value).map_err(|_| ())?;
    let folders = match params.get("workspaceFolders").and_then(|f| f.as_array()) {
        Some(fs) => fs.iter().filter_map(|f| f.get("uri")).collect(),
        None => params.get("rootUri").into_iter().collect::<Vec<_>>(),
    };
    let dirs: Vec<std::path::PathBuf> = (folders.into_iter())
        .filter_map(|u| file_path(&Url::parse(u.as_str()?).ok()?))
        .collect();
    // A base outside the workspace needs a relative pattern.
    let event = |k: &str| caps.pointer(&format!("/workspace/didChangeWatchedFiles/{k}"));
    let yes = Some(&serde_json::Value::Bool(true));
    if event("dynamicRegistration") != yes || event("relativePatternSupport") != yes {
        return Ok((Vec::new(), caps, dirs));
    }
    let roots: Vec<String> = (dirs.iter())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .chain(std_root())
        .collect();
    let watchers = (roots.iter())
        .filter_map(|r| Url::from_directory_path(r).ok())
        .map(|base| FileSystemWatcher {
            glob_pattern: GlobPattern::Relative(RelativePattern {
                base_uri: OneOf::Right(base),
                pattern: "**/*".to_string(),
            }),
            kind: None,
        })
        .collect();
    let register = RegistrationParams {
        registrations: vec![Registration {
            id: WATCH_REQUEST.to_string(),
            method: DidChangeWatchedFiles::METHOD.to_string(),
            register_options: serde_json::to_value(DidChangeWatchedFilesRegistrationOptions {
                watchers,
            })
            .ok(),
        }],
    };
    let request = Request::new(
        WATCH_REQUEST.to_string().into(),
        RegisterCapability::METHOD.to_string(),
        register,
    );
    connection
        .sender
        .send(Message::Request(request))
        .map_err(|_| ())?;
    Ok((roots, caps, dirs))
}

/// Completion triggers: `.` for members; the rest for a generator input's own
/// grammar.
const TRIGGERS: [&str; 7] = [".", "<", "@", ":", "-", " ", "\""];

/// The methods a generator input is served, each with the client capability
/// that says whether the client registers it dynamically.
const INPUT_METHODS: [(&str, &str); 12] = [
    ("textDocument/didOpen", "synchronization"),
    ("textDocument/didChange", "synchronization"),
    ("textDocument/didClose", "synchronization"),
    ("textDocument/hover", "hover"),
    ("textDocument/definition", "definition"),
    ("textDocument/references", "references"),
    ("textDocument/completion", "completion"),
    ("textDocument/documentSymbol", "documentSymbol"),
    ("textDocument/documentHighlight", "documentHighlight"),
    ("textDocument/rename", "rename"),
    ("textDocument/inlayHint", "inlayHint"),
    ("textDocument/semanticTokens", "semanticTokens"),
];

/// Asks the client to send the documents the `inputs` globs and the
/// `languages` entries with a module of the manifest governing `dir` name, and
/// to send this server their requests, once per manifest. Publishes the
/// manifest's warnings on its `vyrn.json`.
fn register_inputs(connection: &Connection, server: &mut Server, dir: &std::path::Path) {
    let Ok(Some(m)) = manifest_of(dir) else {
        return;
    };
    let read = (m.languages.iter()).filter_map(|l| l.module.as_ref().map(|_| &l.files));
    let globs: Vec<&String> = m.inputs.iter().chain(read).collect();
    if globs.is_empty() || !server.inputs_registered.insert(m.dir.clone()) {
        return;
    }
    publish_manifest(connection, &m.dir, &m.language_warnings());
    let Ok(base) = Url::from_directory_path(&m.dir) else {
        return;
    };
    let selector = (globs.into_iter())
        .map(|g| serde_json::json!({ "pattern": { "baseUri": base, "pattern": g } }))
        .collect();
    register_documents(connection, server, &inputs_id(&m.dir), selector);
}

/// Publishes `diags` on the `vyrn.json` in slash directory `dir`; none clears
/// what was published there.
fn publish_manifest(
    connection: &Connection,
    dir: &str,
    diags: &[vyrn_frontend::diagnostics::Diagnostic],
) {
    let file = std::path::Path::new(dir).join("vyrn.json");
    let Ok(uri) = Url::from_file_path(&file) else {
        return;
    };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    publish(connection, &uri, None, &text, diags);
}

/// The request id under which [`register_inputs`] asks for the globs of the
/// manifest in slash directory `dir`; each registration's id extends it.
fn inputs_id(dir: &str) -> String {
    format!("vyrn/inputs:{dir}")
}

/// The directories under `folder` that hold a `vyrn.json`: every module root,
/// found by the walk [`collect_sources`] makes.
fn module_dirs(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    collect_sources(folder, None, 0, usize::MAX, &["json"], &mut files);
    (files.iter())
        .filter(|f| f.file_name() == Some("vyrn.json".as_ref()))
        .filter_map(|f| f.parent().map(|d| d.to_path_buf()))
        .collect()
}

/// Drops what [`register_inputs`] asked of the client for the manifest in
/// `dir`, then asks again for the manifest now governing `dir`: the client sent
/// that `dir/vyrn.json` was created, changed or deleted.
fn reregister_inputs(connection: &Connection, server: &mut Server, dir: &std::path::Path) {
    let key = vyrn_frontend::manifest::dos_to_slash(&dir.to_string_lossy());
    if server.inputs_registered.remove(&key) {
        let id = inputs_id(&key);
        let unregisterations: Vec<serde_json::Value> = (served_methods(server))
            .map(|method| serde_json::json!({ "id": format!("{id}:{method}"), "method": method }))
            .collect();
        let request = Request::new(
            format!("vyrn/drop-inputs:{key}").into(),
            UnregisterCapability::METHOD.to_string(),
            serde_json::json!({ "unregisterations": unregisterations }),
        );
        let _ = connection.sender.send(Message::Request(request));
        publish_manifest(connection, &key, &[]);
    }
    register_inputs(connection, server, dir);
}

/// The [`INPUT_METHODS`] the client registers dynamically: the only ones a
/// registration asks for.
fn served_methods(server: &Server) -> impl Iterator<Item = &'static str> + '_ {
    (INPUT_METHODS.iter())
        .filter(|(_, cap)| {
            let at = format!("/textDocument/{cap}/dynamicRegistration");
            server.client_caps.pointer(&at) == Some(&serde_json::Value::Bool(true))
        })
        .map(|(method, _)| *method)
}

/// Asks the client, under request `id`, to send the documents `selector` names
/// and their requests. A method the client cannot register dynamically is not
/// asked for. The client answers with a response nothing reads.
fn register_documents(
    connection: &Connection,
    server: &Server,
    id: &str,
    selector: Vec<serde_json::Value>,
) {
    let registrations: Vec<serde_json::Value> = (served_methods(server))
        .map(|method| {
            let mut options = match method {
                "textDocument/didChange" => serde_json::json!({ "syncKind": 1 }),
                "textDocument/completion" => serde_json::json!({ "triggerCharacters": TRIGGERS }),
                "textDocument/rename" => serde_json::json!({ "prepareProvider": true }),
                "textDocument/semanticTokens" => serde_json::json!({
                    "legend": semantic_tokens_legend(), "range": true, "full": true
                }),
                _ => serde_json::json!({}),
            };
            options["documentSelector"] = serde_json::json!(selector);
            serde_json::json!({
                "id": format!("{id}:{method}"), "method": method, "registerOptions": options
            })
        })
        .collect();
    if registrations.is_empty() {
        return;
    }
    let request = Request::new(
        id.to_string().into(),
        RegisterCapability::METHOD.to_string(),
        serde_json::json!({ "registrations": registrations }),
    );
    let _ = connection.sender.send(Message::Request(request));
}

fn main_loop(connection: &Connection, server: &mut Server) {
    // URIs whose analysis is owed, held only while more messages are queued:
    // a burst collapses, and an idle connection delays nothing.
    let mut owed: Vec<Url> = Vec::new();
    loop {
        let msg = if owed.is_empty() {
            match connection.receiver.recv() {
                Ok(m) => m,
                Err(_) => return,
            }
        } else {
            match connection.receiver.try_recv() {
                Ok(m) => m,
                Err(_) => {
                    for uri in std::mem::take(&mut owed) {
                        refresh_document(connection, server, &uri);
                    }
                    continue;
                }
            }
        };
        match msg {
            Message::Request(req) => {
                take_proofs(server);
                // Return so `main` can drain the io threads.
                if connection.handle_shutdown(&req).unwrap_or(false) {
                    return;
                }
                // A request reads the analysis, so settle what is owed first.
                for uri in std::mem::take(&mut owed) {
                    refresh_document(connection, server, &uri);
                }
                let m = req.method.clone();
                let u = request_uri(&req).map(|u| u.to_string()).unwrap_or_default();
                dbg_log(&format!("REQ  {m} uri={u}"));
                let resp = handle_request(connection, server, req);
                let empty = match &resp.result {
                    None => true,
                    Some(serde_json::Value::Null) => true,
                    Some(serde_json::Value::Array(a)) => a.is_empty(),
                    _ => false,
                };
                dbg_log(&format!(
                    "RESP {m} -> {}{}",
                    if empty { "EMPTY/null" } else { "ok" },
                    resp.error
                        .as_ref()
                        .map(|e| format!(" ERROR {}", e.message))
                        .unwrap_or_default()
                ));
                let _ = connection.sender.send(Message::Response(resp));
            }
            Message::Notification(notif) => {
                dbg_log(&format!(
                    "NOTIF {} {}",
                    notif.method,
                    notif
                        .params
                        .get("textDocument")
                        .map(|d| format!(
                            "uri={} languageId={}",
                            d.get("uri").and_then(|v| v.as_str()).unwrap_or("?"),
                            d.get("languageId").and_then(|v| v.as_str()).unwrap_or("-")
                        ))
                        .unwrap_or_default()
                ));
                match handle_notification(connection, server, notif) {
                    // Newest wins: one entry per document, refreshed once.
                    Owed::Analyze(uri) => {
                        owed.retain(|u| u != &uri);
                        owed.push(uri);
                    }
                    // A close cancels the analysis it would have raced.
                    Owed::Forget(uri) => owed.retain(|u| u != &uri),
                    Owed::Nothing => {}
                }
            }
            // The loader trusts file events only once the client has agreed to
            // send them.
            Message::Response(resp) => {
                if resp.id == WATCH_REQUEST.to_string().into() && resp.error.is_none() {
                    server.session.watch(&server.watched);
                }
            }
        }
    }
}

/// Gives the analysis of each document the costs its build was found to have.
fn take_proofs(server: &mut Server) {
    for uri in server.proofs.arrived() {
        let analysis = server.analyses.get_mut(&uri).and_then(Rc::get_mut);
        if let (Some(a), Some(text)) = (analysis, server.docs.get(&uri)) {
            server.proofs.apply(&uri, text, a);
        }
    }
}

/// Asks what a build proves of the document `uri`, which was opened or saved. Only a hint or a
/// lens shows it.
fn ask_proofs(server: &Server, uri: &Url) {
    if let Some(text) = server
        .docs
        .get(uri)
        .filter(|_| cost_hints() && is_vyrn_uri(uri))
    {
        (server.proofs).ask(uri.clone(), text.clone(), overlays_of(server));
    }
}

/// Dispatch a request to its handler, or answer method-not-found.
/// Shows `message` to the user as a warning.
fn show_warning(connection: &Connection, message: String) {
    let params = lsp_types::ShowMessageParams {
        typ: lsp_types::MessageType::WARNING,
        message,
    };
    let note = Notification::new("window/showMessage".to_string(), params);
    let _ = connection.sender.send(Message::Notification(note));
}

fn handle_request(connection: &Connection, server: &mut Server, req: Request) -> Response {
    // Owner discovery for a generator input also runs here, in case a request precedes
    // the open's discovery. It publishes no diagnostics; didOpen does.
    if let Some(uri) = request_uri(&req) {
        if !is_vyrn_uri(&uri) && matches!(language_claim(&uri), Ok(None)) && !left_plain(&uri) {
            ensure_input_owner(server, &uri);
            dbg_log(&format!(
                "  input owner for {} => {:?} (ownerless={})",
                uri.path(),
                uri_path(&uri)
                    .and_then(|p| server.input_owner.get(&p))
                    .map(|u| u.to_string()),
                uri_path(&uri)
                    .map(|p| server.input_ownerless.contains(&p))
                    .unwrap_or(false)
            ));
        }
    }
    match req.method.as_str() {
        // Both read files the server has not opened, and wire the owner of
        // each generator input among them.
        "textDocument/references" => {
            return match references::handle(server, req.params) {
                Ok((found, unread)) => {
                    if let Some(message) = unread {
                        show_warning(connection, message);
                    }
                    Response::new_ok(req.id, found)
                }
                Err(msg) => Response::new_err(req.id, -32803 /* RequestFailed */, msg),
            };
        }
        "textDocument/rename" => {
            return match handle_rename(server, req.params) {
                Ok(e) => Response::new_ok(req.id, Some(e)),
                Err(msg) => Response::new_err(req.id, -32803, msg),
            }
        }
        _ => {}
    }
    let server: &Server = server;
    match req.method.as_str() {
        // Use `new_ok(id, Option<T>)`: `None` serializes as `result: null`. A
        // hand-built `Response { result: None, error: None }` omits both fields,
        // which the client rejects.
        "textDocument/hover" => Response::new_ok(req.id, handle_hover(server, req.params)),
        "textDocument/definition" => {
            Response::new_ok(req.id, handle_definition(server, req.params))
        }
        "textDocument/completion" => {
            Response::new_ok(req.id, handle_completion(server, req.params))
        }
        "textDocument/documentSymbol" => {
            Response::new_ok(req.id, handle_document_symbol(server, req.params))
        }
        "textDocument/documentHighlight" => {
            Response::new_ok(req.id, handle_document_highlight(server, req.params))
        }
        "textDocument/codeAction" => {
            Response::new_ok(req.id, handle_code_action(server, req.params))
        }
        // An error, not a null, when there is nothing to rename: the client
        // shows the message.
        "textDocument/prepareRename" => match handle_prepare_rename(server, req.params) {
            Ok(r) => Response::new_ok(req.id, Some(r)),
            Err(msg) => Response::new_err(req.id, -32803, msg),
        },
        "textDocument/formatting" => {
            Response::new_ok(req.id, handle_formatting(server, req.params))
        }
        // A `-> f(..)` label at every move.
        "textDocument/inlayHint" => Response::new_ok(req.id, handle_inlay_hint(server, req.params)),
        "inlayHint/resolve" => Response::new_ok(req.id, handle_inlay_resolve(server, req.params)),
        "textDocument/semanticTokens/full" => {
            Response::new_ok(req.id, handle_semantic_tokens_full(server, req.params))
        }
        "textDocument/semanticTokens/range" => {
            Response::new_ok(req.id, handle_semantic_tokens_range(server, req.params))
        }
        // Whether to show the "Run dev server" CodeLens.
        "vyrn/isDevEntry" => {
            Response::new_ok(req.id, Some(handle_is_dev_entry(server, req.params)))
        }
        "vyrn/runLenses" => Response::new_ok(req.id, Some(handle_run_lenses(server, req.params))),
        "vyrn/costLenses" => Response::new_ok(req.id, Some(handle_cost_lenses(server, req.params))),
        "vyrn/costRows" => Response::new_ok(req.id, Some(handle_cost_rows(server, req.params))),
        "vyrn/theoremLenses" => {
            Response::new_ok(req.id, Some(handle_theorem_lenses(server, req.params)))
        }
        "vyrn/goals" => Response::new_ok(req.id, handle_goals(server, req.params)),
        "vyrn/whyLine" => Response::new_ok(req.id, handle_why_line(server, req.params)),
        "vyrn/generatedSource" => {
            Response::new_ok(req.id, handle_generated_source(server, req.params))
        }
        // A custom request, not `code_lens_provider`: `extension.js` builds
        // every lens from answers like this one.
        "vyrn/routeLenses" => {
            Response::new_ok(req.id, Some(handle_route_lenses(server, req.params)))
        }
        _ => Response {
            id: req.id,
            result: None,
            error: Some(lsp_server::ResponseError {
                code: -32601, // Method not found
                message: format!("unsupported request: {}", req.method),
                data: None,
            }),
        },
    }
}

/// `vyrn/isDevEntry`: whether the open buffer, else the file, calls a generator
/// its module's editor companion lists in `vyrnDevServer*`: a root `vyrn dev`
/// serves.
fn handle_is_dev_entry(server: &Server, params: serde_json::Value) -> bool {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(|v| v.as_str()) else {
        return false;
    };
    let Ok(uri) = Url::parse(uri) else {
        return false;
    };
    let opts = (is_vyrn_uri(&uri).then(|| uri_path(&uri)).flatten())
        .and_then(|path| input_load_options(server, &path));
    opts.is_some_and(|opts| companion_lists(server, &opts, &uri, "vyrnDevServer"))
}

/// `vyrn/runLenses`: one `{ line, act, name }` per block of the document a command runs
/// ([`vyrn_frontend::runs::runs`]), `line` 0-based, `act` its verb and `name` its name.
fn handle_run_lenses(server: &Server, params: serde_json::Value) -> Vec<serde_json::Value> {
    let uri = (params.pointer("/textDocument/uri"))
        .and_then(|v| v.as_str())
        .and_then(|u| Url::parse(u).ok())
        .filter(is_vyrn_uri);
    let src = uri.and_then(|u| doc_text(server, &u)).unwrap_or_default();
    (vyrn_frontend::runs::runs(&src).iter())
        .map(|r| {
            serde_json::json!({
                "line": r.line.saturating_sub(1), "act": r.act.verb(), "name": r.name
            })
        })
        .collect()
}

/// `vyrn/costLenses`: one `{ line, title }` per function that allocates, copies, grows a
/// container or keeps a check ([`cost::lenses`]), `line` 0-based. Empty when the client turned
/// cost hints off, and for a document that does not check.
fn handle_cost_lenses(server: &Server, params: serde_json::Value) -> Vec<serde_json::Value> {
    let uri = (params.pointer("/textDocument/uri"))
        .and_then(|v| v.as_str())
        .and_then(|u| Url::parse(u).ok());
    let Some(uri) = uri.filter(|u| cost_hints() && is_vyrn_uri(u)) else {
        return Vec::new();
    };
    let (Some((analysis, _)), Some(src)) = (lookup(server, &uri), doc_text(server, &uri)) else {
        return Vec::new();
    };
    let mut out = cost::lenses(&analysis, uri_path(&uri).as_deref(), &src);
    out.extend(cost::note_lenses(
        &analysis,
        &run_places(server, &uri, &src, &analysis),
    ));
    out.extend(cost::note_lenses(&analysis, server.proofs.notes(&uri)));
    out
}

/// Where the functions of the document run. A module that hands no function to a translator does
/// not say it: a root that imports it does. Kept until the document's functions, or what one of
/// them says, change: so an edit inside a line asks nothing again.
fn run_places(server: &Server, uri: &Url, text: &str, analysis: &Analysis) -> Rc<Vec<FnNote>> {
    let Some(path) = uri_path(uri) else {
        return Rc::default();
    };
    let overlays = overlays_of(server);
    let of = |root: &Url, text: &str| {
        built(&server.session, root, &overlays, |path, opts, resolver| {
            vyrn_genwasm::places(text, path, opts, resolver, &*engine())
        })
    };
    let said = names_said(text);
    // A document with an error keeps what its last good text said.
    let broken = (analysis.diagnostics.iter())
        .any(|d| d.severity == vyrn_frontend::diagnostics::Severity::Error);
    if let Some((then, notes)) = server.run_places.borrow().get(&path) {
        if broken || *then == said {
            return notes.clone();
        }
    }
    if broken {
        return Rc::default();
    }
    let mut notes = of(uri, text);
    notes.retain(|n| n.file.is_none());
    if notes.is_empty() {
        notes = (importers(server, &path).into_iter())
            .map(|root| {
                let mut found = doc_text(server, &root).map_or_else(Vec::new, |t| of(&root, &t));
                found.retain(|n| n.file.as_ref().is_some_and(|f| same_file(f, &path)));
                found
            })
            .find(|found| !found.is_empty())
            .unwrap_or_default();
    }
    let notes = Rc::new(notes);
    let mut kept = server.run_places.borrow_mut();
    kept.insert(path, (said, notes.clone()));
    notes
}

/// The names `text` says, in order: which function calls which is among them.
fn names_said(text: &str) -> Vec<String> {
    let tokens = vyrn_frontend::lexer::lex(text).unwrap_or_default();
    (tokens.into_iter())
        .filter_map(|t| match t.tok {
            vyrn_frontend::lexer::Tok::Ident(name) => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

/// The `.vyrn` files near `path` that import it, directly or through each other, nearest first.
/// Only the imports are parsed.
fn importers(server: &Server, path: &str) -> Vec<Url> {
    let file = std::path::Path::new(path);
    let Some(dir) = file.parent() else {
        return Vec::new();
    };
    let mut files = Vec::new();
    collect_vyrn(dir, &mut files);
    let mut left: Vec<(Url, Vec<String>)> = (files.into_iter())
        .filter_map(|p| Url::from_file_path(p).ok())
        .filter_map(|u| Some((u.clone(), imported(server, &u)?)))
        .collect();
    let (mut out, mut reached) = (Vec::new(), vec![path.to_string()]);
    while !reached.is_empty() {
        let next = |(_, of): &(Url, Vec<String>)| {
            of.iter().any(|i| reached.iter().any(|r| same_file(i, r)))
        };
        let (found, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(next);
        left = rest;
        reached = found.iter().filter_map(|(u, _)| uri_path(u)).collect();
        out.extend(found.into_iter().map(|(u, _)| u));
    }
    out
}

/// The files the relative imports of `uri` name.
fn imported(server: &Server, uri: &Url) -> Option<Vec<String>> {
    let dir = uri_path(uri).and_then(|p| Some(std::path::Path::new(&p).parent()?.to_owned()))?;
    let tokens = vyrn_frontend::lexer::lex(&doc_text(server, uri)?).ok()?;
    let program = vyrn_frontend::parser::parse_accum(tokens).0;
    let of = |i: &vyrn_frontend::ast::ImportDecl| match &i.source {
        vyrn_frontend::ast::ImportSource::Path(p) if p.starts_with('.') => {
            let mut to = dir.clone();
            for part in p.split('/') {
                match part {
                    "." => {}
                    ".." => _ = to.pop(),
                    name => to.push(name),
                }
            }
            Some(format!("{}.vyrn", to.to_string_lossy()))
        }
        _ => None,
    };
    Some(program.imports.iter().filter_map(of).collect())
}

/// `vyrn/theoremLenses`: one `{ line, title, name }` per theorem of the document, `line`
/// 0-based and `name` as `vyrn why --axioms` takes it
/// ([`vyrn_frontend::symbols::TheoremNote::title`]). Empty for a document another error
/// refuses, whose theorems no check read.
fn handle_theorem_lenses(server: &Server, params: serde_json::Value) -> Vec<serde_json::Value> {
    let uri = (params.pointer("/textDocument/uri"))
        .and_then(|v| v.as_str())
        .and_then(|u| Url::parse(u).ok());
    let Some(uri) = uri.filter(is_vyrn_uri) else {
        return Vec::new();
    };
    let (Some((analysis, _)), Some(src)) = (lookup(server, &uri), doc_text(server, &uri)) else {
        return Vec::new();
    };
    (analysis.theorems.iter())
        .map(|t| serde_json::json!({ "line": t.line - 1, "title": t.title(&src), "name": t.name }))
        .collect()
}

/// `vyrn/costRows`: the cost rows of the document `uri` ([`cost::rows`]), each
/// `{ line, glyph, count, spans, hover }`, `line` 0-based and `spans` LSP ranges, `hover`
/// ending with its link ([`cost::link`]). Empty when the client turned cost hints off, and for a
/// document that does not check. The hints and the expression hover read the same rows.
fn handle_cost_rows(server: &Server, params: serde_json::Value) -> Vec<serde_json::Value> {
    let uri = (params.get("uri"))
        .and_then(|v| v.as_str())
        .and_then(|u| Url::parse(u).ok());
    let Some(uri) = uri.filter(|u| cost_hints() && is_vyrn_uri(u)) else {
        return Vec::new();
    };
    let (Some((analysis, _)), Some(src)) = (lookup(server, &uri), doc_text(server, &uri)) else {
        return Vec::new();
    };
    let path = uri_path(&uri);
    let rows = cost::rows(&analysis, path.as_deref(), &src, 1, usize::MAX);
    let lines = Lines::of(&src);
    (rows.into_iter())
        .map(|r| {
            serde_json::json!({
                "line": r.line - 1,
                "glyph": r.glyph,
                "count": r.count,
                "spans": r.spans.iter().map(|s| cost::range(&lines, s)).collect::<Vec<_>>(),
                "hover": format!("{}\n\n{}", r.hover, cost::link(r.more, uri.as_str(), r.line)),
            })
        })
        .collect()
}

/// `vyrn/goals`, as Lean's `$/lean/plainGoal`: `{ before, after }` at the innermost tactic or
/// `case` arm of a theorem under `position` ([`goals_at`]), each goal `{ hyps, target }`;
/// `after` is null for an arm and a tactic that fails. Null off every tactic.
fn handle_goals(server: &Server, params: serde_json::Value) -> Option<serde_json::Value> {
    let p: TextDocumentPositionParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document.uri;
    let text = doc_text(server, uri)?;
    let (line, col) = to_frontend(&text, &p.position);
    let (analysis, _) = lookup(server, uri)?;
    let g = goals_at(&analysis, line, col)?;
    let shown = |gs: &[vyrn_frontend::symbols::ShownGoal]| -> Vec<Goal> {
        (gs.iter())
            .map(|g| Goal {
                hyps: g.hyps.clone(),
                target: g.target.clone(),
            })
            .collect()
    };
    let after = match &g.after {
        vyrn_frontend::symbols::After::Goals(gs) => Some(shown(gs)),
        _ => None,
    };
    serde_json::to_value(Goals {
        before: shown(&g.before),
        after,
    })
    .ok()
}

/// The answer of `vyrn/goals` ([`handle_goals`]).
#[derive(serde::Serialize)]
struct Goals {
    before: Vec<Goal>,
    after: Option<Vec<Goal>>,
}

/// One goal: each hypothesis as `name: Type`, then the target.
#[derive(serde::Serialize)]
struct Goal {
    hyps: Vec<String>,
    target: String,
}

/// The goals of the innermost tactic or arm whose span holds the frontend position
/// `(line, col)`: of those that hold it, the one that starts last.
fn goals_at(
    analysis: &Analysis,
    line: usize,
    col: usize,
) -> Option<&vyrn_frontend::symbols::TacticGoals> {
    let at = vyrn_frontend::gen::Pos { line, col };
    (analysis.goals.iter())
        .filter(|g| g.from <= at && at <= g.to)
        .max_by_key(|g| g.from)
}

/// `vyrn/routeLenses`: one `{ line, title, method, path, source }` per mounted
/// procedure the document declares, `line` 0-based. Empty for a file no root
/// generates over.
fn handle_route_lenses(server: &Server, params: serde_json::Value) -> Vec<serde_json::Value> {
    let Some(uri) = params
        .pointer("/textDocument/uri")
        .and_then(|v| v.as_str())
        .and_then(|u| Url::parse(u).ok())
    else {
        return Vec::new();
    };
    let mut out: Vec<serde_json::Value> = Vec::new();
    let mut seen: Vec<(usize, String)> = Vec::new();
    for m in route_facts(server, &uri).iter() {
        let (Some(path), Some(title)) = (m.derived("path"), m.route_line()) else {
            continue;
        };
        // The client's stub and the server's handler map the same declaration;
        // one lens per declaration.
        let key = (m.line, path.to_string());
        if m.line == 0 || seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(serde_json::json!({
            "line": m.line - 1,
            "title": title.replace('`', ""),
            "method": m.derived("method").unwrap_or("POST"),
            "path": path,
            "source": m.derived("source").unwrap_or("convention"),
        }));
    }
    out.sort_by_key(|v| v.get("line").and_then(|l| l.as_u64()).unwrap_or(0));
    out
}

/// The hover of a resolved name, its signature fenced as ` ```vyrn ` for
/// highlighting. `symbols.rs` supplies the signature and the prose after it;
/// the fence is presentation, so it lives in the adapter. A hover without a
/// signature is sent as it is.
fn fence_signature(r: &vyrn_frontend::Resolution) -> String {
    match &r.signature {
        Some(sig) if r.doc.is_empty() => format!("```vyrn\n{sig}\n```"),
        Some(sig) => format!("```vyrn\n{sig}\n```\n\n{}", r.doc),
        None => r.hover.clone(),
    }
}

fn handle_hover(server: &Server, params: serde_json::Value) -> Option<Hover> {
    let p: HoverParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document_position_params.text_document.uri;
    let text = doc_text(server, uri)?;
    let (line, col) = to_frontend(&text, &p.text_document_position_params.position);
    // The contract note and the derived wire facts stand without an ordinary
    // hover: in an input's embedded code the forward map has nothing for a declaration.
    let notes = [
        contract_hover_note(server, uri, line, col),
        derived_hover_note(server, uri, line, col),
        derived_members_note(server, uri, line),
    ];
    let notes: Vec<String> = notes.into_iter().flatten().collect();
    let note = (!notes.is_empty()).then(|| notes.join("\n\n"));
    // A resolved name, else a class token, whose hover is not fenced.
    let ordinary = if is_vyrn_uri(uri) {
        lookup(server, uri).and_then(|(analysis, _)| match resolve(&analysis, line, col) {
            Some(r) => Some(fence_signature(&r)),
            None => (server.docs.get(uri))
                .and_then(|src| class_hover(server, uri, &analysis, src, line, col)),
        })
    } else if let Some(h) = companion_hover(server, uri, line, col) {
        Some(format!("```\n{h}\n```"))
    } else {
        input_forward(server, uri, line, col).and_then(|fwd| {
            let a = &fwd.synth.analysis;
            match resolve(a, fwd.line, fwd.col) {
                Some(r) => Some(fence_signature(&r)),
                None => class_hover(server, uri, a, &fwd.synth.gen_source, fwd.line, fwd.col),
            }
        })
    };
    let cost = cost_hover(server, uri, &text, p.text_document_position_params.position);
    let goal =
        (is_vyrn_uri(uri).then(|| lookup(server, uri)).flatten()).and_then(|(analysis, _)| {
            let at = goals_at(&analysis, line, col)?;
            // On the word that opens a tactic, what the tactic does comes first.
            let says = (text.lines().nth(at.from.line - 1))
                .and_then(|l| l.get(at.from.col - 1..))
                .map(|l| {
                    l.split(|c: char| !c.is_ascii_lowercase())
                        .next()
                        .unwrap_or("")
                })
                .filter(|w| line == at.from.line && col < at.from.col + w.len())
                .and_then(vyrn_frontend::tactics::row)
                .map(|r| format!("```vyrn\n{}\n```\n{}\n\n", r.form, r.says));
            let g = at.before.first()?.clone();
            let lines: Vec<String> = g
                .hyps
                .into_iter()
                .chain([format!("|- {}", g.target)])
                .collect();
            Some(format!(
                "{}```vyrn\n{}\n```",
                says.unwrap_or_default(),
                lines.join("\n")
            ))
        });
    // Where the function under the cursor runs and the proofs it has not, which its lenses say
    // in a word.
    let place = (is_vyrn_uri(uri).then(|| lookup(server, uri)).flatten()).and_then(|(a, _)| {
        let r = resolve(&a, line, col)?;
        if r.kind != vyrn_frontend::SymbolKind::Function || r.target_file.is_some() {
            return None;
        }
        let notes = run_places(server, uri, &text, &a);
        let said: Vec<&str> = (notes.iter().chain(server.proofs.notes(uri)))
            .filter(|n| n.is_of(&r))
            .map(|n| n.why.as_str())
            .collect();
        (!said.is_empty()).then(|| said.join("\n\n"))
    });
    let cost_said = cost.as_ref().map(|c| c.0.clone());
    let parts: Vec<String> = [ordinary, place, note, cost_said, goal]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: parts.join("\n\n---\n\n"),
        }),
        range: cost.map(|c| c.1),
    })
}

/// The cost hover of the innermost fact expression that holds `pos` in the Vyrn document
/// `uri`: the hover of the hint after it ([`cost::linked`]), and that expression's range.
/// `None` without cost hints.
fn cost_hover(server: &Server, uri: &Url, text: &str, pos: Position) -> Option<(String, Range)> {
    if !is_vyrn_uri(uri) || !cost_hints() {
        return None;
    }
    let (analysis, _) = lookup(server, uri)?;
    let line = pos.line as usize + 1;
    let path = uri_path(uri);
    let rows = cost::rows(&analysis, path.as_deref(), text, line, line);
    let key = |p: Position| (p.line, p.character);
    // A span inside another starts no earlier and ends no later, so it is the shorter.
    let width = |r: &Range| {
        (
            r.end.line - r.start.line,
            r.end.character.abs_diff(r.start.character),
        )
    };
    let r = (rows
        .iter()
        .flat_map(|row| row.spans.iter().map(|s| cost::range(text, s))))
    .filter(|r| key(r.start) <= key(pos) && key(pos) < key(r.end))
    .min_by_key(width)?;
    let g = (cost::linked(&rows, uri.as_str(), text, &[]).into_iter())
        .find(|g| cost::position(text, g.at) == r.end)?;
    Some((g.hover, r))
}

fn handle_definition(server: &Server, params: serde_json::Value) -> Option<GotoDefinitionResponse> {
    let p: GotoDefinitionParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document_position_params.text_document.uri;
    let text = doc_text(server, uri)?;
    let (line, col) = to_frontend(&text, &p.text_document_position_params.position);
    if is_vyrn_uri(uri) {
        if let Some(loc) = import_path_definition(server, uri, line, col) {
            return Some(loc);
        }
    }
    // A contract member's declaration jumps to the contract; ordinary
    // resolution would jump to itself.
    if let Some(loc) = contract_member_definition(server, uri, line, col) {
        return Some(loc);
    }
    let (r, home_uri) = if is_vyrn_uri(uri) {
        let (analysis, u) = lookup(server, uri)?;
        let src = doc_text(server, uri).unwrap_or_default();
        if let Some(loc) = class_definition(server, uri, &analysis, &src, line, col) {
            return Some(loc);
        }
        (resolve(&analysis, line, col)?, Some(u))
    } else {
        if let Some(loc) = input_definition(server, uri, line, col) {
            return Some(loc);
        }
        let fwd = input_forward(server, uri, line, col)?;
        let (a, gen) = (&fwd.synth.analysis, &fwd.synth.gen_source);
        if let Some(loc) = class_definition(server, uri, a, gen, fwd.line, fwd.col) {
            return Some(loc);
        }
        (resolve(a, fwd.line, fwd.col)?, None)
    };
    // A built-in method resolves for hover but has no declaration.
    if !r.definition {
        return None;
    }
    if let Some(row) = r.builtin {
        let doc = prelude_document();
        let (line, col, end) = *doc.rows.get(row)?;
        return Some(GotoDefinitionResponse::Scalar(Location {
            uri: Url::parse(PRELUDE_URI).ok()?,
            range: lsp_range(&doc.text, line, col, end),
        }));
    }
    if let Some(module) = &r.generated {
        // A generated module's document generates nothing; its owner does.
        let home = home_uri?;
        let owner = generated_key(&home).map_or(home, |(owner, _)| owner);
        let target = synth_for(server, &owner, module)?;
        return Some(GotoDefinitionResponse::Scalar(Location {
            uri: generated_uri(&owner, &target.banner),
            range: lsp_range(
                &target.gen_source,
                r.target_line,
                r.target_col,
                r.target_end_col,
            ),
        }));
    }
    // A remote module key (`github:...`) is no file, so it has no definition.
    let target_uri = match &r.target_file {
        Some(f) if f == vyrn_frontend::prelude::FILE => Url::parse(PRELUDE_TYPES_URI).ok()?,
        Some(f) => Url::from_file_path(f.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?,
        // In place in a Vyrn document; an input's target in the generated module
        // has no file.
        None => home_uri?,
    };
    let target_text = match target_uri.as_str() {
        PRELUDE_TYPES_URI => vyrn_frontend::prelude::source().to_string(),
        _ => doc_text(server, &target_uri).unwrap_or_default(),
    };
    Some(GotoDefinitionResponse::Scalar(Location {
        uri: target_uri,
        range: lsp_range(&target_text, r.target_line, r.target_col, r.target_end_col),
    }))
}

/// The [`companion_definition`] at `line`, `col` of the input `uri`, as a location.
fn input_definition(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<GotoDefinitionResponse> {
    let at = companion_definition(server, uri, line, col)?;
    let target = Url::from_file_path(at.file.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?;
    let text = doc_text(server, &target).unwrap_or_default();
    Some(GotoDefinitionResponse::Scalar(Location {
        range: lsp_range(&text, at.line, at.col, at.col),
        uri: target,
    }))
}

/// The definition the claiming generator module's editor companion gives at
/// `line`, `col` of the input `uri`
/// ([`vyrn_frontend::audience::input_definition`]): a foreign grammar's own
/// names, such as a component tag, are no identifier in the generated module.
fn companion_definition(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<vyrn_frontend::origin::Origin> {
    let (root, claim, file) = input_claim(server, uri)?;
    let overlays = overlays_of(server);
    let (opts, resolver, _, _) = load_context(&server.session, &root, &overlays)?;
    let engine = engine();
    vyrn_frontend::audience::input_definition(
        &claim,
        &file,
        line,
        col,
        &opts,
        &resolver,
        Some(&*engine),
    )
}

/// The hover the claiming module's editor companion gives at `line`, `col` of the
/// input `uri` ([`vyrn_frontend::audience::input_hover`]).
fn companion_hover(server: &Server, uri: &Url, line: usize, col: usize) -> Option<String> {
    let (root, claim, file) = input_claim(server, uri)?;
    let overlays = overlays_of(server);
    let (opts, resolver, _, _) = load_context(&server.session, &root, &overlays)?;
    let engine = engine();
    vyrn_frontend::audience::input_hover(&claim, &file, line, col, &opts, &resolver, Some(&*engine))
}

/// The top of the file an import specifier string under the cursor names,
/// resolved by the linker's loader. `None` for a remote specifier.
fn import_path_definition(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<GotoDefinitionResponse> {
    let src = doc_text(server, uri)?;
    let (spec, cols) = vyrn_frontend::import_spec_at(&src, line, col)?;
    if vyrn_frontend::loader::is_remote(&spec) {
        return None;
    }
    let overlays = overlays_of(server);
    let (opts, _resolver, importer, _) = load_context(&server.session, uri, &overlays)?;
    let target = import_target_file(&spec, &importer, &opts)?;
    let url = Url::from_file_path(target.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?;
    // The origin is the whole path, so the editor underlines it as one link.
    Some(GotoDefinitionResponse::Link(vec![LocationLink {
        origin_selection_range: Some(lsp_range(&src, line, cols.start, cols.end)),
        target_uri: url,
        target_range: Range::default(),
        target_selection_range: Range::default(),
    }]))
}

/// The scheme of a generated module's read-only document ([`generated_uri`]).
const GENERATED_SCHEME: &str = "vyrn-gen";

/// The document of the generated module `module` that the root `owner` generates:
/// `vyrn-gen:/<call>.vyrn?<hex of owner, newline, module>`, `call` the generator call of the
/// module's key without the characters a path segment cannot hold, so the editor's tab names
/// it. `vyrn/generatedSource` answers its text. The query is hex because VS Code re-encodes
/// a URI's `=`, `&` and `%` when it sends the URI back, which breaks a key-value query.
fn generated_uri(owner: &Url, module: &str) -> Url {
    let call = vyrn_frontend::loader::generator_call(module).unwrap_or(module);
    let call: String = (call.chars())
        .filter(|c| c.is_alphanumeric() || "._()".contains(*c))
        .collect();
    let mut uri = Url::parse(&format!("{GENERATED_SCHEME}:/{call}.vyrn"))
        .unwrap_or_else(|_| unreachable!("the path holds only unreserved characters"));
    let key = format!("{owner}\n{module}");
    uri.set_query(Some(
        &key.bytes().map(|b| format!("{b:02x}")).collect::<String>(),
    ));
    uri
}

/// The read-only document of the builtin rows, where a definition of a builtin lands.
const PRELUDE_URI: &str = "vyrn-builtin:/prelude.vyrn";

/// The read-only document of the prelude's types (`Issue`, `Request`), where a
/// definition of one lands.
const PRELUDE_TYPES_URI: &str = "vyrn-builtin:/types.vyrn";

/// The [`vyrn_frontend::PreludeDocument`] over the server's std, each route a `file:` link
/// to its function's line.
fn prelude_document() -> vyrn_frontend::PreludeDocument {
    let link = |file: &str, line: usize| {
        let url = Url::from_file_path(file.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?;
        Some(format!("{url}#L{line}"))
    };
    let resolver = vyrn_frontend::loader::DiskResolver;
    vyrn_frontend::prelude_document(std_root().as_deref(), &resolver, &link)
}

/// `vyrn/generatedSource`: the text of the read-only document `{ uri }` names: the
/// [`PRELUDE_URI`], the [`PRELUDE_TYPES_URI`], or the generated module a [`generated_uri`] names. `null` for another
/// URI and for a module its owner does not generate.
fn handle_generated_source(server: &Server, params: serde_json::Value) -> Option<String> {
    let uri = Url::parse(params.get("uri")?.as_str()?).ok()?;
    if uri.as_str() == PRELUDE_URI {
        return Some(prelude_document().text);
    }
    if uri.as_str() == PRELUDE_TYPES_URI {
        return Some(vyrn_frontend::prelude::source().to_string());
    }
    let (owner, module) = generated_key(&uri)?;
    Some(synth_for(server, &owner, &module)?.gen_source.clone())
}

/// The owner and module a [`generated_uri`] names; `None` for another URI.
fn generated_key(uri: &Url) -> Option<(Url, String)> {
    if uri.scheme() != GENERATED_SCHEME {
        return None;
    }
    let hex = uri.query()?.as_bytes();
    let bytes: Option<Vec<u8>> = (hex.chunks(2))
        .map(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok())
        .collect();
    let key = String::from_utf8(bytes?).ok()?;
    let (owner, module) = key.split_once('\n')?;
    Some((Url::parse(owner).ok()?, module.to_string()))
}

/// The local file an import specifier names. A generator's directory argument
/// resolves to a `.vyrn` guess that does not exist, so it falls back to
/// [`dir_target`]. `None` when nothing on disk matches.
fn import_target_file(
    spec: &str,
    importer: &str,
    opts: &vyrn_frontend::loader::LoadOptions,
) -> Option<String> {
    let resolved = vyrn_frontend::loader::resolve_spec(spec, importer, opts).ok()?;
    if std::path::Path::new(&resolved).is_file() {
        return Some(resolved);
    }
    // A generator's file argument (`./calc.syntax`) is no module: the guess adds `.vyrn`.
    let bare = resolved.strip_suffix(".vyrn").unwrap_or(&resolved);
    if std::path::Path::new(bare).is_file() {
        return Some(bare.to_string());
    }
    dir_target(bare)
}

/// A jump target for a directory a generator consumes, which claims every file
/// in it: the file named like the directory, else the one named `index`, else
/// the first by name, of any extension; the directory itself when it holds no
/// file. `None` when `dir` is not a directory.
fn dir_target(dir: &str) -> Option<String> {
    let p = std::path::Path::new(dir);
    let mut files: Vec<std::path::PathBuf> = (std::fs::read_dir(p).ok()?.flatten())
        .map(|e| e.path())
        .filter(|f| f.is_file())
        .collect();
    files.sort();
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
    let stem = |f: &&std::path::PathBuf| f.file_stem().map(|s| s.to_string_lossy().into_owned());
    let pick = (files.iter().find(|f| stem(f) == name))
        .or_else(|| files.iter().find(|f| stem(f).as_deref() == Some("index")))
        .or(files.first());
    Some(pick.map_or_else(
        || dir.to_string(),
        |f| f.to_string_lossy().replace('\\', "/"),
    ))
}

/// The scope-aware references of the binding under the cursor; the definition
/// is `Write`, uses `Read`. `Some`, possibly empty, for an open document, so the
/// client does not fall back to word matching.
fn handle_document_highlight(
    server: &Server,
    params: serde_json::Value,
) -> Option<Vec<DocumentHighlight>> {
    let p: DocumentHighlightParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document_position_params.text_document.uri;
    let text = doc_text(server, uri).unwrap_or_default();
    let (line, col) = to_frontend(&text, &p.text_document_position_params.position);
    let refs = document_references(server, uri, line, col);
    let lines = Lines::of(&text);
    Some(
        refs.into_iter()
            .map(|r| DocumentHighlight {
                range: lsp_range(&lines, r.line, r.col, r.end_col),
                kind: Some(if r.write {
                    DocumentHighlightKind::WRITE
                } else {
                    DocumentHighlightKind::READ
                }),
            })
            .collect(),
    )
}

/// The references in the document `uri` to what its 1-based cursor names.
fn document_references(server: &Server, uri: &Url, line: usize, col: usize) -> Vec<RefRange> {
    match is_vyrn_uri(uri) {
        true => lookup(server, uri).map_or_else(Vec::new, |(a, _)| references(&a, line, col)),
        false => input_highlights(server, uri, line, col),
    }
}

/// One verbatim origin region of a generator input, aligned with its generated line.
struct InputSpan<'a> {
    region: &'a vyrn_frontend::origin::Region,
    synth: &'a Rc<AnalyzedSynth>,
    input_line: &'a str,
    /// 1-based column in the generated line where the verbatim span starts, and
    /// its length in chars.
    gcol: usize,
    span_len: usize,
}

impl<'a> InputSpan<'a> {
    /// The span of `region`, aligned with its first generated line in `synth`.
    /// `None` when the input tail shares no prefix with that line.
    fn of(
        region: &'a vyrn_frontend::origin::Region,
        synth: &'a Rc<AnalyzedSynth>,
        input_line: &'a str,
    ) -> Option<Self> {
        let gen_line = (synth.gen_source.lines()).nth(region.gen_start_line.saturating_sub(1))?;
        let (gcol, span_len) = align_expr_span(input_line, region.origin.col, gen_line)?;
        Some(InputSpan {
            region,
            synth,
            input_line,
            gcol,
            span_len,
        })
    }

    /// Whether the input position lies in the span, its end included, so a
    /// cursor after the last char maps.
    fn holds(&self, line: usize, col: usize) -> bool {
        let start = self.region.origin.col;
        line == self.region.origin.line && (start..=start + self.span_len).contains(&col)
    }

    /// Whether a generated range lies on the region's first line, inside the
    /// verbatim span. Only such a range maps back.
    fn within(&self, line: usize, col: usize, end_col: usize) -> bool {
        line == self.region.gen_start_line
            && col >= self.gcol
            && end_col <= self.gcol + self.span_len
    }

    /// The generated ranges `refs` the span holds, at their input positions.
    fn held<'r>(&'r self, refs: &'r [RefRange]) -> impl Iterator<Item = RefRange> + 'r {
        let inside = (refs.iter()).filter(|r| self.within(r.line, r.col, r.end_col));
        inside.map(|r| RefRange {
            line: self.region.origin.line,
            col: self.back(r.col),
            end_col: self.back(r.end_col),
            ..r.clone()
        })
    }

    /// The input column of a generated column inside the span.
    fn back(&self, gen_col: usize) -> usize {
        self.region.origin.col + (gen_col - self.gcol)
    }
}

/// Maps a per-feature answer about an input's generated modules back into the
/// input: for each region of the file that `wants` (given the input line), the
/// region's module, its aligned span and the input line go to `step`, which
/// pushes mapped items. The result is sorted by `key` and deduplicated on it,
/// because overlapping regions can emit a position twice. Empty when the file
/// has no owner.
fn input_back_map<T, K: Ord>(
    server: &Server,
    input_uri: &Url,
    wants: impl Fn(&vyrn_frontend::origin::Region, &str) -> bool,
    mut step: impl FnMut(&InputSpan, &mut Vec<T>),
    key: impl Fn(&T) -> K,
) -> Vec<T> {
    let mut out = Vec::new();
    let Some(input_path) = uri_path(input_uri) else {
        return out;
    };
    let Some(owner) = server.input_owner.get(&input_path) else {
        return out;
    };
    let Some(owner_analysis) = server.analyses.get(owner) else {
        return out;
    };
    let Some(input_text) = doc_text(server, input_uri) else {
        return out;
    };
    // `synth_for` re-hashes the owner on every call, so hold one per banner.
    let mut synths: HashMap<String, Option<Rc<AnalyzedSynth>>> = HashMap::new();
    for region in owner_analysis.origins.regions_for(&input_path) {
        let Some(input_line) = input_text.lines().nth(region.origin.line.saturating_sub(1)) else {
            continue;
        };
        if !wants(&region, input_line) {
            continue;
        }
        let Some(synth) = synths
            .entry(region.gen_module.clone())
            .or_insert_with(|| synth_for(server, owner, &region.gen_module))
        else {
            continue;
        };
        if let Some(span) = InputSpan::of(&region, synth, input_line) {
            step(&span, &mut out);
        }
    }
    out.sort_by_key(&key);
    out.dedup_by_key(|t| key(t));
    out
}

/// Highlights in a generator input: references in the generated module, mapped back
/// through the verbatim origin regions. References outside a region are dropped.
fn input_highlights(server: &Server, input_uri: &Url, line: usize, col: usize) -> Vec<RefRange> {
    let Some(fwd) = input_forward(server, input_uri, line, col) else {
        return Vec::new();
    };
    let refs = references(&fwd.synth.analysis, fwd.line, fwd.col);
    input_back_map(
        server,
        input_uri,
        |_, _| true,
        |sp, out| {
            // `refs` index the cursor's module only.
            if !Rc::ptr_eq(sp.synth, &fwd.synth) {
                return;
            }
            out.extend(sp.held(&refs));
        },
        |r| (r.line, r.col),
    )
}

fn handle_completion(server: &Server, params: serde_json::Value) -> Option<CompletionResponse> {
    let p: CompletionParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document_position.text_document.uri;
    let raw = doc_text(server, uri)?;
    let (line, col) = to_frontend(&raw, &p.text_document_position.position);
    if !is_vyrn_uri(uri) {
        return input_completion(server, uri, line, col);
    }
    let (analysis, _uri) = lookup(server, uri)?;
    // In a string literal: the class alphabet for a sequence type (`UtilityClasses`), else
    // the language of a finite string type (`t("` -> every key).
    if string_context(&raw, line, col) {
        if let Some(cls) = class_items(server, uri, &analysis, &raw, line, col) {
            return Some(class_completion_response(&raw, line, col, cls));
        }
        let items = string_literal_completions(&analysis, &raw, line, col)
            .into_iter()
            .map(to_completion_item)
            .collect();
        return Some(CompletionResponse::Array(items));
    }
    let mut items: Vec<CompletionItem> = if member_context(&raw, line, col) {
        member_completions(&analysis, line, col)
    } else {
        scope_completions(&analysis, line)
    }
    .into_iter()
    .map(to_completion_item)
    .collect();
    // At module scope, the contract's members come first.
    if !member_context(&raw, line, col) {
        let mut members = contract_completion_items(server, uri, line, col);
        members.append(&mut items);
        items = members;
        // The names no import brings in yet depend on what is typed, so the client asks again.
        let more = importable_items(server, uri, &raw, (line, col), &items);
        items.extend(more);
        return Some(CompletionResponse::List(CompletionList {
            is_incomplete: true,
            items,
        }));
    }
    Some(CompletionResponse::Array(items))
}

/// How many names an import would bring in one completion offers.
const MOST_IMPORTABLE: usize = 50;

/// What the program at `uri` could import: the names of `std/`, read once, and
/// those of the other open modules.
fn importable(server: &Server, uri: &Url) -> Vec<imports::Export> {
    static STD: std::sync::OnceLock<Vec<imports::Export>> = std::sync::OnceLock::new();
    let std = STD.get_or_init(|| {
        let opts = vyrn_frontend::loader::LoadOptions {
            std_root: std_root(),
            ..Default::default()
        };
        imports::std_exports(&opts, &vyrn_frontend::loader::DiskResolver)
    });
    let slash = |u: &Url| Some(uri_path(u)?.replace('\\', "/"));
    let within_std = |path: &str| std_root().is_some_and(|root| path.starts_with(&*root));
    let from = slash(uri);
    let mut open: Vec<_> = (server.docs.iter())
        .filter(|(other, _)| *other != uri && is_vyrn_uri(other))
        .filter_map(|(other, text)| {
            let (dir, to) = (from.as_deref()?.rsplit_once('/')?.0, slash(other)?);
            let spec = import_specifier(dir, &to, None);
            (!within_std(&to)).then(|| imports::exports_of(&spec, text))
        })
        .flatten()
        .collect();
    open.sort_by(|a, b| (&a.name, &a.module).cmp(&(&b.name, &b.module)));
    open.extend(std.iter().cloned());
    open
}

/// The importable names that begin with what is typed before the cursor and
/// that `known` does not offer, each with the edit that imports it.
fn importable_items(
    server: &Server,
    uri: &Url,
    raw: &str,
    (line, col): (usize, usize),
    known: &[CompletionItem],
) -> Vec<CompletionItem> {
    let row = raw.lines().nth(line - 1).unwrap_or_default();
    let before: Vec<char> = row.chars().take(col.saturating_sub(1)).collect();
    let start = (before.iter())
        .rposition(|c| !(c.is_alphanumeric() || *c == '_'))
        .map_or(0, |i| i + 1);
    let typed = before[start..].iter().collect::<String>().to_lowercase();
    if typed.chars().count() < 2 {
        return Vec::new();
    }
    let have: HashSet<&str> = known.iter().map(|k| k.label.as_str()).collect();
    (importable(server, uri).into_iter())
        .filter(|e| !have.contains(e.name.as_str()) && e.name.to_lowercase().starts_with(&typed))
        .take(MOST_IMPORTABLE)
        .filter_map(|e| {
            let edit = imports::import_edit(raw, &e.name, &e.module)?;
            Some(CompletionItem {
                label_details: Some(CompletionItemLabelDetails {
                    detail: None,
                    description: Some(e.module.clone()),
                }),
                additional_text_edits: Some(vec![TextEdit {
                    range: lsp_range(raw, edit.line, edit.col, edit.col),
                    new_text: edit.text,
                }]),
                // After every name in scope.
                sort_text: Some(format!("~{}", e.name)),
                ..to_completion_item(vyrn_frontend::Completion {
                    label: e.name,
                    kind: e.kind,
                    detail: e.detail,
                    doc: e.doc,
                })
            })
        })
        .collect()
}

/// Completion in a generator input. The generator module that claims the file
/// answers through `vyrnComplete` where its grammar offers a vocabulary;
/// anywhere else the cursor goes through the forward map.
fn input_completion(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<CompletionResponse> {
    let raw = doc_text(server, uri)?;
    let items = generator_completion(server, uri, &raw, line, col);
    if !items.is_empty() {
        return Some(CompletionResponse::Array(items));
    }
    // Contract members must not depend on the forward map: a blank line at
    // module scope has no origin, and that is where they are offered.
    let mut members = contract_completion_items(server, uri, line, col);
    let Some(fwd) = input_forward(server, uri, line, col) else {
        return (!members.is_empty()).then_some(CompletionResponse::Array(members));
    };
    let gen = &fwd.synth.gen_source;
    if string_context(gen, fwd.line, fwd.col) {
        // A class token: the classes the sources define, then the theme's.
        if let Some(cls) = class_items(server, uri, &fwd.synth.analysis, gen, fwd.line, fwd.col) {
            return Some(class_completion_response(&raw, line, col, cls));
        }
        let items = string_literal_completions(&fwd.synth.analysis, gen, fwd.line, fwd.col)
            .into_iter()
            .map(to_completion_item)
            .collect();
        return Some(CompletionResponse::Array(items));
    }
    let items = if member_context(gen, fwd.line, fwd.col) {
        member_completions(&fwd.synth.analysis, fwd.line, fwd.col)
    } else {
        scope_completions(&fwd.synth.analysis, fwd.line)
    };
    members.extend(items.into_iter().map(to_completion_item));
    Some(CompletionResponse::Array(members))
}

/// The generator input `uri` as the `vyrnSource*` of its claiming generator
/// module's editor companion writes it ([`vyrn_frontend::audience::InputView`]), read with the open
/// buffers.
fn input_view(server: &Server, uri: &Url) -> Option<vyrn_frontend::audience::InputView> {
    let (root, claim, file) = input_claim(server, uri)?;
    let overlays = overlays_of(server);
    let (opts, resolver, _, _) = load_context(&server.session, &root, &overlays)?;
    vyrn_frontend::audience::input_view(&claim, &file, &opts, &resolver, Some(&*engine()))
}

/// The items the claiming generator module offers at `line`, `col` of the
/// input `uri`, through the `gen fn vyrnComplete*` of its editor companion
/// ([`vyrn_frontend::loader::call_generator`]). Empty when no module claims the
/// file, no companion declares such a function, or the answer is not a JSON
/// array.
///
/// The call is `(root, path, line, col)`: `root` the claim's argument as the
/// import spells it, so the function may read beside the input, and `path` the
/// input spelled from the same importer. Each item is `{"label", "kind",
/// "detail", "from"}`, `from` the 1-based column the label replaces from.
fn generator_completion(
    server: &Server,
    uri: &Url,
    raw: &str,
    line: usize,
    col: usize,
) -> Vec<CompletionItem> {
    let call = || -> Option<String> {
        let (root, claim, file) = input_claim(server, uri)?;
        let overlays = overlays_of(server);
        let (opts, resolver, importer, _) = load_context(&server.session, &root, &overlays)?;
        use vyrn_frontend::consteval::ConstVal;
        let args = [
            ConstVal::Str(claim.arg.clone()),
            ConstVal::Str(claim.spell(&file)?),
            ConstVal::Int(line as i64),
            ConstVal::Int(col as i64),
        ];
        let (module, engine) = (claim.module()?, engine());
        let out = vyrn_frontend::loader::call_generator(
            &importer,
            module,
            "vyrnComplete",
            &args,
            false,
            &opts,
            &resolver,
            Some(&*engine),
        )?;
        out.ok().map(|w| w.source)
    };
    let Some(out) = call() else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&out) else {
        return Vec::new();
    };
    let item = |it: &serde_json::Value| {
        let kind = match it.get("kind")?.as_str()? {
            "class" => CompletionItemKind::CLASS,
            "field" => CompletionItemKind::FIELD,
            "property" => CompletionItemKind::PROPERTY,
            "keyword" => CompletionItemKind::KEYWORD,
            "event" => CompletionItemKind::EVENT,
            _ => CompletionItemKind::TEXT,
        };
        let from = it.get("from")?.as_u64()? as usize;
        let detail = it.get("detail").and_then(|d| d.as_str()).unwrap_or("");
        let range = replace_range(raw, line, from, col);
        Some(edit_item(it.get("label")?.as_str()?, kind, detail, range))
    };
    items.iter().filter_map(item).collect()
}

/// Class-token completions that replace the typed token.
fn class_token_response(
    raw: &str,
    line: usize,
    start_col: usize,
    col: usize,
    alphabet: Vec<Completion>,
) -> CompletionResponse {
    let prefix = line_slice(raw, line, start_col, col);
    let range = replace_range(raw, line, start_col, col);
    let items = alphabet
        .into_iter()
        .filter(|c| c.label.starts_with(&prefix))
        .map(|c| edit_item(&c.label, CompletionItemKind::CONSTANT, &c.detail, range))
        .collect();
    CompletionResponse::Array(items)
}

/// Class-token completion with the token's start found on the buffer line.
fn class_completion_response(
    raw: &str,
    line: usize,
    col: usize,
    alphabet: Vec<Completion>,
) -> CompletionResponse {
    let start_col = class_token_start(raw, line, col);
    class_token_response(raw, line, start_col, col, alphabet)
}

/// The 1-based start column of the whitespace- or quote-delimited token at `col`.
fn class_token_start(raw: &str, line: usize, col: usize) -> usize {
    let Some(text) = raw.lines().nth(line.saturating_sub(1)) else {
        return col;
    };
    let chars: Vec<char> = text.chars().collect();
    let mut lo = col.saturating_sub(1).min(chars.len());
    while lo > 0 {
        let c = chars[lo - 1];
        if c.is_whitespace() || c == '"' || c == '\'' {
            break;
        }
        lo -= 1;
    }
    lo + 1
}

/// The typed prefix on `line`, from 1-based `start_col` to `col` exclusive.
fn line_slice(raw: &str, line: usize, start_col: usize, col: usize) -> String {
    let Some(text) = raw.lines().nth(line.saturating_sub(1)) else {
        return String::new();
    };
    let chars: Vec<char> = text.chars().collect();
    let lo = start_col.saturating_sub(1).min(chars.len());
    let hi = col.saturating_sub(1).min(chars.len());
    if lo >= hi {
        return String::new();
    }
    chars[lo..hi].iter().collect()
}

/// The range a completion `textEdit` replaces on 1-based `line`: 1-based char
/// columns `start_col..col`, sent as UTF-16 units.
fn replace_range(raw: &str, line: usize, start_col: usize, col: usize) -> Range {
    let l = line.saturating_sub(1) as u32;
    let line_text = line_of_text(raw, l as usize);
    Range {
        start: Position {
            line: l,
            character: char_col_to_utf16(line_text, start_col.saturating_sub(1)),
        },
        end: Position {
            line: l,
            character: char_col_to_utf16(line_text, col.saturating_sub(1)),
        },
    }
}

/// A completion item that replaces `range` with `label`, so a token like
/// `md:hover:bg-...` does not repeat the typed prefix.
fn edit_item(label: &str, kind: CompletionItemKind, detail: &str, range: Range) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        detail: Some(detail.to_string()),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
            range,
            new_text: label.to_string(),
        })),
        ..Default::default()
    }
}

fn to_completion_item(c: vyrn_frontend::Completion) -> CompletionItem {
    CompletionItem {
        label: c.label,
        kind: Some(to_lsp_kind(c.kind)),
        detail: Some(c.detail),
        documentation: c.doc.map(|d| {
            Documentation::MarkupContent(MarkupContent {
                kind: MarkupKind::Markdown,
                value: d,
            })
        }),
        ..Default::default()
    }
}

/// A generator input cursor mapped into its generated module.
struct InputFwd {
    synth: Rc<AnalyzedSynth>,
    /// 1-based generated line and column.
    line: usize,
    col: usize,
}

/// Map an input cursor into its analyzed generated module (forward
/// origin mapping). The innermost region whose span holds the cursor
/// ([`InputSpan::holds`]) maps it column-exactly. Outside every span, a name
/// on an import line maps to the import that kept it, and a component tag to
/// the declaration of what its file provides. `None` anywhere else or when the
/// owner cannot generate.
fn input_forward(server: &Server, input_uri: &Url, line: usize, col: usize) -> Option<InputFwd> {
    let input_path = uri_path(input_uri)?;
    let owner = server.input_owner.get(&input_path)?.clone();
    let owner_analysis = server.analyses.get(&owner)?;
    let regions = owner_analysis.origins.regions_for(&input_path);
    let input_text = doc_text(server, input_uri)?;
    let input_line = input_text.lines().nth(line.checked_sub(1)?)?;
    let starts = regions
        .iter()
        .filter(|r| r.origin.line == line && r.origin.col <= col);
    let held = starts.filter_map(|r| {
        let synth = synth_for(server, &owner, &r.gen_module)?;
        let span = InputSpan::of(r, &synth, input_line)?;
        let fwd = InputFwd {
            line: r.gen_start_line,
            col: span.gcol + (col - r.origin.col),
            synth: synth.clone(),
        };
        span.holds(line, col).then_some((r.origin.col, fwd))
    });
    if let Some((_, fwd)) = held.max_by_key(|(start, _)| *start) {
        return Some(fwd);
    }
    let synth = synth_for(server, &owner, &regions.first()?.gen_module)?;
    kept_import(synth, input_line, col)
        .or_else(|| component_tag(server, &owner, input_uri, line, col))
}

/// A name on an input's import line that the generated module dropped as a
/// repeat, at the same name on the import line it kept. A name binds through one
/// import there, since the generator refuses a name imported from two
/// specifiers.
fn kept_import(synth: Rc<AnalyzedSynth>, input_line: &str, col: usize) -> Option<InputFwd> {
    use vyrn_frontend::lexer::Tok;
    let tokens = vyrn_frontend::lexer::lex(input_line).ok()?;
    if tokens.first()?.tok != Tok::Import {
        return None;
    }
    let (name, into) = tokens.iter().find_map(|t| match &t.tok {
        Tok::Ident(s) if (t.col..t.col + s.chars().count()).contains(&col) => {
            Some((s, col - t.col))
        }
        _ => None,
    })?;
    let gen_lines: Vec<&str> = synth.gen_source.lines().collect();
    let tok = (synth.analysis.tokens.iter()).find(|t| {
        *name == t.text
            && (gen_lines.get(t.line - 1)).is_some_and(|l| l.trim_start().starts_with("import "))
    })?;
    let (line, col) = (tok.line, tok.col + into);
    Some(InputFwd { synth, line, col })
}

/// A component tag, at the declaration of the first name its file provides
/// ([`vyrn_frontend::audience::InputView::provided`]): the file the claiming
/// generator module's editor companion names as the tag's definition.
fn component_tag(
    server: &Server,
    owner: &Url,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<InputFwd> {
    let at = companion_definition(server, uri, line, col)?;
    let target = Url::from_file_path(at.file.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?;
    let name = input_view(server, &target)?.provided.into_iter().next()?;
    let regions = server.analyses.get(owner)?.origins.regions_for(&at.file);
    let synth = synth_for(server, owner, &regions.first()?.gen_module)?;
    let decl = (synth.analysis.symbols.iter()).find(|s| s.name == name && s.file.is_none())?;
    let (line, col) = (decl.line, decl.col);
    Some(InputFwd { synth, line, col })
}

/// The analysis of `owner`'s generated module `banner`, cached until the owner's
/// input signature moves. `None` if the owner cannot be read or does not
/// generate `banner`.
fn synth_for(server: &Server, owner: &Url, banner: &str) -> Option<Rc<AnalyzedSynth>> {
    let overlays = overlays_of(server);
    let (opts, resolver, owner_path, _) = load_context(&server.session, owner, &overlays)?;
    let owner_text = server
        .docs
        .get(owner)
        .cloned()
        .or_else(|| std::fs::read_to_string(&owner_path).ok())?;
    let sig = owner_sig(&owner_text, &owner_path, &overlays);

    let mut cache = server.synth_cache.borrow_mut();
    let entry = match cache.get(owner) {
        Some(e) if e.sig == sig => cache.get_mut(owner).unwrap(),
        _ => {
            let gen_modules = vyrn_frontend::loader::generated_modules(
                &owner_text,
                &owner_path,
                &opts,
                &resolver,
                Some(&*engine()),
            )
            .ok()?;
            cache.insert(
                owner.clone(),
                OwnerSynth {
                    sig,
                    gen_modules,
                    analyzed: HashMap::new(),
                },
            );
            cache.get_mut(owner).unwrap()
        }
    };

    let same = |(b, ..): &&(String, _, _)| vyrn_frontend::loader::same_generation(b, banner);
    let (key, gen_source, spans) = entry.gen_modules.iter().find(same)?;
    if let Some(a) = entry.analyzed.get(key) {
        return Some(a.clone());
    }
    let (key, gen_source) = (key.clone(), gen_source.clone());
    // The module loads under its banner with its span table, as the owner's load saw it.
    // Its diagnostics ("no main") are never read.
    let opts = vyrn_frontend::loader::LoadOptions {
        root_spans: Some(spans.clone()),
        ..opts
    };
    let analysis = analyze_judged(
        &gen_source,
        Some((&key, &opts, &resolver)),
        Some(&*engine()),
        judge(),
    );
    let tokens = vyrn_frontend::semantic_tokens(&analysis);
    let a = Rc::new(AnalyzedSynth {
        banner: key.clone(),
        gen_source,
        analysis: Rc::new(analysis),
        tokens,
    });
    entry.analyzed.insert(key, a.clone());
    Some(a)
}

/// A signature of an owner's generation inputs: its text and every open buffer
/// under its directory. A file that is not open is not tracked.
fn owner_sig(owner_text: &str, owner_path: &str, overlays: &HashMap<String, String>) -> u64 {
    let dir = match owner_path.rfind('/') {
        Some(i) => &owner_path[..=i], // keep the trailing slash
        None => "",
    };
    let mut under: Vec<(&String, &String)> = overlays
        .iter()
        .filter(|(p, _)| p.as_str() != owner_path && (dir.is_empty() || p.starts_with(dir)))
        .collect();
    under.sort_by(|a, b| a.0.cmp(b.0));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    owner_text.hash(&mut h);
    for (p, t) in under {
        p.hash(&mut h);
        t.hash(&mut h);
    }
    h.finish()
}

/// The document's own top-level declarations, as a flat list. Imported symbols
/// carry a `file` and are skipped: their columns index another file.
fn handle_document_symbol(
    server: &Server,
    params: serde_json::Value,
) -> Option<DocumentSymbolResponse> {
    let p: DocumentSymbolParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document.uri;
    let text = doc_text(server, uri).unwrap_or_default();
    let symbols: Vec<DocumentSymbol> = if is_vyrn_uri(uri) {
        let (analysis, _) = lookup(server, uri)?;
        let lines = Lines::of(&text);
        analysis
            .symbols
            .iter()
            .filter(|s| s.file.is_none())
            .filter_map(|s| to_document_symbol(s, &lines))
            .collect()
    } else {
        input_document_symbols(server, uri, &text)
    };
    Some(DocumentSymbolResponse::Nested(symbols))
}

/// The embedded declarations of a generator input: the generated modules' own
/// top-level symbols whose name lies in a verbatim origin region, at the input
/// columns. The view functions a template becomes lie in no region.
fn input_document_symbols(server: &Server, input_uri: &Url, text: &str) -> Vec<DocumentSymbol> {
    let lines = Lines::of(text);
    input_back_map(
        server,
        input_uri,
        |_, _| true,
        |sp, out| {
            for s in &sp.synth.analysis.symbols {
                if s.file.is_some() || !sp.within(s.line, s.col, s.end_col) {
                    continue;
                }
                let end_col = sp.back(s.end_col);
                if !name_ends_at(sp.input_line, end_col, &s.name) {
                    continue;
                }
                let at = vyrn_frontend::Symbol {
                    line: sp.region.origin.line,
                    col: sp.back(s.col),
                    end_col,
                    ..s.clone()
                };
                out.extend(to_document_symbol(&at, &lines));
            }
        },
        |d| (d.range.start.line, d.range.start.character),
    )
}

/// One whole-document replace with the formatter's output; empty if already
/// canonical. `null` when the formatter refuses, so format-on-save never corrupts
/// a buffer mid-edit.
fn handle_formatting(server: &Server, params: serde_json::Value) -> Option<Vec<TextEdit>> {
    let p: DocumentFormattingParams = serde_json::from_value(params).ok()?;
    let text = server.docs.get(&p.text_document.uri)?;
    // A buffer with no file has no project, and takes the default rules. A manifest that
    // cannot be read has its own diagnostic, and the buffer stays as it is.
    let style = match p.text_document.uri.to_file_path() {
        Ok(path) => {
            let (style, dir) = vyrn_frontend::manifest::style(path.parent()?).ok()?;
            if style.skips(&path, &dir) {
                return Some(vec![]);
            }
            style
        }
        Err(()) => vyrn_frontend::fmt::Style::default(),
    };
    let formatted = vyrn_frontend::fmt(text, &style).ok()?;
    if &formatted == text {
        return Some(vec![]);
    }
    Some(vec![TextEdit {
        range: whole_document_range(text),
        new_text: formatted,
    }])
}

/// A `Range` covering all of `text`.
fn whole_document_range(text: &str) -> Range {
    // The last line's length in UTF-16 units: an astral char is two, and a
    // short end would duplicate the tail on save.
    let mut last_line = 0u32;
    let mut last_line_len = 0u32;
    for ch in text.chars() {
        if ch == '\n' {
            last_line += 1;
            last_line_len = 0;
        } else {
            last_line_len += ch.len_utf16() as u32;
        }
    }
    Range {
        start: Position {
            line: 0,
            character: 0,
        },
        end: Position {
            line: last_line,
            character: last_line_len,
        },
    }
}

/// The standard token types the server sends; [`token_index`] is a type's place.
const STANDARD_TOKENS: [SemanticTokenType; 15] = [
    SemanticTokenType::NAMESPACE,
    SemanticTokenType::TYPE,
    SemanticTokenType::PARAMETER,
    SemanticTokenType::VARIABLE,
    SemanticTokenType::PROPERTY,
    SemanticTokenType::FUNCTION,
    SemanticTokenType::METHOD,
    SemanticTokenType::MACRO,
    SemanticTokenType::KEYWORD,
    SemanticTokenType::COMMENT,
    SemanticTokenType::STRING,
    SemanticTokenType::NUMBER,
    SemanticTokenType::OPERATOR,
    SemanticTokenType::REGEXP,
    SemanticTokenType::DECORATOR,
];

/// The legend index of a standard token type.
fn token_index(t: SemanticTokenType) -> u32 {
    let at = STANDARD_TOKENS.iter().position(|s| *s == t);
    at.expect("STANDARD_TOKENS lists the type") as u32
}

/// The semantic token legend: [`STANDARD_TOKENS`], then the scopes no standard
/// type names, in `CUSTOM_TOKENS` order. The order of the modifiers defines
/// their bits; [`sem_mods_bits`] must agree with it.
fn semantic_tokens_legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: (STANDARD_TOKENS.into_iter())
            .chain((vyrn_syntax::CUSTOM_TOKENS.iter()).map(|t| SemanticTokenType::new(t.1)))
            .collect(),
        token_modifiers: vec![
            SemanticTokenModifier::DECLARATION,     // bit 0
            SemanticTokenModifier::READONLY,        // bit 1
            SemanticTokenModifier::DEFAULT_LIBRARY, // bit 2
            // Where an owning value stops being live. A standard modifier, so
            // every theme has a rule for it.
            SemanticTokenModifier::MODIFICATION, // bit 3
        ],
    }
}

/// The legend index of a [`SemKind`].
fn sem_type_index(k: SemKind) -> u32 {
    token_index(match k {
        SemKind::Namespace => SemanticTokenType::NAMESPACE,
        SemKind::Type => SemanticTokenType::TYPE,
        SemKind::Parameter => SemanticTokenType::PARAMETER,
        SemKind::Variable => SemanticTokenType::VARIABLE,
        SemKind::Property => SemanticTokenType::PROPERTY,
        SemKind::Function => SemanticTokenType::FUNCTION,
        SemKind::Method => SemanticTokenType::METHOD,
        SemKind::Macro => SemanticTokenType::MACRO,
    })
}

/// The modifier bitset of [`SemMods`], per [`semantic_tokens_legend`].
fn sem_mods_bits(m: SemMods) -> u32 {
    let mut b = 0;
    if m.declaration {
        b |= 1 << 0;
    }
    if m.readonly {
        b |= 1 << 1;
    }
    if m.default_library {
        b |= 1 << 2;
    }
    if m.last_use {
        b |= 1 << 3;
    }
    b
}

/// Semantic tokens for the whole document. A generator input maps through the origin map;
/// unmapped and region-level spans get none.
fn handle_semantic_tokens_full(
    server: &Server,
    params: serde_json::Value,
) -> Option<SemanticTokensResult> {
    let p: SemanticTokensParams = serde_json::from_value(params).ok()?;
    let text = doc_text(server, &p.text_document.uri).unwrap_or_default();
    if let Some(runs) = language_runs(server, &p.text_document.uri) {
        return Some(SemanticTokensResult::Tokens(encode_runs(&runs, &text)));
    }
    let placed = document_placed(server, &p.text_document.uri, &text)?;
    Some(SemanticTokensResult::Tokens(delta_encode(
        placed.into_iter(),
    )))
}

/// Semantic tokens for a line range: the whole document's, filtered.
fn handle_semantic_tokens_range(
    server: &Server,
    params: serde_json::Value,
) -> Option<SemanticTokensRangeResult> {
    let p: SemanticTokensRangeParams = serde_json::from_value(params).ok()?;
    let text = doc_text(server, &p.text_document.uri).unwrap_or_default();
    let mut placed = document_placed(server, &p.text_document.uri, &text)?;
    let (start, end) = (p.range.start.line, p.range.end.line);
    placed.retain(|t| t.0 >= start && t.0 <= end);
    Some(SemanticTokensRangeResult::Tokens(delta_encode(
        placed.into_iter(),
    )))
}

/// The document's tokens placed at 0-based lines and UTF-16 columns, in
/// order: the classified tokens, and in a `.vyrn` the runs of each island
/// literal ([`island_runs`]).
fn document_placed(server: &Server, uri: &Url, text: &str) -> Option<Vec<Placed>> {
    let mut placed = placed_tokens(document_sem_tokens(server, uri)?, text);
    if let (true, Some((analysis, _))) = (is_vyrn_uri(uri), lookup(server, uri)) {
        placed.extend(placed_runs(
            &island_runs(server, uri, &analysis, text),
            text,
        ));
        placed.sort_by_key(|t| (t.0, t.1));
    }
    Some(placed)
}

/// The coloured runs of each island literal the analysis found in `text`, at
/// source offsets: its decoded text read by its grammar from the island's
/// start rule, mapped through [`vyrn_frontend::lexer::literal_maps`]. Each
/// grammar loads once.
fn island_runs(
    server: &Server,
    uri: &Url,
    analysis: &Analysis,
    text: &str,
) -> Vec<vyrn_syntax::colour::Run> {
    let mut out = Vec::new();
    if analysis.islands.is_empty() {
        return out;
    }
    let Some((_, resolver, _, _)) = load_context(&server.session, uri, &overlays_of(server)) else {
        return out;
    };
    let maps = vyrn_frontend::lexer::literal_maps(text).unwrap_or_default();
    let mut grammars: HashMap<&str, Option<vyrn_syntax::Grammar>> = HashMap::new();
    for site in &analysis.islands {
        let key = site.island.grammar.as_str();
        let g = grammars
            .entry(key)
            .or_insert_with(|| vyrn_syntax::load(&resolver.read(key).ok()?).ok());
        let Some(g) = g else { continue };
        let map = maps
            .iter()
            .find(|m| (m.line, m.col) == (site.line, site.col));
        let (Some(start), Some(map)) = (g.rule(&site.island.start), map) else {
            continue;
        };
        out.extend(
            vyrn_syntax::colour::runs(g, start, &site.text)
                .into_iter()
                .map(|r| vyrn_syntax::colour::Run {
                    start: map.source(r.start),
                    stop: map.source(r.stop),
                    ..r
                }),
        );
    }
    out
}

/// The classified tokens for `uri`; an input maps them from its generated module.
fn document_sem_tokens(server: &Server, uri: &Url) -> Option<Vec<vyrn_frontend::SemToken>> {
    if is_vyrn_uri(uri) {
        let (analysis, _) = lookup(server, uri)?;
        Some(vyrn_frontend::semantic_tokens(&analysis))
    } else {
        Some(input_semantic_tokens(server, uri))
    }
}

/// Inlay hints in the requested lines: a label at every move, the type of
/// every binding whose line does not say it, and what the line costs ([`cost::hints`]). A generator input gets type hints only,
/// from [`input_type_hints`].
fn handle_inlay_hint(server: &Server, params: serde_json::Value) -> Option<Vec<InlayHint>> {
    let p: InlayHintParams = serde_json::from_value(params).ok()?;
    let (from, to) = (
        p.range.start.line as usize + 1,
        p.range.end.line as usize + 1,
    );
    if !is_vyrn_uri(&p.text_document.uri) {
        return Some(input_type_hints(server, &p.text_document.uri, from, to));
    }
    let (analysis, _) = lookup(server, &p.text_document.uri)?;
    let src = doc_text(server, &p.text_document.uri);
    let lines = src.as_deref().map(Lines::of);
    let mut hints: Vec<InlayHint> = vyrn_frontend::inlay_hints(&analysis)
        .into_iter()
        .filter(|h| h.line >= from && h.line <= to)
        .map(|h| {
            let line_text = lines
                .as_ref()
                .map(|t| line_of_text(t, h.line.saturating_sub(1)))
                .unwrap_or("");
            InlayHint {
                position: Position {
                    line: h.line.saturating_sub(1) as u32,
                    character: char_col_to_utf16(line_text, h.col.saturating_sub(1)),
                },
                label: InlayHintLabel::String(h.label),
                kind: None,
                text_edits: None,
                tooltip: None,
                padding_left: Some(true),
                padding_right: None,
                data: None,
            }
        })
        .collect();
    if let Some(src) = src.as_deref() {
        let home = &p.text_document.uri;
        let locate = |name: &str| type_location(server, &analysis, Some(home), name);
        hints.extend(type_hints(&analysis, src, from, to, &locate));
        if cost_hints() && !cost_decorations() {
            let path = uri_path(&p.text_document.uri);
            let uri = p.text_document.uri.as_str();
            hints.extend(cost::hints(&analysis, uri, path.as_deref(), src, from, to));
        }
    }
    Some(hints)
}

/// The text of the document `uri` and its analysis with the proofs traced
/// ([`vyrn_lower::JUDGE_PROOFS`]), which costs one more analysis: a hover or a click asks for
/// it, never an edit.
fn traced(server: &Server, uri: &Url) -> Option<(String, Analysis)> {
    let text = doc_text(server, uri)?;
    let judge = &vyrn_lower::JUDGE_PROOFS;
    let analysis = analyze_doc_with(&server.session, uri, &text, &overlays_of(server), judge);
    Some((text, analysis))
}

/// `vyrn/whyLine`: all `vyrn why` says of the 1-based `line` of the document `uri`
/// ([`vyrn_frontend::glyphs::in_full`]), as `{ uri, line }` asks. `null` for a line it says
/// nothing of.
fn handle_why_line(server: &Server, params: serde_json::Value) -> Option<String> {
    let uri = Url::parse(params.get("uri")?.as_str()?).ok()?;
    let line = usize::try_from(params.get("line")?.as_u64()?).ok()?;
    let (_, analysis) = traced(server, &uri)?;
    vyrn_frontend::glyphs::in_full(&analysis, line)
}

/// A proof glyph's hint with the facts its proofs rest on ([`cost::resolve`]). Another hint
/// answers as it came: the protocol has no empty answer here.
fn handle_inlay_resolve(server: &Server, params: serde_json::Value) -> Option<InlayHint> {
    let hint: InlayHint = serde_json::from_value(params).ok()?;
    let proofs = || {
        let data = hint.data.as_ref()?;
        let uri = Url::parse(data.get("uri")?.as_str()?).ok()?;
        let at = serde_json::from_value(data.get("at")?.clone()).ok()?;
        let (text, analysis) = traced(server, &uri)?;
        Some(cost::resolve(hint.clone(), at, &analysis, &uri, &text))
    };
    proofs().or(Some(hint))
}

/// A `: Type` label after the name of every binding in lines `from..=to` whose
/// source does not already say its type (`let p = o.copy()` -> `p: Outer`). The
/// type is the analysis's, as hover renders it.
fn type_hints(
    analysis: &Analysis,
    src: &str,
    from: usize,
    to: usize,
    locate: &dyn Fn(&str) -> Option<Location>,
) -> Vec<InlayHint> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for b in &analysis.locals {
        if b.line < from || b.line > to || b.end_col == 0 {
            continue;
        }
        let Some(line) = lines.get(b.line - 1) else {
            continue;
        };
        let Some(label) = vyrn_frontend::type_hint_label(b, &analysis.spellings, line, b.end_col)
        else {
            continue;
        };
        out.push(type_hint_at(line, b.line, b.end_col, &label, locate));
    }
    out
}

/// One type hint just past a name at 1-based `(line, end_col)`, `end_col` a char
/// column of `line_text`. Each type name of `label` that `locate` finds is its own label part,
/// with the declaration's location; the rest, a built-in type and the punctuation, stays plain.
fn type_hint_at(
    line_text: &str,
    line: usize,
    end_col: usize,
    label: &str,
    locate: &dyn Fn(&str) -> Option<Location>,
) -> InlayHint {
    InlayHint {
        position: Position {
            line: (line - 1) as u32,
            character: char_col_to_utf16(line_text, end_col - 1),
        },
        label: InlayHintLabel::LabelParts(type_label_parts(label, locate)),
        kind: Some(InlayHintKind::TYPE),
        text_edits: None,
        tooltip: None,
        padding_left: Some(false),
        padding_right: None,
        data: None,
    }
}

/// `: label` as label parts: a part per name `locate` finds, carrying its location, and a
/// plain part for each run between them.
fn type_label_parts(
    label: &str,
    locate: &dyn Fn(&str) -> Option<Location>,
) -> Vec<InlayHintLabelPart> {
    let part = |value: String, location| InlayHintLabelPart {
        value,
        tooltip: None,
        location,
        command: None,
    };
    let mut parts = Vec::new();
    let mut plain = String::from(": ");
    let mut rest = label;
    while !rest.is_empty() {
        let word = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(rest.len());
        let take = word.max(rest.chars().next().map_or(1, char::len_utf8));
        let (head, tail) = rest.split_at(take);
        match (word > 0).then(|| locate(head)).flatten() {
            Some(at) => {
                if !plain.is_empty() {
                    parts.push(part(std::mem::take(&mut plain), None));
                }
                parts.push(part(head.to_string(), Some(at)));
            }
            None => plain.push_str(head),
        }
        rest = tail;
    }
    if !plain.is_empty() {
        parts.push(part(plain, None));
    }
    parts
}

/// The declaration of the type `name` among `analysis`'s symbols: in its module's file, or in
/// `home` for one the document declares. `None` for a built-in type and for a declaration with
/// no file, such as one of a generated module.
fn type_location(
    server: &Server,
    analysis: &Analysis,
    home: Option<&Url>,
    name: &str,
) -> Option<Location> {
    let s = (analysis.symbols.iter()).find(|s| s.kind == SymbolKind::Type && s.name == name)?;
    let uri = match &s.file {
        Some(f) => Url::from_file_path(f.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?,
        None => home?.clone(),
    };
    let text = doc_text(server, &uri).unwrap_or_default();
    Some(Location {
        range: lsp_range(&text, s.line, s.col, s.end_col),
        uri,
    })
}

/// Type hints for a generator input: bindings of the generated module mapped back through
/// the verbatim regions, as [`input_semantic_tokens`] does. A hint is kept only
/// where the author's own name ends at the mapped column; a misplaced hint is
/// worse than a missing one.
fn input_type_hints(server: &Server, input_uri: &Url, from: usize, to: usize) -> Vec<InlayHint> {
    input_back_map(
        server,
        input_uri,
        |region, _| (from..=to).contains(&region.origin.line),
        |sp, out| {
            for b in &sp.synth.analysis.locals {
                if !sp.within(b.line, b.end_col, b.end_col) {
                    continue;
                }
                let col = sp.back(b.end_col);
                if !name_ends_at(sp.input_line, col, &b.name) {
                    continue;
                }
                let Some(label) = vyrn_frontend::type_hint_label(
                    b,
                    &sp.synth.analysis.spellings,
                    sp.input_line,
                    col,
                ) else {
                    continue;
                };
                let analysis = &sp.synth.analysis;
                let locate = |name: &str| type_location(server, analysis, None, name);
                out.push(type_hint_at(
                    sp.input_line,
                    sp.region.origin.line,
                    col,
                    &label,
                    &locate,
                ));
            }
        },
        |h| (h.position.line, h.position.character),
    )
}

/// Whether `name` ends just before 1-based char column `col` of `line`: the
/// proof that a mapped-back position is the author's name, not generator glue.
fn name_ends_at(line: &str, col: usize, name: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let end = col.saturating_sub(1);
    let len = name.chars().count();
    if end > chars.len() || len > end {
        return false;
    }
    chars[end - len..end].iter().collect::<String>() == name
}

/// A token at a 0-based line and UTF-16 column: its line, column, length,
/// legend index and modifier bits.
type Placed = (u32, u32, u32, u32, u32);

/// The classified tokens, sorted and placed in 0-based UTF-16 units.
fn placed_tokens(mut toks: Vec<vyrn_frontend::SemToken>, text: &str) -> Vec<Placed> {
    toks.sort_by_key(|t| (t.line, t.col));
    let lines = Lines::of(text);
    let placed = toks.into_iter().map(|t| {
        let line = t.line.saturating_sub(1) as u32;
        let line_text = line_of_text(&lines, line as usize);
        let start = t.col.saturating_sub(1);
        let col = char_col_to_utf16(line_text, start);
        let len = char_col_to_utf16(line_text, start + t.len) - col;
        (
            line,
            col,
            len,
            sem_type_index(t.kind),
            sem_mods_bits(t.mods),
        )
    });
    placed.collect()
}

/// The tokens of a grammar's runs over `text`: one per line a run covers.
fn encode_runs(runs: &[vyrn_syntax::colour::Run], text: &str) -> SemanticTokens {
    delta_encode(placed_runs(runs, text).into_iter())
}

/// [`encode_runs`]'s tokens, placed in the runs' order.
fn placed_runs(runs: &[vyrn_syntax::colour::Run], text: &str) -> Vec<Placed> {
    let mut placed = Vec::new();
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let utf16 = |a: usize, b: usize| text[a..b].encode_utf16().count() as u32;
    for r in runs {
        let (ty, mods) = scope_token(r.scope);
        let mut line = starts.partition_point(|&s| s <= r.start) - 1;
        let mut from = r.start;
        while from < r.stop {
            let end = text[from..r.stop].find('\n').map_or(r.stop, |i| from + i);
            if end > from {
                placed.push((
                    line as u32,
                    utf16(starts[line], from),
                    utf16(from, end),
                    ty,
                    mods,
                ));
            }
            (from, line) = (end + 1, line + 1);
        }
    }
    placed
}

/// The LSP's relative encoding of tokens placed at an absolute 0-based line and
/// UTF-16 column, in order.
fn delta_encode(placed: impl Iterator<Item = (u32, u32, u32, u32, u32)>) -> SemanticTokens {
    let mut data = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_col = 0u32;
    for (line, col, len, token_type, token_modifiers_bitset) in placed {
        let delta_line = line.saturating_sub(prev_line);
        let delta_start = if delta_line == 0 {
            col.saturating_sub(prev_col)
        } else {
            col
        };
        data.push(SemanticToken {
            delta_line,
            delta_start,
            length: len,
            token_type,
            token_modifiers_bitset,
        });
        prev_line = line;
        prev_col = col;
    }
    SemanticTokens {
        result_id: None,
        data,
    }
}

/// Semantic tokens of a generator input: the generated module's tokens inside each
/// verbatim origin region, re-anchored at the input columns. Derived regions
/// contribute nothing and stay with the TextMate grammar.
fn input_semantic_tokens(server: &Server, input_uri: &Url) -> Vec<vyrn_frontend::SemToken> {
    input_back_map(
        server,
        input_uri,
        |_, _| true,
        |sp, out| {
            for st in sp.synth.tokens.iter() {
                if sp.within(st.line, st.col, st.col + st.len) {
                    out.push(vyrn_frontend::SemToken {
                        line: sp.region.origin.line,
                        col: sp.back(st.col),
                        len: st.len,
                        kind: st.kind,
                        mods: st.mods,
                    });
                }
            }
        },
        |t| (t.line, t.col),
    )
}

/// The `(1-based gen col, char length)` of the longest prefix of the input tail
/// at `origin_col` found in `gen_line`: the verbatim span of a region. The bytes
/// after the expression (`}`, `>`) diverge from the generated wrapper.
fn align_expr_span(input_line: &str, origin_col: usize, gen_line: &str) -> Option<(usize, usize)> {
    let tail: Vec<char> = input_line
        .chars()
        .skip(origin_col.saturating_sub(1))
        .collect();
    let mut len = tail.len();
    while len >= 1 {
        let cand: String = tail[..len].iter().collect();
        if let Some(byte_idx) = gen_line.find(&cand) {
            return Some((gen_line[..byte_idx].chars().count() + 1, len));
        }
        len -= 1;
    }
    None
}

/// An outline entry for a top-level symbol; `None` for a key, field, param or local,
/// which the top-level index never holds.
fn to_document_symbol(sym: &vyrn_frontend::Symbol, text: &impl Text) -> Option<DocumentSymbol> {
    let kind = match sym.kind {
        SymbolKind::Function => lsp_types::SymbolKind::FUNCTION,
        SymbolKind::Method => lsp_types::SymbolKind::METHOD,
        SymbolKind::Type => lsp_types::SymbolKind::STRUCT,
        SymbolKind::Global => lsp_types::SymbolKind::VARIABLE,
        SymbolKind::Key | SymbolKind::Field | SymbolKind::Param | SymbolKind::Local => return None,
    };
    let range = lsp_range(text, sym.line, sym.col, sym.end_col);
    let detail = if sym.detail.is_empty() {
        None
    } else {
        Some(sym.detail.clone())
    };
    // `DocumentSymbol` has no `Default`, so the deprecated field must be named.
    #[allow(deprecated)]
    Some(DocumentSymbol {
        name: sym.name.clone(),
        detail,
        kind,
        tags: None,
        deprecated: None,
        range,
        selection_range: range,
        children: None,
    })
}

/// The cached [`Analysis`] of an open document, or of the generated module a
/// [`generated_uri`] names, whose positions are its text's.
fn lookup(server: &Server, uri: &Url) -> Option<(Rc<Analysis>, Url)> {
    let analysis = match generated_key(uri) {
        Some((owner, module)) => synth_for(server, &owner, &module)?.analysis.clone(),
        None => server.analyses.get(uri)?.clone(),
    };
    Some((analysis, uri.clone()))
}

/// A document seen through the contract that governs it.
struct ContractCtx {
    view: vyrn_frontend::contracts::ContractView,
    /// The buffer for a `.vyrn`; a generator input's view of its Vyrn code, at
    /// the buffer's own positions.
    source: String,
    /// A generator input's view; `None` for a `.vyrn`.
    input: Option<vyrn_frontend::audience::InputView>,
}

impl ContractCtx {
    /// Whether buffer `line` is Vyrn code, where the contract's members apply.
    fn is_code(&self, line: usize) -> bool {
        self.input.as_ref().is_none_or(|v| v.is_code(line))
    }
}

/// Resolve `uri` to the contract that governs it, if any.
///
/// App root -> roles (declared in `vyrn.json`, else discovered) -> the role
/// covering this file -> its contract, all by the frontend. `None` for a file in
/// no role or an unreadable contract module.
fn contract_ctx(server: &Server, uri: &Url) -> Option<ContractCtx> {
    let path = uri_path(uri)?;
    let (source, input) = if is_vyrn_uri(uri) {
        (doc_text(server, uri)?, None)
    } else {
        let view = input_view(server, uri)?;
        (view.code.clone(), Some(view))
    };

    let dir = std::path::Path::new(&path).parent()?.to_path_buf();
    let app_dir = vyrn_frontend::manifest::app_root(&dir);
    let overlays = overlays_of(server);
    let (opts, resolver, _, _) = load_context(&server.session, uri, &overlays)?;

    let mut cache = server.contract_cache.borrow_mut();
    // The same two functions `vyrn why --contract` asks, so the two agree.
    // A missing or unreadable manifest is no manifest: the editor never refuses.
    let doc = vyrn_frontend::manifest::find(&app_dir)
        .ok()
        .flatten()
        .map(|m| m.doc);
    let roots = vyrn_frontend::manifest::role_roots(&app_dir, doc.as_ref());
    let sig = contracts::roles_sig(&app_dir, &roots);
    let entry = cache
        .entry(app_dir.clone())
        .or_insert_with(|| contracts::ContractIndex {
            sig,
            derived: false,
            roles: Vec::new(),
            views: HashMap::new(),
        });
    if entry.sig != sig || !entry.derived {
        entry.sig = sig;
        entry.derived = true;
        entry.roles = vyrn_frontend::contracts::roles_for_project(
            doc.as_ref(),
            &roots,
            &opts,
            &resolver,
            Some(&*engine()),
        );
        entry.views.clear();
    }
    let role = vyrn_frontend::contracts::role_for(&path, &entry.roles)?.clone();
    let key = format!("{}:{}", role.module, role.contract);
    // A cached view is trusted only while its own declaring file is unchanged.
    if let Some((was, view)) = entry.views.get(&key) {
        if *was == contracts::file_sig(std::path::Path::new(&view.file)) {
            return Some(ContractCtx {
                view: view.clone(),
                source,
                input,
            });
        }
    }
    // A role's relative specifier is relative to the manifest, not the page.
    let manifest = app_dir
        .join("vyrn.json")
        .to_string_lossy()
        .replace('\\', "/");
    let view = vyrn_frontend::contracts::load_role_contract(&role, &manifest, &opts, &resolver)?;
    let file_sig = contracts::file_sig(std::path::Path::new(&view.file));
    entry.views.insert(key, (file_sig, view.clone()));
    Some(ContractCtx {
        view,
        source,
        input,
    })
}

/// The governing contract's members as full declarations, offered only at module
/// scope of a file some role covers.
fn contract_completion_items(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Vec<CompletionItem> {
    let Some(ctx) = contract_ctx(server, uri) else {
        return Vec::new();
    };
    if !ctx.is_code(line) || !vyrn_frontend::at_module_scope(&ctx.source, line, col) {
        return Vec::new();
    }
    // What the document already exports, from its source or its form.
    let mut already = contracts::exported_names(&ctx.source);
    already.extend(ctx.input.iter().flat_map(|v| v.provided.iter().cloned()));
    vyrn_frontend::contracts::contract_completions(&ctx.view, &already)
        .into_iter()
        .map(|c| CompletionItem {
            label: c.label,
            kind: Some(CompletionItemKind::SNIPPET),
            detail: Some(c.detail),
            documentation: c.doc.map(|d| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: d,
                })
            }),
            insert_text: Some(c.snippet),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            // Contract members sort ABOVE the document's own symbols: at module
            // scope in a page they are the thing you are there to write.
            sort_text: Some(format!("0{}", c.sort)),
            ..Default::default()
        })
        .collect()
}

/// The contract member named at the cursor, when the cursor is at module scope
/// in a governed file; a local called `data` is no member.
fn contract_member_at(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<(ContractCtx, String)> {
    let ctx = contract_ctx(server, uri)?;
    if !ctx.is_code(line) || !vyrn_frontend::at_module_scope(&ctx.source, line, col) {
        return None;
    }
    let text = server.docs.get(uri)?;
    let (name, _, _) = contracts::ident_at(text, line, col)?;
    ctx.view.member(&name)?;
    Some((ctx, name))
}

/// The `member of contract ...` block appended to a member's hover.
fn contract_hover_note(server: &Server, uri: &Url, line: usize, col: usize) -> Option<String> {
    let (ctx, name) = contract_member_at(server, uri, line, col)?;
    vyrn_frontend::contracts::contract_member_hover(&ctx.view, &name)
}

/// Go-to-definition on a contract member name -> the member in the contract.
fn contract_member_definition(
    server: &Server,
    uri: &Url,
    line: usize,
    col: usize,
) -> Option<GotoDefinitionResponse> {
    let (ctx, name) = contract_member_at(server, uri, line, col)?;
    let m = ctx.view.member(&name)?;
    let target =
        Url::from_file_path(ctx.view.file.replace('/', std::path::MAIN_SEPARATOR_STR)).ok()?;
    let target_text = doc_text(server, &target).unwrap_or_default();
    Some(GotoDefinitionResponse::Scalar(Location {
        uri: target,
        range: lsp_range(&target_text, m.line, m.col, m.end_col),
    }))
}

/// The quick fixes at a range: those each diagnostic of the program carries
/// ([`imports::quick_fixes`]), and the names a contract expects.
fn handle_code_action(
    server: &Server,
    params: serde_json::Value,
) -> Option<Vec<CodeActionOrCommand>> {
    let p: CodeActionParams = serde_json::from_value(params).ok()?;
    let uri = &p.text_document.uri;
    let mut out = contract_actions(server, &p).unwrap_or_default();
    if !is_vyrn_uri(uri) {
        return Some(out);
    }
    let text = doc_text(server, uri)?;
    let (analysis, _) = lookup(server, uri)?;
    for d in &analysis.diagnostics {
        let shown = lsp_diagnostic(&text, d);
        if !ranges_overlap(&shown.range, &p.range) {
            continue;
        }
        for fix in imports::quick_fixes(d, &text, || importable(server, uri)) {
            let edits = (fix.edits.into_iter()).map(|(line, col, end, new_text)| TextEdit {
                range: lsp_range(&text, line, col, end),
                new_text,
            });
            out.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: fix.title,
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![shown.clone()]),
                edit: Some(WorkspaceEdit {
                    changes: Some(HashMap::from([(uri.clone(), edits.collect())])),
                    ..Default::default()
                }),
                ..Default::default()
            }));
        }
    }
    out.extend(chain_actions(server, uri, &text, &analysis, &p.range));
    Some(out)
}

/// The rewrite of the `if` chain with a branch on the lines of `at` as a `match`, unless the
/// rewritten document is refused where this one is not: a `match` takes no constants of some
/// types, and a [`chains::Chain`] knows none.
fn chain_actions(
    server: &Server,
    uri: &Url,
    text: &str,
    analysis: &Analysis,
    at: &Range,
) -> Option<CodeActionOrCommand> {
    let lines = at.start.line as usize + 1..=at.end.line as usize + 1;
    let chain =
        (chains::find(text).into_iter()).find(|c| c.lines.iter().any(|l| lines.contains(l)))?;
    let after = [
        &text[..chain.span.start],
        &chain.text,
        &text[chain.span.end..],
    ]
    .concat();
    let then = analyze_doc_with(&server.session, uri, &after, &overlays_of(server), judge());
    let known = |message: &str| analysis.diagnostics.iter().any(|d| d.message == message);
    let refused = |d: &vyrn_frontend::diagnostics::Diagnostic| {
        d.severity == vyrn_frontend::diagnostics::Severity::Error && !known(&d.message)
    };
    if then.diagnostics.iter().any(refused) {
        return None;
    }
    let edit = TextEdit {
        range: Range {
            start: position_at(text, chain.span.start),
            end: position_at(text, chain.span.end),
        },
        new_text: chain.text,
    };
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: format!("Turn into `match {}`", chain.subject),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        edit: Some(WorkspaceEdit {
            changes: Some(HashMap::from([(uri.clone(), vec![edit])])),
            ..Default::default()
        }),
        ..Default::default()
    }))
}

/// The position of byte `at` of `text`.
fn position_at(text: &str, at: usize) -> Position {
    let before = &text[..at];
    let line = before.rfind('\n').map_or(0, |n| n + 1);
    let character = before[line..].encode_utf16().count() as u32;
    Position::new(before.matches('\n').count() as u32, character)
}

/// The did-you-mean rename of an export a closed contract does not name.
///
/// Computed from the contract, not by parsing a generator's diagnostic text.
/// The client's diagnostics are attached by range overlap, so the lightbulb
/// appears on the squiggle.
fn contract_actions(server: &Server, p: &CodeActionParams) -> Option<Vec<CodeActionOrCommand>> {
    let uri = &p.text_document.uri;
    let ctx = contract_ctx(server, uri)?;
    let mut out = Vec::new();
    let text = doc_text(server, uri).unwrap_or_default();
    for fix in vyrn_frontend::contracts::contract_fixes(&ctx.view, &ctx.source) {
        let range = lsp_range(&text, fix.line, fix.col, fix.end_col);
        if !ranges_overlap(&range, &p.range) {
            continue;
        }
        let diagnostics: Vec<LspDiagnostic> = p
            .context
            .diagnostics
            .iter()
            .filter(|d| ranges_overlap(&d.range, &range) || d.message.contains(&fix.from))
            .cloned()
            .collect();
        let mut changes = std::collections::HashMap::new();
        changes.insert(
            uri.clone(),
            vec![TextEdit {
                range,
                new_text: fix.to.clone(),
            }],
        );
        out.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: format!(
                "Rename `{}` to `{}` ({})",
                fix.from,
                fix.to,
                ctx.view.site()
            ),
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: (!diagnostics.is_empty()).then_some(diagnostics),
            edit: Some(WorkspaceEdit {
                changes: Some(changes),
                ..Default::default()
            }),
            is_preferred: Some(true),
            ..Default::default()
        }));
    }
    Some(out)
}

/// Whether two LSP ranges share a position; touching ends count.
fn ranges_overlap(a: &Range, b: &Range) -> bool {
    let key = |p: &Position| (p.line, p.character);
    key(&a.start) <= key(&b.end) && key(&b.start) <= key(&a.end)
}

// LSP positions are UTF-16 code units (the default `positionEncoding`); frontend
// columns count chars. Every crossing converts through the line's text.

/// The UTF-16 offset of 0-based char column `char_col` in `line` (clamped to the
/// line's end).
pub(crate) fn char_col_to_utf16(line: &str, char_col: usize) -> u32 {
    line.chars()
        .take(char_col)
        .map(|c| c.len_utf16() as u32)
        .sum()
}

/// The 0-based char column of UTF-16 offset `units` in `line`, clamped to the
/// line's end; inside a surrogate pair, the next char.
pub(crate) fn utf16_to_char_col(line: &str, units: u32) -> usize {
    let mut seen = 0u32;
    for (idx, c) in line.chars().enumerate() {
        if seen >= units {
            return idx;
        }
        seen += c.len_utf16() as u32;
    }
    line.chars().count()
}

/// The 0-based `line`-th line of `text`, or "" when out of range.
pub(crate) fn line_of_text(text: &(impl Text + ?Sized), line: usize) -> &str {
    text.line(line).unwrap_or("")
}

/// A document to take lines from: its text, walked from the start for each line, or
/// [`Lines`] for more than a few.
pub(crate) trait Text {
    fn line(&self, n: usize) -> Option<&str>;
}

/// The lines of a document, split once.
pub(crate) struct Lines<'a>(Vec<&'a str>);

impl<'a> Lines<'a> {
    pub(crate) fn of(text: &'a str) -> Self {
        Lines(text.lines().collect())
    }
}

impl Text for Lines<'_> {
    fn line(&self, n: usize) -> Option<&str> {
        self.0.get(n).copied()
    }
}

impl Text for str {
    fn line(&self, n: usize) -> Option<&str> {
        self.lines().nth(n)
    }
}

impl Text for String {
    fn line(&self, n: usize) -> Option<&str> {
        self.as_str().line(n)
    }
}

/// The live text of `uri`: the open buffer, else the file on disk.
fn doc_text(server: &Server, uri: &Url) -> Option<String> {
    server
        .docs
        .get(uri)
        .cloned()
        .or_else(|| uri_path(uri).and_then(|p| std::fs::read_to_string(p).ok()))
}

/// LSP 0-based UTF-16 position -> frontend 1-based (line, char col).
fn to_frontend(text: &str, pos: &Position) -> (usize, usize) {
    let col = utf16_to_char_col(line_of_text(text, pos.line as usize), pos.character);
    ((pos.line + 1) as usize, col + 1)
}

/// Frontend 1-based `(line, col, end_col)` in `text`'s char columns -> LSP
/// `Range`. A col of 0 means an unknown column: a zero-length range at the
/// line start.
fn lsp_range(text: &(impl Text + ?Sized), line: usize, col: usize, end_col: usize) -> Range {
    let l = line.saturating_sub(1) as u32;
    let line_text = line_of_text(text, l as usize);
    let c = if col == 0 {
        0
    } else {
        char_col_to_utf16(line_text, col - 1)
    };
    let ec = if end_col == 0 {
        c
    } else {
        char_col_to_utf16(line_text, end_col - 1)
    };
    Range {
        start: Position {
            line: l,
            character: c,
        },
        end: Position {
            line: l,
            character: ec,
        },
    }
}

fn to_lsp_kind(kind: SymbolKind) -> CompletionItemKind {
    match kind {
        SymbolKind::Function | SymbolKind::Method => CompletionItemKind::FUNCTION,
        SymbolKind::Type => CompletionItemKind::CLASS,
        SymbolKind::Key => CompletionItemKind::ENUM_MEMBER,
        SymbolKind::Field => CompletionItemKind::FIELD,
        SymbolKind::Global | SymbolKind::Param | SymbolKind::Local => CompletionItemKind::VARIABLE,
    }
}

/// Whether `uri` is a `.vyrn` source. Anything else the server tracks is a
/// generator input, analyzed through the Vyrn document that consumes it.
fn is_vyrn_uri(uri: &Url) -> bool {
    uri.path().ends_with(".vyrn")
}

/// Returns the file a `file:` URI names, with a Windows drive letter in upper
/// case. VS Code sends `file:///n%3A/...`; the manifests and the loader spell the
/// drive `N:`, and a path compared against them must agree byte for byte.
fn file_path(uri: &Url) -> Option<std::path::PathBuf> {
    let p = uri.to_file_path().ok()?;
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_lowercase() {
        return Some(std::path::PathBuf::from(format!(
            "{}{}",
            s[..1].to_ascii_uppercase(),
            &s[1..]
        )));
    }
    Some(p)
}

/// The normalized slash path of `uri`, or `None` for a non-file URI. The client
/// sends `file:///n%3A/...` where the loader has `N:/...`, so every path key
/// goes through `norm_path_key`.
fn uri_path(uri: &Url) -> Option<String> {
    let p = file_path(uri)?.to_string_lossy().replace('\\', "/");
    Some(vyrn_frontend::origin::OriginMaps::norm_path_key(&p))
}

/// The `textDocument.uri` a request targets.
fn request_uri(req: &Request) -> Option<Url> {
    let s = req.params.pointer("/textDocument/uri")?.as_str()?;
    Url::parse(s).ok()
}

/// Every open buffer as slash path -> text, so generation sees unsaved edits.
fn overlays_of(server: &Server) -> HashMap<String, String> {
    server
        .docs
        .iter()
        .filter_map(|(u, t)| uri_path(u).map(|p| (p, t.clone())))
        .collect()
}

/// Re-analyze the Vyrn document `root_uri` (open buffer, else disk) and install
/// it with [`install_root`], publishing.
fn reanalyze_root(connection: &Connection, server: &mut Server, root_uri: &Url) {
    let text = match server.docs.get(root_uri) {
        Some(t) => t.clone(),
        None => match uri_path(root_uri).and_then(|p| std::fs::read_to_string(p).ok()) {
            Some(t) => t,
            None => return,
        },
    };
    let overlays = overlays_of(server);
    let analysis = analyze_doc(&server.session, root_uri, &text, &overlays);
    install_root(Some(connection), server, root_uri, &text, analysis);
}

/// Install a root's `analysis`: own every generator input it reads, refresh the
/// route facts, cache the analysis, and, given a `Connection`, publish the
/// root's and inputs' diagnostics. Discovery passes `None`.
fn install_root(
    connection: Option<&Connection>,
    server: &mut Server,
    root_uri: &Url,
    text: &str,
    mut analysis: Analysis,
) {
    if let Some(c) = connection {
        let version = server.versions.get(root_uri).copied();
        publish(c, root_uri, version, text, &analysis.diagnostics);
    }
    for f in analysis.origins.input_files() {
        let f = vyrn_frontend::origin::OriginMaps::norm_path_key(&f);
        server.input_ownerless.remove(&f);
        server.input_owner.insert(f, root_uri.clone());
    }
    if let Some(c) = connection {
        publish_remapped(c, server, &analysis);
    }
    // The route facts' only invalidation. A stale entry can only hide a route
    // note, because the hover matches on name and line.
    if !analysis.symbol_maps.is_empty() {
        let mut grouped: HashMap<String, Vec<MappedSymbol>> = HashMap::new();
        for m in &analysis.symbol_maps {
            grouped
                .entry(vyrn_frontend::origin::OriginMaps::norm_path_key(&m.file))
                .or_default()
                .push(m.clone());
        }
        let mut cache = server.route_facts.borrow_mut();
        for (k, v) in grouped {
            cache.insert(k, Rc::new(v));
        }
    }
    // A root says where its modules' functions run, so what an earlier text of it said goes.
    let own = uri_path(root_uri);
    let is_own = |p: &str| own.as_deref().is_some_and(|o| same_file(o, p));
    server.run_places.borrow_mut().retain(|p, _| is_own(p));
    server.synth_cache.borrow_mut().remove(root_uri);
    if let Some(text) = server.docs.get(root_uri) {
        server.proofs.apply(root_uri, text, &mut analysis);
    }
    server.analyses.insert(root_uri.clone(), Rc::new(analysis));
}

// Owner discovery: a generator input opened alone has no owner until a `.vyrn`
// that generates from it is analyzed. Discovery analyzes the `.vyrn` files
// whose generator imports claim the input ([`claimants`]), in order, until
// one's origins map the input.

/// The most `.vyrn` files discovery reads for one generator input.
const MAX_OWNER_CANDIDATES: usize = 48;
/// The deepest directory level `collect_sources` descends to.
const MAX_COLLECT_DEPTH: usize = 8;

/// Wire `input_uri`'s owner, discovering it without publishing. A no-op for an
/// input already owned or known ownerless.
fn ensure_input_owner(server: &mut Server, input_uri: &Url) {
    let Some(path) = uri_path(input_uri) else {
        return;
    };
    if server.input_owner.contains_key(&path) || server.input_ownerless.contains(&path) {
        return;
    }
    match probe_owner(server, &path) {
        Some((owner, analysis)) => install_root(None, server, &owner, "", analysis),
        None => {
            server.input_ownerless.insert(path);
        }
    }
}

/// Discover and wire `input_uri`'s owner, publishing diagnostics. A miss is
/// cached as ownerless and published as one warning that names the search.
fn discover_input_owner(connection: &Connection, server: &mut Server, input_uri: &Url) {
    let Some(path) = uri_path(input_uri) else {
        return;
    };
    if server.input_owner.contains_key(&path) {
        return;
    }
    if !server.input_ownerless.contains(&path) {
        if let Some((owner, analysis)) = probe_owner(server, &path) {
            let text = doc_text(server, &owner).unwrap_or_default();
            install_root(Some(connection), server, &owner, &text, analysis);
            return;
        }
        server.input_ownerless.insert(path.clone());
    }
    let file = std::path::Path::new(&path);
    let root = vyrn_frontend::manifest::app_root(file.parent().unwrap_or(file));
    let msg = format!(
        "no `.vyrn` file whose generator import names this file maps generated code \
         to it, so it has no types, hovers or hints; searched the \
         {MAX_OWNER_CANDIDATES} `.vyrn` files nearest it under `{}`",
        root.display()
    );
    let text = doc_text(server, input_uri).unwrap_or_default();
    let warning = vyrn_frontend::diagnostics::Diagnostic::warning(1, 0, "lsp", msg);
    let version = server.versions.get(input_uri).copied();
    publish(connection, input_uri, version, &text, &[warning]);
}

/// The first candidate root whose origins claim `input_path`, with its analysis.
/// Mutates nothing; the caller wires the winner.
fn probe_owner(server: &Server, input_path: &str) -> Option<(Url, Analysis)> {
    let want = vyrn_frontend::origin::OriginMaps::norm_path_key(input_path);
    probe_roots(server, input_path, |a| {
        a.origins
            .input_files()
            .iter()
            .any(|f| vyrn_frontend::origin::OriginMaps::norm_path_key(f) == want)
    })
}

/// Analyze the [`claimants`] of `path` until one `claims` it.
fn probe_roots(
    server: &Server,
    path: &str,
    claims: impl Fn(&Analysis) -> bool,
) -> Option<(Url, Analysis)> {
    let overlays = overlays_of(server);
    for (cand, _) in claimants(server, path) {
        let text = match doc_text(server, &cand) {
            Some(t) => t,
            None => continue,
        };
        let analysis = analyze_doc(&server.session, &cand, &text, &overlays);
        if claims(&analysis) {
            return Some((cand, analysis));
        }
    }
    None
}

// A declaration's derived wire facts. An api module reaches no generator, so
// only a root that mounts it knows its route. Analyzed roots are asked first;
// a ranked probe of mounting roots is the fallback.

/// Every mapped symbol whose origin is `path`, from a root that generates over
/// it. Cached per file, the empty answer too.
fn route_facts_for_file(server: &Server, path: &str) -> Rc<Vec<MappedSymbol>> {
    if let Some(hit) = server.route_facts.borrow().get(path) {
        return hit.clone();
    }
    let claims = |a: &Analysis| {
        a.symbol_maps
            .iter()
            .any(|m| vyrn_frontend::symbolmap::same_file(&m.file, path))
    };
    let probed = if server.analyses.values().any(|a| claims(a)) {
        None
    } else {
        // Only roots that call a map-baking generator, so a hover in a module
        // nothing mounts analyzes nothing.
        mounting_roots(server, path).into_iter().find_map(|cand| {
            let text = doc_text(server, &cand)?;
            let a = analyze_doc(&server.session, &cand, &text, &overlays_of(server));
            claims(&a).then_some(a)
        })
    };
    // Cache every file these analyses map, and the requested path either way,
    // so an unmounted module is probed once.
    let mut grouped: HashMap<String, Vec<MappedSymbol>> = HashMap::new();
    grouped.insert(path.to_string(), Vec::new());
    for a in probed
        .iter()
        .chain(server.analyses.values().map(Rc::as_ref))
    {
        for m in &a.symbol_maps {
            grouped
                .entry(vyrn_frontend::origin::OriginMaps::norm_path_key(&m.file))
                .or_default()
                .push(m.clone());
        }
    }
    let mut cache = server.route_facts.borrow_mut();
    for (k, v) in grouped {
        cache.insert(k, Rc::new(v));
    }
    cache
        .get(path)
        .cloned()
        .unwrap_or_else(|| Rc::new(Vec::new()))
}

/// The `.vyrn` roots near `path` with a generator import whose generator bakes
/// a symbol map (`vyrnSymbolMaps*` lists it), nearest first. A map may name a file no claim covers (a shared
/// wire type), so the roots are ranked by distance, not by claim.
///
/// Only the imports are parsed, so as few roots as possible are analyzed.
fn mounting_roots(server: &Server, path: &str) -> Vec<Url> {
    let file = std::path::Path::new(path);
    let (Some(dir), Some(opts)) = (file.parent(), input_load_options(server, path)) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    collect_vyrn(dir, &mut files);
    let mut scored: Vec<(usize, Url)> = (files.into_iter())
        .filter_map(|p| Some((path_distance(&p, dir), Url::from_file_path(p).ok()?)))
        .filter(|(_, root)| companion_lists(server, &opts, root, "vyrnSymbolMaps"))
        .collect();
    scored.sort_by_key(|(d, _)| *d);
    scored.into_iter().map(|(_, root)| root).collect()
}

/// Whether a generator import of `root` calls a generator whose module's editor
/// companion lists it, one per line, in the export named `prefix` plus a slug.
/// Only the imports are parsed.
fn companion_lists(
    server: &Server,
    opts: &vyrn_frontend::loader::LoadOptions,
    root: &Url,
    prefix: &str,
) -> bool {
    let (Some(importer), Some(text)) = (uri_path(root), doc_text(server, root)) else {
        return false;
    };
    let Ok(tokens) = vyrn_frontend::lexer::lex(&text) else {
        return false;
    };
    let program = vyrn_frontend::parser::parse_accum(tokens).0;
    let overlays = overlays_of(server);
    let Some((_, resolver, _, _)) = load_context(&server.session, root, &overlays) else {
        return false;
    };
    let answers = vyrn_frontend::audience::companion_answers(
        &importer,
        &program,
        prefix,
        opts,
        &resolver,
        Some(&*engine()),
    );
    (answers.iter()).any(|(c, names)| match &c.kind {
        ClaimKind::Generator { generator, .. } => names.lines().any(|n| n == generator),
        ClaimKind::Language { .. } => false,
    })
}

/// Every generated symbol standing for a declaration in `path`, from every root
/// that maps the file. [`route_facts_for_file`] stops at the first root; a
/// rename cannot, because `client`, `rpc` and `http` may live in three roots.
fn all_mapped_symbols(server: &Server, path: &str) -> Vec<MappedSymbol> {
    let mut out: Vec<MappedSymbol> = route_facts_for_file(server, path).as_ref().clone();
    let overlays = overlays_of(server);
    for cand in mounting_roots(server, path) {
        let Some(text) = doc_text(server, &cand) else {
            continue;
        };
        let a = analyze_doc(&server.session, &cand, &text, &overlays);
        for m in &a.symbol_maps {
            if vyrn_frontend::symbolmap::same_file(&m.file, path)
                && !out.iter().any(|o| o.name == m.name && o.line == m.line)
            {
                out.push(m.clone());
            }
        }
    }
    out
}

/// The mapped symbols for the document `uri`, for route lenses and hovers.
fn route_facts(server: &Server, uri: &Url) -> Rc<Vec<MappedSymbol>> {
    if !is_vyrn_uri(uri) {
        return Rc::new(Vec::new());
    }
    match uri_path(uri) {
        Some(p) => route_facts_for_file(server, &p),
        None => Rc::new(Vec::new()),
    }
}

/// The derived wire facts (`POST /_/pastes/create`) appended to a hover on a
/// procedure declaration's own name; a use of the name gets none.
/// The members a protocol's derivation wrote for the memberless impl on
/// `line`, fenced as Vyrn source: the source shows only `impl Eq for P {}`.
fn derived_members_note(server: &Server, uri: &Url, line: usize) -> Option<String> {
    if !is_vyrn_uri(uri) {
        return None;
    }
    let (analysis, _) = lookup(server, uri)?;
    let (_, members) = analysis.derived.iter().find(|(l, _)| *l == line)?;
    Some(format!("Derived members:\n\n```vyrn\n{members}\n```"))
}

fn derived_hover_note(server: &Server, uri: &Url, line: usize, col: usize) -> Option<String> {
    if !is_vyrn_uri(uri) {
        return None;
    }
    let (analysis, _) = lookup(server, uri)?;
    let decl = analysis.symbols.iter().find(|s| {
        s.file.is_none() && s.line == line && s.col > 0 && col >= s.col && col <= s.end_col
    })?;
    let name = decl.name.clone();
    let facts = route_facts(server, uri);
    let m = facts
        .iter()
        .find(|m| m.decl == name && m.line == line && m.route_line().is_some())?;
    m.route_line()
}

// Rename: the target is resolved here, from the server's caches; `rename.rs`
// does the rest, pure over what it is handed.

/// The rename target at a position, or the reason there is none. An input is
/// refused: the file to edit would be a generated module.
fn rename_target(
    server: &Server,
    pos: &TextDocumentPositionParams,
) -> Result<(vyrn_frontend::rename::Target, Url), String> {
    let uri = &pos.text_document.uri;
    if !is_vyrn_uri(uri) {
        return Err("rename works on a `.vyrn` declaration; this file is a generator input".into());
    }
    let text = doc_text(server, uri).ok_or_else(|| "this document is not open".to_string())?;
    let (line, col) = to_frontend(&text, &pos.position);
    let path = uri_path(uri).ok_or_else(|| "this document has no file path".to_string())?;
    let (analysis, _) = lookup(server, uri).ok_or_else(|| {
        "this document has not been analyzed yet \u{2014} save it once and try again".to_string()
    })?;
    let target = vyrn_frontend::rename::target_at(&analysis, &path, line, col)?;
    Ok((target, uri.clone()))
}

/// The prepare-rename range and placeholder, or the refusal.
fn handle_prepare_rename(
    server: &Server,
    params: serde_json::Value,
) -> Result<PrepareRenameResponse, String> {
    let p: TextDocumentPositionParams =
        serde_json::from_value(params).map_err(|e| e.to_string())?;
    let (target, _) = rename_target(server, &p)?;
    let text = doc_text(server, &p.text_document.uri).unwrap_or_default();
    Ok(rename::prepare(&target, &text))
}

/// The rename edit, over source files only.
fn handle_rename(server: &mut Server, params: serde_json::Value) -> Result<WorkspaceEdit, String> {
    let p: RenameParams = serde_json::from_value(params).map_err(|e| e.to_string())?;
    let (target, uri) = rename_target(server, &p.text_document_position)?;
    let path = uri_path(&uri).ok_or_else(|| "this document has no file path".to_string())?;
    let maps = all_mapped_symbols(server, &path);
    let (analysis, _) = lookup(server, &uri).ok_or_else(|| "no analysis".to_string())?;
    let named = (vyrn_frontend::target_at(&analysis, target.line, target.col))
        .ok_or("this name declares nothing")?
        .from(&path);
    let names = vyrn_frontend::rename::spellings(&target, &maps);
    let (found, unread) = references::in_project(server, &path, &uri, &named, &names)?;
    // A rename that leaves a file out would break the build.
    if let Some(unread) = unread {
        return Err(unread);
    }
    rename::workspace_edit(&target, &p.new_name, &maps, &found, |u| doc_text(server, u))
}

/// The `.vyrn` files among the [`MAX_OWNER_CANDIDATES`] nearest `path` whose
/// generator imports claim it, each with its first claim on `path`, in path
/// order. Only the imports are parsed, so a file nothing claims costs no
/// analysis.
fn claimants(server: &Server, path: &str) -> Vec<(Url, vyrn_frontend::audience::Claim)> {
    let file = std::path::Path::new(path);
    let (Some(dir), Some(opts)) = (file.parent(), input_load_options(server, path)) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    collect_vyrn(dir, &mut files);
    files.sort();
    files
        .into_iter()
        .filter_map(|p| Url::from_file_path(p).ok())
        .filter_map(|cand| Some((cand.clone(), claim_on(server, &opts, &cand, path)?)))
        .collect()
}

/// The load options a generator input at `path` is read under: its project's.
fn input_load_options(server: &Server, path: &str) -> Option<vyrn_frontend::loader::LoadOptions> {
    let uri = Url::from_file_path(path).ok()?;
    load_context(&server.session, &uri, &HashMap::new()).map(|(opts, ..)| opts)
}

/// The first claim the generator imports of `cand` make on `path`.
fn claim_on(
    server: &Server,
    opts: &vyrn_frontend::loader::LoadOptions,
    cand: &Url,
    path: &str,
) -> Option<vyrn_frontend::audience::Claim> {
    let importer = uri_path(cand)?;
    let tokens = vyrn_frontend::lexer::lex(&doc_text(server, cand)?).ok()?;
    let program = vyrn_frontend::parser::parse_accum(tokens).0;
    (vyrn_frontend::audience::claims(&importer, &program, opts).into_iter())
        .find(|c| c.covers(path))
}

/// The claim a generator input `uri` is read through, with the module that
/// wrote it and the input's path as the disk spells it: the owner's claim when
/// discovery found one, else the claimant the walk last found, else the first
/// claimant's. The first two read one file.
fn input_claim(
    server: &Server,
    uri: &Url,
) -> Option<(Url, vyrn_frontend::audience::Claim, String)> {
    let path = uri_path(uri)?;
    let file = (file_path(uri)?.to_string_lossy()).replace('\\', "/");
    if let Ok(Some(claim)) = language_claim(uri) {
        let root = Url::from_file_path(claim.importer.replace('/', std::path::MAIN_SEPARATOR_STR));
        return Some((root.ok()?, claim, file));
    }
    let owner = server.input_owner.get(&path);
    let kept = server.input_claimant.borrow().get(&path).cloned();
    let stands = |(root, _, text): &(Url, _, String)| {
        owner.is_none_or(|o| o == root) && doc_text(server, root).as_ref() == Some(text)
    };
    if let Some((root, claim, _)) = kept.filter(stands) {
        return Some((root, claim, file));
    }
    let owned = owner.and_then(|root| {
        let opts = input_load_options(server, &path)?;
        Some((root.clone(), claim_on(server, &opts, root, &path)?))
    });
    let (root, claim) = owned.or_else(|| claimants(server, &path).into_iter().next())?;
    if let Some(text) = doc_text(server, &root) {
        let kept = (root.clone(), claim.clone(), text);
        server.input_claimant.borrow_mut().insert(path, kept);
    }
    Some((root, claim, file))
}

/// The claim the language module of the document `uri` makes on it, under its
/// manifest ([`vyrn_frontend::audience::language_claim`]); `Ok(None)` for a
/// document no language reads.
fn language_claim(uri: &Url) -> Result<Option<vyrn_frontend::audience::Claim>, String> {
    let Some(file) = file_path(uri) else {
        return Ok(None);
    };
    let m = manifest_of(file.parent().unwrap_or(&file))?;
    let file = file.to_string_lossy().replace('\\', "/");
    Ok(vyrn_frontend::audience::language_claim(m.as_ref(), &file))
}

/// Whether the manifest's languages leave the document `uri` to no module
/// (`"module": null`): plain text, for which the server serves nothing.
fn left_plain(uri: &Url) -> bool {
    let Some(file) = file_path(uri) else {
        return false;
    };
    let Ok(m) = manifest_of(file.parent().unwrap_or(&file)) else {
        return false;
    };
    let file = file.to_string_lossy().replace('\\', "/");
    let named = vyrn_frontend::manifest::language_of(m.as_ref(), &file);
    matches!(named, Some((_, None)))
}

/// Publishes what a language document's companion refuses
/// ([`vyrn_frontend::audience::input_check`]), or why its manifest cannot be
/// read.
fn check_language(connection: &Connection, server: &Server, uri: &Url, claim: Result<(), String>) {
    let text = doc_text(server, uri).unwrap_or_default();
    let diags = match (claim, input_claim(server, uri)) {
        (Err(e), _) => vec![vyrn_frontend::diagnostics::Diagnostic::error(
            1, 0, "lsp", e,
        )],
        (Ok(()), Some((root, claim, file))) => {
            let overlays = overlays_of(server);
            let Some((opts, resolver, _, _)) = load_context(&server.session, &root, &overlays)
            else {
                return;
            };
            vyrn_frontend::audience::input_check(&claim, &file, &opts, &resolver, Some(&*engine()))
                .and_then(Result::ok)
                .unwrap_or_default()
        }
        (Ok(()), None) => Vec::new(),
    };
    publish(
        connection,
        uri,
        server.versions.get(uri).copied(),
        &text,
        &diags,
    );
}

/// The coloured runs of a language document: its text read by the grammar its
/// language module states ([`vyrn_frontend::loader::grammar_of`]), from the
/// grammar's start rule.
fn language_runs(server: &Server, uri: &Url) -> Option<Vec<vyrn_syntax::colour::Run>> {
    // A generator input, such as a `.vyx` file, is coloured through its owner.
    language_claim(uri).ok()??;
    let (root, claim, _) = input_claim(server, uri)?;
    let overlays = overlays_of(server);
    let (opts, resolver, _, _) = load_context(&server.session, &root, &overlays)?;
    let module = claim.module()?;
    let engine = engine();
    let grammar = vyrn_frontend::loader::grammar_of(
        &claim.importer,
        module,
        &opts,
        &resolver,
        Some(&*engine),
    )
    .ok()??;
    let g = vyrn_syntax::load(&resolver.read(&grammar).ok()?).ok()?;
    Some(vyrn_syntax::colour::runs(
        &g,
        g.start()?,
        &doc_text(server, uri)?,
    ))
}

/// The legend index and modifier bits of a grammar's scope.
fn scope_token(s: vyrn_syntax::Scope) -> (u32, u32) {
    use vyrn_syntax::Scope;
    let library = 1 << 2;
    let (of, mods) = match s {
        Scope::Doc | Scope::Comment => (SemanticTokenType::COMMENT, 0),
        Scope::String | Scope::Char => (SemanticTokenType::STRING, 0),
        Scope::Number => (SemanticTokenType::NUMBER, 0),
        Scope::Operator => (SemanticTokenType::OPERATOR, 0),
        Scope::CharClass => (SemanticTokenType::REGEXP, 0),
        Scope::Label => (SemanticTokenType::DECORATOR, 0),
        Scope::Keyword => (SemanticTokenType::KEYWORD, 0),
        Scope::Function => (SemanticTokenType::FUNCTION, 0),
        Scope::SupportFunction => (SemanticTokenType::FUNCTION, library),
        Scope::TypeName => (SemanticTokenType::TYPE, 0),
        Scope::SupportType => (SemanticTokenType::TYPE, library),
        Scope::Parameter => (SemanticTokenType::PARAMETER, 0),
        Scope::Variable => (SemanticTokenType::VARIABLE, 0),
        Scope::Escape
        | Scope::Group
        | Scope::Quantifier
        | Scope::Alternation
        | Scope::Lookaround
        | Scope::Anchor
        | Scope::Backref => {
            let custom = vyrn_syntax::CUSTOM_TOKENS.iter().position(|t| t.0 == s);
            let at = custom.expect("CUSTOM_TOKENS lists the scope");
            return ((STANDARD_TOKENS.len() + at) as u32, 0);
        }
    };
    (token_index(of), mods)
}

/// The `.vyrn` files nearest `dir`, at most [`MAX_OWNER_CANDIDATES`]: `dir`'s
/// subtree, then each ancestor's up to the app root. A manifest far above the
/// generating root must not spend the cap on unrelated trees.
fn collect_vyrn(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let root = vyrn_frontend::manifest::app_root(dir);
    let mut walked: Option<&std::path::Path> = None;
    for anc in dir.ancestors() {
        collect_sources(anc, walked, 0, MAX_OWNER_CANDIDATES, &["vyrn"], out);
        if anc == root || out.len() >= MAX_OWNER_CANDIDATES {
            return;
        }
        walked = Some(anc);
    }
}

/// Collect files with one of `exts`, or any file when `exts` is empty, under
/// `dir`, at most `cap`, skipping hidden, vendored, build and `public/`
/// directories and the subtree `except`.
/// Subdirectories are visited in name order, so a capped walk is deterministic.
fn collect_sources(
    dir: &std::path::Path,
    except: Option<&std::path::Path>,
    depth: usize,
    cap: usize,
    exts: &[&str],
    out: &mut Vec<std::path::PathBuf>,
) {
    if out.len() >= cap || depth > MAX_COLLECT_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if vyrn_frontend::manifest::holds_no_source(&name) || Some(p.as_path()) == except {
                continue;
            }
            subdirs.push(p);
        } else if exts.is_empty()
            || p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| exts.contains(&x))
        {
            out.push(p);
        }
    }
    subdirs.sort();
    for sub in subdirs {
        collect_sources(&sub, except, depth + 1, cap, exts, out);
        if out.len() >= cap {
            return;
        }
    }
}

/// The number of path components outside the common prefix of `cand`'s
/// directory and `dir`.
fn path_distance(cand: &std::path::Path, dir: &std::path::Path) -> usize {
    let a: Vec<_> = cand.parent().unwrap_or(cand).components().collect();
    let b: Vec<_> = dir.components().collect();
    let common = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    (a.len() - common) + (b.len() - common)
}

/// Publish remapped diagnostics per generator input, so a template error shows
/// in its input file. Every input is republished, empty when clean, so a fix clears.
fn publish_remapped(connection: &Connection, server: &Server, analysis: &Analysis) {
    let mut by_file: HashMap<String, Vec<vyrn_frontend::diagnostics::Diagnostic>> = HashMap::new();
    for f in analysis.origins.input_files() {
        by_file.entry(f).or_default();
    }
    for d in &analysis.remapped {
        if let Some(f) = &d.file {
            by_file.entry(f.clone()).or_default().push(d.clone());
        }
    }
    for (file, diags) in by_file {
        if let Ok(uri) = Url::from_file_path(file.replace('/', std::path::MAIN_SEPARATOR_STR)) {
            // The open buffer: the ranges index the text the user sees.
            let src = server
                .docs
                .get(&uri)
                .cloned()
                .unwrap_or_else(|| std::fs::read_to_string(&file).unwrap_or_default());
            publish(
                connection,
                &uri,
                server.versions.get(&uri).copied(),
                &src,
                &diags,
            );
        }
    }
}

/// Analyze after an open or change: a Vyrn document itself, a generator input
/// its owner, and an input without a known owner through discovery.
fn refresh_document(connection: &Connection, server: &mut Server, uri: &Url) {
    if is_vyrn_uri(uri) {
        // A `.vyrn` change may have made an owner or a nearer claimant.
        server.input_ownerless.clear();
        server.input_claimant.get_mut().clear();
        reanalyze_root(connection, server, uri);
    } else if let Some(claim) = language_claim(uri).map(|c| c.map(|_| ())).transpose() {
        check_language(connection, server, uri, claim);
    } else if left_plain(uri) {
        // Plain text: nothing is served.
    } else if let Some(owner) = uri_path(uri)
        .and_then(|p| server.input_owner.get(&p))
        .cloned()
    {
        reanalyze_root(connection, server, &owner);
    } else {
        discover_input_owner(connection, server, uri);
    }
    // The change may be to a grammar, or to a module that states one: every
    // other open language document is read again, in path order.
    let mut others: Vec<Url> = (server.docs.keys())
        .filter(|d| *d != uri && !is_vyrn_uri(d))
        .cloned()
        .collect();
    others.sort();
    for d in others {
        if let Ok(Some(_)) = language_claim(&d) {
            check_language(connection, server, &d, Ok(()));
        }
    }
}

/// Apply a notification to the server state and return the analysis it owes.
/// `main_loop` defers that until the queue drains, so a burst of keystrokes
/// costs one analysis; an input's edit re-runs generators for seconds.
fn handle_notification(connection: &Connection, server: &mut Server, notif: Notification) -> Owed {
    if DidOpenTextDocument::METHOD == notif.method {
        if let Ok(params) = serde_json::from_value::<DidOpenTextDocumentParams>(notif.params) {
            let uri = params.text_document.uri.clone();
            let text = params.text_document.text;
            server.docs.insert(uri.clone(), text.clone());
            server
                .versions
                .insert(uri.clone(), params.text_document.version);
            // Opening a generator input retries owner discovery, and checks and
            // compiles its claimant's editor companion, which the first
            // completion would otherwise wait for.
            if let Some(p) = uri_path(&uri) {
                server.input_ownerless.remove(&p);
            }
            if !is_vyrn_uri(&uri) {
                generator_completion(server, &uri, &text, 1, 1);
            }
            if let Some(dir) = file_path(&uri).and_then(|p| p.parent().map(|d| d.to_path_buf())) {
                register_inputs(connection, server, &dir);
            }
            // A generated module's document is analyzed through its owner.
            if generated_key(&uri).is_some() {
                return Owed::Nothing;
            }
            ask_proofs(server, &uri);
            return Owed::Analyze(uri);
        }
    } else if DidSaveTextDocument::METHOD == notif.method {
        if let Ok(params) = serde_json::from_value::<DidSaveTextDocumentParams>(notif.params) {
            ask_proofs(server, &params.text_document.uri);
        }
    } else if DidChangeTextDocument::METHOD == notif.method {
        if let Ok(params) = serde_json::from_value::<DidChangeTextDocumentParams>(notif.params) {
            let uri = params.text_document.uri.clone();
            // Full sync: the last change is the whole text.
            if let Some(change) = params.content_changes.into_iter().last() {
                server.docs.insert(uri.clone(), change.text.clone());
                server
                    .versions
                    .insert(uri.clone(), params.text_document.version);
                return Owed::Analyze(uri);
            }
        }
    } else if DidChangeWatchedFiles::METHOD == notif.method {
        if let Ok(params) = serde_json::from_value::<DidChangeWatchedFilesParams>(notif.params) {
            for change in params.changes {
                if let Some(p) = file_path(&change.uri) {
                    server.session.changed(&p.to_string_lossy());
                    if p.file_name() == Some("vyrn.json".as_ref()) {
                        if let Some(dir) = p.parent() {
                            reregister_inputs(connection, server, dir);
                        }
                    }
                }
            }
        }
    } else if DidCloseTextDocument::METHOD == notif.method {
        if let Ok(params) = serde_json::from_value::<DidCloseTextDocumentParams>(notif.params) {
            server.docs.remove(&params.text_document.uri);
            server.versions.remove(&params.text_document.uri);
            server.analyses.remove(&params.text_document.uri);
            server.proofs.forget(&params.text_document.uri);
            let closed = params.text_document.uri.clone();
            let _ = connection
                .sender
                .send(Message::Notification(Notification::new(
                    PublishDiagnostics::METHOD.to_string(),
                    PublishDiagnosticsParams {
                        uri: params.text_document.uri,
                        diagnostics: vec![],
                        version: None,
                    },
                )));
            return Owed::Forget(closed);
        }
    }
    Owed::Nothing
}

/// What a notification leaves outstanding. A close cancels a pending analysis,
/// which would read the file from disk and re-publish the cleared diagnostics.
enum Owed {
    Analyze(Url),
    Forget(Url),
    Nothing,
}

/// `d`, of the text `source`, as the client shows it. A diagnostic with
/// `col == 0` knows only its line and squiggles the whole line; a zero-length
/// range would mark just the first token.
fn lsp_diagnostic(source: &str, d: &vyrn_frontend::diagnostics::Diagnostic) -> LspDiagnostic {
    let line = d.line.saturating_sub(1) as u32;
    // `end_col == 0` is a point.
    let line_text = line_of_text(source, line as usize);
    let (start_char, end_char) = if d.col == 0 {
        (0, line_utf16_len(source, d.line.saturating_sub(1)))
    } else {
        let s = char_col_to_utf16(line_text, d.col.saturating_sub(1));
        let e = if d.end_col == 0 {
            s
        } else {
            char_col_to_utf16(line_text, d.end_col.saturating_sub(1))
        };
        (s, e)
    };
    LspDiagnostic {
        range: Range {
            start: Position {
                line,
                character: start_char,
            },
            end: Position {
                line,
                character: end_char,
            },
        },
        severity: Some(match d.severity {
            vyrn_frontend::diagnostics::Severity::Error => DiagnosticSeverity::ERROR,
            vyrn_frontend::diagnostics::Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        // The rule's name, which `docs/refusals.md` lists.
        code: (d.rule.as_ref()).map(|r| lsp_types::NumberOrString::String(r.name().into())),
        code_description: None,
        source: Some("vyrn".into()),
        // The note (a remapped diagnostic's generated location) has no
        // other place in the client, so it joins the message.
        message: match &d.note {
            Some(n) => format!("{}\n{n}", d.message),
            None => d.message.clone(),
        },
        related_information: None,
        tags: None,
        data: None,
    }
}

/// Push the frontend's diagnostics for `uri` to the client.
///
/// `source` is the text the diagnostics were computed from, and `version` the
/// client's version of it, `None` for a file read from disk.
fn publish(
    connection: &Connection,
    uri: &Url,
    version: Option<i32>,
    source: &str,
    diags: &[vyrn_frontend::diagnostics::Diagnostic],
) {
    let _ = connection
        .sender
        .send(Message::Notification(Notification::new(
            PublishDiagnostics::METHOD.to_string(),
            PublishDiagnosticsParams {
                uri: uri.clone(),
                diagnostics: diags.iter().map(|d| lsp_diagnostic(source, d)).collect(),
                version,
            },
        )));
}

/// The UTF-16 length of 0-based line `line_idx` in `source` without its line
/// ending, or 0 if out of range.
fn line_utf16_len(source: &str, line_idx: usize) -> u32 {
    source
        .lines()
        .nth(line_idx)
        .map(|l| l.chars().map(char::len_utf16).sum::<usize>() as u32)
        .unwrap_or(0)
}
// A class token's hover, completion and definition read the rules of
// `vyrn_frontend::classes`: the component's own block, then the app's sheets.

/// The most matched rules per hover.
const MAX_CSS_RULES: usize = 3;
/// Stop appending rules once the shown CSS reaches this many lines.
const MAX_CSS_LINES: usize = 40;

/// Every rule the document `uri` can name a class of: its own style block when
/// it is a `.vyx`, then its app's stylesheets.
fn class_rules(server: &Server, uri: &Url) -> Vec<vyrn_frontend::classes::Rule> {
    let Some(path) = uri_path(uri) else {
        return Vec::new();
    };
    // The real spelling, because the key folds case.
    let spelled = vyrn_frontend::manifest::real_path(&path).unwrap_or(path);
    let file = std::path::PathBuf::from(spelled.replace('/', std::path::MAIN_SEPARATOR_STR));
    let Some(dir) = file.parent() else {
        return Vec::new();
    };
    let mut sheets: Vec<vyrn_frontend::classes::Sheet> = (doc_text(server, uri).as_deref())
        .and_then(|text| vyrn_frontend::classes::local_sheet(&file, text))
        .into_iter()
        .collect();
    let root = vyrn_frontend::manifest::app_root(dir);
    sheets.extend(stylesheets_in(&mut server.css_cache.borrow_mut(), &root));
    vyrn_frontend::classes::rules(&sheets)
}

/// The hover of the class token at `line`, `col` of `src`, the text `analysis`
/// read for the document `uri`: the theme's answer for it, then each rule that
/// defines it. `None` off a class site, or for a class nothing answers.
fn class_hover(
    server: &Server,
    uri: &Url,
    analysis: &vyrn_frontend::Analysis,
    src: &str,
    line: usize,
    col: usize,
) -> Option<String> {
    let token = class_site(analysis, src, line, col).filter(|t| !t.is_empty())?;
    let theme = class_token_hover(analysis, src, line, col);
    let rules = class_rule_blocks(server, uri, &token);
    if theme.is_none() && rules.is_empty() {
        return None;
    }
    Some(theme.unwrap_or_else(|| format!("**`{token}`**")) + &rules)
}

/// The classes a class site at `line`, `col` of `src` offers: each class of
/// [`class_rules`], once, labelled with its source and file, then the theme's
/// alphabet. `None` off a class site.
fn class_items(
    server: &Server,
    uri: &Url,
    analysis: &vyrn_frontend::Analysis,
    src: &str,
    line: usize,
    col: usize,
) -> Option<Vec<vyrn_frontend::Completion>> {
    class_site(analysis, src, line, col)?;
    let mut out: Vec<vyrn_frontend::Completion> = Vec::new();
    for r in class_rules(server, uri) {
        if out.iter().any(|c| c.label == r.class) {
            continue;
        }
        let file = r.file.file_name().unwrap_or_default().to_string_lossy();
        out.push(vyrn_frontend::Completion {
            detail: format!("{} \u{2014} {file}:{}", r.source.label(), r.line),
            doc: Some(format!("```css\n{}\n```", r.text.trim())),
            label: r.class,
            kind: vyrn_frontend::SymbolKind::Key,
        });
    }
    let theme: Vec<vyrn_frontend::Completion> = (class_completions(analysis, src, line, col)
        .unwrap_or_default()
        .into_iter())
    .filter(|t| !out.iter().any(|c| c.label == t.label))
    .collect();
    out.extend(theme);
    Some(out)
}

/// The first rule, local first, that defines the class token at `line`, `col`
/// of `src`, as a location.
fn class_definition(
    server: &Server,
    uri: &Url,
    analysis: &vyrn_frontend::Analysis,
    src: &str,
    line: usize,
    col: usize,
) -> Option<GotoDefinitionResponse> {
    let token = class_site(analysis, src, line, col)?;
    let rule = class_rules(server, uri)
        .into_iter()
        .find(|r| r.class == token)?;
    let target = Url::from_file_path(&rule.file).ok()?;
    let text = doc_text(server, &target).unwrap_or_default();
    Some(GotoDefinitionResponse::Scalar(Location {
        range: lsp_range(
            &text,
            rule.line,
            rule.col,
            rule.col + 1 + token.chars().count(),
        ),
        uri: target,
    }))
}

/// `file` spelled from `root` with forward slashes, or whole when it lies
/// outside it. Both sides are compared as the filesystem resolves them: a temp
/// directory behind a symlink (macOS `/var`) or an 8.3 name (Windows) spells
/// one directory two ways.
fn relative_to(file: &std::path::Path, root: &std::path::Path) -> String {
    let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (file_real, root_real) = (real(file), real(root));
    let rel = (file.strip_prefix(root).ok())
        .or_else(|| file_real.strip_prefix(&root_real).ok())
        .unwrap_or(file);
    rel.to_string_lossy().replace('\\', "/")
}

/// The rules that define `class`, local first, as hover blocks with the source,
/// the file relative to the app root and the line; capped.
fn class_rule_blocks(server: &Server, uri: &Url, class: &str) -> String {
    let root = (uri_path(uri).map(std::path::PathBuf::from))
        .and_then(|f| f.parent().map(vyrn_frontend::manifest::app_root))
        .unwrap_or_default();
    let mut out = String::new();
    let (mut shown, mut lines) = (0usize, 0usize);
    for r in class_rules(server, uri).iter().filter(|r| r.class == class) {
        if shown >= MAX_CSS_RULES || lines >= MAX_CSS_LINES {
            break;
        }
        let rel = relative_to(&r.file, &root);
        let text = r.text.trim();
        out.push_str(&format!(
            "\n\n```css\n{text}\n```\n\u{2014} {} {rel}:{}",
            r.source.label(),
            r.line
        ));
        shown += 1;
        lines += text.lines().count();
    }
    out
}

/// The global stylesheets of the app at `root` ([`vyrn_frontend::classes::app_sheet_paths`]),
/// from `cache` while [`css_sig`] holds and every mtime lies
/// [`vyrn_frontend::manifest::MTIME_SLACK`] before the last read: a write inside
/// that window can keep its length and show the mtime the read saw.
fn stylesheets_in(
    cache: &mut HashMap<std::path::PathBuf, CssIndex>,
    root: &std::path::Path,
) -> Vec<vyrn_frontend::classes::Sheet> {
    let read_at = std::time::SystemTime::now();
    let paths = vyrn_frontend::classes::app_sheet_paths(root);
    let (sig, newest) = css_sig(paths.iter().map(|(p, _)| p.as_path()));
    let settled = |idx: &&CssIndex| {
        idx.sig == sig && newest + vyrn_frontend::manifest::MTIME_SLACK < idx.read_at
    };
    if let Some(idx) = cache.get(root).filter(settled) {
        return idx.sheets.clone();
    }
    let sheets = vyrn_frontend::classes::read_sheets(paths);
    let index = CssIndex {
        sig,
        read_at,
        sheets: sheets.clone(),
    };
    cache.insert(root.to_path_buf(), index);
    sheets
}

/// A change signature for a set of stylesheets from `stat` alone: each file's
/// path, length and mtime. Also returns the newest mtime.
fn css_sig<'a>(files: impl Iterator<Item = &'a std::path::Path>) -> (u64, std::time::SystemTime) {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut newest = std::time::UNIX_EPOCH;
    for f in files {
        f.to_string_lossy().hash(&mut h);
        if let Ok(m) = std::fs::metadata(f) {
            m.len().hash(&mut h);
            if let Ok(t) = m.modified() {
                newest = newest.max(t);
                if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                    d.as_nanos().hash(&mut h);
                }
            }
        }
    }
    (h.finish(), newest)
}

#[cfg(test)]
mod tests {

    /// A same-length write inside one mtime tick of the read keeps the length and
    /// the mtime the read saw; the slack window reads the file again.
    #[test]
    fn a_stylesheet_rewritten_within_the_mtime_slack_is_read_again() {
        let root = std::env::temp_dir().join(format!("vyrn-lsp-css-{}", std::process::id()));
        std::fs::create_dir_all(root.join("public")).unwrap();
        std::fs::write(
            root.join("vyrn.json"),
            r#"{"stylesheets": ["public/*.css"]}"#,
        )
        .unwrap();
        let css = root.join("public/app.css");
        std::fs::write(&css, ".a { color: red }").unwrap();
        let mtime = std::fs::metadata(&css).unwrap().modified().unwrap();
        let mut cache = HashMap::new();
        assert_eq!(
            stylesheets_in(&mut cache, &root)[0].text,
            ".a { color: red }"
        );
        std::fs::write(&css, ".a { color: tan }").unwrap();
        let file = std::fs::File::options().write(true).open(&css).unwrap();
        file.set_modified(mtime).unwrap();
        drop(file);
        assert_eq!(
            stylesheets_in(&mut cache, &root)[0].text,
            ".a { color: tan }"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    use super::*;
    use vyrn_frontend::ast::Type;
    use vyrn_frontend::LocalKind;

    /// The annotation is the parser's, not the line's: a binding the AST
    /// marks annotated earns no hint, whatever its line spells.
    #[test]
    fn an_annotated_binding_earns_no_hint() {
        let b = vyrn_frontend::LocalBinding {
            name: "n".to_string(),
            kind: LocalKind::Let { mutable: false },
            ty: Some(Type::Int),
            annotated: true,
            line: 1,
            col: 5,
            end_col: 6,
            fn_line: 1,
        };
        assert_eq!(
            vyrn_frontend::type_hint_label(&b, &Default::default(), "let n = pick()", 6),
            None
        );
    }

    /// The emoji is 1 char and 2 UTF-16 units, so every column past it differs
    /// by one.
    const EMOJI_LINE: &str = "show(\"\u{1f389} done\", here)";

    #[test]
    fn utf16_and_char_columns_round_trip_through_an_astral_char() {
        // The emoji sits at char 6, units 6..8.
        for (char_col, units) in [(0usize, 0u32), (5, 5), (6, 6), (7, 8), (15, 16), (20, 21)] {
            assert_eq!(char_col_to_utf16(EMOJI_LINE, char_col), units);
            assert_eq!(utf16_to_char_col(EMOJI_LINE, units), char_col);
        }
        // A unit INSIDE the surrogate pair lands on the next char boundary.
        assert_eq!(utf16_to_char_col(EMOJI_LINE, 7), 7);
        // Past the line end clamps to the line length.
        assert_eq!(
            utf16_to_char_col(EMOJI_LINE, 999),
            EMOJI_LINE.chars().count()
        );
    }

    #[test]
    fn an_inbound_utf16_position_lands_on_the_right_char() {
        // The client sends UTF-16 offset 16 for `here`'s `h`: char col 15,
        // which the frontend reads as 1-based col 16.
        let pos = Position {
            line: 0,
            character: 16,
        };
        assert_eq!(to_frontend(EMOJI_LINE, &pos), (1, 16));
    }

    #[test]
    fn an_outbound_range_leaves_in_utf16_units() {
        // The string literal spans chars 9..11, units 9..12.
        let text = "let s = \"\u{1f389}\"";
        let r = lsp_range(text, 1, 10, 12);
        assert_eq!(r.start.character, 9);
        assert_eq!(r.end.character, 12, "the emoji counts as two units");
    }

    #[test]
    fn whole_document_range_ends_at_the_utf16_end_of_the_last_line() {
        let text = "let a = 1\nshow(\"\u{1f389}\")";
        let r = whole_document_range(text);
        assert_eq!(r.end.line, 1);
        // The last line is 9 chars, 10 UTF-16 units.
        assert_eq!(r.end.character, 10);
    }

    #[test]
    fn semantic_token_lengths_are_utf16_units() {
        // One token of 4 chars, 5 units.
        let text = "let s = \"\u{1f389}x\"";
        let toks = vec![vyrn_frontend::SemToken {
            line: 1,
            col: 9,
            len: 4,
            kind: SemKind::Variable,
            mods: SemMods::default(),
        }];
        let encoded = delta_encode(placed_tokens(toks, text).into_iter());
        assert_eq!(encoded.data.len(), 1);
        assert_eq!(encoded.data[0].delta_start, 8);
        assert_eq!(encoded.data[0].length, 5);
    }
}
