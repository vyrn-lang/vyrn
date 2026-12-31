//! The reading of a body: its rows as statements, with the clauses around them.

use super::*;

/// Whether the model of `body` reads each row, reads no oracle (a call's
/// value, [`any`]) and assumes nothing: each
/// run of it from one entry is the program's one run, traps included.
pub fn exact(body: &Body, slots: &Slots) -> bool {
    read_whole(body, slots, Mode::Shows).is_ok_and(|(ss, whole)| whole && evaluates(&ss))
}

/// [`prog`], and whether it reads each row: no row left any value
/// ([`Arrays::unread`]).
pub(super) fn read_whole(
    body: &Body,
    slots: &Slots,
    mode: Mode,
) -> Result<(Vec<Stmt>, bool), Unfit> {
    let whole = std::cell::Cell::new(true);
    let ss = model_of(body, slots, &whole, mode, None)?;
    Ok((ss, whole.get()))
}

pub(super) fn model_of(
    body: &Body,
    slots: &Slots,
    whole: &std::cell::Cell<bool>,
    mode: Mode,
    contract: Option<Contract>,
) -> Result<Vec<Stmt>, Unfit> {
    // A lambda reads copies of what it captures, so it writes no name of the
    // body's. Its own rows are another frame's, which a body proves beside its
    // own ([`crate::vcgen::removed`], [`crate::vcgen::obliged`]).
    if !body.lambdas.is_empty() && contract.is_none() {
        return Err("a lambda");
    }
    if slots.bound() + INNER + FRESH >= WIDE {
        return Err("more names than a clause numbers");
    }
    let mut read = vec![false; body.names.len()];
    for (s, _) in rows(&body.stmts) {
        s.operands(&mut |v, u| {
            if let (Val::Name(m), false) = (v, matches!(u, Use::Bind | Use::Release)) {
                read[m.index()] = true;
            }
        });
    }
    let mut lets = vec![0u32; body.names.len()];
    for (s, _) in rows(&body.stmts) {
        if let St::Let(n, _) = s {
            lets[n.index()] += 1;
        }
    }
    // A switch arm's binder no row binds is bound once, by its arm.
    for (s, _) in rows(&body.stmts) {
        if let St::Switch { arms, .. } = s {
            for b in arms.iter().flat_map(|a| &a.binds) {
                if lets[b.index()] == 0 {
                    lets[b.index()] = 1;
                }
            }
        }
    }
    let once: Vec<bool> = lets.iter().map(|k| *k == 1).collect();
    let natural = naturals(body);
    let dirty = match contract {
        Some(_) => dirty(body),
        None => Vec::new(),
    };
    let reassigned = reassigned(body, slots);
    let unread: Vec<usize> = (read.iter().enumerate())
        .filter(|(_, r)| !**r)
        .map(|(n, _)| n)
        .collect();
    // An implication that names the result is checked at each return over the
    // value it hands back.
    let result = Name(0);
    let names_result = (body.implied.iter())
        .flat_map(|i| i.when.iter().chain(&i.then))
        .any(|s| s.atom.reads(result));
    let bounded = contract.map_or(Vec::new(), |c| bounded_fields(body, slots, &c));
    let needed = contract.map_or(vec![false; body.names.len()], |c| {
        needed(body, &c, !bounded.is_empty())
    });
    let own: Vec<bool> = (0..body.names.len())
        .map(|x| needed[x] && reassigned[x] && once[x] && slots.words(x))
        .collect();
    let build = |ghosts: &Ghosts| -> Result<Vec<Stmt>, Unfit> {
        let mut m = Arrays {
            slots,
            root: (0..body.names.len()).collect(),
            known: Vec::new(),
            unread: unread.clone(),
            depth: 0,
            returned: names_result.then_some(body),
            body,
            ghosts,
            sized: (body.params.iter())
                .map(|p| p.index())
                .filter(|p| slots.list(*p))
                .collect(),
            views: vec![None; body.names.len()],
            once: once.clone(),
            natural: natural.clone(),
            reassigned: reassigned.clone(),
            whole: true,
            kept: mode != Mode::Shows,
            mode,
            contract,
            dirty: dirty.clone(),
            shown: vec![false; dirty.len()],
            every: Default::default(),
            stable: put_back(body, slots, &bounded),
            fields: bounded.clone(),
            fresh: Vec::new(),
            holds: vec![None; body.names.len()],
            own: own.clone(),
            needed: needed.clone(),
        };
        // An array another array is stored into is its length alone, which
        // its name's slot holds from its first row on: a `let`, or a store
        // in an arm where the name is declared before the arms.
        for n in (0..body.names.len()).filter(|n| reassigned[*n]) {
            m.views[n] = m.havoc_elem(n);
        }
        let mut ss = m.rows(&body.stmts)?;
        // A record parameter holds its invariants where the body starts, and
        // must hold them again at each return: a write may have changed it.
        // An exported body's arguments come from the host, which shows
        // nothing.
        let held: Vec<Poly> = (body.params.iter())
            .filter(|_| !body.export)
            .flat_map(|p| m.invariant(p.index()))
            .collect();
        // A run that falls off the end returns there.
        if contract.is_some_and(|c| c.oblige) && !crate::core::returns(&body.stmts) {
            ss.extend(m.at_return());
            ss.extend(m.post_shown(None));
            ss.extend(m.keeps_shown(None));
        }
        if !held.is_empty() {
            ss.insert(0, m.given(held));
        }
        ss.splice(0..0, m.keeps_marked());
        // The body's entry facts, which every call shows.
        let given = (contract.zip(body.id))
            .and_then(|(c, f)| Some((c, c.contracts.pre.get(&f)?)))
            .map(|(c, fs)| entry(body, slots, c.types, fs))
            .unwrap_or_default();
        if !given.is_empty() {
            ss.insert(0, m.given(given));
        }
        for p in &body.params {
            let ys: Vec<usize> = slots.fields(p.index()).map(|(y, _)| y).collect();
            for y in ys.into_iter().filter_map(|y| m.tracked(y)) {
                ss.splice(0..0, m.any_elems(y, y));
            }
        }
        // A loop may keep what a contract states of each element, where the
        // walk's own pass over the loop knew of no such fact.
        let mut every: Vec<Quant> = Vec::new();
        for q in m.every.take() {
            if !every.contains(&q) {
                every.push(q);
            }
        }
        // An array stored over in a loop holds what the array stored states.
        let calls: Vec<usize> = (0..MARKED)
            .filter_map(|k| m.marks(k, true))
            .flat_map(|m| [m.least, m.most])
            .collect();
        for x in m.fresh.iter().copied().filter(|x| m.own[*x]) {
            let of: Vec<Quant> = (every.iter())
                .filter(|q| {
                    !q.body
                        .iter()
                        .any(|p| calls.iter().any(|c| p.ts.keys().flatten().any(|t| t == c)))
                })
                .filter_map(|q| q.over(x))
                .collect();
            for q in of {
                if !every.contains(&q) {
                    every.push(q);
                }
            }
        }
        if !every.is_empty() {
            each_loop(&mut ss, &mut |elems| {
                let new = every.iter().filter(|q| !elems.contains(q));
                let new: Vec<Quant> = new.cloned().collect();
                elems.extend(new);
            });
        }
        whole.set(m.whole);
        // The arrays of a parameter's records start of one length.
        for p in body.params.iter().filter(|p| slots.records(p.index())) {
            let polys = same_lengths(slots, p.index())?;
            ss.insert(0, Stmt::Assume(polys, Vec::new()));
        }
        if !crate::core::returns(&body.stmts) {
            ss.push(Stmt::Ret(Ex::Lit(0)));
        }
        if body.implied.is_empty() && body.needs.is_empty() {
            return Ok(ss);
        }
        if names_result {
            let (entry, _) = implied(body, slots, ghosts, None)?;
            return Ok(entry.into_iter().chain(ss).collect());
        }
        let (entry, at_ret) = implied(body, slots, ghosts, None)?;
        Ok(entry
            .into_iter()
            .chain(before_returns(ss, &at_ret))
            .collect())
    };
    // A first build finds the ghosts the clauses read; a second reads them.
    let mut ghosts = Ghosts {
        kept: mode != Mode::Shows,
        ..Ghosts::default()
    };
    let first = build(&ghosts);
    let wanted = ghosts.wanted.take();
    if wanted.is_empty() {
        return first;
    }
    if wanted.len() > GHOSTS {
        return Err("more ghosts than the model keeps");
    }
    ghosts.known = (wanted.into_iter().enumerate())
        .map(|(i, (k, a))| (k, a, slots.ghost + i))
        .collect();
    let ss = build(&ghosts)?;
    let mut init = Vec::new();
    for (k, a, g) in &ghosts.known {
        call_stmts(
            *k,
            vec![*a],
            Vec::new(),
            &[*a],
            *g,
            (slots, ghosts.kept),
            &mut init,
        )?;
        // Nothing wrote the array yet, so it is what it was.
        if slots.calls[*k].claims.same {
            init.push(Stmt::Assume(vec![Poly::var(*g, 1).shift(-1)], Vec::new()));
        }
    }
    let mut temp = slots.ghost + GHOSTS;
    Ok(init
        .into_iter()
        .chain(reghost(ss, &ghosts, slots, &mut temp)?)
        .collect())
}

