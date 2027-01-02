//! Std's stored rows: what each given function of a std module
//! ([`Body::Given`]) leaves its importers, written by the module's own load
//! and read by a load that gives std bodies: `vyrn check`
//! ([`loader::std_given`]), and an emit host for what only gen fns reach.
//!
//! A row is what the judgment memo keeps of a body ([`Judgment`]): its frames
//! as the effect judgment walks them, the answer the kernel read, its fact
//! summary and the calls the worklist follows out of it, with what the
//! generation fence reads of it ([`Fenced`]). Each module adds the function
//! values its bodies store and pass, which join the program's
//! (`StoredFnEffects::every_source`).
//!
//! An entry is one module's rows, the rows of the modules its generator
//! imports wrote included. It sits beside the generator cache's entries,
//! keyed by the compiler's identity, the module's key and its text hash,
//! authenticated by the per-user secret, and records every file its load read
//! ([`Inputs`]). A foreign, damaged or stale entry reads as a miss, and the
//! miss writes it again. `VYRN_NO_GEN_CACHE` reads and writes none: each load
//! writes the entries it needs in memory, once per thread. A read indexes an
//! entry's rows by the length each row is written after, and decodes a row
//! only for a function the program links.
//!
//! An entry also holds a row for each instance of a generic function its rows
//! reach by their calls, from any std module: a generic that only given bodies
//! reach is given too ([`loader::is_given_generic`]).
//!
//! A row names a declaration by its written name and module, so a program
//! that renames one apart reads it under the program's name. [`Given::read`]
//! is the one constructor of the table the placer and the worklist read, so
//! every given function of the program has a row there.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use vyrn_frontend::any;
use vyrn_frontend::ast::{Arg, Body, Bound, Function, Head, Intrinsic, Name, Norm, Program, Type};
use vyrn_frontend::checker::{Fenced, Recorded, StoredLambda, StoredSource};
use vyrn_frontend::core::check::{Fact, Word};
use vyrn_frontend::declared::Walk;
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::effects::{self, Call, Effect, Effects, Mark, Walked};
use vyrn_frontend::gen::GenEngine;
use vyrn_frontend::loader::{self, Inputs, LoadOptions, ModuleResolver};
use vyrn_frontend::movecheck::{Judgment, JudgmentKey};
use vyrn_frontend::order::{Key, Leaf, Order};
use vyrn_frontend::session::Session;

use crate::Instance;

/// The format word that opens an entry.
const TAG: &str = "stdrows17";

/// The stored rows of a program's given functions, each decoded once from
/// its module's entry and named as the program names it.
#[derive(Default)]
pub struct Given {
    /// By linked name: the row of each function of the program whose module's
    /// entry holds one, the given functions and a std module's impl methods.
    rows: HashMap<Name, Stored>,
    /// By linked name: the row of each instance of a given generic function,
    /// with its type arguments. The entries of the modules whose given bodies
    /// call them hold these.
    instances: HashMap<Name, Vec<(Vec<Bound>, Stored)>>,
    /// The function values the given bodies store and pass.
    pub(crate) sources: Vec<StoredSource>,
    /// The types that enter an `any P` in the given bodies, with `P`.
    pub(crate) entered: Vec<any::Entry>,
}

impl vyrn_frontend::ast::GivenRows for Given {
    fn fenced(&self, name: &str) -> Option<&Fenced> {
        // What a body calls is one for all its instances.
        let instance = || Some(&self.instances.get(name)?.first()?.1);
        Some(&self.rows.get(name).or_else(instance)?.fenced)
    }
}

impl Given {
    /// The rows of every given function of `program`, read from their
    /// modules' entries and written where an entry is missing or stale.
    ///
    /// # Errors
    ///
    /// The refusals of a std module that does not check as the root of its
    /// own load, and an internal error where its entry holds no row for a
    /// given function.
    pub(crate) fn read(
        program: &Program,
        opts: &LoadOptions,
        resolver: &dyn ModuleResolver,
        engine: Option<&GenEngine>,
    ) -> Result<Given, Vec<Diagnostic>> {
        let mut out = Given::default();
        let given: Vec<&Function> = (program.functions.iter())
            .filter(|f| matches!(f.body, Body::Given(_)))
            .collect();
        // A module whose closed entry the load lacked has its own load write
        // both entries, once.
        let mut fresh: HashMap<&str, Arc<Entry>> = HashMap::new();
        for owner in &program.unclosed {
            fresh.insert(owner, entry(owner, program, opts, resolver, engine)?);
        }
        if given.is_empty() {
            return Ok(out);
        }
        let _p = vyrn_frontend::prof::phase("std rows: read");
        // Each declaration's name in `program`, by its written name and module.
        let linked: HashMap<(&str, &str), &str> = (program.spellings.decls.iter())
            .map(|(l, (w, m))| ((w.as_str(), m.as_str()), l.as_str()))
            .collect();
        let mut entries: BTreeMap<&str, (Arc<Entry>, HashMap<String, Name>)> = BTreeMap::new();
        for f in &given {
            let m = f.module.as_deref().expect("a given function is imported");
            let owner = loader::generated_importer(m).unwrap_or(m);
            if !entries.contains_key(owner) {
                let e = match fresh.remove(owner) {
                    Some(e) => e,
                    None => entry(owner, program, opts, resolver, engine)?,
                };
                let names: HashMap<String, Name> = (e.homes())
                    .filter_map(|(own, w, m)| {
                        // A short function is linked under its full one's name.
                        let to = short_or_full(w, |f| linked.get(&(f, m)).copied().unwrap_or(f));
                        (to != own).then(|| (own.to_string(), (&*to).into()))
                    })
                    .collect();
                for s in &e.sources {
                    let mut s = s.clone();
                    source_names(&mut s, &mut |n| rename(&names, n));
                    s.here = Some(owner.into());
                    out.sources.push(s);
                }
                for (p, ty) in &e.entered {
                    let (mut p, mut ty) = (p.clone(), ty.clone());
                    rename(&names, &mut p);
                    type_names(&mut ty, &mut |n| rename(&names, n));
                    out.entered.push((p, ty));
                }
                entries.insert(owner, (e, names));
            }
        }
        for f in &program.functions {
            let Some(m) = f.module.as_deref() else {
                continue;
            };
            if !f.type_params.is_empty() && f.body.written().is_none() {
                let written = &row_name(program, &f.name);
                let mut rows: Vec<(Vec<Bound>, Stored)> = Vec::new();
                for (e, names) in entries.values() {
                    for (mut args, mut s) in e.instances(m, written) {
                        let types = args.iter_mut().filter_map(Bound::ty_mut);
                        types.for_each(|t| type_names(t, &mut |n| rename(names, n)));
                        if rows.iter().all(|(a, _)| *a != args) {
                            each_name(&mut s, &mut |n| rename(names, n));
                            rows.push((args, s));
                        }
                    }
                }
                if !rows.is_empty() {
                    out.instances.insert(f.name.clone(), rows);
                }
                continue;
            }
            let owner = loader::generated_importer(m).unwrap_or(m);
            let Some((e, names)) = entries.get(owner) else {
                continue;
            };
            match e.row(m, &row_name(program, &f.name), Some(&f.name)) {
                Some(mut s) => {
                    each_name(&mut s, &mut |n| rename(names, n));
                    out.rows.insert(f.name.clone(), s);
                }
                None if matches!(f.body, Body::Given(_)) => return Err(vec![missing(&f.name, m)]),
                None => {}
            }
        }
        once_each(&mut out.sources);
        Ok(out)
    }

    /// The rows `program` carries ([`Program::given`]); none for a program no
    /// load gave a body.
    pub(crate) fn of(program: &Program) -> Arc<Given> {
        let rows = program.given.0.clone().and_then(|r| {
            (r as Arc<dyn std::any::Any + Send + Sync>)
                .downcast::<Given>()
                .ok()
        });
        rows.unwrap_or_default()
    }

    /// `record`, the checker's record of the program, with the function values
    /// the given bodies store and pass.
    pub(crate) fn record(&self, mut record: Recorded) -> Recorded {
        record.stored.sources.extend(self.sources.iter().cloned());
        record
    }

