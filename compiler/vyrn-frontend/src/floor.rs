//! The floor: what an artifact's target can reach.
//!
//! An artifact is an entry point and a target ([`crate::artifacts`]), and a
//! target is a capability set, a fact about where the code runs: no
//! `vyrn.json` edit gives a browser page a filesystem. That separates the
//! floor from the audience fence, which is a declared boundary.
//!
//! ```text
//! requirement(closure(entry)) is a subset of capabilities(target)
//! ```
//!
//! The scan here finds every carrier and writes every refusal, quoting the
//! carrier and its line. The effect judgment decides a call: it
//! can clear a carrier no instance reaches, never add one, because the direct
//! backend emits an `extern` import only for a call it reaches. The one
//! carrier no effect holds is the `logging { sink: file(..) }` declaration,
//! which [`carried`] decides alone.
//!
//! The vocabulary is the lattice's rows read through [`Capability::of`].
//! Reaches every target has (stdout, the clock, entropy) are not tracked.

use crate::artifacts::{Artifact, ArtifactMap, Target};
use crate::ast::{LogSink, Program};
use crate::diagnostics::Diagnostic;
use crate::rules::refuse;

/// A way out of the program that some target lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capability {
    /// The filesystem: the calls of `std/fs`, and the
    /// `logging { sink: file(..) }` declaration.
    Fs,
    /// Standard input: `readLine`.
    Stdin,
    /// The command line: `args`.
    Args,
    /// The environment: `std/env`'s `env`.
    Env,
    /// A host function imported by name: a call to an `extern fn` import.
    Extern,
    /// A C library: a call to an `extern "library" fn`.
    Foreign,
    /// An outbound request: `std/fetch`'s host wait.
    Net,
    /// Connections to and from other programs: `std/net`'s host waits.
    Socket,
    /// Other programs and the system's signals: `std/process`'s host waits.
    Process,
}

/// The vocabulary, for a diagnostic that names it back; it must match
/// [`Capability::parse`].
pub const CAPABILITIES: &str = "fs, stdin, args, env, extern, foreign, net, socket, process";

impl Capability {
    /// The manifest-facing spelling.
    pub fn name(self) -> &'static str {
        match self {
            Capability::Fs => "fs",
            Capability::Stdin => "stdin",
            Capability::Args => "args",
            Capability::Env => "env",
            Capability::Extern => "extern",
            Capability::Foreign => "foreign",
            Capability::Net => "net",
            Capability::Socket => "socket",
            Capability::Process => "process",
        }
    }

    /// Returns the capability `s` names: the inverse of [`Capability::name`], used
    /// by `vyrn why --capability`.
    pub fn parse(s: &str) -> Option<Capability> {
        Some(match s {
            "fs" => Capability::Fs,
            "stdin" => Capability::Stdin,
            "args" => Capability::Args,
            "env" => Capability::Env,
            "extern" => Capability::Extern,
            "foreign" => Capability::Foreign,
            "net" => Capability::Net,
            "socket" => Capability::Socket,
            "process" => Capability::Process,
            _ => return None,
        })
    }

    /// What a module that carries it does, for the first line of the diagnostic.
    /// One phrase per capability covers both readers and writers.
    fn does(self) -> &'static str {
        match self {
            Capability::Fs => "it reaches the filesystem",
            Capability::Stdin => "it reads stdin",
            Capability::Args => "it reads the command line",
            Capability::Env => "it reads the environment",
            Capability::Extern => "it imports a host function",
            Capability::Foreign => "it calls a C library",
            Capability::Net => "it makes outbound requests",
            Capability::Socket => "it opens a network socket",
            Capability::Process => "it runs programs or takes signals",
        }
    }

    /// What the target has none of, for the note and for
    /// `vyrn why --capability`.
    pub fn absence(self) -> &'static str {
        match self {
            Capability::Fs => "no filesystem",
            Capability::Stdin => "no stdin",
            Capability::Args => "no command line",
            Capability::Env => "no environment",
            Capability::Extern => "no host to import from",
            Capability::Foreign => "no C libraries",
            Capability::Net => "no network",
            Capability::Socket => "no port to listen on",
            Capability::Process => "no other programs",
        }
    }

    /// Returns the capability an effect needs, or `None`.
    ///
    /// This is the floor's whole vocabulary, read from the lattice rows. `None`
    /// covers an effect every target has (`alloc`, output, the clock, entropy,
    /// module state, `trap`, `waits`, `unbounded`) and one that exists only in the generator (`gen-only`).
    pub fn of(e: crate::effects::Effect) -> Option<Capability> {
        use crate::effects::Effect;
        Some(match e {
            Effect::FsRead | Effect::FsWrite | Effect::FsList | Effect::FsInfo => Capability::Fs,
            Effect::ReadInput => Capability::Stdin,
            Effect::Args => Capability::Args,
            Effect::Env => Capability::Env,
            Effect::Extern => Capability::Extern,
            Effect::Foreign => Capability::Foreign,
            Effect::Net => Capability::Net,
            Effect::Socket => Capability::Socket,
            Effect::Process => Capability::Process,
            Effect::Alloc
            | Effect::WriteOutput
            | Effect::Clock
            | Effect::Random
            | Effect::ModuleState
            | Effect::Trap
            | Effect::GenOnly
            | Effect::Waits
            | Effect::Unbounded => return None,
        })
    }
}