/// Each statement of `ss` with `pre` before each `return`.
fn before_returns(ss: Vec<Stmt>, pre: &[Stmt]) -> Vec<Stmt> {
    let each = |ss: Vec<Stmt>| before_returns(ss, pre);
    (ss.into_iter())
        .map(|s| match s {
            Stmt::Ret(e) => Stmt::Block(pre.iter().cloned().chain([Stmt::Ret(e)]).collect()),
            Stmt::Block(b) => Stmt::Block(each(b)),
            Stmt::Ite(c, a, b) => Stmt::Ite(c, each(a), each(b)),
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => Stmt::Loop {
                inv,
                quants,
                body: each(body),
                line,
                heads,
                elems,
            },
            s => s,
        })
        .collect()
}

/// The statements that read the implications of `body`'s result clause:
/// where the body starts, the value of each atom that reads `old(..)`, and
/// before each return, the value of each other atom, then for each
/// implication `P ==> Q`, where each atom of `P` holds, a check of each atom
/// of `Q`. None where [`Ghosts::kept`] says the
/// function's own proof shows them.
pub(super) fn implied(
    body: &Body,
    slots: &Slots,
    ghosts: &Ghosts,
    result: Option<&Val>,
) -> Result<(Vec<Stmt>, Vec<Stmt>), Unfit> {
    let params = body.params.len();
    // A name of the clause: the result, the value `result` a return hands
    // back, a parameter, or `old(..)` of one, which the body reads
    // where it starts.
    let by = |n: usize| match n.checked_sub(1) {
        None => result.cloned(),
        Some(k) if k < params => Some(Val::Name(body.params[k])),
        Some(k) => body.params.get(k - params).map(|p| Val::Name(*p)),
    };
    let old = |o: &Opaque| (1 + params..1 + 2 * params).any(|n| o.reads(Name(n as u32)));
    // The parameters the body writes, whose value where it ends may differ.
    let mut written = vec![false; params];
    for (s, _) in rows(&body.stmts) {
        let mut mark = |m: &Name| {
            if let Some(k) = body.params.iter().position(|p| p == m) {
                written[k] = true;
            }
        };
        s.operands(&mut |v, u| {
            if let (Val::Name(m), Use::Root | Use::Bind) = (v, u) {
                mark(m);
            }
        });
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, c) in args {
                if let (
                    Arg::Place(Place::Name(m)) | Arg::Val(Val::Name(m)),
                    vyrn_frontend::ast::Capability::Modify,
                ) = (a, c)
                {
                    mark(m);
                }
            }
        }
    }
    let mixed =
        |o: &Opaque| old(o) && (0..params).any(|k| written[k] && o.reads(Name(1 + k as u32)));
    let names_result = (body.implied.iter())
        .flat_map(|i| i.when.iter().chain(&i.then))
        .any(|s| s.atom.reads(Name(0)));
    let (mut entry, mut at_ret, mut checks) = (Vec::new(), Vec::new(), Vec::new());
    let mut next = slots.clause;
    for i in body.implied.iter().filter(|_| !ghosts.kept) {
        // An atom of `Q` is read where `P` holds, so a value it computes,
        // as an index, need fit only there.
        let mut inner = Vec::new();
        let mut value =
            |st: &vyrn_frontend::core::check::Stated, then: bool| -> Result<Held, Unfit> {
                // An atom read where the body starts sees each parameter as
                // it was, so one that also reads a parameter as it ends is
                // outside the model.
                if let Some(k) = since(&st.atom, params) {
                    let k = body.params[k].index();
                    let g = since_slot(&st.atom, k, slots, &body.implied_fns, ghosts)?;
                    return Ok(Held::word(g, !st.atom.neg));
                }
                if mixed(&st.atom) {
                    return Err("an atom of both `old(..)` and a parameter as it ends");
                }
                // Where no return is in view, only the atoms the start reads
                // are set.
                let o = match (st.atom.with(&by), result) {
                    (Some(o), _) => o,
                    (None, None) if !old(&st.atom) && names_result => {
                        next += atom_width(st);
                        return Ok(Held {
                            slot: 0,
                            truth: true,
                            polys: Vec::new(),
                        });
                    }
                    (None, _) => return Err("an implication that names the result"),
                };
                let out = match (old(&st.atom), then) {
                    (true, _) => &mut entry,
                    (false, false) => &mut at_ret,
                    (false, true) => &mut inner,
                };
                clause_atom(&o, slots, &body.implied_fns, ghosts, &mut next, out)
            };
        let when = (i.when.iter())
            .map(|st| value(st, false))
            .collect::<Result<Vec<_>, _>>()?;
        let then = (i.then.iter())
            .map(|st| value(st, true))
            .collect::<Result<Vec<_>, _>>()?;
        inner.push(Stmt::Check(
            then.into_iter().flat_map(|h| h.polys).collect(),
            Raises::Result,
            Vec::new(),
        ));
        let mut check = inner;
        for h in when.iter().rev() {
            check = vec![match h.truth {
                true => Stmt::Ite(Ex::Var(h.slot), check, Vec::new()),
                false => Stmt::Ite(Ex::Var(h.slot), Vec::new(), check),
            }];
        }
        checks.extend(check);
    }
    // Each parameter's opaque atom holds where the body starts; one the model
    // does not read is left unassumed.
    for st in &body.needs {
        let o = st
            .atom
            .with(&|n: usize| body.params.get(n).map(|p| Val::Name(*p)));
        let mut set = Vec::new();
        let at = next;
        match o.map(|o| clause_atom(&o, slots, &body.implied_fns, ghosts, &mut next, &mut set)) {
            Some(Ok(h)) => {
                entry.extend(set);
                entry.push(Stmt::Assume(h.polys, Vec::new()));
            }
            _ => {
                next = at + atom_width(st);
            }
        }
    }
    at_ret.extend(checks);
    Ok((entry, at_ret))
}