    /// The row the placer serves the given function `func`, borrowed, or
    /// with the memo key it is served under where `keyed`, for the memo to
    /// keep. A written one with a row, an impl method, is served only to a
    /// host that emits nothing, because an emitter walks the body the placer
    /// states.
    pub(crate) fn serve(
        &self,
        program: &Program,
        inst: &Instance,
        keyed: bool,
    ) -> Option<(Option<JudgmentKey>, Cow<'_, Judgment>)> {
        let func = inst.func;
        if func.body.written().is_some() && vyrn_frontend::movecheck::emitting() {
            return None;
        }
        let j = &self.row(func, &inst.type_args)?.judgment;
        let m = func.module.as_ref()?;
        if !keyed {
            return Some((None, Cow::Borrowed(j)));
        }
        let hash = program
            .module_hashes
            .get(m.as_str())
            .cloned()
            .unwrap_or_default();
        let judgment = Judgment {
            verdict: j.verdict.clone(),
            frames: j.frames.clone(),
            state: j.state.clone(),
            summary: j.summary.clone(),
            carries: j.carries.clone(),
            calls: Vec::new(),
        };
        let key = (m.to_string(), hash, inst.spelling().into_owned());
        Some((Some(key), Cow::Owned(judgment)))
    }

    /// The row of `f`, or of its instance at `args` where it is generic.
    fn row(&self, f: &Function, args: &[Bound]) -> Option<&Stored> {
        if args.is_empty() {
            return self.rows.get(f.name.as_str());
        }
        let of = self.instances.get(f.name.as_str())?;
        of.iter().find(|(a, _)| a == args).map(|(_, s)| s)
    }

    /// The calls the worklist follows out of the given function `f` at the type
    /// arguments `args`.
    ///
    /// # Panics
    ///
    /// Where it has no row: [`Given::read`] gives every given function one, a
    /// given generic is called by given bodies alone, whose entries hold each
    /// instance they call, and only the placer's lowering walks a given body.
    pub(crate) fn calls(&self, f: &Function, args: &[Bound]) -> Calls {
        let s = self.row(f, args);
        let s = s.unwrap_or_else(|| {
            panic!(
                "the given `{}` has no stored row",
                crate::spell(&f.name, args)
            )
        });
        (s.judgment.calls.iter())
            .map(|(c, subst)| (c.to_string(), subst.iter().cloned().collect()))
            .collect()
    }
}

/// The calls out of a body, each callee with its solved type parameters.
type Calls = Vec<(String, HashMap<String, Bound>)>;

/// The name an entry keeps the row of `f` under: as its module wrote it. A short function
/// ([`vyrn_frontend::ast::short_name`]) has a row of its own beside its full one's.
fn row_name<'a>(program: &'a Program, f: &'a str) -> Cow<'a, str> {
    short_or_full(f, |f| program.spellings.written(f))
}

/// `to` of the function `f`, where a short one takes its full one's with its own ending.
fn short_or_full<'a>(f: &'a str, to: impl Fn(&'a str) -> &'a str) -> Cow<'a, str> {
    match vyrn_frontend::ast::full_name(f) {
        Some(full) => Cow::Owned(to(full).to_string() + &f[full.len()..]),
        None => Cow::Borrowed(to(f)),
    }
}

/// Renames `n` to the name `names` gives it, if any.
fn rename(names: &HashMap<String, Name>, n: &mut dyn Spelt) {
    if let Some(to) = names.get(n.text()) {
        n.set(to);
    }
}

/// A name a stored row holds, which [`each_name`] reads and renames.
trait Spelt {
    fn text(&self) -> &str;
    fn set(&mut self, to: &Name);
}

impl Spelt for String {
    fn text(&self) -> &str {
        self
    }

    fn set(&mut self, to: &Name) {
        self.clear();
        self.push_str(to);
    }
}

impl Spelt for Name {
    fn text(&self) -> &str {
        self
    }

    fn set(&mut self, to: &Name) {
        self.clone_from(to);
    }
}

/// The refusal of a program whose given function `name` of module `m` has no
/// row: the module's own load wrote none for it.
fn missing(name: &str, m: &str) -> Diagnostic {
    let d = Diagnostic::error(
        0,
        0,
        "check",
        format!("internal error: `{m}` stores no row for `{name}`"),
    );
    Diagnostic {
        file: Some(m.to_string()),
        ..d
    }
}

thread_local! {
    /// The entries this thread read or wrote, by key: the cache key, or the
    /// module and its text hash where `VYRN_NO_GEN_CACHE` keys no file. Either
    /// names the module and its text, so an entry here is never stale.
    static ENTRIES: RefCell<HashMap<String, Arc<Entry>>> = RefCell::new(HashMap::new());
}

/// The entry of std module `owner` as `program` links it: kept, read or
/// written.
fn entry(
    owner: &str,
    program: &Program,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&GenEngine>,
) -> Result<Arc<Entry>, Vec<Diagnostic>> {
    let hash = program.module_hashes.get(owner).map_or("", String::as_str);
    // The cache key names the compiler, so only a load that reads or writes
    // the cache asks for its identity.
    let off = loader::gen_cache_off();
    let key = match off {
        true => format!("{owner}\0{hash}"),
        false => entry_key(owner, hash),
    };
    // A load that lacked the module's closed entry writes both again.
    let unclosed = program.unclosed.contains(owner);
    if let Some(e) = ENTRIES
        .with(|c| c.borrow().get(&key).cloned())
        .filter(|_| !unclosed)
    {
        return Ok(e);
    }
    let cached = (!off)
        .then(|| resolver.gen_cache_get(&key))
        .flatten()
        .and_then(|text| Entry::read(&key, text))
        .filter(|e| !unclosed && e.fresh(program, resolver));
    let e = match cached {
        Some(e) => e,
        None => {
            let w = Entry::written(owner, opts, resolver, engine)?;
            let body = w.encode();
            if !off {
                let tag = loader::gen_cache_tag(&key, body.as_bytes());
                resolver.gen_cache_put(&key, &format!("{TAG} {tag}\n{body}"));
                loader::put_closed(resolver, owner, hash, &w.inputs, &w.generated, &w.closed);
            }
            Entry::parse(body).ok_or_else(|| vec![missing("its own rows", owner)])?
        }
    };
    let e = Arc::new(e);
    ENTRIES.with(|c| c.borrow_mut().insert(key, e.clone()));
    Ok(e)
}

/// The cache key of module `m`'s entry at text hash `hash`.
fn entry_key(m: &str, hash: &str) -> String {
    let seed = format!("{TAG}\0{m}\0{hash}");
    format!("rows-{}", vyrn_frontend::hash::sha256_hex(seed.as_bytes()))
}

/// One given function's row as its module's own load names it.
#[derive(Clone)]
struct Stored {
    judgment: Judgment,
    fenced: Fenced,
}

/// One of [`Judgment::calls`].
type StoredCall = (Name, Vec<(String, Bound)>);

/// Calls `f` with every name `s` holds: the judgment's frames, answers,
/// summary and calls, and the fence's calls. [`Entry::written`] records each
/// one's declaration, and [`Given::read`] renames each through it.
fn each_name(s: &mut Stored, f: &mut impl FnMut(&mut dyn Spelt)) {
    let j = &mut s.judgment;
    for w in &mut j.frames {
        frame_name(&mut w.name, f);
        for g in (w.state.iter_mut().map(|(g, _)| g))
            .chain(w.bounded.iter_mut().flat_map(|b| &mut b.state))
        {
            f(g);
        }
        for c in &mut w.calls {
            for g in &mut c.lends {
                f(g);
            }
            f(&mut c.callee);
            let released = c.part.iter_mut().filter_map(|r| r.value.as_mut());
            for t in c.through.iter_mut().chain(released) {
                type_names(t, f);
            }
        }
        for b in &mut w.bounds {
            f(&mut b.callee);
            match &mut b.given {
                effects::Given::Fn(n) => f(n),
                effects::Given::Lambda(n) => frame_name(n, f),
                effects::Given::Value(t) => type_names(t, f),
                effects::Given::Within(_) => {}
            }
        }
    }
    for c in j.state.iter_mut().flatten() {
        f(&mut c.callee);
        for g in c.stores.iter_mut().chain(&mut c.own) {
            f(g);
        }
    }
    for fact in &mut j.summary {
        type_names(&mut fact.order, f);
    }
    for (c, subst) in &mut j.calls {
        f(c);
        (subst.iter_mut().filter_map(|(_, a)| a.ty_mut())).for_each(|t| type_names(t, f));
    }
    for c in s.fenced.calls.iter_mut().chain(&mut s.fenced.state) {
        f(c);
    }
}

