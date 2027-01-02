//! Per-body reuse for a host that rechecks per function: the editor, whose
//! [`crate::session::Session`] holds the cache. `vyrn check` opens no
//! [`Session`].
//!
//! The data. Per source body (a function, an `impl` projection, a `test`, a
//! `bench`), keyed by its text, an [`Entry`] holds what one check of that
//! text read and what it gave: its diagnostics, its record rows, its root
//! bindings, its stored-function-value facts, its `derive` sites and its read
//! rows. A read is a declaration by kind and name, or a name missed, with the
//! fingerprint of what the lookup answered ([`Session::answer`]).
//!
//! The rule. A body is checked again when no entry holds its text, or when
//! one of its reads answers differently in this check: a changed signature,
//! type, module-state type or variant, or a miss that a new declaration turns
//! into a hit. Otherwise the entry is replayed in the body's place, so the
//! check gives the output a check of every body gives, byte for byte. A
//! body's text counts its lines from its first, so a body an edit moved is
//! replayed with every line it holds moved ([`moved`]); one whose check gave
//! a diagnostic is checked again, because a sentence may name a line. Module
//! state, type declarations, contracts and protocols are checked on every
//! check.
//!
//! What no read row records, [`world`] fingerprints, and an entry answers
//! only under the same fingerprint: every protocol and contract, every union
//! of records and `impl` head, every projection body and the host. Another
//! module's text is no part of it: its bodies are keyed by what the linker
//! made of them, as the root's are, so an edit of one module checks the bodies
//! it changed and those that read a declaration it changed. The parts are
//! written without their positions and docs ([`unplaced`]): each
//! is checked on its own, so no body's result holds one of its lines, and no
//! check reads a doc. A rename apart of another module's declaration changes
//! a name its readers read, so their reads answer differently. A body whose
//! record rows name a node of another unit (an inlined projection's
//! expansion, numbered in [`crate::ast::NodeId::expansion_unit`]) is checked
//! on every check, for two reasons: a replay moves rows into the body's own
//! unit alone ([`in_unit`]), and the world writes a projection without
//! the lines its expansion keeps. No read row names a protocol
//! (`Checker::read` records functions, types and module state), so
//! what a body reads of a protocol or an `impl` is in the world.
//!
//! A body's typing reads the declarations and the module state, never what
//! an earlier body left on the checker: the typing workers take bodies in any
//! order and give one output (`tests/all/parallel.rs`). So a replayed body leaves
//! the next body's typing as it was. Function bodies are replayed or queued
//! for the workers on the loading thread ([`Checker::replayed`]), and the
//! merge stores each typed one ([`Checker::store`]); projection, test and
//! bench bodies take [`Checker::body`].
//!
//! A key or a fingerprint is 64 bits of SipHash; a collision between two
//! bodies' keys would replay the other body's result.

use crate::hash::{QuickMap, QuickSet};
use std::cell::RefCell;
use std::fmt::Write as _;
use std::hash::{Hash as _, Hasher as _};
use std::sync::Mutex;

use crate::ast::{
    unplaced, DeclId, DeclKind, Function, GlobalDecl, Key, NamedBlock, Param, Program, ScopeId,
    TypeDecl, Unplaced,
};
use crate::ast::{Name, SourceBody};
use crate::diagnostics::Diagnostic;

use super::{Checker, Recorded, Typed};
use crate::session::locked;

/// How many sessions a world outlives unopened. A keystroke opens one per
/// program it checks: the root's, the synthesis's and each generator's.
const KEEP: u64 = 64;

/// How many opens of its world an entry outlives unread: one for a check
/// that reads a part of the program (the synthesis's), one for a body edited
/// away.
const STALE: u64 = 2;

/// The next [`Entry::serial`].
static SERIALS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The entries a host's session keeps between checks.
#[derive(Default)]
pub(crate) struct Cache {
    /// Sessions closed.
    sessions: u64,
    /// Per [`world`], the session that last opened it and how many did.
    worlds: QuickMap<u64, (u64, u64)>,
    /// Per [`world`], the [`Linked`] keys of the last program checked under it.
    linked: QuickMap<u64, Linked>,
    entries: QuickMap<u64, Entry>,
    /// `(checked, replayed)` bodies since
    /// [`crate::session::Session::recheck_tally`] last read it.
    pub(crate) tally: (u64, u64),
}