/// The parameter `k` where atom `o` of a result clause of `params`
/// parameters is `p(xs, old(xs))` of it.
fn since(o: &Opaque, params: usize) -> Option<usize> {
    let of = |t: &Term| match t {
        Term::Side(s) => match s.alone()? {
            Operand {
                of: Val::Name(n),
                part: None,
            } => Some(n.index()),
            _ => None,
        },
        _ => None,
    };
    let [x, y] = &o.args[..] else { return None };
    let k = of(x)?.checked_sub(1).filter(|k| *k < params)?;
    (of(y)? == 1 + params + k).then_some(k)
}

/// The slot of `p(xs, old(xs))`, atom `o` of array `a`: a ghost that holds
/// `p` of `xs` as it stands. The value `xs` had where the body starts is one
/// through the run, so the model reads the call as one of `xs` alone.
pub(super) fn since_slot(
    o: &Opaque,
    a: usize,
    slots: &Slots,
    fns: &[(String, FnId, Vec<String>)],
    ghosts: &Ghosts,
) -> Result<usize, Unfit> {
    let Head::Call(callee, ts) = &o.head else {
        return Err("an atom of both `old(..)` and a parameter as it ends");
    };
    let g = fns.iter().find(|(n, ..)| n == callee);
    let solved = |ps: &[String]| -> Vec<(String, Bound)> {
        ps.iter().cloned().zip(ts.iter().cloned()).collect()
    };
    let k = g.and_then(|(_, g, ps)| slots.call(*g, &solved(ps)));
    if !slots.array(a) {
        return Err(
            "a call that relates an array to its `old(..)` where an element is not one \
                    word: a String and a record are not",
        );
    }
    let k = k.ok_or("an atom of both `old(..)` and a parameter as it ends")?;
    if !slots.calls[k].claims.same {
        return Err(
            "a call `p(xs, old(xs))` where no theorem of this file or of std shows \
                    `p(xs, xs)` for every element type; a swap also needs one that a trade of two \
                    elements keeps `p`",
        );
    }
    // The first build only learns the ghost; its slot comes later.
    Ok(ghosts.slot(k, a).unwrap_or(0))
}