/// Calls `f` with every name a function value source holds.
fn source_names(s: &mut StoredSource, f: &mut impl FnMut(&mut dyn Spelt)) {
    type_names(&mut s.sig, f);
    if let Some(n) = &mut s.named {
        f(n);
    }
    if let Some(l) = &mut s.lambda {
        f(&mut l.defined_in);
    }
}

/// Calls `f` with the function a frame's name names: the whole name, or the
/// part before a lambda frame's `@lambda:`.
fn frame_name(name: &mut Name, f: &mut impl FnMut(&mut dyn Spelt)) {
    match name.split_once("@lambda:") {
        Some((owner, at)) => {
            let (mut owner, at) = (owner.to_string(), at.to_string());
            f(&mut owner);
            *name = format!("{owner}@lambda:{at}").into();
        }
        None => f(name),
    }
}

/// Calls `f` with every type name in `t`.
fn type_names(t: &mut Type, f: &mut impl FnMut(&mut dyn Spelt)) {
    if let Type::Named(n) | Type::App(Head::Decl(n), _) = t {
        f(n);
    }
    t.children_mut().for_each(|c| type_names(c, f));
}

/// What a module's own load leaves its importers, as [`Written::encode`]
/// writes it after the entry's tag line.
struct Written {
    /// The files the own load read.
    inputs: Inputs,
    /// The text hash of each generated module the own load linked, by key.
    generated: Vec<(String, String)>,
    /// By each name the rows and sources hold: the written name and module key
    /// of the declaration it names in the own load.
    homes: BTreeMap<String, (String, String)>,
    /// By module key and written name: the row of each given function.
    rows: BTreeMap<String, BTreeMap<String, Stored>>,
    /// The row of each instance of a generic function that the rows reach by
    /// their calls, with the function's name in the own load and the type
    /// arguments.
    instances: Vec<(String, Vec<Bound>, Stored)>,
    /// The function values the module's bodies store and pass, each once.
    sources: Vec<StoredSource>,
    /// The types that enter an `any P` in the module's bodies, with `P`.
    entered: Vec<any::Entry>,
    /// Each given function whose calls open nothing, by module key and
    /// written name ([`crate::effects::StateUse::opens`]); none where the
    /// module reaches an `any P`.
    closed: Vec<(String, String)>,
}

/// One module's stored rows: the entry's text, which a load indexes once and
/// decodes a row of only where the program links its function.
struct Entry {
    inputs: Inputs,
    generated: Vec<(String, String)>,
    /// The entry's text after its tag line.
    text: String,
    /// Each name the entry holds, by index.
    names: Vec<Slot>,
    /// Each home ([`Written::homes`]): the name, the written name and the
    /// module key, as indices into `names`.
    homes: Vec<[usize; 3]>,
    /// Each row's module key and written name, as indices into `names`, and
    /// its bytes in `text`, in the order of module key then written name.
    rows: Vec<(usize, usize, Range<usize>)>,
    /// Each instance's function, as its name's index in `names`, and its type
    /// arguments and row as bytes in `text`.
    instances: Vec<(usize, Range<usize>)>,
    sources: Vec<StoredSource>,
    /// [`Written::entered`].
    entered: Vec<any::Entry>,
}

/// Reads a text a line at a time, keeping the offset of the next line.
struct Cursor<'t> {
    text: &'t str,
    at: usize,
}

impl<'t> Cursor<'t> {
    fn line(&mut self) -> Option<&'t str> {
        let (line, _) = self.text.get(self.at..)?.split_once('\n')?;
        self.at += line.len() + 1;
        Some(line)
    }
}

impl Entry {
    /// Whether every file still holds what the own load read, and `program`
    /// links each generated module with the text the own load linked.
    fn fresh(&self, program: &Program, resolver: &dyn ModuleResolver) -> bool {
        let same = |(k, h): &(String, String)| program.module_hashes.get(k) == Some(h);
        self.generated.iter().all(same) && self.inputs.fresh(resolver, &program.seen)
    }