/// Returns the capabilities a target has: Rust constants, because nothing in
/// `vyrn.json` may alter the floor.
///
/// `wasi` and `browser` run identical bytes under two hosts. A WASI host
/// answers `path_open`, `fd_read` and `args_get`; a page answers `NOENT`, EOF
/// and an empty list, and is the `vyrn` import namespace an `extern` needs.
/// Every host sends a request: the embedded engine and the native host over
/// sockets, a page through its `fetch`.
pub fn capabilities(target: Target) -> &'static [Capability] {
    use Capability::*;
    match target {
        Target::Native => &[Fs, Stdin, Args, Env, Foreign, Net, Socket, Process],
        Target::Wasi => &[Fs, Stdin, Args, Env, Net, Socket, Process],
        Target::Browser => &[Extern, Net],
        #[cfg(test)]
        Target::Offline => &[Fs, Stdin, Args, Env],
    }
}

/// One capability a module carries, and what carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    pub cap: Capability,
    /// The builtin, the `extern fn`'s name, or the declaration, as the diagnostic
    /// quotes it.
    pub carrier: String,
    /// 1-based line of the carrier, or `0` for the `logging` declaration, which
    /// the AST keeps no line for.
    pub line: usize,
    /// 1-based column of the carrier's name, or `0` where `line` is `0`.
    pub col: usize,
    /// Whether the effect judgment answers for this carrier: true for a call,
    /// false for a declaration. Only the scan knows which it found.
    pub judged: bool,
}

/// Returns the capability each bodiless declaration of `program` carries: a
/// host import `extern`, and an intrinsic the first capability its `effects`
/// clause names (`hostFetch`, `net`). An `export extern fn` has a body and is an ordinary
/// function a page may also call.
///
/// A private intrinsic is a detail of its module, so each function of the module
/// that calls it carries what it does, and [`carried`] names that function at its
/// caller: `readFile`, not the intrinsic under it.
pub fn declared_carriers(program: &Program) -> std::collections::HashMap<String, Capability> {
    let mut out: std::collections::HashMap<String, Capability> =
        (program.functions.iter().chain(program.intrinsics()))
            .filter_map(|f| {
                let cap = crate::effects::declared(f)?
                    .iter()
                    .find_map(Capability::of)?;
                Some((f.name.to_string(), cap))
            })
            .collect();
    let hidden = hidden(program);
    let users = (program.functions.iter())
        .filter(|f| f.exported && !f.is_gen && hidden.iter().any(|h| h.module == f.module));
    let mut found: Vec<(String, Capability)> = Vec::new();
    for f in users {
        let Some(mut body) = f.body.written().cloned() else {
            continue;
        };
        crate::project::walk_block(&mut body, &mut |e| {
            if let crate::ast::Expr::Call { name, .. } = e {
                if hidden.iter().any(|h| h.name == *name) {
                    found.push((f.name.to_string(), out[name.as_str()]));
                }
            }
        });
    }
    out.extend(found);
    out
}

/// The private intrinsics of `program` that carry a capability.
fn hidden(program: &Program) -> Vec<&crate::ast::Function> {
    let carries = |f: &crate::ast::Function| {
        crate::effects::declared(f).is_some_and(|e| e.iter().any(|a| Capability::of(a).is_some()))
    };
    // Before the link a module's own intrinsics stand among its functions.
    (program.functions.iter().filter(|f| f.is_intrinsic))
        .chain(program.intrinsics())
        .filter(|f| !f.exported && carries(f))
        .collect()
}