/// How many slots atom `st` takes: its value's, and one for each index it
/// reads at.
fn atom_width(st: &Stated) -> usize {
    let at = |t: &&Term| matches!(t, Term::At(..));
    1 + st.atom.args.iter().filter(at).count()
}

/// How an atom of an implication holds: where slot `slot` holds `truth`,
/// and as a check, where `polys` hold.
pub(super) struct Held {
    slot: usize,
    truth: bool,
    pub(super) polys: Vec<Poly>,
}

impl Held {
    /// The atom whose value slot `slot` holds, `1` or `0`, where it is
    /// `truth`.
    fn word(slot: usize, truth: bool) -> Held {
        let polys = vec![match truth {
            true => Poly::var(slot, 1).shift(-1),
            false => Poly::var(slot, -1),
        }];
        Held { slot, truth, polys }
    }
}

/// The statements that set the value of atom `o`, over the body's names,
/// into the next slot from `next`, onto `out`, and how the atom holds.
pub(super) fn clause_atom(
    o: &Opaque,
    slots: &Slots,
    fns: &[(String, FnId, Vec<String>)],
    ghosts: &Ghosts,
    next: &mut usize,
    out: &mut Vec<Stmt>,
) -> Result<Held, Unfit> {
    let mut take = || {
        *next += 1;
        *next - 1
    };
    let name = |t: &Term| match t {
        Term::Side(s) => match s.alone() {
            Some(Operand {
                of: Val::Name(n),
                part: None,
            }) if !slots.whole(n.index()) => Ok(n.index()),
            _ => Err("an implication's argument other than a name or an element"),
        },
        _ => Err("an implication's argument other than a name or an element"),
    };
    // An element's index or a side, as an expression.
    let mut arg = |t: &Term, out: &mut Vec<Stmt>| -> Result<Ex, Unfit> {
        match t {
            Term::At(
                Operand {
                    of: Val::Name(a),
                    part: None,
                },
                i,
            ) if slots.array(a.index()) => {
                let x = take();
                let i = side_ex(i, slots).ok_or("an index outside the fragment")?;
                out.push(Stmt::Set(x, i));
                Ok(Ex::Get(a.index(), Box::new(Ex::Var(x))))
            }
            Term::Side(s) => side_ex(s, slots).ok_or("an implication's side outside the fragment"),
            _ => Err("an implication's argument outside the fragment"),
        }
    };
    let (callee, ts) = match &o.head {
        Head::Call(callee, ts) => (callee, ts),
        Head::Is { variant, .. } => {
            let n = match o.args.first() {
                Some(Term::Side(s)) => s.alone().filter(|o| o.part.is_none()),
                _ => None,
            };
            let is = n.and_then(|n| match n.of {
                Val::Name(n) => Some((slots.sum(n.index())?.0, slots.variant(n.index(), variant)?)),
                Val::Lit(_) => None,
            });
            let (tag, v) = is.ok_or("a variant of an enum outside the fragment")?;
            let t = take();
            let is = Ex::Op(Calc::Eq, vec![Ex::Var(tag), Ex::Lit(v as i128)]);
            out.push(Stmt::Set(t, is));
            return Ok(Held::word(t, !o.neg));
        }
        Head::Compare(op) => {
            let [l, r] = &o.args[..] else {
                return Err("a comparison of other than two sides");
            };
            let (l, r) = (arg(l, out)?, arg(r, out)?);
            let (lp, rp) = (crate::vcgen::ex_poly(&l), crate::vcgen::ex_poly(&r));
            let (Some(lp), Some(rp)) = (lp, rp) else {
                return Err("a comparison outside the fragment");
            };
            let (le, lt) = (Calc::Le, Calc::Lt);
            let (e, polys) = match (op, o.neg) {
                (BinOp::LtEq, false) | (BinOp::Gt, true) => {
                    (Ex::Op(le, vec![l, r]), vec![rp.plus(&lp, -1)])
                }
                (BinOp::Lt, false) | (BinOp::GtEq, true) => {
                    (Ex::Op(lt, vec![l, r]), vec![rp.plus(&lp, -1).shift(-1)])
                }
                (BinOp::GtEq, false) | (BinOp::Lt, true) => {
                    (Ex::Op(le, vec![r, l]), vec![lp.plus(&rp, -1)])
                }
                (BinOp::Gt, false) | (BinOp::LtEq, true) => {
                    (Ex::Op(lt, vec![r, l]), vec![lp.plus(&rp, -1).shift(-1)])
                }
                (BinOp::Eq, false) | (BinOp::NotEq, true) => {
                    let up = rp.plus(&lp, -1);
                    (Ex::Op(Calc::Eq, vec![l, r]), vec![up.scale(-1), up])
                }
                (BinOp::Eq, true) | (BinOp::NotEq, false) => {
                    let t = take();
                    out.push(Stmt::Set(t, Ex::Op(Calc::Eq, vec![l, r])));
                    return Ok(Held::word(t, false));
                }
                _ => return Err("an operator other than a comparison in an implication"),
            };
            let t = take();
            out.push(Stmt::Set(t, e));
            return Ok(Held {
                slot: t,
                truth: true,
                polys,
            });
        }
    };
    let b = take();
    let e = match slots.rel(callee, ts) {
        Some(k) => {
            let mut word = |t: &Term| match t {
                Term::At(
                    Operand {
                        of: Val::Name(a),
                        part: None,
                    },
                    i,
                ) if slots.elem_word(a.index()) => {
                    let x = take();
                    let i = side_ex(i, slots).ok_or("an index outside the fragment")?;
                    out.push(Stmt::Set(x, i));
                    Ok(Ex::Get(a.index(), Box::new(Ex::Var(x))))
                }
                t => match name(t)? {
                    n if slots.word(n) => Ok(Ex::Var(n)),
                    _ => Err("a relation on other than two words"),
                },
            };
            let [x, y] = &o.args[..] else {
                return Err("a relation on other than two words");
            };
            let (x, y) = (word(x)?, word(y)?);
            out.push(Stmt::Set(b, slots.relates(k, x, y)));
            None
        }
        None => {
            let solved = |ps: &[String]| -> Vec<(String, Bound)> {
                ps.iter().cloned().zip(ts.iter().cloned()).collect()
            };
            let g = fns.iter().find(|(n, ..)| n == callee);
            let k = g.and_then(|(_, g, ps)| slots.call(*g, &solved(ps)));
            Some(k.ok_or("a call in an implication")?)
        }
    };
    if let Some(k) = e {
        let (mut arrays, mut words, mut slot) = (Vec::new(), Vec::new(), Vec::new());
        for t in &o.args {
            let n = name(t)?;
            if !slots.array(n) && slots.list(n) {
                return Err("a call on an array of records or arrays in a clause");
            }
            match slots.array(n) {
                true => arrays.push(n),
                false => words.push(n),
            }
            slot.push(n);
        }
        // A ghost's value, as it stands here.
        let ghost = match (&arrays[..], &words[..]) {
            ([a], []) => ghosts.slot(k, *a),
            _ => None,
        };
        match ghost {
            // A ghost holds the call's value on the array as it stands, so
            // the call's clause holds of it here.
            Some(g) => {
                out.push(Stmt::Assume(
                    Vec::new(),
                    posts(k, &slot, g, (slots, ghosts.kept))?,
                ));
                out.push(Stmt::Set(b, Ex::Var(g)));
            }
            None => call_stmts(k, arrays, words, &slot, b, (slots, ghosts.kept), out)?,
        }
    }
    Ok(Held::word(b, !o.neg))
}