    /// Loads module `m` as its own root and keeps the row of each function an
    /// importer takes as given, the module's own and those of each module its
    /// generator imports wrote.
    ///
    /// # Errors
    ///
    /// The own load's refusals, or an internal error where a file it read
    /// cannot be read back.
    fn written(
        m: &str,
        opts: &LoadOptions,
        resolver: &dyn ModuleResolver,
        engine: Option<&GenEngine>,
    ) -> Result<Written, Vec<Diagnostic>> {
        let _p = vyrn_frontend::prof::phase("std rows: write");
        let unread = || vec![missing("its inputs", m)];
        let text = resolver.read(m).map_err(|_| unread())?;
        let session = Session::rows_writer();
        let own = loader::rows_writer(opts, m, session.clone());
        let (loaded, _) = vyrn_frontend::movecheck::emitting_nothing(|| {
            crate::pipeline::load_warned(&text, m, &own, resolver, engine)
        });
        // The own load's root is `m`, which the importer's diagnostics name.
        let in_m = |ds: Vec<Diagnostic>| -> Vec<Diagnostic> {
            let file = |d: Diagnostic| match d.file {
                None => d.in_file(Some(m.to_string())),
                Some(_) => d,
            };
            ds.into_iter().map(file).collect()
        };
        let (program, world) = loaded.map_err(in_m)?;
        let mut judged = session.take_judgments();
        let root = program.spellings.root.as_str();
        // The module a function the entry holds is in: the root, or one its
        // generator import wrote.
        fn home<'a>(f: &'a vyrn_frontend::ast::Function, root: &'a str) -> Option<&'a str> {
            let k = f.module.as_deref().unwrap_or(root);
            (k == root || loader::generated_importer(k) == Some(root)).then_some(k)
        }
        let fenced = vyrn_frontend::checker::fenced(&program, &world.ownership.record);
        // An instance is the program's own, so a stored call names its function alone.
        let stored = |mut judgment: Judgment, fenced: &Fenced| {
            let calls = judgment.frames.iter_mut().flat_map(|f| &mut f.calls);
            calls.for_each(|c| c.instance = None);
            Stored {
                judgment,
                fenced: fenced.clone(),
            }
        };
        let mut rows = BTreeMap::new();
        let mut closed = Vec::new();
        // A program adds cases to an `any P`, whose members and releases the
        // module's bodies then run, so where the module reaches one none is closed.
        let held =
            (program.type_decls.iter()).any(|d| vyrn_frontend::any::protocol(&d.name).is_some());
        for (i, f) in (0..).zip(&program.functions) {
            let Some(k) = home(f, root).filter(|_| loader::is_given(f)) else {
                continue;
            };
            let at = program.source_id(vyrn_frontend::ast::SourceBody::Fn(i));
            if !held && world.state_use(at).is_some_and(|u| !u.opens) {
                closed.push((k.to_string(), row_name(&program, &f.name).into_owned()));
            }
            let hash = program.module_hashes.get(k).map_or("", String::as_str);
            let key = (k.to_string(), hash.to_string(), f.name.to_string());
            let (Some(judgment), Some(fenced)) = (judged.remove(&key), fenced.get(f.name.as_str()))
            else {
                continue;
            };
            let written = row_name(&program, &f.name).into_owned();
            rows.entry(k.to_string())
                .or_insert_with(BTreeMap::new)
                .insert(written, stored(judgment, fenced));
        }
        let mut instances = Vec::new();
        let by_name = crate::by_name(&program);
        let mut calls: Vec<StoredCall> = (rows.values().flat_map(BTreeMap::values))
            .flat_map(|s: &Stored| s.judgment.calls.iter().cloned())
            .collect();
        let mut met = std::collections::HashSet::new();
        while let Some((callee, subst)) = calls.pop() {
            let Some((_, f)) = by_name.get(callee.as_str()).copied() else {
                continue;
            };
            if !loader::is_given_generic(f, &row_name(&program, &f.name)) {
                continue;
            }
            let k = f.module.as_deref().unwrap_or(root);
            // The importer has no body to build where the row is missing.
            let none = |args: &[Bound]| vec![missing(&crate::spell(&f.name, args), k)];
            let args: Option<Vec<Bound>> = (f.type_params.iter())
                .map(|p| Some(subst.iter().find(|(n, _)| *n == p.name)?.1.clone()))
                .collect();
            let args = args.ok_or_else(|| none(&[]))?;
            let fenced = fenced.get(f.name.as_str()).ok_or_else(|| none(&args))?;
            // An importer has no body to tell which constants one instance
            // serves, so it asks by the arguments the call has.
            if !met.insert((callee, args.clone())) {
                continue;
            }
            let mut shared = args.clone();
            crate::share(&world.ownership.record, &program, f, &mut shared);
            let hash = program.module_hashes.get(k).map_or("", String::as_str);
            let key = (
                k.to_string(),
                hash.to_string(),
                crate::spell(&f.name, &shared),
            );
            let judgment = judged.get(&key).cloned().ok_or_else(|| none(&args))?;
            calls.extend(judgment.calls.iter().cloned());
            instances.push((f.name.to_string(), args, stored(judgment, fenced)));
        }
        let record = &world.ownership.record.stored;
        // A module on the writers' stack is checked here too, and has an entry of its own:
        // a source of it would make this entry depend on which load came first.
        let ours = |here: &Option<Name>| {
            (here.as_deref()).is_none_or(|k| loader::generated_importer(k) == Some(root))
        };
        let sources = record.every_source().filter(|s| ours(&s.here));
        let mut sources: Vec<StoredSource> = sources.cloned().collect();
        sources.iter_mut().for_each(|s| s.here = None);
        once_each(&mut sources);
        let entered = world.ownership.record.entered.iter();
        let mut entered: Vec<any::Entry> = entered
            .filter(|(here, _)| ours(here))
            .map(|(_, e)| e.clone())
            .collect();
        entered.sort_by_cached_key(|e| format!("{e:?}"));
        entered.dedup();
        // Every name the rows and sources hold that a declaration answers to.
        let decl = |n: &str| -> Option<(String, String)> {
            let full = vyrn_frontend::ast::full_name(n).unwrap_or(n);
            if let Some((w, m)) = program.spellings.decls.get(full) {
                return Some((w.clone() + &n[full.len()..], m.clone()));
            }
            let module = (program
                .functions
                .iter()
                .map(|f| (f.name.as_str(), &f.module)))
            .chain(
                program
                    .type_decls
                    .iter()
                    .map(|t| (t.name.as_str(), &t.module)),
            )
            .chain(program.globals.iter().map(|g| (g.name.as_str(), &g.module)))
            .find(|(name, _)| *name == n)?
            .1;
            Some((n.to_string(), module.as_deref().unwrap_or(root).to_string()))
        };
        let mut homes = BTreeMap::new();
        let mut note = |n: &mut dyn Spelt| {
            let n = n.text();
            if !homes.contains_key(n) {
                if let Some(d) = decl(n) {
                    homes.insert(n.to_string(), d);
                }
            }
        };
        for s in rows.values_mut().flat_map(|r| r.values_mut()) {
            each_name(s, &mut note);
        }
        for (f, args, s) in &mut instances {
            note(f);
            let types = args.iter_mut().filter_map(Bound::ty_mut);
            types.for_each(|t| type_names(t, &mut note));
            each_name(s, &mut note);
        }
        for s in &mut sources {
            source_names(s, &mut note);
        }
        for (p, ty) in &mut entered {
            note(p);
            type_names(ty, &mut note);
        }
        // A generated module has no file; the program that reads the entry
        // holds it again, under the same key.
        let (generated, files): (Vec<_>, Vec<_>) = (program.module_hashes.iter())
            .partition(|(k, _)| loader::generated_importer(k).is_some());
        let generated = (generated.into_iter())
            .map(|(k, h)| (k.clone(), h.clone()))
            .collect();
        let files = (files.into_iter().map(|(k, _)| k.clone())).chain([root.to_string()]);
        let inputs = Inputs::now(files, resolver).ok_or_else(unread)?;
        Ok(Written {
            inputs,
            generated,
            homes,
            rows,
            instances,
            sources,
            entered,
            closed,
        })
    }

    /// Reads the entry `text` stored under `key`; `None` for a foreign,
    /// damaged or other-format entry.
    fn read(key: &str, mut text: String) -> Option<Entry> {
        let (head, body) = text.split_once('\n')?;
        let tag = head.strip_prefix(TAG)?.strip_prefix(' ')?;
        if loader::gen_cache_tag(key, body.as_bytes()) != tag {
            return None;
        }
        let head = head.len() + 1;
        text.replace_range(..head, "");
        Entry::parse(text)
    }

    /// Indexes the text [`Written::encode`] wrote and decodes all of it but the
    /// homes and the rows; `None` where it does not hold that shape.
    fn parse(text: String) -> Option<Entry> {
        let mut cur = Cursor { text: &text, at: 0 };
        let inputs = Inputs::read(&mut || cur.line())?;
        let mut d = Dec {
            text: &text,
            at: cur.at,
            names: &[],
        };
        let names: Vec<_> = d.list(|d| {
            Some(Slot {
                at: d.bytes()?,
                shared: std::sync::OnceLock::new(),
            })
        })?;
        let mut d = Dec { names: &names, ..d };
        let generated = d.list(|d| Some((d.s()?, d.s()?)))?;
        let homes = d.list(|d| Some([d.id()?, d.id()?, d.id()?]))?;
        let rows: Vec<_> = d.list(|d| Some((d.id()?, d.id()?, d.bytes()?)))?;
        let instances = d.list(|d| Some((d.id()?, d.bytes()?)))?;
        let sources = d.list(Dec::source)?;
        let entered = d.list(|d| Some((d.s()?, d.ty()?)))?;
        let end = d.at;
        let key = |(m, n, _): &(usize, usize, Range<usize>)| {
            (&text[names[*m].at.clone()], &text[names[*n].at.clone()])
        };
        let sorted = rows.windows(2).all(|w| key(&w[0]) < key(&w[1]));
        (sorted && end == text.len()).then_some(Entry {
            inputs,
            generated,
            names,
            homes,
            rows,
            instances,
            sources,
            entered,
            text,
        })
    }

    /// The name at index `i`, which [`Entry::parse`] checked is one.
    fn name(&self, i: usize) -> &str {
        &self.text[self.names[i].at.clone()]
    }

    /// Each home: a name the rows hold, and the written name and module key
    /// of the declaration it names in the own load.
    fn homes(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        (self.homes.iter()).map(|[n, w, m]| (self.name(*n), self.name(*w), self.name(*m)))
    }

    /// The row of the function written `name` in module `m`, decoded; `None`
    /// where the entry holds none. A `shared` name spelt `name`, the
    /// program's own, is the copy the row's frames take.
    fn row(&self, m: &str, name: &str, shared: Option<&Name>) -> Option<Stored> {
        let i = (self.rows)
            .binary_search_by(|(rm, rn, _)| (self.name(*rm), self.name(*rn)).cmp(&(m, name)))
            .ok()?;
        let (_, rn, r) = &self.rows[i];
        if let Some(n) = shared.filter(|n| n.as_str() == name) {
            let _ = self.names[*rn].shared.set(n.clone());
        }
        let mut d = Dec {
            text: &self.text[..r.end],
            at: r.start,
            names: &self.names,
        };
        let s = d.row()?;
        (d.at == r.end).then_some(s)
    }

