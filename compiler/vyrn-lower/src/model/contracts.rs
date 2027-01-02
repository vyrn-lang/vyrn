//! What bodies promise each other: entry facts, results, and what a call leaves of an array.

use super::*;

/// A part of an [`Invariant`]: a field's value, its length or each of its
/// elements, by the field's name, or the constant one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Val(String),
    Len(String),
    Elem(String),
    One,
}

/// What a body keeps of its parameter of that number, an integer array it
/// takes by `modify`, or whose elements it answers, or a record it takes by
/// `modify`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Every element it leaves lies between two the array held at entry.
    Elems(usize),
    /// The length never falls.
    Grows(usize),
    /// The length never rises.
    Shrinks(usize),
    /// Every element of the result lies between two the array held at entry.
    Result(usize),
    /// The length of each field whose bit is set, by the field's place in the
    /// record's declaration, a string or an array.
    Fields(usize, u64),
    /// The length of none of those fields falls.
    Longer(usize, u64),
}

impl Keep {
    /// The number of the parameter.
    pub fn param(self) -> usize {
        let (Keep::Elems(k)
        | Keep::Grows(k)
        | Keep::Shrinks(k)
        | Keep::Result(k)
        | Keep::Fields(k, _)
        | Keep::Longer(k, _)) = self;
        k
    }
}

/// The slots an array's least and greatest element and its length take, for
/// what a body keeps of a parameter ([`Keep`]).
#[derive(Clone, Copy)]
pub(super) struct Marks {
    pub(super) least: usize,
    pub(super) most: usize,
    pub(super) length: usize,
}

/// The most parameters [`Marks`] are kept for.
pub(super) const MARKED: usize = 7;

/// The most `old(..)` operands of a callee's clause a whole-body proof keeps,
/// and past them the most fields of [`Keep::Longer`] it marks, of the body's
/// own parameters and of a call's arguments. The slots are the ghosts' that
/// [`Marks`] leave.
pub(super) const OLDS: usize = 8;

pub(super) const LONGER: usize = 5;

/// What whole-body proofs assume of a program and every body shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contracts {
    /// The invariants each record declaration keeps, a generic one's at any
    /// type arguments, by its name: every value of it a run meets holds
    /// each, but a record a body writes field by field, between its writes.
    pub of: BTreeMap<String, Vec<Invariant>>,
    /// The facts each body assumes where it starts, over the values
    /// and lengths of its parameters and of their fields, a parameter `k`
    /// named `Name(k + 1)`: every call of it shows them of its arguments.
    pub pre: QuickMap<FnId, Vec<crate::facts::Lin>>,
    /// What each body shows where it returns, over the values and
    /// lengths of its result, of its parameters and of the parameters'
    /// fields, the result named `Name(0)`: the
    /// facts of every return, and those of every return of a value at
    /// least zero. A call outside the body's recursion assumes them.
    pub post: QuickMap<FnId, (Vec<crate::facts::Lin>, Vec<crate::facts::Lin>)>,
    /// What each body keeps of the integer arrays it takes by `modify`, over
    /// any elements they held at entry: a call outside the body's recursion
    /// assumes it of its arguments.
    pub keeps: QuickMap<FnId, Vec<Keep>>,
    /// Each body and the number of a parameter it owns whose length a fact of
    /// its `post` names as it was at entry ([`steady`]). At a return the array
    /// may be gone, so any other owned parameter says nothing to a call.
    pub steady: QuickSet<(FnId, usize)>,
    /// Each body's recursion: bodies of one group reach each other by calls.
    /// A call within a group assumes no `post`, so none is read circularly.
    pub group: QuickMap<FnId, usize>,
    /// The instances of each generic function: a call of one reads the
    /// contracts of the instance it runs.
    pub instances: std::sync::Arc<crate::elide::Instances>,
    /// The type of each parameter of a body whose facts name a parameter's
    /// field: a field's place means the same field only in an argument of
    /// the same type.
    pub params: std::sync::Arc<QuickMap<FnId, Vec<Type>>>,
    /// The declared result clause of each body that has one: it checks or
    /// proves the clause before each return, so every call assumes it.
    pub states: std::sync::Arc<QuickMap<FnId, Ensures>>,
    /// Each declaration whose invariants a body failed to show, by the
    /// first such body: what `vyrn why` names.
    pub broken: BTreeMap<String, FnId>,
    /// Each body whose entry facts a caller failed to show, by that caller.
    pub broken_pre: QuickMap<FnId, FnId>,
    /// Each body whose `post` its own returns failed to show.
    pub broken_post: QuickSet<FnId>,
}