/// The keys of the bodies of the modules with a content hash, by module, name and
/// position, under the hash of all those modules' texts. The linker made the
/// bodies of these texts, so a program of the same texts under the same world has
/// them as they were: an edit of the root writes only the root's.
#[derive(Default)]
struct Linked {
    texts: u64,
    keys: QuickMap<u64, u64>,
}

/// What one check of a body's text read and gave.
struct Entry {
    /// The [`world`] the entry answers under.
    world: u64,
    /// How many sessions had opened `world` when the entry was last stored or
    /// replayed.
    seen: u64,
    /// The unit the body was numbered as when checked; its record rows are
    /// keyed in it.
    unit: u32,
    /// The line the body starts on in `typed`'s rows.
    line: usize,
    /// Unique per stored entry in the process ([`Recorded::entries`]).
    serial: u64,
    reads: Vec<Read>,
    /// What typing the body gave, its read rows in `reads`.
    typed: Typed,
}

/// A lookup a body made, and the fingerprint of its answer.
struct Read {
    looked: Looked,
    /// The hash of `looked`, which [`Session::answers`] is keyed by.
    id: u64,
    answer: u64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Looked {
    Decl(DeclKind, String),
    /// A miss, with the reading module ([`ScopeId`]).
    Miss(Option<Name>, String),
}

/// The text a body is keyed by.
#[derive(Clone, Copy)]
pub(super) enum Text<'a> {
    Fn(&'a Function),
    Block(&'a NamedBlock),
}

impl Text<'_> {
    fn line(self) -> usize {
        match self {
            Text::Fn(f) => f.line,
            Text::Block(b) => b.line,
        }
    }

    fn unit(self) -> u32 {
        match self {
            Text::Fn(f) => f.body.written().map_or(0, |b| b.id.0.unit()),
            Text::Block(b) => b.body.id.0.unit(),
        }
    }
}

/// One recording check's view of the cache.
pub(super) struct Session<'a> {
    program: &'a Program,
    /// The host's cache.
    cache: &'a Mutex<Cache>,
    /// [`world`] of the program.
    world: u64,
    /// The key of each of the program's functions, by its index.
    fns: Vec<u64>,
    /// Each answer by [`Read::id`], fingerprinted once per check.
    answers: RefCell<QuickMap<u64, Option<u64>>>,
    /// Each read's row in this check by [`Read::id`].
    keys: RefCell<QuickMap<u64, Key>>,
}