    /// Each instance the entry holds of the generic written `name` in module
    /// `m`: its type arguments and its row, decoded.
    fn instances<'e>(
        &'e self,
        m: &'e str,
        name: &'e str,
    ) -> impl Iterator<Item = (Vec<Bound>, Stored)> + 'e {
        let of = (self.homes()).find(|(_, w, k)| (*w, *k) == (name, m));
        let of = of.map(|(own, ..)| own);
        (self.instances.iter())
            .filter(move |(f, _)| of == Some(self.name(*f)))
            .filter_map(|(_, r)| {
                let mut d = Dec {
                    text: &self.text[..r.end],
                    at: r.start,
                    names: &self.names,
                };
                let args = d.list(|d| d.arg().map(Bound::from))?;
                let s = d.row()?;
                (d.at == r.end).then_some((args, s))
            })
    }
}

/// Keeps the first of each run of equal sources, in their order.
fn once_each(sources: &mut Vec<StoredSource>) {
    let keep: Vec<bool> = {
        let mut seen = std::collections::HashSet::new();
        sources.iter().map(|s| seen.insert(s)).collect()
    };
    let mut keep = keep.into_iter();
    sources.retain(|_| keep.next().unwrap_or(false));
}

const N_LEAVES: usize = 7;

/// The types an entry codes as their tag alone, the tag being the index.
const LEAVES: [Type; N_LEAVES] = [
    Type::Int,
    Type::Float,
    Type::Float32,
    Type::Bool,
    Type::Unit,
    Type::Never,
    Type::PROP,
];

/// The tags of the other types an entry holds, after [`LEAVES`].
const INT_N: usize = N_LEAVES;
const CONST_INT: usize = INT_N + 1;
const NAMED: usize = INT_N + 2;
const PARAM: usize = INT_N + 3;
const APP: usize = INT_N + 4;
const UNION: usize = INT_N + 5;
const FN: usize = INT_N + 6;
const RECORD: usize = INT_N + 7;
const ENUM: usize = INT_N + 8;
const ARRAY_N: usize = INT_N + 9;
const SMALL: usize = INT_N + 10;
const ARRAY: usize = INT_N + 11;
const STREAM: usize = INT_N + 12;
const LAZY: usize = INT_N + 13;
const ELEM: usize = INT_N + 14;
const MAP: usize = INT_N + 15;
const TASK: usize = INT_N + 16;
const CONST_PARAM: usize = INT_N + 17;
const CONST_BOOL: usize = INT_N + 18;
const CONST_VARIANT: usize = INT_N + 19;
const ORDER: usize = INT_N + 20;
/// A [`RECORD`] whose fields are placed.
const PLACED: usize = INT_N + 21;

/// One bit per effect of `set`, at its place in [`Effect::ALL`].
fn mask_of(set: Effects) -> usize {
    set.iter().fold(0, |m, a| m | 1 << a as usize)
}

/// The set [`mask_of`] coded as `mask`.
fn set_of(mask: usize) -> Effects {
    (Effect::ALL.into_iter())
        .filter(|e| mask >> *e as usize & 1 == 1)
        .fold(Effects::PURE, Effects::with)
}

/// The code of a call's mark, whether it passes a function value and whether
/// it binds an owned result.
fn mark_code(c: &Call) -> usize {
    let mark = match c.mark {
        Mark::None => 0,
        Mark::Await => 1,
        Mark::Fork => 2,
        Mark::AwaitBound => 3,
    };
    mark * 4 + usize::from(c.passes) * 2 + usize::from(c.born)
}

/// The mark, the passed value and the owned result [`mark_code`] coded as
/// `code`.
fn mark_of(code: usize) -> (Mark, bool, bool) {
    let mark = match code / 4 {
        0 => Mark::None,
        1 => Mark::Await,
        2 => Mark::Fork,
        _ => Mark::AwaitBound,
    };
    (mark, code & 2 != 0, code & 1 != 0)
}

impl Written {
    /// The entry's text after its tag line: [`Inputs::render`]'s lines, then
    /// the coded part ([`Enc`]): the name table, the generated modules, the
    /// homes, each row after its length, each source and what enters an `any P`.
    fn encode(&self) -> String {
        let mut e = Enc::default();
        e.list(self.generated.iter(), |e, (k, h)| {
            e.s(k);
            e.s(h);
        });
        e.list(self.homes.iter(), |e, (n, (w, m))| {
            e.s(n);
            e.s(w);
            e.s(m);
        });
        let rows = (self.rows.iter()).flat_map(|(m, r)| r.iter().map(move |(n, s)| (m, n, s)));
        e.u(rows.clone().count());
        for (module, name, s) in rows {
            e.s(module);
            e.s(name);
            e.sized(|e| e.row(s));
        }
        e.list(self.instances.iter(), |e, (f, args, s)| {
            e.s(f);
            e.sized(|e| {
                e.list(args.iter(), Enc::bound);
                e.row(s);
            });
        });
        e.list(self.sources.iter(), Enc::source);
        e.list(self.entered.iter(), |e, (p, ty)| {
            e.s(p);
            e.ty(ty);
        });
        let mut out = String::new();
        self.inputs.render(&mut out);
        let mut table = Enc::default();
        table.list(e.names.iter(), |t, n| {
            t.u(n.len());
            t.out.push_str(n);
        });
        out.push_str(&table.out);
        out.push_str(&e.out);
        out
    }
}

/// Writes an entry's coded part. Each count, index and tag is a varint of
/// ASCII bytes, six bits each and 0x40 where another follows, so the entry
/// stays the UTF-8 text the cache stores; each name is an index into one
/// table, in first-use order.
#[derive(Default)]
struct Enc<'a> {
    out: String,
    ids: HashMap<&'a str, usize>,
    names: Vec<&'a str>,
}

impl<'a> Enc<'a> {
    fn u(&mut self, mut v: usize) {
        while v >= 0x40 {
            self.out.push(char::from(0x40 | (v & 0x3f) as u8));
            v >>= 6;
        }
        self.out.push(char::from(v as u8));
    }

    /// What `f` writes, after its length in bytes.
    fn sized(&mut self, f: impl FnOnce(&mut Self)) {
        let outer = std::mem::take(&mut self.out);
        f(self);
        let body = std::mem::replace(&mut self.out, outer);
        self.u(body.len());
        self.out.push_str(&body);
    }

    /// A count, then each item.
    fn list<T>(
        &mut self,
        items: impl ExactSizeIterator<Item = T>,
        mut f: impl FnMut(&mut Self, T),
    ) {
        self.u(items.len());
        items.for_each(|t| f(self, t));
    }

    fn s(&mut self, s: &'a str) {
        let next = self.names.len();
        let id = *self.ids.entry(s).or_insert(next);
        if id == next {
            self.names.push(s);
        }
        self.u(id);
    }

    fn opt(&mut self, s: Option<&'a str>) {
        self.list(s.into_iter(), Enc::s);
    }

    fn tys(&mut self, ts: &'a [Type]) {
        self.list(ts.iter(), Enc::ty);
    }

    /// A type argument: a type, or a const under its own tag.
    ///
    /// # Panics
    ///
    /// On const arithmetic: only a generic signature holds it, and a generic
    /// function has no stored row.
    fn arg(&mut self, a: &'a Arg) {
        match a {
            Arg::Type(t) => self.ty(t),
            Arg::Const(n) => self.constant(n),
            Arg::Bool(b) => self.flag(*b),
            Arg::Variant(e, v) => self.variant(e, v),
        }
    }

    /// [`Enc::arg`] over a binding.
    ///
    /// # Panics
    ///
    /// On a constructor: a non-generic std body solves none.
    fn bound(&mut self, b: &'a Bound) {
        match b {
            Bound::Type(t) => self.ty(t),
            Bound::Const(n) => self.constant(n),
            Bound::Bool(v) => self.flag(*v),
            Bound::Variant(e, v) => self.variant(e, v),
            Bound::Ctor(c) => panic!("a stored row holds no constructor: `{c}`"),
        }
    }

    fn flag(&mut self, b: bool) {
        self.u(CONST_BOOL);
        self.u(usize::from(b));
    }

    fn variant(&mut self, e: &'a str, v: &'a str) {
        self.u(CONST_VARIANT);
        self.s(e);
        self.s(v);
    }

    fn constant(&mut self, n: &'a Norm) {
        match (n.size(), n.as_param()) {
            (Some(n), _) => {
                self.u(CONST_INT);
                self.u(n);
            }
            (_, Some(p)) => {
                self.u(CONST_PARAM);
                self.s(p);
            }
            _ => panic!("a stored row holds no const arithmetic: `{n}`"),
        }
    }