impl Contracts {
    /// The row whose body call row `rhs` runs ([`crate::elide::runs`]).
    pub(crate) fn runs(&self, rhs: &Rhs) -> Option<FnId> {
        crate::elide::runs(&self.instances, rhs)
    }

    /// Whether no record declaration keeps an invariant.
    pub fn is_empty(&self) -> bool {
        self.of.values().all(Vec::is_empty)
    }
}

/// The numbers of the parameters of `body` it owns and names the length of in
/// a fact of `post`, and whose array no row grows, shrinks or hands to a call
/// that may: the facts of its length may hold of the one at entry, which
/// each return then shows ([`Arrays::post_shown`]).
pub fn steady(body: &Body, post: &[crate::facts::Lin]) -> Vec<usize> {
    use crate::facts::Term;
    let holds = |p: Name| {
        let mut of = QuickSet::from_iter([p]);
        rows(&body.stmts).all(|(s, _)| {
            let named = |a: &Arg| match a {
                Arg::Val(Val::Name(n)) => Some(*n),
                Arg::Place(p) => p.root(),
                Arg::Val(Val::Lit(_)) => None,
            };
            if let St::Let(n, Rhs::Val(Val::Name(m)) | Rhs::Read(Place::Name(m))) = s {
                if of.contains(m) {
                    of.insert(*n);
                }
            }
            let (St::Let(_, Rhs::Call { callee, args, .. })
            | St::Do {
                rhs: Rhs::Call { callee, args, .. },
                ..
            }) = s
            else {
                return true;
            };
            !(args.iter()).any(|(a, cap)| {
                (*cap == vyrn_frontend::ast::Capability::Modify || pushes(callee) || pops(callee))
                    && named(a).is_some_and(|n| of.contains(&n))
            })
        })
    };
    (body.params.iter().take(MARKED).enumerate())
        .filter(|(_, p)| {
            let info = &body.names[p.index()];
            info.releases && !info.is_modify_param()
        })
        .filter(|(k, _)| {
            (post.iter().flat_map(|f| &f.terms))
                .any(|(t, _)| matches!(t, Term::Len(n) if n.index() == k + 1))
        })
        .filter(|(_, p)| holds(**p))
        .map(|(k, _)| k)
        .collect()
}

/// What a model takes of the record [`Contracts`]: it assumes each where a
/// record comes from elsewhere (a parameter, a call's result, an element),
/// and where `oblige`, it shows each where a record a body holds goes
/// elsewhere (an argument, a stored, pushed or returned value, a parameter
/// at a return), with every other check assumed: what [`obligations`]
/// reads.
#[derive(Clone, Copy)]
pub struct Contract<'a> {
    pub contracts: &'a Contracts,
    /// Those of `contracts` a body with `oblige` set shows.
    pub shows: &'a Contracts,
    pub types: &'a Types,
    pub oblige: bool,
}

/// The record declarations of a name of type `ty`, each with the prefix its
/// fields' flat names take ([`flat`]): the record's own, and each record
/// field's, by the field's name and a dot.
pub(super) fn record_decls(
    ty: &Type,
    types: &Types,
    prefix: &str,
    out: &mut Vec<(String, String)>,
) {
    let (Type::Named(d) | Type::App(vyrn_frontend::ast::Head::Decl(d), _)) = ty else {
        return;
    };
    let Some(fs) = record_fields(ty, types).filter(|_| out.len() <= WIDE) else {
        return;
    };
    out.push((prefix.to_string(), d.to_string()));
    for f in &fs {
        record_decls(&f.ty, types, &format!("{prefix}{}.", f.name), out);
    }
}

/// The flat prefix ([`flat`]) of what field place `p` of a name holds;
/// `None` for any other place.
pub(super) fn field_path(p: &Place) -> Option<String> {
    match p {
        Place::Name(_) => Some(String::new()),
        Place::Field(b, f) => Some(format!("{}{f}.", field_path(b)?)),
        _ => None,
    }
}

/// That each array `ss` pushes to is no longer than [`LENGTHS`], those in its
/// loops too where `within`.
pub(super) fn grown(ss: &[Stmt], within: bool) -> Vec<Poly> {
    let mut out = Vec::new();
    for s in ss {
        match s {
            Stmt::Push(a, _) => out.extend(len_at(*a).map(|n| Poly::var(n, -1).shift(LENGTHS))),
            Stmt::Block(b) => out.extend(grown(b, within)),
            Stmt::Ite(_, a, b) if within => {
                out.extend([grown(a, within), grown(b, within)].concat())
            }
            Stmt::Loop { body, .. } if within => out.extend(grown(body, within)),
            _ => {}
        }
    }
    let mut kept: Vec<Poly> = Vec::new();
    out.retain(|p| {
        !kept.contains(p) && {
            kept.push(p.clone());
            true
        }
    });
    out
}