impl<'a> Session<'a> {
    /// The session of a check of `program` that records read rows.
    pub(super) fn open(program: &'a Program, host: &'a crate::session::Session) -> Session<'a> {
        let world = world(program);
        let cache = &host.recheck;
        {
            let c = &mut *locked(cache);
            let (last, opens) = c.worlds.entry(world).or_default();
            *last = c.sessions;
            *opens += 1;
        }
        let fns = keys(program, world, cache);
        Session {
            program,
            cache,
            world,
            fns,
            answers: RefCell::default(),
            keys: RefCell::default(),
        }
    }

    /// The [`key`] of `body`, whose text is `text`.
    fn key(&self, body: SourceBody, text: Text<'_>) -> u64 {
        let tag = match body {
            SourceBody::Fn(i) => return self.fns[i as usize],
            SourceBody::Place(_) => 'p',
            SourceBody::Test(_) => 't',
            SourceBody::Bench(_) => 'b',
            SourceBody::Global(_) => 'g',
            SourceBody::TypeDecl(_) => 'd',
        };
        key(self.world, tag, text)
    }

    /// The fingerprint of what looking up `looked`, whose hash is `id`,
    /// answers in `c`'s check, or `None` for an answer no fingerprint states.
    fn answer(&self, c: &Checker, id: u64, looked: &Looked) -> Option<u64> {
        if let Some(a) = self.answers.borrow().get(&id) {
            return *a;
        }
        let a = self.answer_now(c, looked);
        self.answers.borrow_mut().insert(id, a);
        a
    }

    fn answer_now(&self, c: &Checker, l: &Looked) -> Option<u64> {
        let mut h = Sip::default();
        let _ = match l {
            Looked::Decl(DeclKind::Fn, n) => {
                head(&mut h, &c.functions[c.fn_decls.get(n.as_str())?.index()]);
                Ok(())
            }
            Looked::Decl(DeclKind::Type, n) => {
                let (_, t) = c.types.get(n.as_str())?;
                type_head(&mut h, t);
                Ok(())
            }
            Looked::Decl(DeclKind::Global, n) => {
                let (d, b) = c.globals.borrow().get(n).cloned()?;
                let g = &self.program.globals[d.index()];
                let GlobalDecl {
                    name,
                    mutable,
                    ty,
                    module,
                    held,
                    setting,
                    init: _,
                    doc: _,
                    line: _,
                } = g;
                let bound = (&b.ty, b.mutable);
                write!(
                    h,
                    "{name}|{mutable}|{ty:?}|{module:?}|{held:?}|{setting}|{bound:?}"
                )
            }
            Looked::Decl(DeclKind::Protocol, _) => return None,
            // A miss names no table, so a declaration of the name in any of
            // them moves it.
            Looked::Miss(_, n) => {
                let fs = c.fn_decls.contains_key(n.as_str());
                let ts = c.types.contains_key(n.as_str());
                let gs = c.globals.borrow().contains_key(n);
                write!(h, "{fs}{ts}{gs}")
            }
        };
        Some(h.0.finish())
    }

    /// The reads of `rows`, each once in the order read, or `None` when one
    /// has no answer a fingerprint states.
    fn reads(&self, c: &Checker, rows: &[(SourceBody, Key)]) -> Option<Vec<Read>> {
        let mut seen = QuickSet::default();
        let mut out = Vec::new();
        for (_, k) in rows {
            let looked = match k {
                Key::Decl(d) => Looked::Decl(d.kind, self.name_of(*d)?.to_string()),
                Key::Miss(s, n) => Looked::Miss(s.module.clone(), n.clone()),
            };
            let mut h = std::hash::DefaultHasher::new();
            looked.hash(&mut h);
            let id = h.finish();
            if seen.insert(id) {
                let answer = self.answer(c, id, &looked)?;
                out.push(Read { looked, id, answer });
            }
        }
        Some(out)
    }

    fn name_of(&self, d: DeclId) -> Option<&'a str> {
        let p = self.program;
        Some(match d.kind {
            DeclKind::Fn => &p.functions[d.index()].name,
            DeclKind::Type => &p.type_decls[d.index()].name,
            DeclKind::Global => &p.globals[d.index()].name,
            DeclKind::Protocol => return None,
        })
    }

    /// The row `r` records in `c`'s check. The caller has seen `r` answer
    /// as it did when stored, so a declaration it names exists, and it is no
    /// protocol, which [`Session::answer`] does not fingerprint.
    fn key_of(&self, c: &Checker, r: &Read) -> Key {
        if let Some(k) = self.keys.borrow().get(&r.id) {
            return k.clone();
        }
        let k = match &r.looked {
            Looked::Decl(kind, n) => Key::Decl(match kind {
                DeclKind::Fn => c.fn_decls[n.as_str()],
                DeclKind::Type => c.types[n.as_str()].0,
                DeclKind::Global => c.globals.borrow()[n].0,
                DeclKind::Protocol => unreachable!("a protocol read is never stored"),
            }),
            Looked::Miss(m, n) => Key::Miss(ScopeId { module: m.clone() }, n.clone()),
        };
        self.keys.borrow_mut().insert(r.id, k.clone());
        k
    }
}

/// How many sessions opened `world`, or 0 once the cache dropped it, which
/// happens to an open session's world only while another thread closes
/// [`KEEP`] sessions.
fn opens(worlds: &QuickMap<u64, (u64, u64)>, world: u64) -> u64 {
    worlds.get(&world).map_or(0, |w| w.1)
}

impl Drop for Session<'_> {
    /// Drops every world no session opened for [`KEEP`] sessions, and every
    /// entry its world's sessions did not read for [`STALE`] opens.
    fn drop(&mut self) {
        let c = &mut *locked(self.cache);
        c.sessions += 1;
        let now = c.sessions;
        c.worlds.retain(|_, (last, _)| *last + KEEP >= now);
        let worlds = &c.worlds;
        c.linked.retain(|w, _| worlds.contains_key(w));
        (c.entries).retain(|_, e| worlds.get(&e.world).is_some_and(|w| w.1 <= e.seen + STALE));
    }
}