    /// # Panics
    ///
    /// On a type no checked signature or row holds: a type-level operator the
    /// checker resolves (`Omit`, `Pick`, `Merge`, `Partial`), or an error type.
    fn ty(&mut self, t: &'a Type) {
        if let Some(i) = LEAVES.iter().position(|l| l == t) {
            return self.u(i);
        }
        match t {
            Type::IntN { bits, signed } => {
                self.u(INT_N);
                self.u(usize::from(*bits) * 2 + usize::from(*signed));
            }
            Type::Named(n) => {
                self.u(NAMED);
                self.s(n);
            }
            Type::Param(n) => {
                self.u(PARAM);
                self.s(n);
            }
            Type::App(Head::Decl(n), args) => {
                self.u(APP);
                self.s(n);
                self.list(args.iter(), Enc::arg);
            }
            Type::Union(ts) => {
                self.u(UNION);
                self.tys(ts);
            }
            Type::Fn(ps, r) => {
                self.u(FN);
                self.tys(ps);
                self.ty(r);
            }
            Type::Record(fs) => {
                self.u(match vyrn_frontend::foreign::is_placed(fs) {
                    true => PLACED,
                    false => RECORD,
                });
                self.list(fs.iter(), |e, f| {
                    e.s(&f.name);
                    e.ty(&f.ty);
                });
            }
            Type::Enum(vs) => {
                self.u(ENUM);
                self.list(vs.iter(), |e, v| {
                    e.s(&v.name);
                    e.tys(&v.payload);
                });
            }
            Type::App(Head::Intrinsic(k @ (Intrinsic::ArrayN | Intrinsic::BoundedArray)), _) => {
                let (_, b, n) = t
                    .as_inline()
                    .expect("an intrinsic of an element and a length");
                self.u(if *k == Intrinsic::ArrayN {
                    ARRAY_N
                } else {
                    SMALL
                });
                self.u(n);
                self.ty(b);
            }
            t @ Type::App(Head::Intrinsic(Intrinsic::Task), _) => {
                self.u(TASK);
                self.ty(t.task_of().expect("a task's result type"));
            }
            t @ Type::App(Head::Intrinsic(Intrinsic::Stream), _) => {
                self.u(STREAM);
                self.ty(t.stream_of().expect("a stream's element type"));
            }
            Type::Lazy(b) | Type::Elem(b) => {
                self.u(if matches!(t, Type::Lazy(_)) {
                    LAZY
                } else {
                    ELEM
                });
                self.ty(b);
            }
            ref arr_ty if let Some(b) = arr_ty.array_of() => {
                self.u(ARRAY);
                self.ty(b);
            }
            ref map_ty if let Some((k, v)) = map_ty.map_of() => {
                self.u(MAP);
                self.ty(k);
                self.ty(v);
            }
            Type::Order(o) => {
                self.u(ORDER);
                self.ty(o.elem());
                self.list(o.keys().iter(), |e, k| {
                    e.u(usize::from(k.desc));
                    match &k.leaf {
                        Leaf::Value => e.u(0),
                        Leaf::Field(f) => {
                            e.u(1);
                            e.s(f);
                        }
                        Leaf::Param(i) => {
                            e.u(2);
                            e.u(*i);
                        }
                    }
                });
                self.tys(o.params());
            }
            other => panic!("a stored row holds the type `{other:?}`"),
        }
    }

    fn row(&mut self, s: &'a Stored) {
        let j = &s.judgment;
        self.list(j.frames.iter().zip(&j.state), |e, (f, state)| {
            e.s(&f.name);
            e.u(mask_of(f.own));
            e.list(f.state.iter(), |e, (g, stored)| {
                e.s(g);
                e.u(usize::from(*stored));
            });
            e.list(f.lambdas.iter(), |e, l| e.u(*l));
            e.list(f.calls.iter(), |e, c| {
                e.s(&c.callee);
                e.u(c.line);
                e.u(mark_code(c));
                e.list(c.through.iter(), Enc::ty);
                e.list(c.most.iter(), |e, m| e.u(mask_of(*m)));
                e.list(c.lends.iter(), |e, g| e.s(g));
                e.list(c.part.iter(), |e, r| {
                    e.u(usize::from(r.walk == Walk::Copy));
                    e.u(usize::from(r.captured));
                    e.list(r.value.iter(), Enc::ty);
                });
            });
            e.list(f.bounds.iter(), |e, b| {
                e.s(&b.callee);
                e.s(&b.param);
                e.u(b.line);
                e.u(mask_of(b.most));
                match &b.given {
                    effects::Given::Fn(n) => {
                        e.u(0);
                        e.s(n);
                    }
                    effects::Given::Lambda(n) => {
                        e.u(1);
                        e.s(n);
                    }
                    effects::Given::Value(t) => {
                        e.u(2);
                        e.ty(t);
                    }
                    effects::Given::Within(m) => {
                        e.u(3);
                        e.u(mask_of(*m));
                    }
                }
            });
            e.list(f.bounded.iter(), |e, l| {
                e.u(match l.rows {
                    effects::Rows::Turn => 0,
                    effects::Rows::Else => 1,
                    effects::Rows::Lane => 2,
                });
                e.u(l.line);
                e.u(mask_of(l.own));
                e.list(l.state.iter(), |e, g| e.s(g));
                e.list(l.calls.iter(), |e, c| e.u(*c));
            });
            e.list(f.held.iter(), |e, h| {
                e.u(usize::from(h.function));
                e.u(usize::from(h.late));
                e.list(h.into.iter(), |e, (call, slot)| {
                    let (kind, at) = match *slot {
                        effects::Slot::At(i) => (0, i),
                        effects::Slot::Value(i) => (1, i),
                        effects::Slot::Function(i) => (2, i),
                    };
                    [*call, kind, at].into_iter().for_each(|n| e.u(n));
                });
            });
            e.list(f.kept.iter(), |e, k| {
                e.u(k.function);
                e.u(usize::from(k.own));
                e.list(k.into.iter(), |e, h| {
                    e.u(h.call);
                    e.u(h.function);
                    e.u(usize::from(h.wrapped));
                });
            });
            e.list(f.lent.iter(), |e, l| {
                e.u(l.call);
                e.u(l.function);
                e.ty(&l.ty);
            });
            e.list(state.iter(), |e, c| {
                e.s(&c.callee);
                e.list(c.stores.iter(), |e, g| e.s(g));
                e.list(c.own.iter(), |e, g| e.s(g));
                e.list(c.held.iter(), |e, held| {
                    e.list(held.iter(), |e, (function, late)| {
                        e.u(usize::from(*function));
                        e.u(usize::from(*late));
                    });
                });
            });
        });
        self.list(j.summary.iter(), |e, fact| {
            e.s(&fact.word.0);
            e.ty(&fact.order);
        });
        self.list(j.calls.iter(), |e, (c, subst)| {
            e.s(c);
            e.list(subst.iter(), |e, (p, a)| {
                e.s(p);
                e.bound(a);
            });
        });
        self.opt(s.fenced.impure.as_deref());
        self.list(s.fenced.state.iter(), |e, g| e.s(g));
        self.list(s.fenced.calls.iter(), |e, c| e.s(c));
    }

    fn source(&mut self, s: &'a StoredSource) {
        self.ty(&s.sig);
        self.opt(s.named.as_deref());
        self.list(s.lambda.iter(), |e, l| {
            e.s(&l.defined_in);
            e.u(l.line);
            e.u(l.col);
        });
    }
}

/// Reads what [`Enc`] wrote, from `at` in `text`. Every read is bounded by
/// `text`, so a truncated or damaged entry reads as `None`.
struct Dec<'t> {
    text: &'t str,
    at: usize,
    names: &'t [Slot],
}

/// A name an [`Entry`] holds: its bytes in the entry's text, and the one
/// [`Name`] every row of the entry that decodes it shares.
struct Slot {
    at: Range<usize>,
    shared: std::sync::OnceLock<Name>,
}