/// Returns the capability a call to `name` carries: the one reading of a call
/// site, shared by [`carried`] and `vyrn_lower::effects::reaches`. A builtin
/// carries its lattice row, and a declaration what `declared` gives it:
/// [`declared_carriers`] of the program the call is in.
pub fn call_carrier(
    name: &str,
    declared: &std::collections::HashMap<String, Capability>,
) -> Option<Capability> {
    if let Some(c) = crate::effects::atom(name).and_then(Capability::of) {
        return Some(c);
    }
    declared.get(name).copied()
}

/// Returns every capability `program` carries, in a stable order. `declared`
/// is [`declared_carriers`] over every module of the load, because a call to
/// `std/fs`'s `readFile` sits in a module that does not declare it.
///
/// The `&mut` belongs to [`crate::project::walk_block`], the frontend's one
/// exhaustive expression walk; nothing here changes a node. A `gen fn` body
/// runs at generation time and never enters the artifact, and `test` and
/// `bench` blocks are never built, so neither is scanned.
pub fn carried(
    program: &mut Program,
    declared: &std::collections::HashMap<String, Capability>,
) -> Vec<Carried> {
    let visit = |e: &mut crate::ast::Expr, out: &mut Vec<Carried>| {
        let col = e.col();
        let crate::ast::Expr::Call { name, line, .. } = e else {
            return;
        };
        if let Some(cap) = call_carrier(name, declared) {
            out.push(Carried {
                cap,
                carrier: crate::foreign::spoken(name).into(),
                line: *line,
                col,
                judged: true,
            });
        }
    };

    let mut out: Vec<Carried> = Vec::new();

    // The one capability a declaration carries. It degrades silently in a page:
    // the line vanishes and the exit code is 0.
    if let LogSink::File(path) = &program.log_sink {
        out.push(Carried {
            cap: Capability::Fs,
            carrier: format!("logging {{ sink: file(\"{path}\") }}"),
            line: 0,
            col: 0,
            judged: false,
        });
    }

    let hidden: Vec<_> = hidden(program).iter().map(|f| f.name.clone()).collect();
    for f in &mut program.functions {
        if f.is_gen {
            continue;
        }
        let exported = f.exported;
        if let Some(b) = f.body.written_mut() {
            crate::project::walk_block(b, &mut |e| match e {
                // Named at the callers of `f` ([`declared_carriers`]).
                crate::ast::Expr::Call { name, .. }
                    if exported && hidden.iter().any(|h| h.as_str() == name.as_str()) => {}
                _ => visit(e, &mut out),
            });
        }
    }
    for im in &mut program.impls {
        for m in im.methods.iter_mut().chain(im.places.iter_mut()) {
            if let Some(b) = m.body.written_mut() {
                crate::project::walk_block(b, &mut |e| visit(e, &mut out));
            }
        }
    }
    for g in &mut program.globals {
        crate::project::walk_bare(&mut g.init, &mut |e| visit(e, &mut out));
    }
    for t in &mut program.type_decls {
        if let Some(p) = &mut t.predicate {
            crate::project::walk_bare(p, &mut |e| visit(e, &mut out));
        }
    }
    out
}

/// What the floor decides on: `(module key, resolved import targets, carried)`
/// per linked module. [`objection`] refuses over it, and `vyrn why
/// --capability` reports over the same triples through
/// [`crate::loader::capability_graph`], so the report and the check read the
/// same load, generated modules included.
pub type Graph = Vec<(String, Vec<String>, Vec<Carried>)>;

/// Returns the floor's objection to building `root` as the artifact that
/// declares it. `modules` is the load's [`Graph`]; `None` when `root` is no
/// artifact's entry point.
///
/// The chain is breadth-first from the entry, so the diagnostic shows the
/// shortest path to the offending module.
pub fn objection(modules: &Graph, root: &str, map: &ArtifactMap) -> Option<Diagnostic> {
    let (artifact, key, c, parent) = locate(modules, root, map)?;
    Some(refusal(artifact, key, c, &parent, map))
}