/// `len a = x`, as pairs `0 <= p`: array `a` has as many elements as slot
/// `x` says.
pub(super) fn tied(a: usize, x: usize) -> Vec<Poly> {
    let Some(len) = len_at(a) else {
        return Vec::new();
    };
    let d = Poly::var(len, 1).plus(&Poly::var(x, 1), -1);
    vec![d.scale(-1), d]
}

/// The field slots of `body`'s records whose elements an invariant of `c`
/// bounds.
pub(super) fn bounded_fields(body: &Body, slots: &Slots, c: &Contract) -> Vec<usize> {
    let mut out = Vec::new();
    for (x, info) in body.names.iter().enumerate() {
        if !slots.record(x) {
            continue;
        }
        let mut decls = Vec::new();
        record_decls(&info.ty, c.types, "", &mut decls);
        for (prefix, d) in decls {
            let both = [c.contracts, c.shows].map(|k| k.of.get(&d));
            for (part, _) in both.into_iter().flatten().flatten().flatten() {
                let Part::Elem(f) = part else { continue };
                let name = format!("{prefix}{f}");
                let of = slots.fields(x).find(|(_, g)| g.name == name);
                let held = |g: &Field| slots.list_elem(&g.ty).is_some_and(|t| bounds(t).is_some());
                match of {
                    Some((y, g)) if held(g) && !out.contains(&y) => out.push(y),
                    _ => {}
                }
            }
        }
    }
    out
}

/// For each name of `body`, whether a value it holds, or an element of its
/// array, may come to index an array, be compared with one that does, be an
/// argument, or be what a contract bounds, a record's where `fields`: the elements of any other array show
/// nothing.
pub(super) fn needed(body: &Body, c: &Contract, fields: bool) -> Vec<bool> {
    use crate::facts::{Lin, Term};
    let of = c.contracts;
    // Whether a fact of `fs` is over the value of interface name `k`.
    let values = |fs: Option<&Vec<Lin>>, k: usize| {
        (fs.into_iter().flatten().flat_map(|f| &f.terms))
            .any(|(t, _)| matches!(t, Term::Val(n) if n.index() == k))
    };
    let mut need = vec![false; body.names.len()];
    let set = |v: &Val, need: &mut Vec<bool>| match v {
        Val::Name(n) => !std::mem::replace(&mut need[n.index()], true),
        Val::Lit(_) => false,
    };
    fn indexes(p: &Place, f: &mut dyn FnMut(&Val)) {
        match p {
            Place::Elem(q, i) => {
                f(i);
                indexes(q, f);
            }
            Place::Field(q, _) | Place::Key(q, _) => indexes(q, f),
            _ => {}
        }
    }
    let named = |a: &Arg| match a {
        Arg::Val(v) => Some(v.clone()),
        Arg::Place(p) => p.root().map(Val::Name),
    };
    let keeps = body.id.and_then(|f| of.keeps.get(&f));
    let elems = |k: &&Keep| !matches!(k, Keep::Fields(..) | Keep::Longer(..));
    for k in keeps.into_iter().flatten().filter(elems) {
        let p = body.params.get(k.param());
        need[p.map_or(0, |p| p.index())] |= p.is_some();
    }
    let answers = (body.id).is_some_and(|f| values(of.post.get(&f).map(|(all, _)| all), 0))
        || (keeps.into_iter().flatten()).any(|k| matches!(k, Keep::Result(_)));
    for (s, _) in rows(&body.stmts) {
        let rhs = match s {
            St::Let(_, rhs) | St::Do { rhs, .. } => rhs,
            St::Store { place, value, .. } => {
                indexes(place, &mut |v| _ = set(v, &mut need));
                if fields && matches!(place, Place::Field(..)) {
                    set(value, &mut need);
                }
                continue;
            }
            St::Return { value: Some(v), .. } if answers => {
                set(v, &mut need);
                continue;
            }
            _ => continue,
        };
        match rhs {
            Rhs::Read(p) | Rhs::Take(p) => indexes(p, &mut |v| _ = set(v, &mut need)),
            Rhs::Call { args, .. } => {
                let g = of.runs(rhs);
                for (k, (a, _)) in args.iter().enumerate() {
                    if g.is_some_and(|g| values(of.pre.get(&g), k + 1)) {
                        named(a).map(|v| set(&v, &mut need));
                    }
                }
            }
            Rhs::Make(Ctor::Record(..), vs) if fields => {
                for v in vs {
                    set(v, &mut need);
                }
            }
            _ => {}
        }
    }
    // What a needed name takes its value from is needed.
    let mut more = true;
    while std::mem::take(&mut more) {
        for (s, _) in rows(&body.stmts) {
            match s {
                St::Let(n, _) if need[n.index()] => {
                    s.operands(&mut |v, _| more |= set(v, &mut need));
                }
                St::Store { place, value, .. } if place.root().is_some_and(|n| need[n.index()]) => {
                    more |= set(value, &mut need);
                }
                _ => {}
            }
            // What a needed value is compared with bounds it.
            if let St::Let(_, Rhs::Prim(Op::Bin(op), vs, _)) = s {
                let orders = matches!(op, BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq);
                let of = |v: &Val| matches!(v, Val::Name(n) if need[n.index()]);
                if orders && vs.iter().any(of) {
                    for v in vs {
                        more |= set(v, &mut need);
                    }
                }
            }
            // An argument a call writes takes what the others hold.
            if let St::Let(_, Rhs::Call { args, .. })
            | St::Do {
                rhs: Rhs::Call { args, .. },
                ..
            } = s
            {
                let writes = (args.iter())
                    .filter(|(_, cap)| *cap == vyrn_frontend::ast::Capability::Modify)
                    .filter_map(|(a, _)| named(a))
                    .any(|v| matches!(v, Val::Name(n) if need[n.index()]));
                for v in args.iter().filter(|_| writes).filter_map(|(a, _)| named(a)) {
                    more |= set(&v, &mut need);
                }
            }
        }
    }
    need
}