impl Checker<'_> {
    /// The result of `body` that an entry holds, when this checker has a
    /// [`Session`] and every read of the entry answers as it did, with its
    /// record rows keyed in the body's unit and its read rows in this check's
    /// ids. `None` means the caller types the body.
    pub(super) fn replayed(&self, body: SourceBody, text: Text<'_>) -> Option<Typed> {
        let s = self.recheck.as_ref()?;
        let (key, line) = (s.key(body, text), text.line());
        let cache = &mut *locked(s.cache);
        let e = (cache.entries.get_mut(&key)).filter(|e| {
            (e.line == line || e.typed.diags.is_empty())
                && (e.reads.iter()).all(|r| s.answer(self, r.id, &r.looked) == Some(r.answer))
        })?;
        // A moved record is another record: a walk a lowering keeps under
        // the old serial names a lambda by its line.
        if e.line != line {
            moved(&mut e.typed, line.wrapping_sub(e.line) as isize);
            e.line = line;
            e.serial = SERIALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        e.seen = opens(&cache.worlds, s.world);
        cache.tally.1 += 1;
        let unit = text.unit();
        let record = (e.typed.record.as_ref()).map(|r| match e.unit == unit {
            true => r.clone(),
            false => in_unit(r, unit),
        });
        let reads = e.reads.iter().map(|r| (body, s.key_of(self, r))).collect();
        let record = record.map(|r| Recorded {
            entries: vec![(body, e.serial)],
            ..r
        });
        let trapped = (e.typed.trapped.iter()).map(|k| k.in_unit(unit)).collect();
        Some(Typed {
            record,
            reads,
            trapped,
            ..e.typed.clone()
        })
    }

    /// Stores `t`, what typing `body` gave, as an entry, unless a read or a
    /// record row cannot follow the body to another check, and names the
    /// entry in `t`'s record.
    pub(super) fn store(&self, body: SourceBody, text: Text<'_>, t: &mut Typed) {
        let Some(s) = &self.recheck else {
            return;
        };
        locked(s.cache).tally.0 += 1;
        let unit = text.unit();
        let rows = t.record.iter().flat_map(|r| {
            (r.node_types.keys())
                .chain(r.joins.keys())
                .chain(r.node_substs.keys())
                .chain(r.calls.keys())
        });
        if !rows.map(|k| k.unit()).all(|u| u == unit) {
            return;
        }
        let Some(reads) = s.reads(self, &t.reads) else {
            return;
        };
        let typed = Typed {
            reads: Vec::new(),
            ..t.clone()
        };
        let c = &mut *locked(s.cache);
        let seen = opens(&c.worlds, s.world);
        let (world, key) = (s.world, s.key(body, text));
        let serial = SERIALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let e = Entry {
            world,
            seen,
            unit,
            line: text.line(),
            serial,
            reads,
            typed,
        };
        c.entries.insert(key, e);
        if let Some(r) = &mut t.record {
            r.entries.push((body, serial));
        }
    }

    /// Checks one body on this thread: `check` appends its diagnostics to
    /// `out` and writes the rest on the checker. A body [`Checker::replayed`]
    /// answers is not checked.
    pub(super) fn body(
        &self,
        body: SourceBody,
        text: Text<'_>,
        out: &mut Vec<Diagnostic>,
        check: impl FnOnce(&mut Vec<Diagnostic>),
    ) {
        if self.recheck.is_none() {
            self.reading(body);
            return check(out);
        }
        if let Some(t) = self.replayed(body, text) {
            return out.extend(self.absorb(t));
        }
        let aside = self.taken(Vec::new());
        self.reading(body);
        let mut diags = Vec::new();
        check(&mut diags);
        let mut t = self.taken(diags);
        self.put(aside);
        self.store(body, text, &mut t);
        out.extend(self.absorb(t));
    }
}

/// `r` with every row keyed in `unit`: the same nodes of a body numbered as
/// another unit.
fn in_unit(r: &Recorded, unit: u32) -> Recorded {
    let at = |k: &crate::ast::NodeId| k.in_unit(unit);
    Recorded {
        asks: r.asks.clone(),
        node_types: (r.node_types.iter())
            .map(|(k, t)| (at(k), t.clone()))
            .collect(),
        joins: (r.joins.iter()).map(|(k, t)| (at(k), t.clone())).collect(),
        node_substs: (r.node_substs.iter())
            .map(|(k, s)| (at(k), s.clone()))
            .collect(),
        calls: (r.calls.iter()).map(|(k, d)| (at(k), d.clone())).collect(),
        stored: r.stored.clone(),
        reads: r.reads.clone(),
        entries: Vec::new(),
        islands: r.islands.clone(),
        trapped: r.trapped.iter().map(at).collect(),
        owned: (r.owned.iter()).map(|(k, c)| (at(k), c.clone())).collect(),
        placed: (r.placed.iter()).map(|(k, p)| (at(k), p.clone())).collect(),
        // A body that reads one holds a node of an expansion, and so has no entry.
        parts: Default::default(),
        part_stores: Default::default(),
        coercions: r.coercions.clone(),
        entered: r.entered.clone(),
    }
}