impl<'t> Dec<'t> {
    fn u(&mut self) -> Option<usize> {
        let (mut v, mut shift) = (0usize, 0u32);
        loop {
            let b = *self.text.as_bytes().get(self.at)?;
            self.at += 1;
            if b >= 0x80 || shift >= usize::BITS {
                return None;
            }
            v |= usize::from(b & 0x3f) << shift;
            if b & 0x40 == 0 {
                return Some(v);
            }
            shift += 6;
        }
    }

    /// A count ([`Dec::n`]), then that many items.
    fn list<T, C: FromIterator<T>>(
        &mut self,
        mut f: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<C> {
        (0..self.n()?).map(|_| f(self)).collect()
    }

    /// A count of items each at least one byte long, so no more than the
    /// bytes left.
    fn n(&mut self) -> Option<usize> {
        let n = self.u()?;
        (n <= self.text.len() - self.at).then_some(n)
    }

    /// A length, then that many bytes of whole characters: their range.
    fn bytes(&mut self) -> Option<Range<usize>> {
        let n = self.u()?;
        let r = self.at..self.at.checked_add(n)?;
        self.text.get(r.clone())?;
        self.at = r.end;
        Some(r)
    }

    fn id(&mut self) -> Option<usize> {
        let i = self.u()?;
        (i < self.names.len()).then_some(i)
    }

    fn s(&mut self) -> Option<String> {
        let r = self.names.get(self.u()?)?;
        Some(self.text.get(r.at.clone())?.to_string())
    }

    /// [`Dec::s`] as the entry's one copy of the name.
    fn name(&mut self) -> Option<Name> {
        let slot = self.names.get(self.u()?)?;
        let text = self.text.get(slot.at.clone())?;
        Some(slot.shared.get_or_init(|| text.into()).clone())
    }

    /// What [`Enc`] wrote as a list of none or one.
    fn opt<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<Option<T>> {
        match self.u()? {
            0 => Some(None),
            1 => f(self).map(Some),
            _ => None,
        }
    }

    fn tys(&mut self) -> Option<Vec<Type>> {
        self.list(Dec::ty)
    }

    fn boxed(&mut self) -> Option<Box<Type>> {
        self.ty().map(Box::new)
    }

    fn ty(&mut self) -> Option<Type> {
        let tag = self.u()?;
        self.tagged(tag)
    }

    fn arg(&mut self) -> Option<Arg> {
        match self.u()? {
            CONST_INT => Some(Arg::Const(Norm::lit(self.u()? as i128))),
            CONST_PARAM => Some(Arg::Const(Norm::param(self.s()?))),
            CONST_BOOL => Some(Arg::Bool(self.u()? == 1)),
            CONST_VARIANT => Some(Arg::Variant(self.s()?, self.s()?)),
            tag => self.tagged(tag).map(Arg::Type),
        }
    }

    /// The type whose tag was read.
    fn tagged(&mut self, tag: usize) -> Option<Type> {
        if let Some(t) = LEAVES.get(tag) {
            return Some(t.clone());
        }
        Some(match tag {
            INT_N => {
                let v = self.u()?;
                Type::IntN {
                    bits: u8::try_from(v / 2).ok()?,
                    signed: v % 2 == 1,
                }
            }
            NAMED => Type::Named(self.name()?),
            PARAM => Type::Param(self.name()?),
            APP => Type::App(Head::Decl(self.name()?), self.list(Dec::arg)?),
            UNION => Type::Union(self.tys()?),
            FN => Type::Fn(self.tys()?, self.boxed()?),
            tag @ (RECORD | PLACED) => Type::Record(self.list(|d| {
                Some(vyrn_frontend::ast::Field {
                    name: d.s()?,
                    ty: d.ty()?,
                    placed: tag == PLACED,
                })
            })?),
            ENUM => Type::Enum(self.list(|d| {
                let name = d.s()?;
                let payload = d.tys()?;
                Some(vyrn_frontend::ast::EnumVariant { name, payload })
            })?),
            ARRAY_N => {
                let n = self.u()?;
                Type::inline(Intrinsic::ArrayN, self.ty()?, n)
            }
            SMALL => {
                let n = self.u()?;
                Type::inline(Intrinsic::BoundedArray, self.ty()?, n)
            }
            ARRAY => Type::array(self.ty()?),
            STREAM => Type::stream(self.ty()?),
            TASK => Type::task(self.ty()?),
            LAZY => Type::Lazy(self.boxed()?),
            ELEM => Type::Elem(self.boxed()?),
            MAP => Type::map(self.ty()?, self.ty()?),
            ORDER => {
                let elem = self.ty()?;
                let keys = self.list(|d| {
                    let desc = d.u()? == 1;
                    let leaf = match d.u()? {
                        0 => Leaf::Value,
                        1 => Leaf::Field(d.s()?),
                        2 => Leaf::Param(d.u()?),
                        _ => return None,
                    };
                    Some(Key { leaf, desc })
                })?;
                Type::Order(Box::new(Order::stored(elem, keys, self.tys()?)?))
            }
            _ => return None,
        })
    }

    fn call(&mut self) -> Option<Call> {
        let callee = self.name()?;
        let line = self.u()?;
        let (mark, passes, born) = mark_of(self.u()?);
        Some(Call {
            callee,
            instance: None,
            through: self.opt(Dec::ty)?,
            most: self.opt(Dec::u)?.map(set_of),
            line,
            born,
            passes,
            mark,
            lends: self.list(Dec::name)?,
            part: self.opt(|d| {
                Some(effects::Part {
                    walk: match d.u()? {
                        0 => Walk::Release,
                        _ => Walk::Copy,
                    },
                    captured: d.u()? != 0,
                    value: d.opt(Dec::ty)?,
                })
            })?,
        })
    }

    fn bound_fn(&mut self) -> Option<effects::Bound> {
        Some(effects::Bound {
            callee: self.name()?,
            param: self.name()?,
            line: self.u()?,
            most: set_of(self.u()?),
            given: match self.u()? {
                0 => effects::Given::Fn(self.name()?),
                1 => effects::Given::Lambda(self.name()?),
                2 => effects::Given::Value(self.ty()?),
                3 => effects::Given::Within(set_of(self.u()?)),
                _ => return None,
            },
        })
    }

    fn frame(&mut self) -> Option<(Walked, vyrn_frontend::own::StateRow)> {
        let name = self.name()?;
        let own = set_of(self.u()?);
        let walked = Walked {
            name,
            own,
            state: self.list(|d| Some((d.name()?, d.u()? != 0)))?,
            lambdas: self.list(Dec::u)?,
            calls: self.list(Dec::call)?,
            bounds: self.list(Dec::bound_fn)?,
            bounded: self.list(|d| {
                Some(effects::Bounded {
                    rows: match d.u()? {
                        0 => effects::Rows::Turn,
                        1 => effects::Rows::Else,
                        2 => effects::Rows::Lane,
                        _ => return None,
                    },
                    line: d.u()?,
                    own: set_of(d.u()?),
                    state: d.list(Dec::name)?,
                    calls: d.list(Dec::u)?,
                })
            })?,
            held: self.list(|d| {
                Some(effects::Held {
                    function: d.u()? != 0,
                    late: d.u()? != 0,
                    into: d.list(|d| {
                        let (call, kind, at) = (d.u()?, d.u()?, d.u()?);
                        Some((
                            call,
                            match kind {
                                0 => effects::Slot::At(at),
                                1 => effects::Slot::Value(at),
                                2 => effects::Slot::Function(at),
                                _ => return None,
                            },
                        ))
                    })?,
                })
            })?,
            kept: self.list(|d| {
                Some(effects::Kept {
                    function: d.u()?,
                    own: d.u()? != 0,
                    into: d.list(|d| {
                        Some(effects::Handed {
                            call: d.u()?,
                            function: d.u()?,
                            wrapped: d.u()? != 0,
                        })
                    })?,
                })
            })?,
            lent: self.list(|d| {
                Some(effects::Lent {
                    call: d.u()?,
                    function: d.u()?,
                    ty: d.ty()?,
                })
            })?,
        };
        let answer = self.list(|d| {
            Some(vyrn_frontend::own::StateCall {
                callee: d.name()?,
                stores: d.list(Dec::name)?,
                own: d.list(Dec::name)?,
                held: d.opt(|d| d.list(|d| Some((d.u()? != 0, d.u()? != 0))))?,
            })
        })?;
        Some((walked, answer))
    }

    fn row(&mut self) -> Option<Stored> {
        let n = self.n()?;
        let (mut frames, mut state) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for _ in 0..n {
            let (walked, answer) = self.frame()?;
            frames.push(walked);
            state.push(answer);
        }
        let summary = self.list(|d| {
            let word = Word(d.s()?);
            Some(Fact {
                word,
                order: d.ty()?,
            })
        })?;
        let calls =
            self.list(|d| Some((d.name()?, d.list(|d| Some((d.s()?, d.arg()?.into())))?)))?;
        let judgment = Judgment {
            verdict: Vec::new(),
            frames,
            state,
            summary,
            // Not stored: a function of std that hands keys on states so.
            carries: Vec::new(),
            calls,
        };
        let fenced = Fenced {
            impure: self.opt(Dec::s)?,
            state: self.list(Dec::name)?,
            calls: self.list(Dec::name)?,
        };
        Some(Stored { judgment, fenced })
    }

    fn source(&mut self) -> Option<StoredSource> {
        let sig = self.ty()?;
        let named = self.opt(Dec::s)?;
        let lambda = self.opt(|d| {
            Some(StoredLambda {
                defined_in: d.s()?,
                line: d.u()?,
                col: d.u()?,
            })
        })?;
        Some(StoredSource {
            here: None,
            sig,
            named,
            lambda,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key of std module `name`: the std directory beside this crate,
    /// slash-separated as module keys are, and the file.
    fn key(name: &str) -> String {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
        let dir = std::fs::canonicalize(dir).expect("std");
        let dir = dir.to_string_lossy().replace('\\', "/");
        format!("{}/{name}", dir.strip_prefix("//?/").unwrap_or(&dir))
    }

    /// What [`Entry::written`] keeps of std module `m`, loaded without a
    /// generator engine.
    fn own(m: &str) -> Result<Written, Vec<Diagnostic>> {
        let std = key("");
        let opts = LoadOptions {
            std_root: Some(std.trim_end_matches('/').to_string()),
            ..LoadOptions::default()
        };
        // The own load recurses as deep as the driver's, which runs it on a
        // deep stack.
        std::thread::scope(|scope| {
            (std::thread::Builder::new().stack_size(vyrn_frontend::trap::DEEP_STACK_BYTES))
                .spawn_scoped(scope, || {
                    Entry::written(m, &opts, &loader::DiskResolver, None)
                })
                .expect("spawn the own load")
                .join()
                .expect("the own load returns")
        })
    }

    /// The callee of each call of each frame of the row of `name` in std
    /// module `m`.
    fn row_calls(m: &str, name: &str) -> Vec<String> {
        let k = key(m);
        let w = own(&k).expect("the module writes its rows");
        let frames = &w.rows[&k][name].judgment.frames;
        (frames.iter().flat_map(|f| &f.calls))
            .map(|c| c.callee.to_string())
            .collect()
    }

    /// The own load expands a projection as an importer's does: `std/stream`'s
    /// `cells[h]` reads through `std/collections/slots`' `at`, which checks the handle is
    /// alive.
    #[test]
    fn a_stored_row_judges_a_projection_as_the_importer_runs_it() {
        let calls = row_calls("stream.vyrn", "cursorGet");
        assert!(
            calls.iter().any(|c| c == "Slots.alive"),
            "cursorGet calls {calls:?}"
        );
    }

    /// The own load names its sites as an importer's does: the runtime's
    /// `panic` is its fixed trap, never stamped with a site.
    #[test]
    fn a_stored_row_names_its_sites_as_the_importer_does() {
        let calls = row_calls("runtime.vyrn", "arenaAlloc");
        assert!(
            calls.iter().any(|c| c == "panic"),
            "arenaAlloc calls {calls:?}"
        );
        assert!(
            !calls.iter().any(|c| c.contains("panicAt")),
            "arenaAlloc calls {calls:?}"
        );
    }

    /// `sha256` calls `hashed` at `Sha256`, whose hidden constant one body serves
    /// for every hash: an importer, which has no body, asks by the block it is.
    #[test]
    fn a_stored_row_brings_the_instances_its_body_calls() {
        let w = own(&key("crypto.vyrn")).expect("std/crypto writes its rows");
        let hashed = |(f, args, _): &(String, Vec<Bound>, Stored)| {
            let args: Vec<String> = args.iter().map(Bound::to_string).collect();
            f.ends_with("hashed") && args.len() == 2 && args[1] == "64"
        };
        let of: Vec<&String> = w.instances.iter().map(|(f, ..)| f).collect();
        assert!(w.instances.iter().any(hashed), "the entry holds {of:?}");
    }

    #[test]
    fn every_std_module_s_rows_decode_to_the_rows_written() {
        let dir = key("");
        let modules = vyrn_frontend::laws::std_modules(std::path::Path::new(&dir));
        let keys: Vec<String> = (modules.expect("read std").into_iter())
            .filter(|(m, _)| !m.ends_with(".editor"))
            .map(|(m, _)| format!("{dir}{m}.vyrn"))
            .collect();
        let mut decoded = 0;
        for m in keys {
            // A module whose load runs a generator needs an engine.
            let Ok(w) = own(&m) else {
                continue;
            };
            decoded += 1;
            let e = Entry::parse(w.encode()).unwrap_or_else(|| panic!("{m} does not parse"));
            assert_eq!(e.generated, w.generated, "{m}");
            let homes: Vec<_> = (w.homes.iter())
                .map(|(n, (wr, md))| (n.as_str(), wr.as_str(), md.as_str()))
                .collect();
            assert_eq!(e.homes().collect::<Vec<_>>(), homes, "{m}");
            assert_eq!(e.sources, w.sources, "{m}");
            assert_eq!(e.entered, w.entered, "{m}");
            let rows = (w.rows.iter()).flat_map(|(k, r)| r.iter().map(move |(n, s)| (k, n, s)));
            assert_eq!(e.rows.len(), rows.clone().count(), "{m}");
            for (k, n, s) in rows {
                let back = e
                    .row(k, n, None)
                    .unwrap_or_else(|| panic!("{m}: no row {n}"));
                assert_eq!(
                    format!("{:?} {:?}", back.judgment, back.fenced),
                    format!("{:?} {:?}", s.judgment, s.fenced),
                    "{m}: row {n}"
                );
            }
            for (f, args, s) in &w.instances {
                let (written, module) = &w.homes[f];
                let back = (e.instances(module, written)).find(|(a, _)| a == args);
                let (_, back) = back.unwrap_or_else(|| panic!("{m}: no instance of {f}"));
                assert_eq!(
                    format!("{:?} {:?}", back.judgment, back.fenced),
                    format!("{:?} {:?}", s.judgment, s.fenced),
                    "{m}: an instance of {f}"
                );
            }
        }
        assert!(decoded >= 40, "{decoded} std modules wrote rows");
    }

    #[test]
    fn a_truncated_or_flipped_entry_reads_as_a_miss() {
        let m = key("task.vyrn");
        let body = own(&m).expect("std/task writes its rows").encode();
        let k = entry_key(&m, "test");
        let tag = loader::gen_cache_tag(&k, body.as_bytes());
        let text = format!("{TAG} {tag}\n{body}");
        assert!(Entry::read(&k, text.clone()).is_some());
        for cut in [text.len() - 1, text.len() / 2, tag.len()] {
            assert!(
                Entry::read(&k, text[..cut].to_string()).is_none(),
                "cut {cut}"
            );
        }
        let mut flipped = text.clone().into_bytes();
        flipped[text.len() - body.len() / 3] ^= 1;
        let flipped = String::from_utf8(flipped).expect("a flipped bit 0 keeps UTF-8");
        assert!(Entry::read(&k, flipped).is_none());
        // An entry no tag guards decodes each prefix without a panic.
        for cut in 0..body.len() {
            let prefix = body.get(..cut).and_then(|b| Entry::parse(b.to_string()));
            assert!(prefix.is_none(), "a prefix of {cut} bytes parsed");
        }
    }
}