/// Returns what the floor would object to, without the diagnostic. The loader
/// asks first: the judgment needs a checked program, so an objection on a
/// judged row is deferred to [`decide`].
pub fn objected(modules: &Graph, root: &str, map: &ArtifactMap) -> Option<Carried> {
    locate(modules, root, map).map(|(_, _, c, _)| c.clone())
}

/// Returns the artifact, the module, the carrier and each module's first
/// parent, for [`objection`] and [`objected`].
#[allow(clippy::type_complexity)]
fn locate<'a>(
    modules: &'a Graph,
    root: &'a str,
    map: &'a ArtifactMap,
) -> Option<(
    &'a Artifact,
    &'a str,
    &'a Carried,
    std::collections::HashMap<&'a str, &'a str>,
)> {
    let artifact = map.artifact_for(root)?;
    let has = capabilities(artifact.target);

    // Breadth-first from the root, recording each module's first parent.
    let mut parent: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut order: Vec<&str> = vec![root];
    let mut seen: std::collections::HashSet<&str> = [root].into_iter().collect();
    let mut i = 0;
    while i < order.len() {
        let key = order[i];
        i += 1;
        let Some((_, imports, _)) = modules.iter().find(|(k, _, _)| k == key) else {
            continue;
        };
        for t in imports {
            if seen.insert(t) {
                parent.insert(t, key);
                order.push(t);
            }
        }
    }
    // Modules linked with no importer, like the runtime modules a builtin's
    // desugar injects, are in the artifact too.
    for (k, _, _) in modules {
        if seen.insert(k) {
            order.push(k);
        }
    }

    for key in order {
        let Some((_, _, carried)) = modules.iter().find(|(k, _, _)| k == key) else {
            continue;
        };
        let Some(c) = carried.iter().find(|c| !has.contains(&c.cap)) else {
            continue;
        };
        return Some((artifact, key, c, parent));
    }
    None
}

/// `VYRN_NO_JUDGE=1` is a bisect knob that sets the judgments aside: the floor
/// refuses every scanned carrier, reached or not, inside the load and before
/// every type error. `tests/all/floor.rs` pins it.
fn no_judge() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("VYRN_NO_JUDGE").is_ok_and(|v| v == "1"))
}

/// Returns whether the load defers this carrier's refusal to [`decide`].
///
/// It asks per carrier, not per capability: `fs` has calls the judgment
/// decides and the `logging` declaration, which it does not. Judging by
/// capability would defer the declaration's refusal for no gain.
pub fn is_judged(c: &Carried) -> bool {
    c.judged && !no_judge()
}

/// A floor decision the load could not make: the scan of the linked program,
/// held until the program is checked. The outermost load returns it beside the
/// program; [`decide`] answers it.
pub struct Pending {
    pub(crate) graph: Graph,
    pub(crate) root: String,
    pub(crate) map: ArtifactMap,
    pub(crate) origins: crate::origin::OriginMaps,
}

/// Returns the floor's objection to a checked program, or `None`.
///
/// `reached` is the effect judgment's answer for the program: which capability
/// each module reaches, by the load's module key, `""` for the root. It only
/// clears a row: a module keeps a judged carrier when some instance of it
/// reaches the capability. With no judgment, `None`, every scanned carrier
/// stands. The refusal quotes the scan's carrier and line.
pub fn decide(mut p: Pending, reached: Option<&[(String, Capability)]>) -> Option<Diagnostic> {
    if let Some(reached) = reached {
        for (key, _, carried) in &mut p.graph {
            carried.retain(|c| {
                !c.judged
                    || reached.iter().any(|(m, rc)| {
                        *rc == c.cap && (m == key || (m.is_empty() && *key == p.root))
                    })
            });
        }
    }
    let mut d = objection(&p.graph, &p.root, &p.map)?;
    if d.file.as_deref() == Some(p.root.as_str()) {
        d.file = None;
    }
    if !p.origins.is_empty() {
        p.origins.remap(&mut d);
    }
    Some(d)
}

