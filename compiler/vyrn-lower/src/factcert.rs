//! The certificates of the fact judgment: every fact the walk of
//! [`crate::fact_flow`] derives is proved in the logic and checked by the
//! logic kernel, so the walk is search and the kernel decides.
//!
//! The recording walk logs [`Step`]s: each row with the state before and
//! after it and what its semantics gives ([`Given`]), each branch and arm,
//! each join and loop head, and each fact a call, a return or a promise
//! needs. A step is an obligation over its own variables: every fact of the
//! state after it that the state before it does not already state of the
//! same values is a goal, proved from the facts before it and the givens
//! by the theorems of std/logic/array-model (`seq.image`). Checking each
//! step alone checks the walk's states as an inductive invariant: entry,
//! every row, every join and every loop head's entry and back edge.
//!
//! An order predicate's fact is a local predicate on sequences, one per
//! word and order, so the kernel knows nothing of it but the laws the step
//! uses ([`Premise`]): each the statement over sequences of a function of
//! [`Laws`], which `vcgen` proves from its body. A step's goal is then
//! proved for every predicate those laws hold of.
//!
//! A value is a `V`; `arr`, `opt` and `bool` read one as a sequence, an
//! `Option` and a `Bool`; each order key reads a field through a getter.
//! The givens and [`writes`] are the model the certificates trust: what a
//! row means and which names it writes.

use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::Capability;
use vyrn_frontend::ast::Type;
use vyrn_frontend::core::{Name, Rhs, St};
use vyrn_frontend::order::{Key, Order};
use vyrn_frontend::types::Decls;
use vyrn_logic::{image, Env, Expr, ExprId, Session};

use crate::fact_flow::{Atom, Held, State, Term};
use crate::laws::Laws;

static SEQ: &[u8] = include_bytes!("../../vyrn-logic/logic/seq.image");

/// std/logic's empty list and its push to the front.
const NIL: &str = "std.logic.List.Nil";
const CONS: &str = "std.logic.List.Cons";

/// std/option's `Option`, `None` and `Some`.
const OPTION: [&str; 3] = [
    "std.option.Option",
    "std.option.Option.None",
    "std.option.Option.Some",
];

/// What a row's semantics gives about its names, in the walk's names: `pre`
/// names hold their value before the row, `post` names after it.
#[derive(Debug, Clone)]
pub(crate) enum Given {
    /// `t` (post) is what the callee's clause states of an extension of `xs`
    /// (pre) by `v` (pre), or by a value no name holds
    /// (std/logic/array-model's `extended`).
    Extend { t: Name, xs: Name, v: Option<Name> },
    /// `t` (post) is what a truncation of `xs` answers, `xs` before and
    /// after under the callee's clauses (std/logic/array-model's `truncated`).
    Pop { xs: Name, t: Name },
    /// `n` (post) is empty.
    Nil(Name),
    /// `to` (post) holds the value of `from` (pre).
    Copy { to: Name, from: Name },
    /// `c` (post) answers `before` of `a` and `b` (pre) under the order.
    Before {
        c: Name,
        order: usize,
        a: Name,
        b: Name,
    },
    /// `c` (post) answers whether `xs` (pre) holds the fact: a call of its
    /// order predicate.
    Answers { c: Name, xs: Name, held: Held },
    /// `n` (post) is the literal `b`.
    Bool { n: Name, b: bool },
    /// `n` (post) is `!of`.
    Not { n: Name, of: Name },
    /// `n` (post) holds the fact: a callee's result clause states it, which
    /// the callee's own judgment proves.
    Fact { n: Name, held: Held },
    /// A pop of `xs` that binds `t`, where `xs` held `held` (pre): the law
    /// of adjacent elements of `held`'s word relates the element `t` takes
    /// and the new last, strictly where `strict`
    /// ([`crate::laws::Laws::adjacent`]).
    Law {
        xs: Name,
        t: Name,
        held: Held,
        strict: bool,
    },
    /// The Bool `c` answered `b`: a branch on it, or on a name bound to `!c`
    /// that answered `!b`.
    Branch { c: Name, b: bool },
    /// The `Option` `t` is `Some` of `bind` (post), or `None`.
    Arm { t: Name, bind: Option<Name> },
    /// The `Option` `t` is `None`.
    ArmNone { t: Name },
}

/// One obligation of the recording walk.
#[derive(Debug, Clone)]
pub(crate) enum Step {
    /// A row, branch or arm: `post` follows from `pre` and `given`, the
    /// names `writes` names holding new values.
    Row {
        line: usize,
        pre: State,
        writes: Vec<Name>,
        given: Vec<Given>,
        post: State,
    },
    /// A join or a loop head: `out` follows from each of `ins`.
    Join {
        line: usize,
        ins: Vec<State>,
        out: State,
    },
    /// `n` holds `want` where the state is `st`.
    Need {
        line: usize,
        st: State,
        n: Name,
        want: Held,
    },
}

/// The names a row writes: a `let`'s name, a store's root and each name a
/// call modifies. A consumed name keeps its value; it is only out of reach.
pub(crate) fn writes(s: &St) -> Vec<Name> {
    let mut out = Vec::new();
    let rhs = |r: &Rhs, out: &mut Vec<Name>| {
        if let Rhs::Call { args, .. } = r {
            for (a, cap) in args {
                if *cap == Capability::Modify {
                    out.extend(a.root());
                }
            }
        }
        if let Rhs::Take(p) = r {
            out.extend(p.root());
        }
    };
    match s {
        St::Let(n, r) => {
            out.push(*n);
            rhs(r, &mut out);
        }
        St::Do { rhs: r, .. } => rhs(r, &mut out),
        St::Store { place, .. } => out.extend(place.root()),
        _ => {}
    }
    out
}

/// The kind of value an order key compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyKind {
    Int,
    Bool,
    Bytes,
}

/// A term of an atom over an obligation's variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tm {
    Val(u32),
    Last(u32),
    Taken(u32),
}

/// A proposition of the fact language over an obligation's variables.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum P {
    Nil(u32),
    Small(u32),
    /// `arr xs` is nonempty.
    Full(u32),
    /// `lo <= hi`, or `lo < hi`, under the canonical order `ord`, each
    /// `Last` and `Taken` term guarding it.
    Rel(Rel),
    /// Where `bool c` is `yes`, the atom holds.
    Cond {
        c: u32,
        yes: bool,
        rel: Rel,
    },
    /// Where `opt t` is `none`, `arr xs` is empty.
    NoneEmpties {
        t: u32,
        xs: u32,
    },
    IsNone(u32),
    SnocEq {
        t: u32,
        xs: u32,
        v: u32,
    },
    /// The result clause of an extension (std/logic/array-model's `extended`), in the
    /// prefix the element comparison states and the element read.
    Extends {
        t: u32,
        xs: u32,
        v: u32,
    },
    /// The clauses of a truncation (std/logic/array-model's `truncated`): `a` before, `b`
    /// after, `t` the `Option` it answers.
    Truncates {
        a: u32,
        b: u32,
        t: u32,
    },
    Pop {
        a: u32,
        b: u32,
        t: u32,
    },
    BoolEq {
        c: u32,
        ord: usize,
        a: u32,
        b: u32,
    },
    BoolIs {
        c: u32,
        b: bool,
    },
    /// `of` is `!b` where `n` is `b`.
    Flip {
        n: u32,
        b: bool,
        of: u32,
    },
    /// `arr x` holds the order predicate `w` at the order `ord` where `c` is
    /// `b`.
    Tells {
        c: u32,
        b: bool,
        w: usize,
        ord: usize,
        x: u32,
    },
    OptSome {
        t: u32,
        y: u32,
    },
    /// `arr x` holds the order predicate `w` at the order `ord`.
    Word {
        w: usize,
        ord: usize,
        x: u32,
    },
    False,
}