/// Moves every line `t` holds by `by`: what a check of the same body `by`
/// lines lower gives. `t` holds no diagnostic, whose sentence may name a
/// line. Its record rows are keyed by node and its types hold no position. A
/// node the parser made up stays on line 0.
fn moved(t: &mut Typed, by: isize) {
    let at = |(line, col): (usize, usize)| match line {
        0 => (0, col),
        _ => (line.wrapping_add_signed(by), col),
    };
    t.binders = t.binders.drain().map(|(k, ty)| (at(k), ty)).collect();
    t.uses = t.uses.drain().map(|(k, to)| (at(k), to.map(at))).collect();
    t.members = std::mem::take(&mut t.members).moved(at);
    let stored = (t.record.iter_mut().map(|r| &mut r.stored)).chain([&mut t.stored]);
    for s in stored {
        for l in (s.sources.iter_mut().chain(&mut s.arg_sources)).filter_map(|x| x.lambda.as_mut())
        {
            l.line = l.line.wrapping_add_signed(by);
        }
    }
    for i in t.record.iter_mut().flat_map(|r| &mut r.islands) {
        i.line = i.line.wrapping_add_signed(by);
    }
}

/// The [`key`] of each function of `program`, by its index. Writing a body's text
/// is the most of it, so every thread does a part, and [`Linked`] answers where no
/// module but the root moved.
fn keys(program: &Program, world: u64, cache: &Mutex<Cache>) -> Vec<u64> {
    let mut h = Sip::default();
    let _ = write!(h, "{:?}", program.module_hashes);
    let texts = h.0.finish();
    let held = (locked(cache).linked.remove(&world)).filter(|l| l.texts == texts);
    let found = crate::par::in_parallel(
        &program.functions,
        |_| 1,
        || (),
        |(), f| {
            let of = (f.module.as_ref()).filter(|m| program.module_hashes.contains_key(m.as_str()));
            let id = of.map(|m| {
                let mut h = Sip::default();
                let _ = write!(h, "{m:?}|{}|{}|{}", f.name, f.line, f.col);
                h.0.finish()
            });
            let known = id.and_then(|id| held.as_ref()?.keys.get(&id).copied());
            (id, known.unwrap_or_else(|| key(world, 'f', Text::Fn(f))))
        },
    );
    let linked = held.unwrap_or_else(|| Linked {
        texts,
        keys: (found.iter())
            .filter_map(|(id, key)| Some(((*id)?, *key)))
            .collect(),
    });
    locked(cache).linked.insert(world, linked);
    found.into_iter().map(|(_, key)| key).collect()
}

/// The key of a body of kind `tag` under `world`: its whole text as linked, its
/// lines counted from its first ([`Unplaced`]).
fn key(world: u64, tag: char, text: Text<'_>) -> u64 {
    let mut h = Sip::default();
    let _ = write!(h, "{world}|{tag}|");
    let _ = match text {
        Text::Fn(f) => {
            head(&mut h, f);
            let _ = write!(h, "{}|", f.col);
            let own = (&f.params, &f.ret_clause, &f.proof, &f.rules, &f.body);
            write!(Unplaced::new(&mut h, Some(f.line)), "{own:?}")
        }
        Text::Block(b) => {
            let _ = write!(h, "{:?}|", b.name);
            write!(Unplaced::new(&mut h, Some(b.line)), "{:?}", b.body)
        }
    };
    h.0.finish()
}