/// Those of the field slots `ys` that hold one array through the whole body:
/// each store into the field puts back the array the body took from it,
/// grown or not, and none replaces a record around it.
pub(super) fn put_back(body: &Body, slots: &Slots, ys: &[usize]) -> Vec<usize> {
    let slot = |p: &Place| {
        let Place::Field(q, f) = p else { return None };
        let (n, prefix) = path(q)?;
        slots.field(n.index(), &format!("{prefix}{f}"))
    };
    let mut from: Vec<Option<usize>> = vec![None; body.names.len()];
    let mut out = ys.to_vec();
    for (s, _) in rows(&body.stmts) {
        match s {
            St::Let(n, rhs) => {
                from[n.index()] = match rhs {
                    Rhs::Take(p) => slot(p),
                    Rhs::Val(Val::Name(m)) | Rhs::Read(Place::Name(m)) => from[m.index()],
                    Rhs::Call { callee, args, .. } if grows(callee) => match args.first() {
                        Some((Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)) => {
                            from[m.index()]
                        }
                        _ => None,
                    },
                    _ => None,
                }
            }
            St::Store { place, value, .. } => {
                let same = |y: usize| {
                    slot(place) == Some(y)
                        && matches!(value, Val::Name(m) if from[m.index()] == Some(y))
                };
                let Some((n, prefix)) = path(place) else {
                    continue;
                };
                let under = |y: usize| {
                    (slots.fields(n.index())).any(|(x, f)| {
                        x == y && (f.name.starts_with(&prefix) || slot(place) == Some(y))
                    })
                };
                out.retain(|y| !under(*y) || same(*y));
            }
            _ => {}
        }
    }
    out
}

/// Whether a row of `body` may leave each name's record other than as it
/// arrived, where [`Arrays::assumed`] gave it its invariants: a row writes
/// into it, takes a part of it, or passes a part of it to a call that
/// modifies it, or a row binds it other than to a call's result, a payload
/// or a record no name holds. A name no row leaves so holds its invariants from
/// where it arrives on, so it shows them nowhere.
pub(super) fn dirty(body: &Body) -> Vec<bool> {
    let mut out = vec![false; body.names.len()];
    let mut mark = |p: &Place| {
        if let Some(n) = p.root() {
            out[n.index()] = true;
        }
    };
    let mut bound = Vec::new();
    for (s, _) in rows(&body.stmts) {
        match s {
            St::Store { place, .. } => mark(place),
            St::Let(n, rhs) => match rhs {
                Rhs::Take(p) => {
                    mark(p);
                    // What it takes out of a name may be broken.
                    if !Arrays::held_elsewhere(p) {
                        bound.push(*n);
                    }
                }
                Rhs::Call { .. } => {}
                Rhs::Read(p) if Arrays::held_elsewhere(p) => {}
                _ => bound.push(*n),
            },
            _ => {}
        }
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, cap) in args {
                if let (
                    Arg::Place(p),
                    vyrn_frontend::ast::Capability::Modify
                    | vyrn_frontend::ast::Capability::Consume,
                ) = (a, cap)
                {
                    if !matches!(p, Place::Name(_)) {
                        mark(p);
                    }
                }
            }
        }
    }
    for n in bound {
        out[n.index()] = true;
    }
    out
}