/// Sets slot `b` to call `k`'s value on `arrays` and `words` (`slot` each
/// argument in order) and assumes the call's quantifiers.
fn call_stmts(
    k: usize,
    arrays: Vec<usize>,
    words: Vec<usize>,
    slot: &[usize],
    b: usize,
    slots: (&Slots, bool),
    out: &mut Vec<Stmt>,
) -> Result<(), Unfit> {
    let call = Ex::Fit(0, 2, Box::new(Ex::Call(k, arrays, words)));
    let quants = posts(k, slot, b, slots)?;
    out.push(Stmt::Set(b, call));
    out.push(Stmt::Assume(Vec::new(), quants));
    Ok(())
}

/// The quantifiers of call `k`'s clause where slot `b` holds its value on
/// the arguments `slot`; those the model reads alone where `kept` is
/// [`Ghosts::kept`].
fn posts(
    k: usize,
    slot: &[usize],
    b: usize,
    (slots, kept): (&Slots, bool),
) -> Result<Vec<Quant>, Unfit> {
    let at = |p: Name| match p.index().checked_sub(1) {
        None => Some(b),
        Some(j) => slot.get(j).copied(),
    };
    let c = &slots.calls[k];
    let quants = c.post.iter().map(|q| quant(q, slots, &at, &c.solved));
    match kept {
        true => Ok(quants.flatten().collect()),
        false => {
            (quants.collect::<Option<_>>()).ok_or("a call whose clause is outside the fragment")
        }
    }
}