/// Builds the floor's diagnostic: what was refused, the chain that reaches
/// it, why, and, for fs in a browser, what to write instead.
fn refusal(
    artifact: &Artifact,
    module: &str,
    c: &Carried,
    parent: &std::collections::HashMap<&str, &str>,
    map: &ArtifactMap,
) -> Diagnostic {
    // The chain, entry first. An injected module has no parent, so its chain is
    // the entry and itself.
    let mut chain: Vec<&str> = vec![module];
    while let Some(p) = parent.get(chain[0]) {
        chain.insert(0, p);
    }
    // Asked through the map's file identity: the entry is stored realpathed and a key is as
    // relative as the CLI's argument, so a raw comparison would name the entry twice (#588).
    if !map
        .artifact_for(chain[0])
        .is_some_and(|a| a.name == artifact.name)
    {
        chain.insert(0, &artifact.entry);
    }
    let shown: Vec<String> = chain.iter().map(|k| map.display_path(k)).collect();

    let mut note = format!(
        "{}\n   = `{}` needs `{}`; target `{}` has {}",
        shown.join(" \u{2192} "),
        c.carrier,
        c.cap.name(),
        artifact.target,
        c.cap.absence()
    );
    // The fence quotes the same [`crossing`], so every remedy names a module the
    // project contains.
    if c.cap == Capability::Fs && artifact.target == Target::Browser {
        let importer = chain[chain.len().saturating_sub(2)];
        note.push_str(&format!(
            "\n   = call it through the wire instead: {}",
            crossing(importer, module)
        ));
    }
    refuse!(
        "floor",
        c.line,
        c.col,
        FloorCannotInclude,
        artifact = artifact.name,
        target = artifact.target,
        module = map.display_path(module),
        what = c.cap.does()
    )
    .in_file(Some(module.to_string()))
    .with_note(note)
}

/// Returns the call `importer` writes to reach `module` through the wire
/// instead of importing it. The floor and the audience fence both end with it,
/// spelled from the module that imports, so the remedy names a file the
/// project contains.
pub fn crossing(importer: &str, module: &str) -> String {
    format!("connect(\"{}\")", spec_from(importer, module))
}