/// The fingerprint of what a body reads that no read row records.
fn world(p: &Program) -> u64 {
    let mut h = Sip::default();
    let _ = write!(h, "{:?}|{:?}|", p.host, p.islands);
    for x in &p.protocols {
        let _ = write!(h, "{}|", unplaced(x));
    }
    for x in &p.contracts {
        let _ = write!(h, "{}|", unplaced(x));
    }
    // A join reads which unions declare its members, and names none it missed.
    let union = |d: &&crate::ast::TypeDecl| matches!(d.base, crate::ast::Type::Union(_));
    for d in p.type_decls.iter().filter(union) {
        let _ = write!(h, "{}|{:?}|{:?}|", d.name, d.type_params, d.base);
    }
    for i in &p.impls {
        let bounds = &i.type_bounds;
        let (protocol, params, ty, assoc) = (&i.protocol, &i.type_params, &i.ty, &i.assoc);
        let _ = write!(h, "{protocol}|{params:?}|{bounds:?}|{ty:?}|{assoc:?}|");
        for f in &i.methods {
            head(&mut h, f);
        }
        for f in &i.places {
            head(&mut h, f);
            let _ = write!(h, "{}|{}", unplaced(&f.params), unplaced(&f.body));
        }
    }
    h.0.finish()
}

/// Writes what a reader of `f` reads: all of it but its body, its proof, its
/// docs and its positions. The pattern names every field, so a new one does not
/// compile until it is written here, or in [`key`] for the function's own check.
pub(crate) fn head(h: &mut impl std::fmt::Write, f: &Function) {
    let Function {
        name,
        exported,
        export_to,
        module,
        type_params,
        type_bounds,
        params,
        ret,
        ret_clause,
        clause_bounds,
        is_extern,
        foreign,
        is_export_extern,
        is_gen,
        is_mut,
        caller_line,
        is_intrinsic,
        effects,
        rules,
        claim: _,
        annotations: _,
        proof: _,
        body: _,
        doc: _,
        line: _,
        col: _,
    } = f;
    let flags = [
        *exported,
        *is_extern,
        *is_export_extern,
        *is_gen,
        *is_mut,
        *caller_line,
        *is_intrinsic,
    ];
    let _ = write!(
        h,
        "{module:?}|{name}|{type_params:?}|{type_bounds:?}|{ret:?}|{clause_bounds:?}|{flags:?}|\
         {export_to:?}|{foreign:?}|{effects:?}|"
    );
    for p in params {
        let Param {
            name,
            capability,
            ty,
            clause,
            effects,
            default,
            line: _,
            col: _,
            id: _,
        } = p;
        let _ = write!(h, "{name}|{capability:?}|{ty:?}|{effects:?}|{default:?}|");
        clause_text(h, clause.as_ref());
    }
    clause_text(h, ret_clause.as_ref());
    for r in rules.iter().flatten() {
        let _ = write!(h, "{}|", r.name);
    }
}

/// Writes what a reader of `t` reads: all of it but its docs, its positions and
/// its library, which only a build reads, and its `sum`, which its `base` and the declarations of its members give. The
/// pattern names every field, as [`head`]'s does.
fn type_head(h: &mut impl std::fmt::Write, t: &TypeDecl) {
    let TypeDecl {
        name,
        exported,
        export_to,
        module,
        type_params,
        type_bounds,
        base,
        predicate,
        limit,
        members,
        annotations,
        private_fields,
        field_defaults,
        measure,
        proved,
        written,
        released,
        sum: _,
        library: _,
        doc: _,
        member_docs: _,
        line: _,
    } = t;
    let _ = write!(
        h,
        "{name}|{exported}|{export_to:?}|{module:?}|{type_params:?}|{type_bounds:?}|{base:?}|\
         {members:?}|{private_fields:?}|{measure:?}|{proved}|{written:?}|{released}|"
    );
    clause_text(h, predicate.as_ref());
    clause_text(h, limit.as_ref());
    if !annotations.is_empty() {
        let _ = h.write_str(&unplaced(annotations));
    }
    if !field_defaults.is_empty() {
        let _ = h.write_str(&unplaced(&&**field_defaults));
    }
}

/// Writes a clause without its positions, or `-` for none.
fn clause_text(h: &mut impl std::fmt::Write, clause: Option<&impl std::fmt::Debug>) {
    let _ = match clause {
        Some(e) => write!(h, "{}|", unplaced(e)),
        None => h.write_str("-|"),
    };
}

/// A hasher that text is written into, so no fingerprint allocates its text.
#[derive(Default)]
struct Sip(std::hash::DefaultHasher);

impl std::fmt::Write for Sip {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write(s.as_bytes());
        Ok(())
    }
}