/// Two stores of one array, which trade two of its elements where each writes
/// what the other's place held before both.
struct Trade {
    array: usize,
    /// Where the stores are in their list.
    first: usize,
    second: usize,
    /// The index and the value of each.
    at: [Ex; 2],
    put: [Ex; 2],
    /// Per ghost of the array, its slot, and the slots of the two elements,
    /// the first value and the ghost, as each was before both stores.
    held: Vec<(usize, [usize; 4])>,
}

/// Each pair of stores of `ss` next to each other on one array, with only rows
/// between that check a value or set a slot the second's index does not read. The
/// second reads no element itself: the first store may have changed it.
/// The second store of a pair starts no other.
fn trades(ss: &[Stmt]) -> Vec<Trade> {
    let mut out: Vec<Trade> = Vec::new();
    let mut last: Option<usize> = None;
    let mut set: Vec<(usize, &Ex)> = Vec::new();
    for (n, s) in ss.iter().enumerate() {
        match s {
            Stmt::Store(a, i, v) => {
                let first = last.and_then(|m| match &ss[m] {
                    Stmt::Store(b, j, w) if a == b => Some((m, j, w)),
                    _ => None,
                });
                // An index a row between computed is what that row computes.
                let i = match i {
                    Ex::Var(x) => set.iter().find(|(y, _)| y == x).map_or(i, |(_, e)| *e),
                    i => i,
                };
                let steady = !set.iter().any(|(x, _)| reads_slot(i, *x))
                    && (1..set.len()).all(|k| set[..k].iter().all(|(x, _)| *x != set[k].0))
                    && ![i, v].iter().any(|e| reads_slot(e, *a));
                last = match first.filter(|_| steady) {
                    Some((m, j, w)) => {
                        out.push(Trade {
                            array: *a,
                            first: m,
                            second: n,
                            at: [j.clone(), i.clone()],
                            put: [w.clone(), v.clone()],
                            held: Vec::new(),
                        });
                        None
                    }
                    None => Some(n),
                };
                set.clear();
            }
            Stmt::Set(x, e) => set.push((*x, e)),
            Stmt::Check(..) | Stmt::Assume(..) => {}
            _ => last = None,
        }
    }
    out
}