/// Returns how `importer` would spell an import of `module`: a relative
/// specifier without extension.
///
/// Two keys from one load are relative to one working directory, so counting
/// `..` from the importer needs no shared prefix, and the answer does not
/// depend on where `vyrn` was invoked. A pair that cannot be counted between
/// gets the module key: a generated banner, a remote key or a `std/` module,
/// and an absolute path beside a relative one or on another Windows drive.
fn spec_from(importer: &str, module: &str) -> String {
    let strip = |s: &str| s.trim_end_matches(".vyrn").to_string();
    let (from, to): (Vec<&str>, Vec<&str>) =
        (importer.split('/').collect(), module.split('/').collect());
    let not_a_path = |s: &str| {
        s.starts_with("generated by ") || crate::loader::is_remote(s) || s.starts_with("std/")
    };
    let rooted = crate::audience::is_absolute(importer);
    if not_a_path(importer)
        || not_a_path(module)
        || rooted != crate::audience::is_absolute(module)
        || (rooted && from[0] != to[0])
    {
        return strip(module);
    }
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(a, b)| a == b)
        .count()
        .min(from.len() - 1);
    let up = from.len() - 1 - shared;
    let mut out = String::new();
    for _ in 0..up {
        out.push_str("../");
    }
    if up == 0 {
        out.push_str("./");
    }
    out.push_str(&to[shared..].join("/"));
    strip(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(src: &str) -> Program {
        crate::parser::parse(crate::lexer::lex(src).expect("lexes")).expect("parses")
    }

    fn caps(src: &str) -> Vec<(Capability, String)> {
        let mut p = program(src);
        let declared = declared_carriers(&p);
        carried(&mut p, &declared)
            .into_iter()
            .map(|c| (c.cap, c.carrier))
            .collect()
    }

    #[test]
    fn every_carrier_in_the_vocabulary() {
        assert_eq!(
            caps(
                "intrinsic fn readFile(p: String) -> Result<String, String> effects fsRead\n\
                 fn f() -> Int64 {\n    match readFile(\"a\") { Ok(s) => 0, Err(e) => 1 }\n}"
            ),
            vec![(Capability::Fs, "readFile".into())]
        );
        for (src, want) in [
            ("readLine()", Capability::Stdin),
            ("args()", Capability::Args),
        ] {
            let src = format!("fn f() -> Int64 {{\n    let x = {src}\n    return 0\n}}");
            assert_eq!(caps(&src).first().map(|c| c.0), Some(want), "{src}");
        }
    }

    /// The one capability a declaration carries.
    #[test]
    fn the_logging_file_sink_is_a_carrier() {
        let c = caps("logging { sink: file(\"app.log\") }\nfn main() -> Int64 {\n    return 0\n}");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].0, Capability::Fs);
        assert!(c[0].1.contains("app.log"), "{:?}", c[0].1);
        // A sink that is not a file reaches nothing.
        assert!(caps("logging { sink: stdout }\nfn main() -> Int64 {\n    return 0\n}").is_empty());
    }

    /// The call carries `extern`, not the declaration: the direct backend imports
    /// only what a reached call needs. An `export extern fn` carries nothing.
    #[test]
    fn an_extern_import_is_carried_by_the_call() {
        assert_eq!(
            caps(
                "extern fn jsAdd(a: Int64, b: Int64) -> Int64\n\
                 fn main() -> Int64 {\n    return jsAdd(1, 2)\n}"
            ),
            vec![(Capability::Extern, "jsAdd".into())]
        );
        assert!(caps(
            "extern fn jsAdd(a: Int64, b: Int64) -> Int64\n\
             fn main() -> Int64 {\n    return 0\n}"
        )
        .is_empty());
        assert!(caps(
            "export extern fn twice(a: Int64) -> Int64 {\n    return a + a\n}\n\
             fn main() -> Int64 {\n    return twice(2)\n}"
        )
        .is_empty());
    }

    /// A `gen fn` runs at generation time and `test` blocks are never built.
    #[test]
    fn generation_and_test_bodies_are_not_in_the_artifact() {
        assert!(caps(
            "gen fn mod(p: String) -> String {\n    match readFile(p) { Ok(s) => s, Err(e) => e }\n}"
        )
        .is_empty());
        assert!(caps(
            "fn main() -> Int64 {\n    return 0\n}\n\
             test \"reads\" {\n    let x = readLine()\n}"
        )
        .is_empty());
    }

    fn map(target: Target) -> ArtifactMap {
        ArtifactMap {
            list: vec![Artifact {
                name: "app".into(),
                entry: "/p/client/boot.vyrn".into(),
                target,
            }],
            base: "/p".into(),
            realpath: None,
        }
    }

    fn graph(
        caps: &[(&str, &[&str], &[(Capability, &str)])],
    ) -> Vec<(String, Vec<String>, Vec<Carried>)> {
        caps.iter()
            .map(|(k, imports, carried)| {
                (
                    k.to_string(),
                    imports.iter().map(|s| s.to_string()).collect(),
                    carried
                        .iter()
                        .map(|(cap, carrier)| Carried {
                            cap: *cap,
                            carrier: carrier.to_string(),
                            line: 7,
                            col: 0,
                            judged: true,
                        })
                        .collect(),
                )
            })
            .collect()
    }

    /// The union over the import closure, and the chain the author never saw.
    #[test]
    fn the_closure_is_the_requirement_and_the_chain_is_the_diagnostic() {
        let g = graph(&[
            ("/p/client/boot.vyrn", &["/p/shared/format.vyrn"], &[]),
            ("/p/shared/format.vyrn", &["/p/server/db.vyrn"], &[]),
            ("/p/server/db.vyrn", &[], &[(Capability::Fs, "readFile")]),
        ]);
        let d = objection(&g, "/p/client/boot.vyrn", &map(Target::Browser)).expect("refused");
        assert_eq!(
            d.message,
            "artifact `app` (browser) cannot include `server/db.vyrn`: it reaches the filesystem"
        );
        let note = d.note.unwrap();
        assert!(
            note.starts_with(
                "client/boot.vyrn \u{2192} shared/format.vyrn \u{2192} server/db.vyrn"
            ),
            "{note}"
        );
        assert!(
            note.contains("`readFile` needs `fs`; target `browser` has no filesystem"),
            "{note}"
        );
        assert!(note.contains("connect(\"../server/db\")"), "{note}");
        assert_eq!(d.file.as_deref(), Some("/p/server/db.vyrn"));
        assert_eq!(d.line, 7);

        // The same tree under a target with a filesystem is fine.
        assert!(objection(&g, "/p/client/boot.vyrn", &map(Target::Native)).is_none());
    }

    /// Per target and capability: the subset test as a table.
    #[test]
    fn each_target_refuses_exactly_what_it_lacks() {
        for (target, refused) in [
            (Target::Native, vec![Capability::Extern]),
            (Target::Wasi, vec![Capability::Extern]),
            (
                Target::Browser,
                vec![
                    Capability::Fs,
                    Capability::Stdin,
                    Capability::Args,
                    Capability::Env,
                    Capability::Socket,
                    Capability::Process,
                ],
            ),
        ] {
            for cap in [
                Capability::Fs,
                Capability::Stdin,
                Capability::Args,
                Capability::Env,
                Capability::Extern,
                Capability::Net,
                Capability::Socket,
                Capability::Process,
            ] {
                let g = graph(&[("/p/client/boot.vyrn", &[], &[(cap, "x")])]);
                let got = objection(&g, "/p/client/boot.vyrn", &map(target)).is_some();
                assert_eq!(got, refused.contains(&cap), "{target} / {}", cap.name());
            }
        }
    }

    /// The remedy is counted from the importer, so the same edge spelled three
    /// ways by the working directory gets one answer.
    #[test]
    fn the_crossing_is_counted_from_the_importer_whatever_the_cwd() {
        for (importer, module) in [
            // `cd examples/leak && vyrn check client/boot.vyrn`: no shared first
            // segment.
            ("shared/format.vyrn", "server/db.vyrn"),
            ("leak/shared/format.vyrn", "leak/server/db.vyrn"),
            ("/p/leak/shared/format.vyrn", "/p/leak/server/db.vyrn"),
            ("N:/e/leak/shared/format.vyrn", "N:/e/leak/server/db.vyrn"),
        ] {
            assert_eq!(
                crossing(importer, module),
                "connect(\"../server/db\")",
                "{importer} -> {module}"
            );
        }
        // An importer at the root has no `..` to climb, and a specifier without
        // `./` would name a package.
        assert_eq!(
            crossing("boot.vyrn", "server/db.vyrn"),
            "connect(\"./server/db\")"
        );
        assert_eq!(
            crossing("client/boot.vyrn", "db.vyrn"),
            "connect(\"../db\")"
        );
    }

    /// A key that is not a path, or two different roots, is quoted whole.
    #[test]
    fn a_key_that_is_not_a_path_is_quoted_whole() {
        for module in [
            "github:acme/x@v1/src/a",
            "std/rpc",
            "generated by client(\"./server/api\") at client/boot",
        ] {
            assert_eq!(
                crossing("client/boot.vyrn", &format!("{module}.vyrn")),
                format!("connect(\"{module}\")"),
                "{module}"
            );
        }
        assert_eq!(
            crossing("client/boot.vyrn", "/p/server/db.vyrn"),
            "connect(\"/p/server/db\")"
        );
        assert_eq!(
            crossing("C:/a/boot.vyrn", "D:/b/db.vyrn"),
            "connect(\"D:/b/db\")"
        );
    }

    /// The witness for `net`: every real target has it, so a test-only target
    /// without it refuses a request with the floor's sentence.
    #[test]
    fn a_target_without_a_network_refuses_a_request() {
        let g = graph(&[
            ("/p/client/boot.vyrn", &["std/httpclient.page.vyrn"], &[]),
            (
                "std/httpclient.page.vyrn",
                &[],
                &[(Capability::Net, "hostFetch")],
            ),
        ]);
        let d = objection(&g, "/p/client/boot.vyrn", &map(Target::Offline)).expect("refused");
        assert_eq!(
            d.message,
            "artifact `app` (offline) cannot include `std/httpclient.page.vyrn`: it makes outbound requests"
        );
        let note = d.note.unwrap();
        assert!(
            note.contains("`hostFetch` needs `net`; target `offline` has no network"),
            "{note}"
        );
        for target in [Target::Native, Target::Wasi, Target::Browser] {
            assert!(
                objection(&g, "/p/client/boot.vyrn", &map(target)).is_none(),
                "{target}"
            );
        }
    }

    /// A root no artifact names gets no floor, whatever it carries.
    #[test]
    fn a_root_that_is_no_artifacts_entry_gets_no_floor() {
        let g = graph(&[(
            "/p/examples/externdemo.vyrn",
            &[],
            &[(Capability::Extern, "jsAdd")],
        )]);
        assert!(objection(&g, "/p/examples/externdemo.vyrn", &map(Target::Native)).is_none());
    }
}