/// The name `rhs` converts to the type of `n`, where that type holds every
/// value of the name's own.
pub(super) fn widened(body: &Body, n: Name, rhs: &Rhs) -> Option<Name> {
    let of = |n: Name| bounds(&body.names[n.index()].ty);
    let Rhs::Prim(Op::Conv(_), args, _) = rhs else {
        return None;
    };
    let [Val::Name(m)] = args[..] else {
        return None;
    };
    let (from, to) = (of(m)?, of(n)?);
    (to.0 <= from.0 && from.1 <= to.1).then_some(m)
}

/// Whether each name of `body` is at least zero by its one `let`, and nothing
/// else writes it, a store or a call that takes it by `modify`: a length, a
/// literal, a mask by a literal, a conversion of a narrower word that has no
/// sign, or another such name.
pub(super) fn naturals(body: &Body) -> Vec<bool> {
    let mut out = vec![false; body.names.len()];
    let writes = crate::elide::writes_count(&body.stmts, body.names.len());
    crate::elide::each_row(&body.stmts, &mut |s| {
        let St::Let(n, rhs) = s else { return };
        out[n.index()] = writes[n.index()] == 1
            && match rhs {
                Rhs::Read(Place::Field(_, f)) => is_length(f),
                Rhs::Val(Val::Lit(Lit::Int(c))) => *c >= 0,
                Rhs::Val(Val::Name(m)) => out[m.index()],
                Rhs::Prim(Op::Bin(BinOp::BitAnd), args, _) => {
                    (args.iter()).any(|a| matches!(a, Val::Lit(Lit::Int(c)) if *c >= 0))
                }
                Rhs::Prim(..) => (widened(body, *n, rhs))
                    .and_then(|m| bounds(&body.names[m.index()].ty))
                    .is_some_and(|(lo, _)| lo >= 0),
                _ => false,
            };
    });
    out
}

/// The slot of a fact's term `t` that names a field of record name `x` by
/// its place in the declaration: a word field's for its value, and a list
/// field's, which holds its length, for its length.
pub(super) fn field_slot(
    body: &Body,
    slots: &Slots,
    types: &Types,
    x: usize,
    t: &crate::facts::Term,
) -> Option<usize> {
    use crate::facts::Term;
    let (Term::Field(_, i) | Term::Col(_, i)) = t else {
        return None;
    };
    let declared = vyrn_frontend::types::record_fields(&body.names[x].ty, types)?;
    let name = &declared.get(*i as usize)?.name;
    let (y, f) = slots.fields(x).find(|(_, f)| f.name == *name)?;
    let word = bounds(&f.ty).is_some();
    match t {
        Term::Field(..) => word,
        _ => !word && slots.list_elem(&f.ty).is_some(),
    }
    .then_some(y)
}

/// The facts of `given` over `body`'s parameters the model states: each
/// whose every term is a word parameter's value, a list parameter's
/// length, or either of a record parameter's field ([`field_slot`]), a term
/// of parameter `k` naming it as `Name(k + 1)`. The value of an array is
/// each of its elements, at [`Slots::bound`].
pub(super) fn entry(
    body: &Body,
    slots: &Slots,
    types: &Types,
    given: &[crate::facts::Lin],
) -> Vec<Poly> {
    use crate::facts::Term;
    let poly = |f: &crate::facts::Lin| {
        let mut out = Poly::constant(i128::from(f.c));
        for (t, k) in &f.terms {
            let p = *body.params.get(t.name()?.index().checked_sub(1)?)?;
            let x = p.index();
            let at = match t {
                Term::Val(_) if slots.words(x) => get_at(x, slots.bound())?,
                Term::Val(_) if !slots.whole(x) && !slots.list(x) => x,
                Term::Len(_) if slots.list(x) => len_at(x)?,
                t => field_slot(body, slots, types, x, t)?,
            };
            out = out.plus(&Poly::var(at, i128::from(*k)), 1);
        }
        Some(out)
    };
    given.iter().filter_map(poly).collect()
}