/// Whether `e` reads slot `x`, an array of which it reads an element or the
/// length included.
fn reads_slot(e: &Ex, x: usize) -> bool {
    match e {
        Ex::Var(y) | Ex::Len(y) => *y == x,
        Ex::Lit(_) => false,
        Ex::Get(a, i) => *a == x || reads_slot(i, x),
        Ex::Div(a, _) | Ex::Fit(_, _, a) => reads_slot(a, x),
        Ex::Rel(_, a, b) => reads_slot(a, x) || reads_slot(b, x),
        Ex::Call(_, arrays, words) => arrays.iter().chain(words).any(|y| *y == x),
        Ex::Op(_, es) => es.iter().any(|e| reads_slot(e, x)),
    }
}

/// Each statement of `ss` with each ghost of an array set again after each
/// write of the array.
fn reghost(
    ss: Vec<Stmt>,
    ghosts: &Ghosts,
    slots: &Slots,
    temp: &mut usize,
) -> Result<Vec<Stmt>, Unfit> {
    let mut out = Vec::new();
    let mut trades = trades(&ss);
    for (at, s) in ss.into_iter().enumerate() {
        // What a second store that trades two elements reads of the array
        // before the first one: each slot is set once.
        let mut traded = Vec::new();
        let first = trades.iter().position(|t| t.first == at);
        let second = trades.iter().position(|t| t.second == at);
        if let Some(t) = first.map(|i| &mut trades[i]) {
            for (k, b, g) in &ghosts.known {
                if *b != t.array || !slots.calls[*k].claims.trade {
                    continue;
                }
                if *temp + 6 > slots.ghost + GHOSTS + REGHOSTS {
                    return Err("more writes of an array a ghost reads than the model keeps");
                }
                let [i, j, x, y, v, was] = std::array::from_fn(|n| *temp + n);
                *temp += 6;
                let read = |i: usize| Ex::Get(t.array, Box::new(Ex::Var(i)));
                out.push(Stmt::Set(i, t.at[0].clone()));
                out.push(Stmt::Set(j, t.at[1].clone()));
                out.push(Stmt::Set(x, read(i)));
                out.push(Stmt::Set(y, read(j)));
                out.push(Stmt::Set(v, t.put[0].clone()));
                out.push(Stmt::Set(was, Ex::Var(*g)));
                t.held.push((*g, [x, y, v, was]));
            }
        }
        if let Some(t) = second.map(|i| &trades[i]) {
            for (g, [x, y, v, was]) in &t.held {
                let put = crate::vcgen::ex_poly(&t.put[1]).ok_or("a store outside the fragment")?;
                let same = |a: Poly, b: Poly| [a.plus(&b, -1), b.plus(&a, -1)];
                // `p` of the array with elements `i` and `j` traded holds
                // where `p` of the array before did.
                let guard = same(Poly::var(*v, 1), Poly::var(*y, 1))
                    .into_iter()
                    .chain(same(put, Poly::var(*x, 1)))
                    .chain([Poly::var(*was, 1).shift(-1)])
                    .collect();
                traded.push(Quant::plain(vec![Poly::var(*g, 1).shift(-1)], guard));
            }
        }
        let written = match &s {
            Stmt::Push(a, _) | Stmt::Pop(a) | Stmt::Store(a, ..) | Stmt::Forget(a) => Some(*a),
            _ => None,
        };
        out.push(match s {
            Stmt::Block(b) => Stmt::Block(reghost(b, ghosts, slots, temp)?),
            Stmt::Ite(c, a, b) => {
                let a = reghost(a, ghosts, slots, temp)?;
                Stmt::Ite(c, a, reghost(b, ghosts, slots, temp)?)
            }
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => Stmt::Loop {
                inv,
                quants,
                body: reghost(body, ghosts, slots, temp)?,
                line,
                heads,
                elems,
            },
            s => s,
        });
        if let Some(a) = written {
            for (k, b, g) in &ghosts.known {
                if *b == a {
                    if *temp >= slots.ghost + GHOSTS + REGHOSTS {
                        return Err("more writes of an array a ghost reads than the model keeps");
                    }
                    call_stmts(
                        *k,
                        vec![a],
                        Vec::new(),
                        &[a],
                        *temp,
                        (slots, ghosts.kept),
                        &mut out,
                    )?;
                    out.push(Stmt::Set(*g, Ex::Var(*temp)));
                    *temp += 1;
                }
            }
        }
        if !traded.is_empty() {
            out.push(Stmt::Assume(Vec::new(), traded));
        }
    }
    Ok(out)
}

/// Whether the model reads a check of `guard` as a check, so a proof of the
/// body shows it holds.
pub fn reads(guard: &Guard) -> bool {
    match guard {
        Guard::Index(..) | Guard::Span(..) | Guard::Below(..) => true,
        Guard::Range(s, ..) => matches!(s, Val::Name(_)),
        Guard::NonZero(Val::Lit(Lit::Int(k))) => *k != 0,
        Guard::NoOverflow(_, Val::Lit(Lit::Int(k)), _) => *k != -1,
        Guard::NonZero(d) | Guard::NoOverflow(_, d, _) => matches!(d, Val::Name(_)),
        _ => false,
    }
}