/// A law of the program's, as the obligation assumes it: the statement of
/// a proved function of [`Laws`] at one instance, over sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Premise {
    /// `small (arr x) -> p (arr x)`.
    Small { w: usize, ord: usize },
    /// `Pop (arr a) (arr b) (opt t) -> p (arr a) -> p (arr b)`.
    Prefix { w: usize, ord: usize },
    /// `p (arr a) -> arr a != [] -> last (arr a) <= y -> p (snoc (arr a) y)`,
    /// `<` where `strict`.
    Extend { w: usize, ord: usize, strict: bool },
    /// `Pop (arr a) (arr b) (opt t) -> p (arr a) -> forall y, opt t = some y
    /// -> arr b != [] -> last (arr b) <= y`, `<` where `strict`.
    Adjacent { w: usize, ord: usize, strict: bool },
    /// `p (arr x) -> q (arr x)`.
    Implies {
        from: (usize, usize),
        to: (usize, usize),
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Rel {
    lo: Tm,
    hi: Tm,
    strict: bool,
    ord: usize,
}

/// The certifier of one program: the logic with std/logic/array-model's theorems loaded and the
/// key kinds of the orders the walk met.
pub(crate) struct Certifier {
    env: Env,
    cache: Cache,
}

/// The names the certifier cites, and the constants one `check` built.
#[derive(Default)]
struct Cache {
    names: QuickMap<&'static str, vyrn_logic::Name>,
    consts: QuickMap<(&'static str, usize), ExprId>,
}

impl Certifier {
    pub(crate) fn new() -> Certifier {
        let _pp = vyrn_frontend::prof::phase("factcert: load");
        Certifier {
            env: image::load(SEQ).expect("seq.image is an image vyrn_logic::image wrote"),
            cache: Cache::default(),
        }
    }

    /// The steps the kernel does not accept, each as its line and why.
    pub(crate) fn check(
        &mut self,
        steps: &[Step],
        orders: &[Order],
        laws: &Laws,
        decls: &dyn Decls,
    ) -> Vec<(usize, String)> {
        let _pp = vyrn_frontend::prof::phase("factcert");
        let (_, shapes) = shapes(orders, decls);
        let mut failed = Vec::new();
        // The steps share their terms; the store drops them all at the end.
        let mark = self.env.store.mark();
        // One session checks every term: its caches serve the next goal.
        let mut session = self.env.session();
        for s in steps.iter().filter(|s| !settled(s)) {
            let mut ob = Ob::new(&mut session, &mut self.cache, &shapes, laws, orders);
            if let Err(why) = ob.step(s) {
                let line = match s {
                    Step::Row { line, .. } | Step::Join { line, .. } | Step::Need { line, .. } => {
                        *line
                    }
                };
                failed.push((line, why));
            }
        }
        drop(session);
        self.env.store.release(mark);
        self.cache.consts.clear();
        failed
    }
}

/// What [`Certifier::check`] shows of `steps`, as [`crate::answers::ask`]
/// keys it: all it reads but the lines, so a body that moves claims what it
/// did.
pub(crate) fn claim(steps: &[Step], orders: &[Order], laws: &Laws, decls: &dyn Decls) -> String {
    use std::fmt::Write;
    let mut out = String::from("facts");
    for s in steps.iter().filter(|s| !settled(s)) {
        let _ = match s {
            Step::Row {
                line: _,
                pre,
                writes,
                given,
                post,
            } => write!(out, "\nrow {pre:?} {writes:?} {given:?} {post:?}"),
            Step::Join {
                line: _,
                ins,
                out: to,
            } => write!(out, "\njoin {ins:?} {to:?}"),
            Step::Need {
                line: _,
                st,
                n,
                want,
            } => write!(out, "\nneed {st:?} {n:?} {want:?}"),
        };
    }
    let _ = write!(out, "\n{orders:?}\n{:?}\n{laws:?}", shapes(orders, decls).1);
    out
}

/// Whether `s` derives no fact: each fact after it held before it, over
/// names it does not write, so the fact's hypothesis is its proof.
pub(crate) fn settled(s: &Step) -> bool {
    match s {
        Step::Row {
            pre,
            writes,
            given,
            post,
            ..
        } => {
            let copied = |n: Name| {
                given
                    .iter()
                    .any(|g| matches!(g, Given::Copy { to, .. } if *to == n))
            };
            // A fact a callee's clause gives, what a literal is and what a
            // `!` answers are their own hypotheses.
            let mut post = post.clone();
            for g in given {
                match g {
                    Given::Fact { n, held } => {
                        if let Some(hs) = post.held.get_mut(n) {
                            hs.remove(held);
                            if hs.is_empty() {
                                post.held.remove(n);
                            }
                        }
                    }
                    Given::Bool { n, b } if post.bools.get(n) == Some(b) => {
                        post.bools.remove(n);
                    }
                    Given::Not { n, of } if post.nots.get(n) == Some(of) => {
                        post.nots.remove(n);
                    }
                    _ => {}
                }
            }
            pre.dead || (!post.dead && within(&post, pre, &|n| writes.contains(&n) || copied(n)))
        }
        Step::Join { ins, out, .. } => {
            out.dead || ins.iter().all(|i| i.dead || within(out, i, &|_| false))
        }
        Step::Need { st, n, want, .. } => {
            st.dead || st.held.get(n).is_some_and(|h| h.contains(want))
        }
    }
}

/// Whether every fact of `a` is a fact of `b` and names nothing `touched`.
fn within(a: &State, b: &State, touched: &dyn Fn(Name) -> bool) -> bool {
    let atom = |x: &Atom| [x.lo, x.hi].iter().all(|t| !(t.names_any(touched)));
    let sets = [
        (&a.empty, &b.empty),
        (&a.single, &b.single),
        (&a.full, &b.full),
    ];
    (a.held.iter()).all(|(n, hs)| !touched(*n) && b.held.get(n).is_some_and(|g| hs.is_subset(g)))
        && sets
            .iter()
            .all(|(x, y)| x.iter().all(|n| !touched(*n) && y.contains(n)))
        && a.atoms.iter().all(|x| atom(x) && b.atoms.contains(x))
        && a.conds.iter().all(|(c, cs)| {
            !touched(*c) && cs.iter().flatten().all(atom) && b.conds.get(c) == Some(cs)
        })
        && (a.tells.iter()).all(|(c, xs)| {
            !touched(c.0)
                && xs.iter().all(|(n, _)| !touched(*n))
                && b.tells.get(c).is_some_and(|ys| xs.is_subset(ys))
        })
        && (a.nots.iter()).all(|(n, of)| !touched(*n) && !touched(*of) && b.nots.get(n) == Some(of))
        && (a.bools.iter()).all(|(n, v)| !touched(*n) && b.bools.get(n) == Some(v))
        && (a.taken.iter()).all(|(t, v)| !touched(*t) && !touched(v.0) && b.taken.get(t) == Some(v))
}

/// What the certifier reads of one order: its canonical order's index in
/// the orders, whether it is that order flipped, and each canonical key as
/// its getter's index, its kind and whether it descends, or `None` where a
/// key's type is none of the kinds.
#[derive(Debug)]
struct Shape {
    canon: usize,
    flipped: bool,
    keys: Option<Vec<(usize, KeyKind, bool)>>,
}

/// The orders the walk met with each canonical one they lack, and the
/// shape of each.
fn shapes(orders: &[Order], decls: &dyn Decls) -> (Vec<Order>, Vec<Shape>) {
    let mut all = orders.to_vec();
    let mut getters: Vec<(String, Option<String>)> = Vec::new();
    let mut shapes = Vec::new();
    let mut i = 0;
    while i < all.len() {
        let (c, flipped) = all[i].canonical();
        let canon = match all.iter().position(|o| *o == c) {
            Some(k) => k,
            None => {
                all.push(c.clone());
                all.len() - 1
            }
        };
        let keys = key_kinds(&c, decls).map(|kinds| {
            (c.keys().iter().zip(kinds))
                .map(|(k, kind)| {
                    let key = (c.elem().to_string(), k.field().map(str::to_string));
                    let g = match getters.iter().position(|x| *x == key) {
                        Some(g) => g,
                        None => {
                            getters.push(key);
                            getters.len() - 1
                        }
                    };
                    (g, kind, k.desc)
                })
                .collect()
        });
        shapes.push(Shape {
            canon,
            flipped,
            keys,
        });
        i += 1;
    }
    (all, shapes)
}

/// The key kinds of `o`, or `None` where a key's type is none of them.
fn key_kinds(o: &Order, decls: &dyn Decls) -> Option<Vec<KeyKind>> {
    (o.keys().iter())
        .map(|k: &Key| match o.key_type(k, decls).ok()? {
            Type::Int | Type::IntN { .. } => Some(KeyKind::Int),
            Type::Bool => Some(KeyKind::Bool),
            t if t.is_string() => Some(KeyKind::Bytes),
            _ => None,
        })
        .collect()
}

/// One obligation's context: its locals, its variables and hypotheses.
struct Ob<'e, 's> {
    env: &'e mut Session<'s>,
    cache: &'e mut Cache,
    shapes: &'e [Shape],
    lctx: Vec<ExprId>,
    /// `V`, `d`, `arr`, `opt`, `bool`.
    v: ExprId,
    d: ExprId,
    arr: ExprId,
    opt: ExprId,
    boolf: ExprId,
    /// Every local in binding order, the hypotheses after the variables.
    binders: Vec<ExprId>,
    vars: Vec<ExprId>,
    /// The getter of each (element type, field) key.
    getters: Vec<Option<ExprId>>,
    /// Each order's relation and its `Weak` proof, once built.
    built: Vec<Option<(ExprId, ExprId)>>,
    hyps: Vec<(P, ExprId)>,
    /// Each element known equal to another, with the proof of `a = b`.
    depth: u32,
    laws: &'e Laws,
    /// The walk's orders, then each order a chain of implications passes
    /// through.
    ords: Vec<Order>,
    /// The local each word at each order stands for, a predicate on
    /// sequences: the obligation holds of every predicate its laws hold of.
    words: QuickMap<(usize, usize), ExprId>,
    /// The local each law the obligation assumes is.
    premises: QuickMap<Premise, ExprId>,
}

type Res<T> = Result<T, String>;

impl<'e, 's> Ob<'e, 's> {
    fn new(
        env: &'e mut Session<'s>,
        cache: &'e mut Cache,
        shapes: &'e [Shape],
        laws: &'e Laws,
        orders: &[Order],
    ) -> Ob<'e, 's> {
        let z = env.store().bvar(0);
        let mut ob = Ob {
            env,
            cache,
            shapes,
            lctx: Vec::new(),
            v: z,
            d: z,
            arr: z,
            opt: z,
            boolf: z,
            binders: Vec::new(),
            vars: Vec::new(),
            getters: Vec::new(),
            built: vec![None; shapes.len()],
            hyps: Vec::new(),
            depth: 0,
            laws,
            ords: orders.to_vec(),
            words: QuickMap::default(),
            premises: QuickMap::default(),
        };
        let z = ob.env.store().zero();
        let one = ob.env.store().succ(z);
        let ty = ob.env.store().sort(one);
        ob.v = ob.local(ty);
        ob.d = ob.local(ob.v);
        let list = ob.list_ty();
        ob.arr = ob.local_arrow(list);
        let o = ob.opt_ty();
        ob.opt = ob.local_arrow(o);
        let b = ob.bool_ty();
        ob.boolf = ob.local_arrow(b);
        ob
    }

    // Terms.

    /// The constant `name` at level 0 for each of its `levels` parameters.
    fn k(&mut self, name: &'static str, levels: usize) -> ExprId {
        let key = (name, levels);
        if let Some(&e) = self.cache.consts.get(&key) {
            return e;
        }
        let s = self.env.store();
        let n = *self.cache.names.entry(name).or_insert_with(|| s.name(name));
        let z = s.zero();
        let e = s.cnst(n, &[z; 2][..levels]);
        self.cache.consts.insert(key, e);
        e
    }

    /// The constant `name` with each of its universe parameters at level 0.
    #[cfg(test)]
    fn at(&mut self, name: &str) -> ExprId {
        let n = self.env.store().name(name);
        let params = self.env.env().get(n).map_or(0, |c| c.params.len());
        let s = self.env.store();
        let z = s.zero();
        s.cnst(n, &vec![z; params])
    }

    fn app(&mut self, f: ExprId, args: &[ExprId]) -> ExprId {
        self.env.store().apps(f, args)
    }

    /// The std/logic/array-model constant `name`, each type parameter's universe at
    /// level 0, applied to `args`.
    fn seq(&mut self, name: &'static str, args: &[ExprId]) -> ExprId {
        let n = *(self.cache.names.entry(name)).or_insert_with(|| self.env.store().name(name));
        let levels = self.env.env().get(n).map_or(0, |c| c.params.len());
        let f = self.k(name, levels);
        self.app(f, args)
    }

    /// Takes the bound locals `xs` out of `binders`.
    fn unbind(&mut self, xs: &[ExprId]) {
        self.binders.retain(|b| !xs.contains(b));
    }

    fn local(&mut self, ty: ExprId) -> ExprId {
        let i = self.lctx.len() as u32;
        self.lctx.push(ty);
        let x = self.env.store().mk(Expr::FVar(i));
        self.binders.push(x);
        x
    }

    /// A local of type `V -> to`.
    fn local_arrow(&mut self, to: ExprId) -> ExprId {
        let ty = self.arrow(self.v, to);
        self.local(ty)
    }

    fn arrow(&mut self, a: ExprId, b: ExprId) -> ExprId {
        let b = self.env.store().lift(b, 1);
        self.env.store().pi(a, b)
    }

    fn bind(&mut self, pi: bool, fvars: &[ExprId], body: ExprId) -> ExprId {
        let ids: Vec<u32> = fvars.iter().map(|&f| self.fvar(f)).collect();
        let mut r = self.env.store().abstract_fvars(body, &ids);
        for i in (0..ids.len()).rev() {
            let ty = self.lctx[ids[i] as usize];
            let ty = self.env.store().abstract_fvars(ty, &ids[..i]);
            r = match pi {
                true => self.env.store().pi(ty, r),
                false => self.env.store().lam(ty, r),
            };
        }
        r
    }

    fn fvar(&self, f: ExprId) -> u32 {
        match self.env.env().store.node(f) {
            Expr::FVar(i) => i,
            _ => unreachable!("a local"),
        }
    }

    fn list_ty(&mut self) -> ExprId {
        self.list_of(self.v)
    }

    /// `List ty`.
    fn list_of(&mut self, ty: ExprId) -> ExprId {
        let l = self.k(vyrn_logic::LIST, 1);
        self.app(l, &[ty])
    }

    fn eq(&mut self, ty: ExprId, a: ExprId, b: ExprId) -> ExprId {
        let e = self.k(vyrn_logic::EQ, 1);
        self.app(e, &[ty, a, b])
    }

    /// `a != b`, as std/logic/array-model's claims state it: `Not (a = b)`.
    fn ne(&mut self, ty: ExprId, a: ExprId, b: ExprId) -> ExprId {
        let e = self.eq(ty, a, b);
        let not = self.k(vyrn_logic::NOT, 0);
        self.app(not, &[e])
    }

    /// What a theorem over `K: Eq` takes of the type `ty`: its `==`, and
    /// that it is equality.
    #[cfg(test)]
    fn equality(&mut self, ty: ExprId) -> [ExprId; 3] {
        let answer = self.bool_ty();
        let to = self.arrow(ty, answer);
        let f = self.arrow(ty, to);
        let f = self.local(f);
        let on = self.boolean(true);
        let (a, b) = (self.local(ty), self.local(ty));
        let same = self.app(f, &[a, a]);
        let same = self.eq(answer, same, on);
        let reflexive = self.bind(true, &[a], same);
        let (found, equal) = (self.app(f, &[a, b]), self.eq(ty, a, b));
        let found = self.eq(answer, found, on);
        let sound = self.arrow(found, equal);
        let sound = self.bind(true, &[a, b], sound);
        self.unbind(&[a, b]);
        [f, self.local(reflexive), self.local(sound)]
    }

    fn nil(&mut self) -> ExprId {
        let n = self.k(NIL, 1);
        self.app(n, &[self.v])
    }

    fn arr_of(&mut self, x: u32) -> ExprId {
        let v = self.vars[x as usize];
        self.app(self.arr, &[v])
    }

    fn opt_of(&mut self, x: u32) -> ExprId {
        let v = self.vars[x as usize];
        self.app(self.opt, &[v])
    }

    fn bool_of(&mut self, x: u32) -> ExprId {
        let v = self.vars[x as usize];
        self.app(self.boolf, &[v])
    }

    fn is_nil(&mut self, x: u32) -> ExprId {
        let (l, a, n) = (self.list_ty(), self.arr_of(x), self.nil());
        self.eq(l, a, n)
    }

    fn ne_nil(&mut self, a: ExprId) -> ExprId {
        let (l, n) = (self.list_ty(), self.nil());
        self.ne(l, a, n)
    }

    fn opt_ty(&mut self) -> ExprId {
        let o = self.k(OPTION[0], 1);
        self.app(o, &[self.v])
    }

    fn some(&mut self, y: ExprId) -> ExprId {
        let s = self.k(OPTION[2], 1);
        self.app(s, &[self.v, y])
    }

    fn none(&mut self) -> ExprId {
        let s = self.k(OPTION[1], 1);
        self.app(s, &[self.v])
    }

    fn boolean(&mut self, b: bool) -> ExprId {
        self.k(if b { vyrn_logic::ON } else { vyrn_logic::OFF }, 0)
    }

    fn bool_ty(&mut self) -> ExprId {
        self.k(vyrn_logic::BOOL, 0)
    }

    fn var(&mut self) -> u32 {
        let x = self.local(self.v);
        self.vars.push(x);
        (self.vars.len() - 1) as u32
    }

    fn last(&mut self, x: u32) -> ExprId {
        let a = self.arr_of(x);
        self.seq("std.logic.array-model.lastOf", &[self.v, self.d, a])
    }

    // Orders.

    fn getter(&mut self, g: usize, kind: KeyKind) -> ExprId {
        if let Some(Some(e)) = self.getters.get(g) {
            return *e;
        }
        let to = match kind {
            KeyKind::Int => self.k(vyrn_logic::INT[0], 0),
            KeyKind::Bool => self.bool_ty(),
            KeyKind::Bytes => {
                let n = self.k(vyrn_logic::NAT[0], 0);
                self.list_of(n)
            }
        };
        let e = self.local_arrow(to);
        if self.getters.len() <= g {
            self.getters.resize(g + 1, None);
        }
        self.getters[g] = Some(e);
        e
    }

    /// The relation of a canonical key of a shape, and its `Weak` proof.
    fn key_rel(&mut self, (g, kind, desc): (usize, KeyKind, bool)) -> (ExprId, ExprId) {
        let g = self.getter(g, kind);
        let (name, weak) = match kind {
            KeyKind::Int => (
                "std.logic.array-model.intKey",
                "std.logic.array-model.weakIntKey",
            ),
            KeyKind::Bool => (
                "std.logic.array-model.boolKey",
                "std.logic.array-model.weakBoolKey",
            ),
            KeyKind::Bytes => (
                "std.logic.array-model.bytesKey",
                "std.logic.array-model.weakBytesKey",
            ),
        };
        let mut r = self.seq(name, &[self.v, g]);
        let mut w = self.seq(weak, &[self.v, g]);
        if desc {
            w = self.seq("std.logic.array-model.weakFlipped", &[self.v, r, w]);
            r = self.seq("std.logic.array-model.flipped", &[self.v, r]);
        }
        (r, w)
    }

    fn rel_ty(&mut self) -> ExprId {
        let b = self.bool_ty();
        let vb = self.arrow(self.v, b);
        self.arrow(self.v, vb)
    }

    /// The relation of the canonical order `o`, `lexicographic` of its keys,
    /// and the proof that it is a strict weak order. A relation of any other
    /// order is stated in its canonical one ([`Self::canon`]).
    fn order(&mut self, o: usize) -> Res<(ExprId, ExprId)> {
        if let Some(b) = self.built[o] {
            return Ok(b);
        }
        let shapes = self.shapes;
        let sh = &shapes[o];
        let keys = sh
            .keys
            .as_ref()
            .ok_or("an order key has a type no key reads")?;
        let rel_ty = self.rel_ty();
        let keys: Vec<(ExprId, ExprId)> = keys.iter().map(|k| self.key_rel(*k)).collect();
        let nil = self.k(NIL, 1);
        let nil = self.app(nil, &[rel_ty]);
        let rels = self.list_of(rel_ty);
        let refl = self.k(vyrn_logic::REFL, 1);
        let refl = self.app(refl, &[rels, nil]);
        let mut w = self.seq("std.logic.array-model.weakNoKeys", &[self.v, nil, refl]);
        let mut ks = nil;
        for (r, wr) in keys.into_iter().rev() {
            let tail = ks;
            w = self.seq("std.logic.array-model.weakKeys", &[self.v, r, tail, wr, w]);
            let cons = self.k(CONS, 1);
            ks = self.app(cons, &[rel_ty, r, tail]);
        }
        let r = self.seq("std.logic.array-model.lexicographic", &[self.v, ks]);
        self.built[o] = Some((r, w));
        Ok((r, w))
    }

    // Propositions.

    fn elem(&mut self, t: Tm, at: &QuickMap<Tm, ExprId>) -> ExprId {
        match t {
            Tm::Val(x) => self.vars[x as usize],
            Tm::Last(x) => self.last(x),
            Tm::Taken(_) => at[&t],
        }
    }

    /// Whether the value `a` is before the value `b` in the order `ord`, a
    /// Bool the canonical order decides.
    fn compared(&mut self, ord: usize, a: u32, b: u32) -> Res<ExprId> {
        let r = self.canon(Rel {
            lo: Tm::Val(a),
            hi: Tm::Val(b),
            strict: true,
            ord,
        });
        let (rel, _) = self.order(r.ord)?;
        let none = QuickMap::default();
        let (lo, hi) = (self.elem(r.lo, &none), self.elem(r.hi, &none));
        Ok(self.app(rel, &[lo, hi]))
    }

    /// The relation of `r` between its terms, with no guard, in its canonical
    /// order: a fact and the goal it closes are one term, whichever direction
    /// each was stated in.
    fn rel_body(&mut self, r: Rel, at: &QuickMap<Tm, ExprId>) -> Res<ExprId> {
        let r = self.canon(r);
        let (rel, _) = self.order(r.ord)?;
        let (lo, hi) = (self.elem(r.lo, at), self.elem(r.hi, at));
        let name = if r.strict {
            "std.logic.array-model.precedes"
        } else {
            "std.logic.array-model.notAfter"
        };
        Ok(self.seq(name, &[self.v, rel, lo, hi]))
    }

    /// The guards of `r`'s terms, in order: each `Taken` binds its element.
    fn guards(r: Rel) -> Vec<Tm> {
        let mut out = Vec::new();
        for t in [r.lo, r.hi] {
            if !matches!(t, Tm::Val(_)) && !out.contains(&t) {
                out.push(t);
            }
        }
        out
    }

    /// The type of `p`.
    fn prop(&mut self, p: &P) -> Res<ExprId> {
        Ok(match *p {
            P::Nil(x) => self.is_nil(x),
            P::Full(x) => {
                let a = self.arr_of(x);
                self.ne_nil(a)
            }
            P::Small(x) => {
                let a = self.arr_of(x);
                self.seq("std.logic.array-model.atMostOne", &[self.v, a])
            }
            P::Rel(r) => self.guarded(r)?,
            P::Cond { c, yes, rel } => {
                let (b, ty) = (self.bool_of(c), self.bool_ty());
                let lit = self.boolean(yes);
                let h = self.eq(ty, b, lit);
                let body = self.guarded(rel)?;
                self.arrow(h, body)
            }
            P::NoneEmpties { t, xs } => {
                let (o, ty, n) = (self.opt_of(t), self.opt_ty(), self.none());
                let h = self.eq(ty, o, n);
                let body = self.is_nil(xs);
                self.arrow(h, body)
            }
            P::IsNone(t) => {
                let (o, ty, n) = (self.opt_of(t), self.opt_ty(), self.none());
                self.eq(ty, o, n)
            }
            P::SnocEq { t, xs, v } => {
                let (l, a) = (self.list_ty(), self.arr_of(t));
                let b = self.arr_of(xs);
                let y = self.vars[v as usize];
                let s = self.seq("std.logic.array-model.snoc", &[self.v, b, y]);
                self.eq(l, a, s)
            }
            P::Pop { a, b, t } => {
                let (x, y, o) = (self.arr_of(a), self.arr_of(b), self.opt_of(t));
                self.seq("std.logic.array-model.popped", &[self.v, x, y, o])
            }
            P::Extends { t, xs, v } => {
                let (a, b) = (self.arr_of(t), self.arr_of(xs));
                let y = self.vars[v as usize];
                self.seq("std.logic.array-model.extended", &[self.v, self.d, a, b, y])
            }
            P::Truncates { a, b, t } => {
                let (x, y, o) = (self.arr_of(a), self.arr_of(b), self.opt_of(t));
                self.seq(
                    "std.logic.array-model.truncated",
                    &[self.v, self.d, x, y, o],
                )
            }
            P::BoolEq { c, ord, a, b } => {
                let rab = self.compared(ord, a, b)?;
                let (bc, ty) = (self.bool_of(c), self.bool_ty());
                self.eq(ty, bc, rab)
            }
            P::BoolIs { c, b } => {
                let (bc, ty, lit) = (self.bool_of(c), self.bool_ty(), self.boolean(b));
                self.eq(ty, bc, lit)
            }
            P::Flip { n, b, of } => {
                let h = self.prop(&P::BoolIs { c: n, b })?;
                let body = self.prop(&P::BoolIs { c: of, b: !b })?;
                self.arrow(h, body)
            }
            P::Tells { c, b, w, ord, x } => {
                let h = self.prop(&P::BoolIs { c, b })?;
                let body = self.prop(&P::Word { w, ord, x })?;
                self.arrow(h, body)
            }
            P::OptSome { t, y } => {
                let (o, ty) = (self.opt_of(t), self.opt_ty());
                let y = self.vars[y as usize];
                let s = self.some(y);
                self.eq(ty, o, s)
            }
            P::Word { w, ord, x } => {
                let p = self.word_pred(w, ord);
                let a = self.arr_of(x);
                self.app(p, &[a])
            }
            P::False => self.k(vyrn_logic::FALSE, 0),
        })
    }

    /// `r` under its guards: for each `Taken(t)` term, every `y` that
    /// `opt t = some y`, then for each `Last(m)` term, `arr m` nonempty.
    fn guarded(&mut self, r: Rel) -> Res<ExprId> {
        let mut at = QuickMap::default();
        let mut bound = Vec::new();
        let guards = Self::guards(r);
        for g in &guards {
            if let Tm::Taken(t) = *g {
                let y = self.local(self.v);
                let (o, ty) = (self.opt_of(t), self.opt_ty());
                let s = self.some(y);
                let h = self.eq(ty, o, s);
                let hy = self.local(h);
                bound.extend([y, hy]);
                at.insert(*g, y);
            }
        }
        for g in &guards {
            if let Tm::Last(m) = *g {
                let a = self.arr_of(m);
                let ne = self.ne_nil(a);
                let h = self.local(ne);
                bound.push(h);
            }
        }
        let body = self.rel_body(r, &at);
        // The locals made here are bound, so they leave `binders`.
        self.unbind(&bound);
        let body = body?;
        Ok(self.bind(true, &bound, body))
    }

    /// Assumes `p`. A callee's clause also gives what its definitions make
    /// of it: an extension's result is a push (`extends_snoc`), and a
    /// truncation is a pop (`truncates_pop`).
    fn hyp(&mut self, p: P) -> Res<()> {
        let ty = self.prop(&p)?;
        let h = self.local(ty);
        self.hyps.push((p.clone(), h));
        match p {
            P::Extends { t, xs, v } => {
                let (a, b, y) = (self.arr_of(t), self.arr_of(xs), self.vars[v as usize]);
                let e = self.seq(
                    "std.logic.array-model.extendedSnoc",
                    &[self.v, self.d, a, y, b, h],
                );
                self.hyps.push((P::SnocEq { t, xs, v }, e));
            }
            P::Truncates { a, b, t } => {
                let (x, y, o) = (self.arr_of(a), self.arr_of(b), self.opt_of(t));
                let e = self.seq(
                    "std.logic.array-model.truncatedPopped",
                    &[self.v, self.d, x, y, o, h],
                );
                self.hyps.push((P::Pop { a, b, t }, e));
            }
            P::BoolIs { c, b } => self.answered(c, b, h),
            _ => {}
        }
        Ok(())
    }

    /// Adds what `c = b`, which `h` proves, gives: each fact told of it, and
    /// the answer of the name `c` is the `!` of.
    fn answered(&mut self, c: u32, b: bool, h: ExprId) {
        let given: Vec<_> = (self.hyps.iter())
            .filter_map(|(p, t)| match *p {
                P::Tells {
                    c: c2,
                    b: b2,
                    w,
                    ord,
                    x,
                } if (c2, b2) == (c, b) => Some((P::Word { w, ord, x }, *t)),
                P::Flip { n, b: b2, of } if (n, b2) == (c, b) => {
                    Some((P::BoolIs { c: of, b: !b }, *t))
                }
                _ => None,
            })
            .collect();
        for (p, t) in given {
            if self.find(&p).is_some() {
                continue;
            }
            let e = self.app(t, &[h]);
            self.hyps.push((p.clone(), e));
            if let P::BoolIs { c, b } = p {
                self.answered(c, b, e);
            }
        }
    }

    // Steps.

    fn step(&mut self, s: &Step) -> Res<()> {
        match s {
            Step::Row {
                pre,
                writes,
                given,
                post,
                ..
            } => {
                if pre.dead {
                    return Ok(());
                }
                let mut pre_v: QuickMap<Name, u32> = QuickMap::default();
                let mut post_v: QuickMap<Name, u32> = QuickMap::default();
                let pre_props = self.props(pre, &mut pre_v)?;
                for (_, h) in &pre_props {
                    let _ = h;
                }
                // Each written name takes a fresh variable; a copy takes its
                // source's.
                for n in writes {
                    let x = self.var();
                    post_v.insert(*n, x);
                }
                let mut gs = Vec::new();
                for g in given {
                    if let Given::Copy { to, from } = g {
                        let x = self.name_var(&mut pre_v, *from);
                        post_v.insert(*to, x);
                    }
                }
                for g in given {
                    gs.extend(self.given(g, &mut pre_v, &mut post_v));
                }
                for p in pre_props.iter().map(|(p, _)| p.clone()).chain(gs) {
                    self.hyp(p)?;
                }
                // A law of adjacent elements gives its atom where the kernel
                // checks the array held the law's word before the pop.
                for g in given {
                    let Given::Law {
                        xs,
                        t,
                        held,
                        strict,
                    } = *g
                    else {
                        continue;
                    };
                    let a = self.name_var(&mut pre_v, xs);
                    let (Some(&b), Some(&t)) = (post_v.get(&xs), post_v.get(&t)) else {
                        continue;
                    };
                    self.adjacent(a, b, t, held, strict);
                }
                let mut at = |n: Name, ob: &mut Self| match post_v.get(&n) {
                    Some(x) => *x,
                    None => ob.name_var(&mut pre_v, n),
                };
                let goals = match post.dead {
                    true => vec![P::False],
                    false => {
                        let mut out = Vec::new();
                        self.each_prop(post, &mut |n, ob| at(n, ob), &mut out);
                        out
                    }
                };
                self.goals(goals)
            }
            Step::Join { ins, out, .. } => {
                if out.dead {
                    return Ok(());
                }
                for i in ins.iter().filter(|i| !i.dead) {
                    let mark = (self.lctx.len(), self.binders.len(), self.hyps.len());
                    let (getters, vars) = (self.getters.clone(), self.vars.len());
                    let built = self.built.clone();
                    let (words, premises) = (self.words.clone(), self.premises.clone());
                    let mut vs = QuickMap::default();
                    let ps = self.props(i, &mut vs)?;
                    for (p, _) in ps {
                        self.hyp(p)?;
                    }
                    let mut goals = Vec::new();
                    self.each_prop(out, &mut |n, ob| ob.name_var(&mut vs, n), &mut goals);
                    self.goals(goals)?;
                    self.lctx.truncate(mark.0);
                    self.binders.truncate(mark.1);
                    self.hyps.truncate(mark.2);
                    self.vars.truncate(vars);
                    self.getters = getters;
                    self.built = built;
                    self.words = words;
                    self.premises = premises;
                }
                Ok(())
            }
            Step::Need { st, n, want, .. } => {
                if st.dead {
                    return Ok(());
                }
                let mut vs = QuickMap::default();
                let ps = self.props(st, &mut vs)?;
                for (p, _) in ps {
                    self.hyp(p)?;
                }
                let x = self.name_var(&mut vs, *n);
                self.goals(vec![P::Word {
                    w: want.word,
                    ord: want.order,
                    x,
                }])
            }
        }
    }

    fn name_var(&mut self, vs: &mut QuickMap<Name, u32>, n: Name) -> u32 {
        if let Some(x) = vs.get(&n) {
            return *x;
        }
        let x = self.var();
        vs.insert(n, x);
        x
    }

    /// The propositions `st` states, over `vs`.
    fn props(&mut self, st: &State, vs: &mut QuickMap<Name, u32>) -> Res<Vec<(P, ())>> {
        let mut out = Vec::new();
        self.each_prop(st, &mut |n, ob| ob.name_var(vs, n), &mut out);
        Ok(out.into_iter().map(|p| (p, ())).collect())
    }

    fn each_prop(
        &mut self,
        st: &State,
        at: &mut dyn FnMut(Name, &mut Self) -> u32,
        out: &mut Vec<P>,
    ) {
        let tm = |t: Term, ob: &mut Self, at: &mut dyn FnMut(Name, &mut Self) -> u32| match t {
            Term::Val(n) => Tm::Val(at(n, ob)),
            Term::Last(n) => Tm::Last(at(n, ob)),
            Term::Taken(n) => Tm::Taken(at(n, ob)),
        };
        let rel = |a: &Atom, ob: &mut Self, at: &mut dyn FnMut(Name, &mut Self) -> u32| Rel {
            lo: tm(a.lo, ob, at),
            hi: tm(a.hi, ob, at),
            strict: a.strict,
            ord: a.order,
        };
        for (n, hs) in &st.held {
            for h in hs {
                let x = at(*n, self);
                out.push(P::Word {
                    w: h.word,
                    ord: h.order,
                    x,
                });
            }
        }
        for n in &st.empty {
            let x = at(*n, self);
            out.push(P::Nil(x));
        }
        for n in &st.single {
            let x = at(*n, self);
            out.push(P::Small(x));
        }
        for n in &st.full {
            let x = at(*n, self);
            out.push(P::Full(x));
        }
        for a in &st.atoms {
            let r = rel(a, self, at);
            out.push(P::Rel(r));
        }
        for (c, [yes, no]) in &st.conds {
            for (b, atoms) in [(true, yes), (false, no)] {
                for a in atoms {
                    let x = at(*c, self);
                    let r = rel(a, self, at);
                    out.push(P::Cond {
                        c: x,
                        yes: b,
                        rel: r,
                    });
                }
            }
        }
        for ((c, b), facts) in &st.tells {
            for (xs, h) in facts {
                let (c, x) = (at(*c, self), at(*xs, self));
                out.push(P::Tells {
                    c,
                    b: *b,
                    w: h.word,
                    ord: h.order,
                    x,
                });
            }
        }
        for (n, of) in &st.nots {
            let (n, of) = (at(*n, self), at(*of, self));
            out.extend([true, false].map(|b| P::Flip { n, b, of }));
        }
        for (n, b) in &st.bools {
            let c = at(*n, self);
            out.push(P::BoolIs { c, b: *b });
        }
        for (t, (xs, _, none)) in &st.taken {
            let (x, y) = (at(*t, self), at(*xs, self));
            out.push(P::NoneEmpties { t: x, xs: y });
            if *none {
                out.push(P::IsNone(x));
            }
        }
    }

    fn given(
        &mut self,
        g: &Given,
        pre: &mut QuickMap<Name, u32>,
        post: &mut QuickMap<Name, u32>,
    ) -> Vec<P> {
        let mut pv = |n: Name, ob: &mut Self| ob.name_var(pre, n);
        let qv = |n: Name, ob: &mut Self, pre: &mut QuickMap<Name, u32>| match post.get(&n) {
            Some(x) => *x,
            None => ob.name_var(pre, n),
        };
        match *g {
            Given::Extend { t, xs, v } => {
                let a = pv(xs, self);
                let v = match v {
                    Some(v) => pv(v, self),
                    None => self.var(),
                };
                let t = qv(t, self, pre);
                vec![P::Extends { t, xs: a, v }]
            }
            Given::Pop { xs, t } => {
                let a = pv(xs, self);
                let b = qv(xs, self, pre);
                let t = qv(t, self, pre);
                vec![P::Truncates { a, b, t }]
            }
            Given::Nil(n) => vec![P::Nil(qv(n, self, pre))],
            Given::Copy { .. } => Vec::new(),
            Given::Before { c, order, a, b } => {
                let (a, b) = (pv(a, self), pv(b, self));
                let c = qv(c, self, pre);
                vec![P::BoolEq {
                    c,
                    ord: order,
                    a,
                    b,
                }]
            }
            Given::Answers { c, xs, held } => vec![P::Tells {
                c: qv(c, self, pre),
                b: true,
                w: held.word,
                ord: held.order,
                x: qv(xs, self, pre),
            }],
            Given::Bool { n, b } => vec![P::BoolIs {
                c: qv(n, self, pre),
                b,
            }],
            Given::Not { n, of } => {
                let of = pv(of, self);
                let n = qv(n, self, pre);
                vec![P::Flip { n, b: true, of }, P::Flip { n, b: false, of }]
            }
            Given::Fact { n, held } => vec![P::Word {
                w: held.word,
                ord: held.order,
                x: qv(n, self, pre),
            }],
            // Proved from the state before the pop ([`Ob::adjacent`]).
            Given::Law { .. } => Vec::new(),
            Given::Branch { c, b } => vec![P::BoolIs { c: pv(c, self), b }],
            Given::Arm { t, bind } => {
                let t = pv(t, self);
                match bind {
                    Some(y) => vec![P::OptSome {
                        t,
                        y: qv(y, self, pre),
                    }],
                    None => Vec::new(),
                }
            }
            Given::ArmNone { t } => vec![P::IsNone(pv(t, self))],
        }
    }

    /// Proves each goal no hypothesis states, and checks each proof.
    fn goals(&mut self, goals: Vec<P>) -> Res<()> {
        for g in goals {
            if self.hyps.iter().any(|(p, _)| *p == g) {
                continue;
            }
            let ty = self.prop(&g)?;
            let pf = self
                .prove(&g)
                .ok_or_else(|| format!("no proof of `{}`", self.show(&g)))?;
            let binders = self.binders.clone();
            let t = self.bind(true, &binders, ty);
            let v = self.bind(false, &binders, pf);
            self.kernel(t, v).map_err(|e| {
                format!("the kernel refuses the proof of `{}`: {e:?}", self.show(&g))
            })?;
        }
        Ok(())
    }

    /// Checks that the closed `v` has the type `t`, a proposition.
    fn kernel(&mut self, t: ExprId, v: ExprId) -> Result<(), String> {
        let st = self.env.store();
        if st.bvars(t) > 0 || st.has_fvar(t) || st.bvars(v) > 0 || st.has_fvar(v) {
            return Err("a term with a free variable".into());
        }
        let sort = self.env.infer(t).map_err(|e| e.to_string())?;
        let sort = self.env.whnf(sort).map_err(|e| e.to_string())?;
        if !matches!(self.env.store().node(sort), Expr::Sort(_)) {
            return Err("a statement that is no type".into());
        }
        let found = self.env.infer(v).map_err(|e| e.to_string())?;
        match self.env.is_def_eq(found, t).map_err(|e| e.to_string())? {
            true => Ok(()),
            false => Err("a proof of another statement".into()),
        }
    }

    fn show(&self, p: &P) -> String {
        format!("{p:?}")
    }

    fn find(&self, p: &P) -> Option<ExprId> {
        self.hyps.iter().find(|(q, _)| q == p).map(|(_, h)| *h)
    }

    // Proof search.

    fn prove(&mut self, g: &P) -> Option<ExprId> {
        if let Some(h) = self.find(g) {
            return Some(h);
        }
        if self.depth > 12 {
            return None;
        }
        self.depth += 1;
        let out = self.prove_by_rule(g);
        self.depth -= 1;
        out
    }

    fn prove_by_rule(&mut self, g: &P) -> Option<ExprId> {
        match *g {
            P::Nil(x) => self.nil_of(x),
            P::Full(x) => {
                let mut ctx = Ctx {
                    at: QuickMap::default(),
                    known: Vec::new(),
                };
                self.term(Tm::Last(x), &mut ctx)?.1
            }
            P::Small(x) => self.small_of(x),
            P::Rel(r) => self.rel(r),
            P::Cond { c, yes, rel } => {
                (self.cond(c, yes, rel)).or_else(|| self.under(c, yes, &P::Rel(rel)))
            }
            P::Tells { c, b, w, ord, x } => self.under(c, b, &P::Word { w, ord, x }),
            P::NoneEmpties { t, xs } => {
                let (a, hp) = self.pop_into(xs, t)?;
                let (aa, b, o) = (self.arr_of(a), self.arr_of(xs), self.opt_of(t));
                Some(self.seq("std.logic.array-model.popNone", &[self.v, aa, b, o, hp]))
            }
            P::IsNone(t) => {
                let (a, b, hp) = self.pop_of(t)?;
                let hn = self.prove(&P::Nil(a))?;
                let (aa, bb, o) = (self.arr_of(a), self.arr_of(b), self.opt_of(t));
                Some(self.seq(
                    "std.logic.array-model.popOfNil",
                    &[self.v, aa, bb, o, hp, hn],
                ))
            }
            P::Word { w, ord, x } => self.word(w, ord, x),
            P::False => self.absurd(),
            _ => None,
        }
    }

    /// The pop given that left `b` and bound `t`: its `a` and its proof.
    fn pop_into(&self, b: u32, t: u32) -> Option<(u32, ExprId)> {
        self.hyps.iter().find_map(|(p, h)| match *p {
            P::Pop { a, b: b2, t: t2 } if b2 == b && t2 == t => Some((a, *h)),
            _ => None,
        })
    }

    fn pop_of(&self, t: u32) -> Option<(u32, u32, ExprId)> {
        self.hyps.iter().find_map(|(p, h)| match *p {
            P::Pop { a, b, t: t2 } if t2 == t => Some((a, b, *h)),
            _ => None,
        })
    }

    fn pop_left(&self, b: u32) -> Option<(u32, u32, ExprId)> {
        self.hyps.iter().find_map(|(p, h)| match *p {
            P::Pop { a, b: b2, t } if b2 == b => Some((a, t, *h)),
            _ => None,
        })
    }

    fn snoc_of(&self, t: u32) -> Option<(u32, u32, ExprId)> {
        self.hyps.iter().find_map(|(p, h)| match *p {
            P::SnocEq { t: t2, xs, v } if t2 == t => Some((xs, v, *h)),
            _ => None,
        })
    }

    /// `arr x` is empty.
    fn nil_of(&mut self, x: u32) -> Option<ExprId> {
        if let Some(h) = self.find(&P::Nil(x)) {
            return Some(h);
        }
        // The rest of a pop of an array of at most one element.
        if let Some((a, t, hp)) = self.pop_left(x) {
            let (aa, b, o) = (self.arr_of(a), self.arr_of(x), self.opt_of(t));
            if let Some(hs) = self.find(&P::Small(a)) {
                return Some(self.seq(
                    "std.logic.array-model.popAtMostOne",
                    &[self.v, aa, b, o, hp, hs],
                ));
            }
            if let Some(hn) = self.find(&P::IsNone(t)) {
                let pn = self.seq("std.logic.array-model.popNone", &[self.v, aa, b, o, hp]);
                return Some(self.app(pn, &[hn]));
            }
            if let Some(hn) = self.find(&P::Nil(a)) {
                let hs = self.seq("std.logic.array-model.atMostOneNil", &[self.v, aa, hn]);
                return Some(self.seq(
                    "std.logic.array-model.popAtMostOne",
                    &[self.v, aa, b, o, hp, hs],
                ));
            }
        }
        // A `None` arm of an `Option` whose `None` leaves `x` empty.
        let found = self.hyps.iter().find_map(|(p, h)| match *p {
            P::NoneEmpties { t, xs } if xs == x => Some((t, *h)),
            _ => None,
        });
        if let Some((t, h)) = found {
            if let Some(hn) = self.find(&P::IsNone(t)) {
                return Some(self.app(h, &[hn]));
            }
        }
        None
    }

    fn small_of(&mut self, x: u32) -> Option<ExprId> {
        if let Some(h) = self.find(&P::Small(x)) {
            return Some(h);
        }
        let a = self.arr_of(x);
        if let Some(h) = self.nil_of(x) {
            return Some(self.seq("std.logic.array-model.atMostOneNil", &[self.v, a, h]));
        }
        if let Some((xs, v, he)) = self.snoc_of(x) {
            let hn = self.nil_of(xs)?;
            let (b, y) = (self.arr_of(xs), self.vars[v as usize]);
            let s = self.seq("std.logic.array-model.snoc", &[self.v, b, y]);
            let ps = self.seq("std.logic.array-model.atMostOneSnoc", &[self.v, b, y, hn]);
            let p = self.pred(|ob, l| ob.seq("std.logic.array-model.atMostOne", &[ob.v, l]));
            let l = self.list_ty();
            return Some(self.back(l, p, a, s, he, ps));
        }
        if let Some((a2, t, hp)) = self.pop_left(x) {
            let hs = self.small_of(a2)?;
            let (aa, o) = (self.arr_of(a2), self.opt_of(t));
            let hn = self.seq(
                "std.logic.array-model.popAtMostOne",
                &[self.v, aa, a, o, hp, hs],
            );
            return Some(self.seq("std.logic.array-model.atMostOneNil", &[self.v, a, hn]));
        }
        None
    }

    /// `fun l => f l` over a list.
    fn pred(&mut self, f: impl FnOnce(&mut Self, ExprId) -> ExprId) -> ExprId {
        let l = self.list_ty();
        let x = self.local(l);
        let body = f(self, x);
        self.unbind(&[x]);
        self.bind(false, &[x], body)
    }

    /// `fun z => f z` over an element.
    fn pred_v(&mut self, f: impl FnOnce(&mut Self, ExprId) -> Res<ExprId>) -> Res<ExprId> {
        let z = self.local(self.v);
        let body = f(self, z);
        self.unbind(&[z]);
        Ok(self.bind(false, &[z], body?))
    }

    /// `back ty p a b (h : a = b) (q : p b) : p a`.
    fn back(
        &mut self,
        ty: ExprId,
        p: ExprId,
        a: ExprId,
        b: ExprId,
        h: ExprId,
        q: ExprId,
    ) -> ExprId {
        self.seq("std.logic.array-model.rewriteBack", &[ty, p, a, b, h, q])
    }

    /// `False`, from the hypotheses: an arm of `Some` on an `Option` known
    /// `None`.
    fn absurd(&mut self) -> Option<ExprId> {
        let somes: Vec<(u32, u32, ExprId)> = (self.hyps.iter())
            .filter_map(|(p, h)| match *p {
                P::OptSome { t, y } => Some((t, y, *h)),
                _ => None,
            })
            .collect();
        for (t, y, hs) in somes {
            if let Some(hn) = self.prove(&P::IsNone(t)) {
                let (f, o, yv) = (
                    self.k(vyrn_logic::FALSE, 0),
                    self.opt_of(t),
                    self.vars[y as usize],
                );
                return Some(self.seq(
                    "std.logic.array-model.someNone",
                    &[self.v, f, o, yv, hn, hs],
                ));
            }
        }
        None
    }

    fn cond(&mut self, c: u32, yes: bool, rel: Rel) -> Option<ExprId> {
        // `bool c = R a b`, read under the canonical order.
        let found = self.hyps.iter().find_map(|(p, h)| match *p {
            P::BoolEq { c: c2, ord, a, b } if c2 == c => Some((ord, a, b, *h)),
            _ => None,
        });
        let (ord, a, b, hg) = found?;
        let (bc, ty) = (self.bool_of(c), self.bool_ty());
        let lit = self.boolean(yes);
        let hty = self.eq(ty, bc, lit);
        let h = self.local(hty);
        let rab = self.compared(ord, a, b);
        self.unbind(&[h]);
        let rab = rab.ok()?;
        // `R a b = yes`, which is `lt R a b` or `le R b a`.
        let fact = self.seq("std.logic.array-model.condOf", &[bc, rab, lit, hg, h]);
        let stated = Rel {
            lo: if yes { Tm::Val(a) } else { Tm::Val(b) },
            hi: if yes { Tm::Val(b) } else { Tm::Val(a) },
            strict: yes,
            ord,
        };
        let out = (self.canon(stated) == self.canon(rel)).then_some(fact)?;
        Some(self.bind(false, &[h], out))
    }

    /// `c = b -> goal`: from the other answer, which `c` has, or from what
    /// `c = b` gives.
    fn under(&mut self, c: u32, b: bool, goal: &P) -> Option<ExprId> {
        let not = self.find(&P::BoolIs { c, b: !b });
        let hyps = self.hyps.len();
        self.hyp(P::BoolIs { c, b }).ok()?;
        let h = self.hyps[hyps].1;
        let pf = match not {
            Some(not) => {
                let (y, p) = (self.bool_of(c), self.prop(goal).ok());
                let (yes, no) = if b { (h, not) } else { (not, h) };
                p.map(|p| self.seq("std.logic.array-model.bothTrueFalse", &[y, p, yes, no]))
            }
            None => self.prove(goal),
        };
        self.hyps.truncate(hyps);
        self.unbind(&[h]);
        Some(self.bind(false, &[h], pf?))
    }

    /// `r` in its canonical order's direction.
    fn canon(&self, r: Rel) -> Rel {
        let sh = &self.shapes[r.ord];
        let ord = sh.canon;
        match sh.flipped {
            true => Rel {
                lo: r.hi,
                hi: r.lo,
                ord,
                ..r
            },
            false => Rel { ord, ..r },
        }
    }

    /// `r`, with its guards: introduces each, then finds a chain.
    fn rel(&mut self, r: Rel) -> Option<ExprId> {
        let guards = Self::guards(r);
        let mut at: QuickMap<Tm, ExprId> = QuickMap::default();
        let mut known: Vec<(Tm, ExprId)> = Vec::new();
        let mut bound = Vec::new();
        for g in &guards {
            if let Tm::Taken(t) = *g {
                let y = self.local(self.v);
                let (o, ty) = (self.opt_of(t), self.opt_ty());
                let s = self.some(y);
                let h = self.eq(ty, o, s);
                let hy = self.local(h);
                bound.extend([y, hy]);
                at.insert(*g, y);
                known.push((*g, hy));
            }
        }
        for g in &guards {
            if let Tm::Last(m) = *g {
                let a = self.arr_of(m);
                let ne = self.ne_nil(a);
                let h = self.local(ne);
                bound.push(h);
                known.push((*g, h));
            }
        }
        let body = self.rel_in(r, &at, &known);
        self.unbind(&bound);
        let body = body?;
        Some(self.bind(false, &bound, body))
    }

    /// `r`'s relation, unguarded, where the guards `known` hold: a guard on
    /// an empty array never holds, an atom relates a term to itself, or a
    /// chain of atoms relates them.
    fn rel_in(
        &mut self,
        r: Rel,
        at: &QuickMap<Tm, ExprId>,
        known: &[(Tm, ExprId)],
    ) -> Option<ExprId> {
        let goal = self.rel_body(r, at).ok()?;
        for (t, h) in known {
            if let Tm::Last(m) = *t {
                if let Some(hn) = self.nil_of(m) {
                    let a = self.arr_of(m);
                    let l = self.list_ty();
                    let _ = l;
                    return Some(
                        self.seq("std.logic.array-model.vacuous", &[self.v, goal, a, hn, *h]),
                    );
                }
            }
        }
        let mut ctx = Ctx {
            at: at.clone(),
            known: known.to_vec(),
        };
        self.chain(r, &mut ctx)
    }
}

/// The element each guarded term stands for where its guard holds, and the
/// guard's proof.
struct Ctx {
    at: QuickMap<Tm, ExprId>,
    known: Vec<(Tm, ExprId)>,
}

/// An edge of an order chain: `from <= to` or `from < to`, proved.
struct Edge {
    from: ExprId,
    to: ExprId,
    strict: bool,
    pf: ExprId,
}

impl<'e, 's> Ob<'e, 's> {
    /// The element of `t` where its guard holds in `ctx`, with what proves
    /// the guard: the context's, or a push or pop given.
    fn term(&mut self, t: Tm, ctx: &mut Ctx) -> Option<(ExprId, Option<ExprId>)> {
        match t {
            Tm::Val(x) => Some((self.vars[x as usize], None)),
            Tm::Last(m) => {
                let e = self.last(m);
                if let Some((_, h)) = ctx.known.iter().find(|(k, _)| *k == t) {
                    return Some((e, Some(*h)));
                }
                if let Some(h) = self.find(&P::Full(m)) {
                    return Some((e, Some(h)));
                }
                // A push leaves its array nonempty.
                if let Some((xs, v, he)) = self.snoc_of(m) {
                    let (a, b, y) = (self.arr_of(m), self.arr_of(xs), self.vars[v as usize]);
                    let h = self.seq("std.logic.array-model.eqSnocNotNil", &[self.v, a, b, y, he]);
                    return Some((e, Some(h)));
                }
                // A pop that took `y` leaves what it popped nonempty.
                let pops: Vec<(u32, u32, ExprId)> = (self.hyps.iter())
                    .filter_map(|(p, h)| match *p {
                        P::Pop { a, b, t } if a == m => Some((b, t, *h)),
                        _ => None,
                    })
                    .collect();
                for (b, tt, hp) in pops {
                    if let Some((y, hy)) = self.taken(tt, ctx) {
                        let (aa, bb, o) = (self.arr_of(m), self.arr_of(b), self.opt_of(tt));
                        let h = self.seq(
                            "std.logic.array-model.popNotNil",
                            &[self.v, aa, bb, o, y, hp, hy],
                        );
                        return Some((e, Some(h)));
                    }
                }
                None
            }
            Tm::Taken(tt) => {
                let (y, h) = self.taken(tt, ctx)?;
                Some((y, Some(h)))
            }
        }
    }

    /// The element `opt t` holds, with `opt t = some y`.
    fn taken(&mut self, t: u32, ctx: &Ctx) -> Option<(ExprId, ExprId)> {
        if let (Some(y), Some((_, h))) = (
            ctx.at.get(&Tm::Taken(t)),
            ctx.known.iter().find(|(k, _)| *k == Tm::Taken(t)),
        ) {
            return Some((*y, *h));
        }
        self.hyps.iter().find_map(|(p, h)| match *p {
            P::OptSome { t: t2, y } if t2 == t => Some((self.vars[y as usize], *h)),
            _ => None,
        })
    }

    /// Instantiates the guarded atom proof `h` of `r` in `ctx`.
    fn open(&mut self, r: Rel, h: ExprId, ctx: &mut Ctx) -> Option<(ExprId, ExprId, ExprId)> {
        let guards = Self::guards(r);
        let mut args = Vec::new();
        for g in &guards {
            if let Tm::Taken(t) = *g {
                let (y, hy) = self.taken(t, ctx)?;
                args.extend([y, hy]);
            }
        }
        for g in &guards {
            if let Tm::Last(_) = *g {
                let (_, h) = self.term(*g, ctx)?;
                args.push(h?);
            }
        }
        let lo = self.term(r.lo, ctx)?.0;
        let hi = self.term(r.hi, ctx)?.0;
        Some((lo, hi, self.app(h, &args)))
    }

    /// The edges of `ord`'s chains in `ctx`: each atom hypothesis whose
    /// guards hold, each branch atom whose condition a given answers, each
    /// pop's new last against what it took, and each element equality.
    fn edges(&mut self, ord: usize, ctx: &mut Ctx) -> Vec<Edge> {
        let mut out = Vec::new();
        let hyps = self.hyps.clone();
        for (p, h) in &hyps {
            match *p {
                P::Rel(r) if self.canon(r).ord == ord => {
                    let r = self.canon(r);
                    if let Some((lo, hi, pf)) = self.open(r, *h, ctx) {
                        out.push(Edge {
                            from: lo,
                            to: hi,
                            strict: r.strict,
                            pf,
                        });
                    }
                }
                P::Cond { c, yes, rel } if self.canon(rel).ord == ord => {
                    let is = P::BoolIs { c, b: yes };
                    if let Some(hb) = self.find(&is) {
                        let r = self.canon(rel);
                        let h = self.app(*h, &[hb]);
                        if let Some((lo, hi, pf)) = self.open(r, h, ctx) {
                            out.push(Edge {
                                from: lo,
                                to: hi,
                                strict: r.strict,
                                pf,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The element equalities of `ctx`: the last of a push is what it
    /// pushed, and the last of what a pop took from is what it took.
    fn equalities(&mut self, ctx: &mut Ctx) -> Vec<(ExprId, ExprId, ExprId)> {
        let mut out = Vec::new();
        let hyps = self.hyps.clone();
        for (p, h) in &hyps {
            match *p {
                P::SnocEq { t, xs, v } => {
                    let (a, b, y) = (self.arr_of(t), self.arr_of(xs), self.vars[v as usize]);
                    let pf = self.seq(
                        "std.logic.array-model.eqLastSnoc",
                        &[self.v, self.d, a, b, y, *h],
                    );
                    let l = self.last(t);
                    out.push((l, y, pf));
                }
                P::Pop { a, b, t } => {
                    if let Some((y, hy)) = self.taken(t, ctx) {
                        let (aa, bb, o) = (self.arr_of(a), self.arr_of(b), self.opt_of(t));
                        let pf = self.seq(
                            "std.logic.array-model.popLastEq",
                            &[self.v, self.d, aa, bb, o, y, *h, hy],
                        );
                        let l = self.last(a);
                        out.push((l, y, pf));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// A chain from `r.lo` to `r.hi` under `r`'s order: a search over the
    /// edges, each element moved to its representative through the
    /// equalities.
    fn chain(&mut self, r: Rel, ctx: &mut Ctx) -> Option<ExprId> {
        let r = self.canon(r);
        let (rel, w) = self.order(r.ord).ok()?;
        let lo = self.term(r.lo, ctx)?.0;
        let hi = self.term(r.hi, ctx)?.0;
        let eqs = self.equalities(ctx);
        let edges = self.edges(r.ord, ctx);
        // Representatives: each `a = b` maps `a` to `b`.
        let rep = |e: ExprId| -> ExprId {
            let mut e = e;
            for _ in 0..eqs.len() {
                match eqs.iter().find(|(a, _, _)| *a == e) {
                    Some((_, b, _)) => e = *b,
                    None => break,
                }
            }
            e
        };
        // Moves a proof of `P(rep x)` to `P(x)`, rewriting each step.
        let (rlo, rhi) = (rep(lo), rep(hi));
        if rlo == rhi && !r.strict {
            let p = self.seq("std.logic.array-model.notAfterRefl", &[self.v, rel, rlo, w]);
            return self.unrep(r, lo, hi, rlo, rhi, p, &eqs, rel);
        }
        // Breadth-first: (element, strict so far, proof of lo ~ element).
        let mut todo: Vec<(ExprId, bool, Option<ExprId>)> = vec![(rlo, false, None)];
        let mut seen: Vec<(ExprId, bool)> = Vec::new();
        let mut i = 0;
        while i < todo.len() {
            let (e, strict, pf) = todo[i];
            i += 1;
            if e == rhi && (strict || !r.strict) {
                let pf = match (pf, strict, r.strict) {
                    (Some(p), true, false) => self.seq(
                        "std.logic.array-model.notAfterOfPrecedes",
                        &[self.v, rel, rlo, rhi, w, p],
                    ),
                    (Some(p), _, _) => p,
                    (None, _, _) => continue,
                };
                return self.unrep(r, lo, hi, rlo, rhi, pf, &eqs, rel);
            }
            if seen.contains(&(e, strict)) || seen.len() > 64 {
                continue;
            }
            seen.push((e, strict));
            for k in 0..edges.len() {
                let (from, to) = (rep(edges[k].from), rep(edges[k].to));
                if from != e {
                    continue;
                }
                let step = self.unrep_edge(&edges[k], from, to, &eqs, rel)?;
                let s2 = strict || edges[k].strict;
                let next = match pf {
                    None => step,
                    Some(p) => {
                        let name = match (strict, edges[k].strict) {
                            (false, false) => "std.logic.array-model.notAfterTrans",
                            (true, false) => "std.logic.array-model.precedesNotAfter",
                            (false, true) => "std.logic.array-model.notAfterPrecedes",
                            (true, true) => "std.logic.array-model.precedesTrans",
                        };
                        self.seq(name, &[self.v, rel, rlo, e, to, w, p, step])
                    }
                };
                todo.push((to, s2, Some(next)));
            }
        }
        None
    }

    /// The proof of `edge` between the representatives of its ends.
    fn unrep_edge(
        &mut self,
        edge: &Edge,
        from: ExprId,
        to: ExprId,
        eqs: &[(ExprId, ExprId, ExprId)],
        rel: ExprId,
    ) -> Option<ExprId> {
        let name = if edge.strict {
            "std.logic.array-model.precedes"
        } else {
            "std.logic.array-model.notAfter"
        };
        let mut pf = edge.pf;
        let mut cur = (edge.from, edge.to);
        // Rewrite the left end forward to its representative.
        while cur.0 != from {
            let (a, b, h) = *eqs.iter().find(|(a, _, _)| *a == cur.0)?;
            let other = cur.1;
            let p = self
                .pred_v(|ob, z| Ok(ob.seq(name, &[ob.v, rel, z, other])))
                .ok()?;
            pf = self.fwd(p, a, b, h, pf)?;
            cur.0 = b;
        }
        while cur.1 != to {
            let (a, b, h) = *eqs.iter().find(|(a, _, _)| *a == cur.1)?;
            let other = cur.0;
            let p = self
                .pred_v(|ob, z| Ok(ob.seq(name, &[ob.v, rel, other, z])))
                .ok()?;
            pf = self.fwd(p, a, b, h, pf)?;
            cur.1 = b;
        }
        Some(pf)
    }

    /// From `h : a = b` and `q : P a`, a proof of `P b`.
    fn fwd(&mut self, p: ExprId, a: ExprId, b: ExprId, h: ExprId, q: ExprId) -> Option<ExprId> {
        Some(self.seq(
            "std.logic.array-model.rewriteForward",
            &[self.v, p, a, b, h, q],
        ))
    }

    /// Moves a proof between the representatives back to `lo` and `hi`.
    #[allow(clippy::too_many_arguments)]
    fn unrep(
        &mut self,
        r: Rel,
        lo: ExprId,
        hi: ExprId,
        rlo: ExprId,
        rhi: ExprId,
        pf: ExprId,
        eqs: &[(ExprId, ExprId, ExprId)],
        rel: ExprId,
    ) -> Option<ExprId> {
        let name = if r.strict {
            "std.logic.array-model.precedes"
        } else {
            "std.logic.array-model.notAfter"
        };
        // `lo` rewrites to `rlo` through a path of equations; `back` takes
        // each step from the representative back to the term.
        let mut path = Vec::new();
        let mut e = lo;
        while e != rlo {
            let (a, b, h) = *eqs.iter().find(|(a, _, _)| *a == e)?;
            path.push((a, b, h));
            e = b;
        }
        let mut pf = pf;
        for (a, b, h) in path.into_iter().rev() {
            let p = self
                .pred_v(|ob, z| Ok(ob.seq(name, &[ob.v, rel, z, rhi])))
                .ok()?;
            pf = self.back(self.v, p, a, b, h, pf);
        }
        let mut path = Vec::new();
        let mut e = hi;
        while e != rhi {
            let (a, b, h) = *eqs.iter().find(|(a, _, _)| *a == e)?;
            path.push((a, b, h));
            e = b;
        }
        for (a, b, h) in path.into_iter().rev() {
            let p = self
                .pred_v(|ob, z| Ok(ob.seq(name, &[ob.v, rel, lo, z])))
                .ok()?;
            pf = self.back(self.v, p, a, b, h, pf);
        }
        Some(pf)
    }
}

/// A std intrinsic whose clause the logic proves of its model: the clause is
/// a theorem, no postulate. The model of a `Map` is std/logic/map-model's, its
/// entries in insertion order.
pub struct Modeled {
    /// The type key of the `impl` the member is declared in, and its name.
    pub owner: &'static str,
    pub member: &'static str,
    /// The model of the call and what it is a function of. Only the test
    /// that checks each entry reads these three.
    #[cfg_attr(not(test), allow(dead_code))]
    model: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    of: Of,
    /// The theorem whose statement is each part of the clause over the
    /// model: its atoms, its frames, its implications, what it states of
    /// every element of the result, then what it states at each key.
    #[cfg_attr(not(test), allow(dead_code))]
    theorems: &'static [&'static str],
}

/// What the model of a [`Modeled`] member takes and answers. Each takes the
/// receiver before the call.
#[cfg_attr(not(test), allow(dead_code))]
enum Of {
    /// The key and, where `valued`, a value of any choice; the receiver after
    /// the call.
    Update { valued: bool },
    /// The key; the result, with the receiver as it was.
    Read,
    /// The receiver alone; the result, with the receiver as it was.
    Whole,
}

/// Every std intrinsic whose clause is a theorem of its model.
pub const MODELED: &[Modeled] = &[
    Modeled {
        owner: "Map",
        member: "atSet",
        model: "std.logic.map-model.set",
        of: Of::Update { valued: true },
        theorems: &[
            "std.logic.map-model.hasSetSelf",
            "std.logic.map-model.hasSetOther",
        ],
    },
    Modeled {
        owner: "Map",
        member: "remove",
        model: "std.logic.map-model.remove",
        of: Of::Update { valued: false },
        theorems: &[
            "std.logic.map-model.hasRemoveSelf",
            "std.logic.map-model.hasRemoveOther",
        ],
    },
    Modeled {
        owner: "Map",
        member: "at",
        model: "std.logic.map-model.get",
        of: Of::Read,
        theorems: &["std.logic.map-model.hasNotNone"],
    },
    Modeled {
        owner: "Map",
        member: "keys",
        model: "std.logic.map-model.keyList",
        of: Of::Whole,
        theorems: &[
            "std.logic.map-model.keyCount",
            "std.logic.map-model.hasEachKey",
            "std.logic.map-model.eachKeyIsListed",
        ],
    },
];

/// The model of each function an atom of a modeled clause calls, by the
/// member name its builtin row or link spells.
#[cfg(test)]
const MODEL_ATOMS: &[(&str, &str)] = &[("has", "std.logic.map-model.has")];

/// The model of the items a walk of a map meets, `m.nth(i)` for each `i`.
#[cfg(test)]
const MODEL_ITEMS: &str = "std.logic.map-model.keyList";

#[cfg(test)]
impl Certifier {
    /// Whether the kernel accepts `m.theorem` as a proof of `f`'s result
    /// clause read over the model: each atom `f(self, k)` as the model's
    /// function over the receiver after the call, `old(self)` as the receiver
    /// before, and each frame as `forall j, j ≠ k -> g(after, j) = g(before, j)`.
    /// An array the call answers is the model's list, so `all(i.., f(value[i]))`
    /// is `forall j, inList(value, j) -> f(j)`, and `any(i.., value[i] == j)`
    /// is `inList(value, j)`.
    pub fn models(&mut self, f: &vyrn_frontend::ast::Function, m: &Modeled) -> Result<(), String> {
        use vyrn_frontend::core::check::{
            carries, frames, implications, opaques, Ensures, Flow, Head, Implied, Keyed, Opaque,
            Term as Element, To,
        };
        let decls: QuickMap<String, vyrn_frontend::ast::TypeDecl> = QuickMap::default();
        let orders = vyrn_frontend::order::Names::default();
        let atoms = opaques(f, &decls, &orders).map_err(|(_, r)| r.render())?;
        let atoms: Vec<_> = atoms.into_iter().filter(|(k, _)| k.is_none()).collect();
        let frames = frames(f, &decls, &orders).map_err(|(_, r)| r.render())?;
        let params = f.params.len();
        let mark = self.env.store.mark();
        let mut session = self.env.session();
        let laws = Laws::default();
        let mut ob = Ob::new(&mut session, &mut self.cache, &[], &laws, &[]);
        let z = ob.env.store().zero();
        let one = ob.env.store().succ(z);
        let ty = ob.env.store().sort(one);
        let (key, val) = (ob.local(ty), ob.local(ty));
        let same = ob.equality(key);
        let inst = same[0];
        let entry = ob.at("std.logic.map-model.Entry");
        let entry = ob.app(entry, &[key, val]);
        let list = ob.at("std.logic.List");
        let map = ob.app(list, &[entry]);
        let before = ob.local(map);
        let k = ob.local(key);
        let mut binders = vec![key, val];
        binders.extend(same);
        binders.push(before);
        let mut call = vec![key, val, inst, before];
        if !matches!(m.of, Of::Whole) {
            binders.push(k);
            call.push(k);
        }
        if matches!(m.of, Of::Update { valued: true }) {
            let v = ob.local(val);
            binders.push(v);
            call.push(v);
        }
        let call_fn = ob.at(m.model);
        let answer = ob.app(call_fn, &call);
        let update = matches!(m.of, Of::Update { .. });
        let after = if update { answer } else { before };
        // A name of the clause: the result, `self` after the call, `k` and
        // `old(self)`.
        let name = |e: &Element| match e {
            Element::Side(s) => match s.alone() {
                Some(o) if o.part.is_none() => match o.of {
                    vyrn_frontend::core::Val::Name(n) => Some(n.index()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let term = |i: usize| match i {
            0 if !update => Some(answer),
            1 => Some(after),
            2 if params > 1 => Some(k),
            i if i == 1 + params => Some(before),
            _ => None,
        };
        let model = |h: &Head| match h {
            Head::Call(n, _) => {
                let n = n.trim_start_matches('@');
                let member = vyrn_frontend::ast::owner_of(n).map_or(n, |(_, m)| m);
                MODEL_ATOMS
                    .iter()
                    .find(|(a, _)| *a == member)
                    .map(|(_, d)| *d)
            }
            Head::Compare(_) | Head::Is { .. } => None,
        };
        let mut parts = Vec::new();
        let bool_ty = ob.bool_ty();
        // `o`, where the argument at `at.0` is `at.1`.
        let atom = |o: &Opaque, at: Option<(usize, ExprId)>, ob: &mut Ob| {
            let def = model(&o.head)
                .ok_or_else(|| format!("an atom the model does not define: {:?}", o.head))?;
            let arg = |(i, a)| match at {
                Some((k, j)) if k == i => Some(j),
                _ => name(a).and_then(term),
            };
            let args = (o.args.iter().enumerate().map(arg))
                .collect::<Option<Vec<_>>>()
                .ok_or("an argument the model does not name")?;
            let mut all = vec![key, val, inst];
            all.extend(args);
            let def = ob.at(def);
            let lhs = ob.app(def, &all);
            let rhs = ob.boolean(!o.neg);
            Ok::<_, String>(ob.eq(bool_ty, lhs, rhs))
        };
        if let Some(e) = Ensures::of(f, &decls, &orders, m.member).map_err(|(_, r)| r.render())? {
            let len = Some(vyrn_frontend::prelude::LENGTH);
            if e.grows(0, len, len, &|_| true) != Some((0, Some(0))) {
                return Err("a length the model does not read".into());
            }
            let of = ob.at("std.logic.array-model.lengthOf");
            let (kept, held) = (ob.app(of, &[key, answer]), ob.app(of, &[entry, before]));
            let nat = ob.at("std.logic.Nat");
            parts.push(ob.eq(nat, kept, held));
        }
        // The answer is the walk's items where the two are one function of the map.
        let walks = Flow::Items { from: 0 }.atoms(params);
        for (_, s) in &atoms {
            match walks.contains(&s.atom) && m.model == MODEL_ITEMS {
                true => {}
                false => parts.push(atom(&s.atom, None, &mut ob)?),
            }
        }
        for fr in &frames {
            let def = model(&fr.atom.head).ok_or("a frame the model does not define")?;
            let j = ob.local(key);
            let at = |s: ExprId, ob: &mut Ob| {
                let mut all = vec![key, val, inst];
                for (i, a) in fr.atom.args.iter().enumerate() {
                    match i == fr.key {
                        true => all.push(j),
                        false => all.push(match name(a).and_then(term) {
                            Some(x) if x == after => s,
                            Some(x) => x,
                            None => return None,
                        }),
                    }
                }
                let def = ob.at(def);
                Some(ob.app(def, &all))
            };
            let now = at(after, &mut ob).ok_or("a frame argument the model does not name")?;
            let was = at(before, &mut ob).ok_or("a frame argument the model does not name")?;
            let same = ob.eq(bool_ty, now, was);
            let body = match fr.every {
                true => same,
                false => {
                    let kk = term(2).ok_or("a frame with no key")?;
                    let ne = ob.ne(key, j, kk);
                    ob.arrow(ne, same)
                }
            };
            parts.push(ob.bind(true, &[j], body));
            ob.unbind(&[j]);
        }
        for i in implications(f, &decls, &orders).map_err(|(_, r)| r.render())? {
            let (Some(("None", 0)), [then]) = (Implied::variant(&i.when), &i.then[..]) else {
                return Err(format!(
                    "an implication the model does not read: {}",
                    i.says
                ));
            };
            let some = ob.at("std.option.Option");
            let some = ob.app(some, &[val]);
            let none = ob.at("std.option.Option.None");
            let none = ob.app(none, &[val]);
            let when = ob.eq(some, answer, none);
            let then = atom(&then.atom, None, &mut ob)?;
            parts.push(ob.arrow(when, then));
        }
        // `forall j, from(j) -> to(j)`, a side with no atom as `j` an element
        // of the result.
        let each = |from: Option<&Keyed>, to: Option<&Keyed>, ob: &mut Ob| {
            let j = ob.local(key);
            let side = |k: Option<&Keyed>, ob: &mut Ob| match k {
                Some(k) => atom(&k.atom, Some((k.key, j)), ob),
                None => {
                    let def = ob.at("std.logic.map-model.inList");
                    let held = ob.app(def, &[key, inst, answer, j]);
                    let on = ob.boolean(true);
                    Ok(ob.eq(bool_ty, held, on))
                }
            };
            let (from, to) = (side(from, ob)?, side(to, ob)?);
            let body = ob.arrow(from, to);
            let all = ob.bind(true, &[j], body);
            ob.unbind(&[j]);
            Ok::<_, String>(all)
        };
        for b in Ensures::bounded(f, &decls, &orders) {
            let (o, at) = b.each().ok_or("a quantifier the model does not read")?;
            parts.push(each(None, Some(&Keyed::of(&o, at)), &mut ob)?);
        }
        for c in carries(f, &decls, &orders) {
            let to = match &c.to {
                To::Holds(k) => Some(k),
                To::Element => None,
            };
            parts.push(each(Some(&c.from), to, &mut ob)?);
        }
        if parts.len() != m.theorems.len() {
            return Err(format!(
                "a clause of {} parts proved by {} theorems",
                parts.len(),
                m.theorems.len()
            ));
        }
        let mut out = Ok(());
        for (part, theorem) in parts.into_iter().zip(m.theorems) {
            let statement = ob.bind(true, &binders, part);
            let proof = ob.at(theorem);
            out = out.and_then(|()| {
                ob.kernel(statement, proof)
                    .map_err(|e| format!("{theorem}: {e}"))
            });
        }
        drop(session);
        self.env.store.release(mark);
        self.cache.consts.clear();
        out
    }
}

impl Modeled {
    /// The declaration: a member of a builtin's home, or of a role impl in
    /// std/types/builtins.
    pub fn decl(&self) -> Option<&'static vyrn_frontend::ast::Function> {
        use vyrn_frontend::prelude;
        let row =
            (prelude::METHODS.iter()).find(|r| r.owner == self.owner && r.name == self.member);
        if let Some(r) = row {
            return prelude::method_decl(r.internal());
        }
        (prelude::built_in_impls().iter())
            .filter(|i| vyrn_frontend::types::built_in_key(&i.ty) == Some(self.owner))
            .flat_map(|i| i.methods.iter().chain(&i.places))
            .find(|f| f.name == self.member)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The members of `Map` the compiler carries out state their clauses with
    /// no body to prove them; each part is the statement of a theorem of std/logic/map-model.
    #[test]
    fn each_modeled_clause_is_its_theorem() {
        let mut c = Certifier {
            env: map_model(),
            cache: Cache::default(),
        };
        for m in MODELED {
            let f = m.decl().expect("the modeled member is declared");
            assert!(f.ret_clause.is_some(), "{} states a clause", m.member);
            if let Err(why) = c.models(f, m) {
                panic!("{}.{}: {why}", m.owner, m.member);
            }
        }
    }

    /// std/logic/map-model's theorems, proved from its Vyrn source.
    fn map_model() -> vyrn_logic::Env {
        let std = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
        let std = std.canonicalize().expect("the std tree");
        let path = std.join("logic/map-model.vyrn");
        let slash = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
        let src = std::fs::read_to_string(&path).expect("std/logic/map-model.vyrn");
        let opts = vyrn_frontend::loader::LoadOptions {
            std_root: Some(slash(&std)),
            expansions: vyrn_frontend::project::Expansions::shared(),
            ..Default::default()
        };
        let resolver = vyrn_frontend::loader::DiskResolver;
        let program = crate::pipeline::load(&src, &slash(&path), &opts, &resolver, None)
            .expect("std/logic/map-model checks");
        crate::theorem::library(&program, "std.logic.map-model")
            .expect("std/logic/map-model's theorems prove")
    }

    /// Each rule the walk keeps a key atom by is its theorem's statement.
    #[test]
    fn each_key_rule_is_its_theorem() {
        let mut c = Certifier::new();
        for r in [
            KeyRule::FrameKeep,
            KeyRule::EveryKeep,
            KeyRule::FrameSame,
            KeyRule::SameTrans,
        ] {
            if let Err(why) = c.rule(r) {
                panic!("{r:?}: {why}");
            }
        }
    }
}

/// The laws: each word at each order a predicate the obligation holds for
/// every choice of, and each law it reads a premise of that predicate.
impl<'e, 's> Ob<'e, 's> {
    /// The first of the orders equal to order `ord`, so equal orders share
    /// one predicate.
    fn ord_key(&self, ord: usize) -> usize {
        let o = &self.ords[ord];
        self.ords.iter().position(|x| x == o).unwrap_or(ord)
    }

    /// The index of `o` among the orders, added where it is new.
    fn ord_of(&mut self, o: &Order) -> usize {
        match self.ords.iter().position(|x| x == o) {
            Some(i) => i,
            None => {
                self.ords.push(o.clone());
                self.ords.len() - 1
            }
        }
    }

    /// The local `List V -> Prop` the word `w` at order `ord` stands for.
    fn word_pred(&mut self, w: usize, ord: usize) -> ExprId {
        let key = (w, self.ord_key(ord));
        if let Some(&p) = self.words.get(&key) {
            return p;
        }
        let l = self.list_ty();
        let z = self.env.store().zero();
        let prop = self.env.store().sort(z);
        let ty = self.arrow(l, prop);
        let p = self.local(ty);
        self.words.insert(key, p);
        p
    }

    /// `p (arr x)` for the word `w` at `ord`, over the local `x`.
    fn pred_at(&mut self, w: usize, ord: usize, x: ExprId) -> ExprId {
        let p = self.word_pred(w, ord);
        let a = self.app(self.arr, &[x]);
        self.app(p, &[a])
    }

    /// The local that assumes the law `k`, built once per obligation.
    fn premise(&mut self, k: Premise) -> Res<ExprId> {
        if let Some(&h) = self.premises.get(&k) {
            return Ok(h);
        }
        let ty = self.premise_ty(k);
        let h = self.local(ty?);
        self.premises.insert(k, h);
        Ok(h)
    }

    /// The statement of the law `k`, closed over its variables.
    fn premise_ty(&mut self, k: Premise) -> Res<ExprId> {
        let fresh = |ob: &mut Self, n: usize| -> Vec<u32> { (0..n).map(|_| ob.var()).collect() };
        let pop = |ob: &mut Self, a: u32, b: u32, t: u32| {
            let (x, y, o) = (ob.arr_of(a), ob.arr_of(b), ob.opt_of(t));
            ob.seq("std.logic.array-model.popped", &[ob.v, x, y, o])
        };
        let (vs, body) = match k {
            Premise::Small { w, ord } => {
                let vs = fresh(self, 1);
                let a = self.arr_of(vs[0]);
                let small = self.seq("std.logic.array-model.atMostOne", &[self.v, a]);
                let p = self.pred_at(w, ord, self.vars[vs[0] as usize]);
                (vs, Ok(self.arrow(small, p)))
            }
            Premise::Prefix { w, ord } => {
                let vs = fresh(self, 3);
                let h = pop(self, vs[0], vs[1], vs[2]);
                let pa = self.pred_at(w, ord, self.vars[vs[0] as usize]);
                let pb = self.pred_at(w, ord, self.vars[vs[1] as usize]);
                let inner = self.arrow(pa, pb);
                (vs, Ok(self.arrow(h, inner)))
            }
            Premise::Extend { w, ord, strict } => {
                let vs = fresh(self, 2);
                let (a, y) = (vs[0], vs[1]);
                let pa = self.pred_at(w, ord, self.vars[a as usize]);
                let arr = self.arr_of(a);
                let ne = self.ne_nil(arr);
                let r = Rel {
                    lo: Tm::Last(a),
                    hi: Tm::Val(y),
                    strict,
                    ord,
                };
                let rel = self.rel_body(r, &QuickMap::default());
                let snoc = self.seq(
                    "std.logic.array-model.snoc",
                    &[self.v, arr, self.vars[y as usize]],
                );
                let p = self.word_pred(w, ord);
                let ps = self.app(p, &[snoc]);
                let body = rel.map(|rel| {
                    let r = self.arrow(rel, ps);
                    let n = self.arrow(ne, r);
                    self.arrow(pa, n)
                });
                (vs, body)
            }
            Premise::Adjacent { w, ord, strict } => {
                let vs = fresh(self, 3);
                let (a, b, t) = (vs[0], vs[1], vs[2]);
                let h = pop(self, a, b, t);
                let pa = self.pred_at(w, ord, self.vars[a as usize]);
                let r = Rel {
                    lo: Tm::Last(b),
                    hi: Tm::Taken(t),
                    strict,
                    ord,
                };
                let body = self.guarded(r).map(|g| {
                    let inner = self.arrow(pa, g);
                    self.arrow(h, inner)
                });
                (vs, body)
            }
            Premise::Implies { from, to } => {
                let vs = fresh(self, 1);
                let x = self.vars[vs[0] as usize];
                let p = self.pred_at(from.0, from.1, x);
                let q = self.pred_at(to.0, to.1, x);
                (vs, Ok(self.arrow(p, q)))
            }
        };
        let locals: Vec<ExprId> = vs.iter().map(|v| self.vars[*v as usize]).collect();
        self.unbind(&locals);
        let body = body?;
        Ok(self.bind(true, &locals, body))
    }

    /// `arr x` holds the word `w` at order `ord`: a hypothesis states it, a
    /// law of short arrays, of pushes or of pops gives it, or a chain of
    /// implications passes it from a word a hypothesis states.
    fn word(&mut self, w: usize, ord: usize, x: u32) -> Option<ExprId> {
        let laws = self.laws;
        let o = self.ords[ord].clone();
        let xv = self.vars[x as usize];
        if laws.small(w, &o) {
            if let Some(hs) = self.small_of(x) {
                let h = self.premise(Premise::Small { w, ord }).ok()?;
                return Some(self.app(h, &[xv, hs]));
            }
        }
        if laws.prefix(w, &o) {
            if let Some((a, t, hp)) = self.pop_left(x) {
                if let Some(hw) = self.prove(&P::Word { w, ord, x: a }) {
                    let h = self.premise(Premise::Prefix { w, ord }).ok()?;
                    let (av, tv) = (self.vars[a as usize], self.vars[t as usize]);
                    return Some(self.app(h, &[av, xv, tv, hp, hw]));
                }
            }
        }
        if ord < self.shapes.len() {
            for strict in laws.extend(w, &o) {
                if let Some(pf) = self.extended(w, ord, x, strict) {
                    return Some(pf);
                }
            }
        }
        // A chain from a word a hypothesis states of the same array.
        let stated: Vec<(usize, usize, ExprId)> = (self.hyps.iter())
            .filter_map(|(p, h)| match *p {
                P::Word {
                    w: w2,
                    ord: o2,
                    x: x2,
                } if x2 == x => Some((w2, o2, *h)),
                _ => None,
            })
            .collect();
        for (w2, o2, h2) in stated {
            let from = self.ords[o2].clone();
            let Some(path) = laws.path(w2, &from, w, &o, crate::fact_flow::DEPTH) else {
                continue;
            };
            let mut pf = h2;
            let mut at = (w2, self.ord_key(o2));
            for (wn, on) in path.into_iter().skip(1) {
                let to = (wn, self.ord_of(&on));
                let to = (to.0, self.ord_key(to.1));
                let h = self.premise(Premise::Implies { from: at, to }).ok()?;
                pf = self.app(h, &[xv, pf]);
                at = to;
            }
            return Some(pf);
        }
        None
    }

    /// `arr x` holds `w` at `ord` as a push onto an array that held it, of a
    /// value the order puts after its last.
    /// Where nothing shows `arr xs` nonempty, the two cases of it: an empty
    /// one makes the push short, which a law of short arrays reads.
    fn extended(&mut self, w: usize, ord: usize, x: u32, strict: bool) -> Option<ExprId> {
        let (xs, v, he) = self.snoc_of(x)?;
        if let Some(hf) = self.prove(&P::Full(xs)) {
            return self.extended_full(w, ord, x, strict, (xs, v, he), hf);
        }
        if self.find(&P::Nil(xs)).is_some() {
            return None;
        }
        let goal = self.prop(&P::Word { w, ord, x }).ok()?;
        let a = self.arr_of(xs);
        let nil = self.is_nil(xs);
        let hn = self.local(nil);
        self.hyps.push((P::Nil(xs), hn));
        let empty = self.prove(&P::Word { w, ord, x });
        self.hyps.pop();
        self.unbind(&[hn]);
        let empty = self.bind(false, &[hn], empty?);
        let ne = self.ne_nil(a);
        let hf = self.local(ne);
        self.hyps.push((P::Full(xs), hf));
        let full = self.extended_full(w, ord, x, strict, (xs, v, he), hf);
        self.hyps.pop();
        self.unbind(&[hf]);
        let full = self.bind(false, &[hf], full?);
        Some(self.seq(
            "std.logic.array-model.nilCases",
            &[self.v, goal, a, empty, full],
        ))
    }

    /// [`Ob::extended`] where `hf` proves `arr xs` nonempty.
    fn extended_full(
        &mut self,
        w: usize,
        ord: usize,
        x: u32,
        strict: bool,
        (xs, v, he): (u32, u32, ExprId),
        hf: ExprId,
    ) -> Option<ExprId> {
        let hw = self.prove(&P::Word { w, ord, x: xs })?;
        let r = Rel {
            lo: Tm::Last(xs),
            hi: Tm::Val(v),
            strict,
            ord,
        };
        let hr = self.prove(&P::Rel(r))?;
        let hr = self.app(hr, &[hf]);
        let h = self.premise(Premise::Extend { w, ord, strict }).ok()?;
        let (xsv, vv) = (self.vars[xs as usize], self.vars[v as usize]);
        let q = self.app(h, &[xsv, vv, hw, hf, hr]);
        let p = self.word_pred(w, ord);
        let (l, a, b) = (self.list_ty(), self.arr_of(x), self.arr_of(xs));
        let s = self.seq("std.logic.array-model.snoc", &[self.v, b, vv]);
        Some(self.back(l, p, a, s, he, q))
    }

    /// Assumes the atom a law of adjacent elements gives of a pop of `arr a`
    /// into `arr b` binding `opt t`, where the kernel finds `a` held the law's
    /// word; nothing where it does not, so a fact read from the atom fails.
    fn adjacent(&mut self, a: u32, b: u32, t: u32, held: Held, strict: bool) {
        let Some(hp) = (self.hyps.iter()).find_map(|(p, h)| match *p {
            P::Pop {
                a: a2,
                b: b2,
                t: t2,
            } if (a2, b2, t2) == (a, b, t) => Some(*h),
            _ => None,
        }) else {
            return;
        };
        let (w, ord) = (held.word, held.order);
        let Some(hw) = self.prove(&P::Word { w, ord, x: a }) else {
            return;
        };
        let Ok(h) = self.premise(Premise::Adjacent { w, ord, strict }) else {
            return;
        };
        let (av, bv, tv) = (
            self.vars[a as usize],
            self.vars[b as usize],
            self.vars[t as usize],
        );
        let pf = self.app(h, &[av, bv, tv, hp, hw]);
        let r = Rel {
            lo: Tm::Last(b),
            hi: Tm::Taken(t),
            strict,
            ord,
        };
        self.hyps.push((P::Rel(r), pf));
    }
}

/// A rule the fact judgment keeps an opaque atom by across a call that
/// writes the atom's argument (`fact_flow`'s `framed` and `same_kept`), each
/// the statement of a theorem of std/logic/array-model. A rule states nothing of a
/// program, so a test checks each once, and no compile loads the logic for it.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum KeyRule {
    /// A guarded frame keeps an atom at a key other than the call's.
    FrameKeep,
    /// A frame that keeps every key keeps every atom.
    EveryKeep,
    /// A guarded frame keeps every key where the atom at its key holds the
    /// same truth before and after.
    FrameSame,
    /// Keeping every key composes.
    SameTrans,
}

#[cfg(test)]
impl KeyRule {
    fn theorem(self) -> &'static str {
        match self {
            KeyRule::FrameKeep => "std.logic.array-model.frameKeep",
            KeyRule::EveryKeep => "std.logic.array-model.everyKeep",
            KeyRule::FrameSame => "std.logic.array-model.frameSame",
            KeyRule::SameTrans => "std.logic.array-model.sameTrans",
        }
    }
}

#[cfg(test)]
impl Certifier {
    /// Whether the kernel accepts the theorem of `r` as a proof of the rule
    /// the walk applies, stated here over any `f : S -> K -> Bool`.
    fn rule(&mut self, r: KeyRule) -> Result<(), String> {
        let mark = self.env.store.mark();
        let mut session = self.env.session();
        let laws = Laws::default();
        let mut ob = Ob::new(&mut session, &mut self.cache, &[], &laws, &[]);
        let z = ob.env.store().zero();
        let one = ob.env.store().succ(z);
        let ty = ob.env.store().sort(one);
        let (st, key) = (ob.local(ty), ob.local(ty));
        let mut binders = vec![st, key];
        if r == KeyRule::FrameSame {
            binders.extend(ob.equality(key));
        }
        let b = ob.bool_ty();
        let kb = ob.arrow(key, b);
        let fty = ob.arrow(st, kb);
        let f = ob.local(fty);
        binders.push(f);
        let o = (r == KeyRule::SameTrans).then(|| ob.local(st));
        binders.extend(o);
        let (s, t) = (ob.local(st), ob.local(st));
        binders.extend([s, t]);
        let at = |ob: &mut Ob, x: ExprId, j: ExprId| ob.app(f, &[x, j]);
        let eq = |ob: &mut Ob, a: ExprId, c: ExprId| ob.eq(b, a, c);
        let ne = |ob: &mut Ob, j: ExprId, k: ExprId| ob.ne(key, j, k);
        // `forall j, [j ≠ k ->] f x j = f y j`.
        let frame = |ob: &mut Ob, x: ExprId, y: ExprId, k: Option<ExprId>| {
            let j = ob.local(key);
            let (l, r) = (at(ob, x, j), at(ob, y, j));
            let mut body = eq(ob, l, r);
            if let Some(k) = k {
                let n = ne(ob, j, k);
                body = ob.arrow(n, body);
            }
            let out = ob.bind(true, &[j], body);
            ob.unbind(&[j]);
            out
        };
        let statement = match r {
            KeyRule::FrameKeep | KeyRule::EveryKeep => {
                let k = (r == KeyRule::FrameKeep).then(|| ob.local(key));
                binders.extend(k);
                let (j, c) = (ob.local(key), ob.local(b));
                binders.extend([j, c]);
                let fr = frame(&mut ob, t, s, k);
                let held = at(&mut ob, s, j);
                let held = eq(&mut ob, held, c);
                let goal = at(&mut ob, t, j);
                let mut goal = eq(&mut ob, goal, c);
                if let Some(k) = k {
                    let n = ne(&mut ob, j, k);
                    goal = ob.arrow(n, goal);
                }
                let body = ob.arrow(held, goal);
                ob.arrow(fr, body)
            }
            KeyRule::FrameSame => {
                let (k, c) = (ob.local(key), ob.local(b));
                binders.extend([k, c]);
                let fr = frame(&mut ob, t, s, Some(k));
                let before = at(&mut ob, s, k);
                let before = eq(&mut ob, before, c);
                let after = at(&mut ob, t, k);
                let after = eq(&mut ob, after, c);
                let goal = frame(&mut ob, t, s, None);
                let body = ob.arrow(after, goal);
                let body = ob.arrow(before, body);
                ob.arrow(fr, body)
            }
            KeyRule::SameTrans => {
                let o = o.expect("bound above");
                let a = frame(&mut ob, t, s, None);
                let c = frame(&mut ob, s, o, None);
                let goal = frame(&mut ob, t, o, None);
                let body = ob.arrow(c, goal);
                ob.arrow(a, body)
            }
        };
        let statement = ob.bind(true, &binders, statement);
        let proof = ob.seq(r.theorem(), &[]);
        let out = ob.kernel(statement, proof);
        drop(session);
        self.env.store.release(mark);
        self.cache.consts.clear();
        out
    }
}
