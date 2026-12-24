//! Inductive declarations, their recursors, nested inductives and quotients.
//!
//! `add` follows Lean 4's kernel. It checks each type's binders and sort,
//! declares the types, checks each constructor (parameters, field universes,
//! strict positivity, return type), declares the constructors, and derives
//! one recursor per type with its computation rules. A nested occurrence
//! (`Array Syntax` in a constructor of `Syntax`) is first replaced by an
//! auxiliary type copied from `Array` with its parameters fixed; the block is
//! checked as a mutual one, and the auxiliary types are then replaced back,
//! their recursors renamed `I.rec_1`, `I.rec_2`, ... as Lean names them.

use crate::expr::{Expr, ExprId, FxMap, LevelId, Name};
use crate::tc::Tc;
use crate::{Const, Env, IndType, Inductive, KernelError, Kind, QuotKind, Rec, Res, Rule};

fn refuse(env: &Env, n: Name, reason: &'static str) -> KernelError {
    KernelError::Inductive {
        name: env.store.show_name(n),
        reason,
    }
}

/// The name of the literals' type or of one of its constructors that `d`
/// declares, unless `d` is that type: `Zero : Nat` and `Succ : Nat -> Nat`,
/// which make each literal a distinct value and every value a literal.
fn misnames_nat(env: &mut Env, d: &Inductive) -> Option<Name> {
    let own = env.k.literals();
    let named = (d.types.iter())
        .flat_map(|t| std::iter::once(t.name).chain(t.ctors.iter().map(|c| c.0)))
        .find(|n| own.contains(n))?;
    let [nat, zero, succ] = own;
    let st = &mut env.store;
    let of = st.cnst(nat, &[]);
    let (step, one) = (st.pi(of, of), st.succ(st.zero()));
    let sort = st.sort(one);
    let same = matches!(&d.types[..], [t] if d.params.is_empty()
        && d.num_params == 0
        && t.name == nat
        && t.ty == sort
        && t.ctors[..] == [(zero, of), (succ, step)]);
    (!same).then_some(named)
}

pub(crate) fn add(env: &mut Env, d: Inductive) -> Res<()> {
    env.distinct(&d.params)?;
    let Some(first) = d.types.first().map(|t| t.name) else {
        return Err(KernelError::Inductive {
            name: String::new(),
            reason: "the block declares no type",
        });
    };
    for t in &d.types {
        for &(c, ty) in std::iter::once(&(t.name, t.ty)).chain(&t.ctors) {
            env.closed(c, ty)?;
            // Its applications to distinct literals are distinct terms.
            if env.k.computed(c) {
                return Err(KernelError::Operation(env.store.show_name(c)));
            }
        }
    }
    if let Some(n) = misnames_nat(env, &d) {
        return Err(KernelError::Literals(env.store.show_name(n)));
    }
    let originals: Vec<Name> = d.types.iter().map(|t| t.name).collect();
    let base = env.consts.len();
    let (block, nested) = eliminate(env, d)?;
    let checked = Block::check(env, &block);
    if checked.is_err() {
        env.truncate_consts(base);
        return checked;
    }
    if nested.aux.is_empty() {
        return Ok(());
    }
    let generated = env.truncate_consts(base);
    let mut renamed = Vec::new();
    for (k, a) in nested.aux.iter().enumerate() {
        let from = env.store.name_str(a.name, "rec");
        renamed.push((from, env.store.name_str(first, &format!("rec_{}", k + 1))));
    }
    if let Some(e) = renamed.iter().find_map(|&(_, to)| env.fresh(to).err()) {
        return Err(e);
    }
    let np = block.num_params as usize;
    let mut restore = Restore {
        nested: &nested,
        renamed: &renamed,
        np,
        memo: FxMap::default(),
    };
    for mut c in generated {
        if nested
            .aux
            .iter()
            .any(|a| a.name == c.name || a.ctors.iter().any(|x| x.0 == c.name))
        {
            continue;
        }
        c.ty = restore.run(env, c.ty);
        match &mut c.kind {
            Kind::Inductive { all, .. } => *all = originals.clone().into(),
            Kind::Rec(r) => {
                r.all = originals.clone().into();
                for rule in r.rules.iter_mut() {
                    rule.rhs = restore.run(env, rule.rhs);
                    if let Some(x) = nested
                        .aux
                        .iter()
                        .flat_map(|a| &a.ctors)
                        .find(|x| x.0 == rule.ctor)
                    {
                        rule.ctor = x.1;
                    }
                }
                if let Some(&(_, to)) = renamed.iter().find(|r| r.0 == c.name) {
                    r.major = nested
                        .aux
                        .iter()
                        .find(|a| a.name == r.major)
                        .expect("an auxiliary major")
                        .copies;
                    c.name = to;
                }
            }
            _ => {}
        }
        env.insert(c);
    }
    Ok(())
}

/// An auxiliary type standing for one nested occurrence `J Ds`.
struct Aux {
    name: Name,
    /// `J Ds` with the block's parameters abstracted as loose bound variables.
    occurrence: ExprId,
    /// The inductive type `J`.
    copies: Name,
    /// Each auxiliary constructor, the constructor of `J` it copies, `J`'s
    /// levels and `Ds` with the block's parameters abstracted.
    ctors: Vec<(Name, Name, Vec<LevelId>, Vec<ExprId>)>,
}

struct Nested {
    aux: Vec<Aux>,
}

struct Eliminate<'t, 'a> {
    tc: &'t mut Tc<'a>,
    params: Vec<ExprId>,
    param_ids: Vec<u32>,
    levels: Vec<LevelId>,
    types: Vec<IndType>,
    /// Each occurrence met, `J Ds` over the parameter locals, and its type.
    seen: Vec<(ExprId, Name)>,
    out: Nested,
}

/// Replaces every nested occurrence in the constructors of `d` by an
/// auxiliary type, adding the auxiliary types to the block.
fn eliminate(env: &mut Env, d: Inductive) -> Res<(Inductive, Nested)> {
    let out = Nested { aux: Vec::new() };
    let mut tc = Tc::new(env, d.params.clone());
    let mut params = Vec::new();
    let mut t = d.types[0].ty;
    while params.len() < d.num_params as usize {
        let Expr::Pi(dom, b) = tc.env.store.node(t) else {
            return Ok((d, out));
        };
        let p = tc.local(dom);
        params.push(p);
        t = tc.env.store.instantiate(b, &[p]);
    }
    let param_ids = params.iter().map(|&p| tc.fvar_index(p)).collect();
    let levels = d.params.iter().map(|&p| tc.env.store.param(p)).collect();
    let mut el = Eliminate {
        tc: &mut tc,
        params,
        param_ids,
        levels,
        types: d.types,
        seen: Vec::new(),
        out,
    };
    let mut i = 0;
    while i < el.types.len() {
        for c in 0..el.types[i].ctors.len() {
            let params = el.params.clone();
            let Some(body) = open(el.tc, el.types[i].ctors[c].1, &params) else {
                continue;
            };
            let body = el.nest(body)?;
            el.types[i].ctors[c].1 = el.tc.bind(true, &params, body);
        }
        i += 1;
    }
    let types = el.types;
    let out = el.out;
    Ok((
        Inductive {
            params: d.params,
            num_params: d.num_params,
            types,
        },
        out,
    ))
}

/// Instantiates the first `args.len()` binders of `t`, or `None` if it has fewer.
fn open(tc: &mut Tc, mut t: ExprId, args: &[ExprId]) -> Option<ExprId> {
    for _ in args {
        let Expr::Pi(_, b) = tc.env.store.node(t) else {
            return None;
        };
        t = b;
    }
    Some(tc.env.store.instantiate(t, args))
}

impl Eliminate<'_, '_> {
    fn nest(&mut self, e: ExprId) -> Res<ExprId> {
        if let Some(r) = self.replace_if_nested(e)? {
            return Ok(r);
        }
        let x = self.tc.env.store.node(e);
        let y = match x {
            Expr::App(a, b) => Expr::App(self.nest(a)?, self.nest(b)?),
            Expr::Lam(a, b) => Expr::Lam(self.nest(a)?, self.nest(b)?),
            Expr::Pi(a, b) => Expr::Pi(self.nest(a)?, self.nest(b)?),
            Expr::Let(t, v, b) => Expr::Let(self.nest(t)?, self.nest(v)?, self.nest(b)?),
            Expr::Proj(n, i, a) => Expr::Proj(n, i, self.nest(a)?),
            _ => return Ok(e),
        };
        Ok(self.tc.env.store.mk(y))
    }

    fn replace_if_nested(&mut self, e: ExprId) -> Res<Option<ExprId>> {
        let (h, args) = self.tc.env.store.spine(e);
        let Expr::Const(j, ls) = self.tc.env.store.node(h) else {
            return Ok(None);
        };
        let Some(Kind::Inductive {
            num_params, all, ..
        }) = self.tc.env.get(j).map(|c| &c.kind)
        else {
            return Ok(None);
        };
        let (jp, all) = (*num_params as usize, all.clone());
        if args.len() < jp {
            return Ok(None);
        }
        let names: Vec<Name> = self.types.iter().map(|t| t.name).collect();
        let s = &self.tc.env.store;
        if !args[..jp]
            .iter()
            .any(|&a| s.mentions(a, &|n| names.contains(&n)))
        {
            return Ok(None);
        }
        if args[..jp].iter().any(|&a| s.bvars(a) > 0) {
            return Err(refuse(
                self.tc.env,
                j,
                "a nested occurrence's parameters mention a field",
            ));
        }
        let jls: Vec<LevelId> = s.levels(ls).to_vec();
        let ds = args[..jp].to_vec();
        let occ = self.tc.env.store.apps(h, &ds);
        if let Some(&(_, aux)) = self.seen.iter().find(|x| x.0 == occ) {
            return Ok(Some(self.aux_app(aux, &args[jp..])));
        }
        let mut result = None;
        for &jj in all.iter() {
            let aux = self.fresh(self.types[0].name);
            let jj_c = self.tc.env.store.cnst(jj, &jls);
            let jj_occ = self.tc.env.store.apps(jj_c, &ds);
            self.seen.push((jj_occ, aux));
            if jj == j {
                result = Some(self.aux_app(aux, &args[jp..]));
            }
            let ty = self.copy_type(jj, &jls, &ds)?;
            let Some(Kind::Inductive { ctors, .. }) = self.tc.env.get(jj).map(|c| &c.kind) else {
                unreachable!()
            };
            let jctors = ctors.clone();
            let abs_ds: Vec<ExprId> = ds
                .iter()
                .map(|&x| self.tc.env.store.abstract_fvars(x, &self.param_ids))
                .collect();
            let mut ctors = Vec::new();
            let mut copied = Vec::new();
            for (i, &c) in jctors.iter().enumerate() {
                let aux_c = self.tc.env.store.name_num(aux, i as u64);
                ctors.push((aux_c, self.copy_type(c, &jls, &ds)?));
                copied.push((aux_c, c, jls.clone(), abs_ds.clone()));
            }
            let occurrence = self.tc.env.store.abstract_fvars(jj_occ, &self.param_ids);
            self.out.aux.push(Aux {
                name: aux,
                occurrence,
                copies: jj,
                ctors: copied,
            });
            self.types.push(IndType {
                name: aux,
                ty,
                ctors,
            });
        }
        Ok(result)
    }

    /// A name under `base` that no constant and no type of the block has.
    fn fresh(&mut self, base: Name) -> Name {
        let mut k = 1;
        loop {
            let n = self.tc.env.store.name_num(base, k);
            let taken = self
                .types
                .iter()
                .any(|t| t.name == n || t.ctors.iter().any(|c| c.0 == n));
            if self.tc.env.get(n).is_none() && !taken {
                return n;
            }
            k += 1;
        }
    }

    /// The type of `c` with its own parameters fixed to `ds`, over the block's parameters.
    fn copy_type(&mut self, c: Name, jls: &[LevelId], ds: &[ExprId]) -> Res<ExprId> {
        let ty = self.tc.env.get(c).expect("a declared constant").ty;
        let ty = self.tc.env.inst_const(c, ty, jls);
        let t = open(self.tc, ty, ds)
            .ok_or_else(|| refuse(self.tc.env, c, "fewer binders than parameters"))?;
        let params = self.params.clone();
        Ok(self.tc.bind(true, &params, t))
    }

    fn aux_app(&mut self, aux: Name, rest: &[ExprId]) -> ExprId {
        let s = &mut self.tc.env.store;
        let c = s.cnst(aux, &self.levels);
        let c = s.apps(c, &self.params);
        s.apps(c, rest)
    }
}

/// Replaces auxiliary types, constructors and recursors by what they stand for.
struct Restore<'a> {
    nested: &'a Nested,
    renamed: &'a [(Name, Name)],
    np: usize,
    memo: FxMap<ExprId, ExprId>,
}

impl Restore<'_> {
    fn run(&mut self, env: &mut Env, e: ExprId) -> ExprId {
        if let Some(&r) = self.memo.get(&e) {
            return r;
        }
        let r = match self.replace(env, e) {
            Some(r) => r,
            None => {
                let x = env.store.node(e);
                let y = match x {
                    Expr::App(a, b) => Expr::App(self.run(env, a), self.run(env, b)),
                    Expr::Lam(a, b) => Expr::Lam(self.run(env, a), self.run(env, b)),
                    Expr::Pi(a, b) => Expr::Pi(self.run(env, a), self.run(env, b)),
                    Expr::Let(t, v, b) => {
                        Expr::Let(self.run(env, t), self.run(env, v), self.run(env, b))
                    }
                    Expr::Proj(n, i, a) => Expr::Proj(n, i, self.run(env, a)),
                    _ => x,
                };
                if y == x {
                    e
                } else {
                    env.store.mk(y)
                }
            }
        };
        self.memo.insert(e, r);
        r
    }

    fn replace(&mut self, env: &mut Env, e: ExprId) -> Option<ExprId> {
        if let Expr::Const(n, ls) = env.store.node(e) {
            if let Some(&(_, to)) = self.renamed.iter().find(|r| r.0 == n) {
                return Some(env.store.mk(Expr::Const(to, ls)));
            }
        }
        let (h, args) = env.store.spine(e);
        let Expr::Const(n, _) = env.store.node(h) else {
            return None;
        };
        let np = self.np;
        let head = if let Some(a) = self.nested.aux.iter().find(|a| a.name == n) {
            env.store.instantiate(a.occurrence, &args[..np])
        } else {
            let (_, ctor, ls, ds) = self
                .nested
                .aux
                .iter()
                .flat_map(|a| &a.ctors)
                .find(|x| x.0 == n)?;
            let c = env.store.cnst(*ctor, ls);
            let ds: Vec<ExprId> = ds
                .iter()
                .map(|&d| env.store.instantiate(d, &args[..np]))
                .collect();
            env.store.apps(c, &ds)
        };
        let rest: Vec<ExprId> = args[np..].iter().map(|&a| self.run(env, a)).collect();
        Some(env.store.apps(head, &rest))
    }
}

/// One block's check and recursor derivation, every local in one context.
struct Block<'b, 'a> {
    tc: Tc<'a>,
    d: &'b Inductive,
    np: usize,
    names: Vec<Name>,
    /// `Const(I_k, params as levels)` for each type.
    consts: Vec<ExprId>,
    lvls: Vec<LevelId>,
    params: Vec<ExprId>,
    nindices: Vec<u32>,
    nfields: Vec<u32>,
    result: LevelId,
}

impl<'b, 'a> Block<'b, 'a> {
    fn check(env: &'a mut Env, d: &'b Inductive) -> Res<()> {
        for t in &d.types {
            env.fresh(t.name)?;
            for &(c, _) in &t.ctors {
                env.fresh(c)?;
            }
        }
        let lvls: Vec<LevelId> = d.params.iter().map(|&p| env.store.param(p)).collect();
        let consts = d
            .types
            .iter()
            .map(|t| env.store.cnst(t.name, &lvls))
            .collect();
        let names = d.types.iter().map(|t| t.name).collect();
        let result = env.store.zero();
        let mut b = Block {
            tc: Tc::new(env, d.params.clone()),
            d,
            np: d.num_params as usize,
            names,
            consts,
            lvls,
            params: Vec::new(),
            nindices: Vec::new(),
            nfields: Vec::new(),
            result,
        };
        b.check_types()?;
        b.check_ctors()?;
        b.recursors()
    }

    /// A local for a binder of domain `d`, without the elaborator's
    /// annotations `outParam`, `semiOutParam`, `optParam` and `autoParam`, as Lean's kernel makes it.
    fn local(&mut self, mut d: ExprId) -> ExprId {
        let Some(marks) = self.tc.env.k.lean.as_ref().map(|l| l.marks) else {
            return self.tc.local(d);
        };
        loop {
            let (h, args) = self.tc.env.store.spine(d);
            match self.tc.env.store.node(h) {
                Expr::Const(n, _) if marks.contains(&(n, args.len())) => d = args[0],
                _ => return self.tc.local(d),
            }
        }
    }

    fn err(&self, n: Name, reason: &'static str) -> KernelError {
        refuse(self.tc.env, n, reason)
    }

    fn mentions_block(&self, e: ExprId) -> bool {
        self.tc.env.store.mentions(e, &|n| self.names.contains(&n))
    }

    /// The index of the type `t` applies, with the block's parameters, if any.
    fn valid_app(&self, t: ExprId) -> Option<usize> {
        let (h, args) = self.tc.env.store.spine(t);
        let k = self.consts.iter().position(|&c| c == h)?;
        let ok =
            args.len() == self.np + self.nindices[k] as usize && args[..self.np] == self.params[..];
        ok.then_some(k)
    }

    fn whnf_unless_pi(&mut self, t: ExprId) -> Res<ExprId> {
        match self.tc.env.store.node(t) {
            Expr::Pi(..) => Ok(t),
            _ => self.tc.whnf(t),
        }
    }

    fn check_types(&mut self) -> Res<()> {
        let d = self.d;
        for (k, it) in d.types.iter().enumerate() {
            self.tc.check_type(it.ty)?;
            let (mut t, mut i, mut nidx) = (it.ty, 0, 0);
            loop {
                t = self.whnf_unless_pi(t)?;
                let Expr::Pi(dom, b) = self.tc.env.store.node(t) else {
                    break;
                };
                let x = if i >= self.np {
                    nidx += 1;
                    self.local(dom)
                } else if k == 0 {
                    let p = self.local(dom);
                    self.params.push(p);
                    p
                } else {
                    let p = self.params[i];
                    let pt = self.tc.local_type(p);
                    if !self.tc.is_def_eq(dom, pt)? {
                        return Err(self.err(
                            it.name,
                            "its parameters differ from the block's first type's",
                        ));
                    }
                    p
                };
                t = self.tc.env.store.instantiate(b, &[x]);
                i += 1;
            }
            if i < self.np {
                return Err(self.err(it.name, "its type has fewer binders than parameters"));
            }
            let l = self.tc.ensure_sort(t, it.ty)?;
            if k == 0 {
                self.result = l;
            } else if !self.tc.env.store.level_eq(self.result, l) {
                return Err(self.err(
                    it.name,
                    "the types of a mutual block live in different universes",
                ));
            }
            self.nindices.push(nidx);
        }
        for (k, it) in d.types.iter().enumerate() {
            let kind = Kind::Inductive {
                num_params: d.num_params,
                num_indices: self.nindices[k],
                all: self.names.clone().into(),
                ctors: it.ctors.iter().map(|c| c.0).collect(),
                is_rec: false,
            };
            self.tc.env.insert(Const {
                name: it.name,
                params: d.params.clone().into(),
                ty: it.ty,
                kind,
            });
        }
        Ok(())
    }

    fn check_ctors(&mut self) -> Res<()> {
        let d = self.d;
        let mut is_rec = false;
        for (k, it) in d.types.iter().enumerate() {
            for &(c, cty) in &it.ctors {
                self.tc.check_type(cty)?;
                let (mut t, mut i) = (cty, 0u32);
                while let Expr::Pi(dom, b) = self.tc.env.store.node(t) {
                    is_rec |= self.mentions_block(dom);
                    let x = if (i as usize) < self.np {
                        let pt = self.tc.local_type(self.params[i as usize]);
                        if !self.tc.is_def_eq(dom, pt)? {
                            return Err(self.err(c, "its parameters differ from its type's"));
                        }
                        self.params[i as usize]
                    } else {
                        let s = self.tc.infer(dom, false)?;
                        let l = self.tc.ensure_sort(s, dom)?;
                        let store = &self.tc.env.store;
                        if !store.level_leq(l, self.result) && !store.level_is_zero(self.result) {
                            return Err(KernelError::Universe {
                                ctor: store.show_name(c),
                                arg: i + 1,
                            });
                        }
                        self.positive(dom, c, i + 1)?;
                        self.local(dom)
                    };
                    t = self.tc.env.store.instantiate(b, &[x]);
                    i += 1;
                }
                if (i as usize) < self.np || self.valid_app(t) != Some(k) {
                    return Err(
                        self.err(c, "it does not return its type applied to the parameters")
                    );
                }
                self.nfields.push(i - self.np as u32);
            }
        }
        let mut f = 0;
        for (k, it) in d.types.iter().enumerate() {
            if let Some(Kind::Inductive { is_rec: r, .. }) =
                self.tc.env.get_mut(it.name).map(|c| &mut c.kind)
            {
                *r = is_rec;
            }
            for (cidx, &(c, cty)) in it.ctors.iter().enumerate() {
                let kind = Kind::Ctor {
                    induct: self.names[k],
                    cidx: cidx as u32,
                    num_params: d.num_params,
                    num_fields: self.nfields[f],
                };
                f += 1;
                self.tc.env.insert(Const {
                    name: c,
                    params: d.params.clone().into(),
                    ty: cty,
                    kind,
                });
            }
        }
        Ok(())
    }

    /// Strict positivity of a field's type.
    fn positive(&mut self, mut t: ExprId, c: Name, arg: u32) -> Res<()> {
        loop {
            t = self.tc.whnf(t)?;
            if !self.mentions_block(t) {
                return Ok(());
            }
            match self.tc.env.store.node(t) {
                Expr::Pi(d, b) if !self.mentions_block(d) => {
                    let x = self.local(d);
                    t = self.tc.env.store.instantiate(b, &[x]);
                }
                _ if self.valid_app(t).is_some() => return Ok(()),
                _ => {
                    return Err(KernelError::NotPositive {
                        ctor: self.tc.env.store.show_name(c),
                        arg,
                    })
                }
            }
        }
    }

    /// Whether the recursor eliminates only into `Prop`: Lean's rule for an
    /// inductive predicate without the subsingleton property.
    fn elim_only_at_zero(&mut self) -> Res<bool> {
        let d = self.d;
        if self.tc.env.store.level_never_zero(self.result) {
            return Ok(false);
        }
        match &d.types[..] {
            [only] if only.ctors.len() <= 1 => {}
            _ => return Ok(true),
        }
        let Some(&(_, mut t)) = d.types[0].ctors.first() else {
            return Ok(false);
        };
        let (mut i, mut to_check) = (0, Vec::new());
        while let Expr::Pi(dom, b) = self.tc.env.store.node(t) {
            let x = self.local(dom);
            if i >= self.np {
                let s = self.tc.infer(dom, false)?;
                let l = self.tc.ensure_sort(s, dom)?;
                if !self.tc.env.store.level_is_zero(l) {
                    to_check.push(x);
                }
            }
            t = self.tc.env.store.instantiate(b, &[x]);
            i += 1;
        }
        let (_, args) = self.tc.env.store.spine(t);
        Ok(to_check.iter().any(|x| !args.contains(x)))
    }

    /// A constructor's fields, its recursive fields and its return type.
    fn open_ctor(&mut self, cty: ExprId) -> Res<(Vec<ExprId>, Vec<ExprId>, ExprId)> {
        let (mut t, mut i, mut fields, mut recs) = (cty, 0, Vec::new(), Vec::new());
        while let Expr::Pi(d, b) = self.tc.env.store.node(t) {
            let x = if i < self.np {
                self.params[i]
            } else {
                let x = self.local(d);
                fields.push(x);
                if self.rec_arg(d)? {
                    recs.push(x);
                }
                x
            };
            t = self.tc.env.store.instantiate(b, &[x]);
            i += 1;
        }
        Ok((fields, recs, t))
    }

    fn rec_arg(&mut self, t: ExprId) -> Res<bool> {
        let mut t = self.tc.whnf(t)?;
        while let Expr::Pi(d, b) = self.tc.env.store.node(t) {
            let x = self.local(d);
            let body = self.tc.env.store.instantiate(b, &[x]);
            t = self.tc.whnf(body)?;
        }
        Ok(self.valid_app(t).is_some())
    }

    /// For a recursive field `u`: its binders, the type index it returns and its indices.
    fn ih_parts(&mut self, u: ExprId) -> Res<(Vec<ExprId>, usize, Vec<ExprId>)> {
        let ut = self.tc.local_type(u);
        let mut t = self.tc.whnf(ut)?;
        let mut xs = Vec::new();
        while let Expr::Pi(d, b) = self.tc.env.store.node(t) {
            let x = self.local(d);
            xs.push(x);
            let body = self.tc.env.store.instantiate(b, &[x]);
            t = self.tc.whnf(body)?;
        }
        let k = self
            .valid_app(t)
            .expect("a recursive field returns a type of the block");
        let (_, args) = self.tc.env.store.spine(t);
        Ok((xs, k, args[self.np..].to_vec()))
    }

    fn recursors(&mut self) -> Res<()> {
        let d = self.d;
        let (rec_params, rec_lvls, elim) = if self.elim_only_at_zero()? {
            (
                d.params.clone(),
                self.lvls.clone(),
                self.tc.env.store.zero(),
            )
        } else {
            let mut u = self.tc.env.store.name("u");
            let mut i = 1;
            while d.params.contains(&u) {
                u = self.tc.env.store.name_str(Name::ANON, &format!("u_{i}"));
                i += 1;
            }
            let lu = self.tc.env.store.param(u);
            let params = std::iter::once(u).chain(d.params.iter().copied()).collect();
            (
                params,
                std::iter::once(lu)
                    .chain(self.lvls.iter().copied())
                    .collect(),
                lu,
            )
        };
        let mut infos = Vec::new();
        for (k, it) in d.types.iter().enumerate() {
            let (mut t, mut i, mut indices) = (it.ty, 0, Vec::new());
            loop {
                t = self.whnf_unless_pi(t)?;
                let Expr::Pi(dom, b) = self.tc.env.store.node(t) else {
                    break;
                };
                let x = if i < self.np {
                    self.params[i]
                } else {
                    let x = self.local(dom);
                    indices.push(x);
                    x
                };
                t = self.tc.env.store.instantiate(b, &[x]);
                i += 1;
            }
            let s = &mut self.tc.env.store;
            let major_ty = s.apps(self.consts[k], &self.params);
            let major_ty = s.apps(major_ty, &indices);
            let major = self.local(major_ty);
            let sort = self.tc.env.store.sort(elim);
            let over: Vec<ExprId> = indices.iter().copied().chain([major]).collect();
            let motive_ty = self.tc.bind(true, &over, sort);
            let motive = self.local(motive_ty);
            infos.push((indices, major, motive));
        }
        let motives: Vec<ExprId> = infos.iter().map(|i| i.2).collect();
        let mut minors = Vec::new();
        for (k, it) in d.types.iter().enumerate() {
            for &(c, cty) in &it.ctors {
                let (fields, recs, t) = self.open_ctor(cty)?;
                let (_, args) = self.tc.env.store.spine(t);
                let s = &mut self.tc.env.store;
                let intro = s.cnst(c, &self.lvls);
                let intro = s.apps(intro, &self.params);
                let intro = s.apps(intro, &fields);
                let goal = s.apps(motives[k], &args[self.np..]);
                let goal = s.app(goal, intro);
                let mut over = fields.clone();
                for u in recs {
                    let (xs, k2, idx) = self.ih_parts(u)?;
                    let s = &mut self.tc.env.store;
                    let ih = s.apps(motives[k2], &idx);
                    let applied = s.apps(u, &xs);
                    let ih = s.app(ih, applied);
                    let ih_ty = self.tc.bind(true, &xs, ih);
                    over.push(self.local(ih_ty));
                }
                let minor_ty = self.tc.bind(true, &over, goal);
                minors.push(self.local(minor_ty));
            }
        }
        let rec_names: Vec<Name> = d
            .types
            .iter()
            .map(|t| self.tc.env.store.name_str(t.name, "rec"))
            .collect();
        for &r in &rec_names {
            self.tc.env.fresh(r)?;
        }
        let head: Vec<ExprId> = self
            .params
            .iter()
            .chain(&motives)
            .chain(&minors)
            .copied()
            .collect();
        let k_target = d.types.len() == 1
            && self.tc.env.store.level_is_zero(self.result)
            && d.types[0].ctors.len() == 1
            && self.nfields[0] == 0;
        let mut m = 0;
        let mut recs = Vec::new();
        for (k, it) in d.types.iter().enumerate() {
            let (indices, major, motive) = &infos[k];
            let s = &mut self.tc.env.store;
            let goal = s.apps(*motive, indices);
            let goal = s.app(goal, *major);
            let over: Vec<ExprId> = head.iter().chain(indices).chain([major]).copied().collect();
            let ty = self.tc.bind(true, &over, goal);
            let mut rules = Vec::new();
            for &(c, cty) in &it.ctors {
                let (fields, recs, _) = self.open_ctor(cty)?;
                let mut e = self.tc.env.store.apps(minors[m], &fields);
                for u in recs {
                    let (xs, k2, idx) = self.ih_parts(u)?;
                    let s = &mut self.tc.env.store;
                    let r = s.cnst(rec_names[k2], &rec_lvls);
                    let r = s.apps(r, &head);
                    let r = s.apps(r, &idx);
                    let applied = s.apps(u, &xs);
                    let r = s.app(r, applied);
                    let ih = self.tc.bind(false, &xs, r);
                    e = self.tc.env.store.app(e, ih);
                }
                let over: Vec<ExprId> = head.iter().chain(&fields).copied().collect();
                let rhs = self.tc.bind(false, &over, e);
                rules.push(Rule {
                    ctor: c,
                    num_fields: fields.len() as u32,
                    rhs,
                });
                m += 1;
            }
            let rec = Rec {
                all: self.names.clone().into(),
                major: it.name,
                num_params: d.num_params,
                num_indices: self.nindices[k],
                num_motives: motives.len() as u32,
                num_minors: minors.len() as u32,
                rules: rules.into(),
                k: k_target,
            };
            recs.push(Const {
                name: rec_names[k],
                params: rec_params.clone().into(),
                ty,
                kind: Kind::Rec(rec),
            });
        }
        for r in recs {
            self.tc.env.insert(r);
        }
        Ok(())
    }
}

/// Declares `Quot`, `Quot.mk`, `Quot.lift` and `Quot.ind` with the types Lean gives them.
pub(crate) fn add_quot(env: &mut Env) -> Res<()> {
    let Some(lean) = &env.k.lean else {
        return Err(KernelError::Quot("the logic has no quotients"));
    };
    let (eq, names) = (lean.eq, lean.quot);
    let [quot, mk, lift, ind] = names;
    for n in names {
        env.fresh(n)?;
    }
    let Some(c) = env.get(eq) else {
        return Err(KernelError::Quot("`Eq` is not declared"));
    };
    let (eq_ty, eq_params) = (c.ty, c.params.clone());
    let eq_ok = matches!(&c.kind, Kind::Inductive { ctors, .. } if ctors.len() == 1)
        && eq_params.len() == 1;
    let s = &mut env.store;
    let zero = s.zero();
    let prop = s.sort(zero);
    let b: Vec<ExprId> = (0..6).map(|i| s.bvar(i)).collect();
    let pi = |s: &mut crate::Store, ds: &[ExprId], body: ExprId| {
        ds.iter().rev().fold(body, |r, &d| s.pi(d, r))
    };
    if !eq_ok || {
        let lu = s.param(eq_params[0]);
        let sort_u = s.sort(lu);
        eq_ty != pi(s, &[sort_u, b[0], b[1]], prop)
    } {
        return Err(KernelError::Quot(
            "`Eq` does not have the type `{a : Sort u} -> a -> a -> Prop`",
        ));
    }
    let (u, v) = (s.name("u"), s.name("v"));
    let (lu, lv) = (s.param(u), s.param(v));
    let sort_u = s.sort(lu);
    let sort_v = s.sort(lv);
    let rel = pi(s, &[b[0], b[1]], prop);
    let quot_c = s.cnst(quot, &[lu]);
    let mk_c = s.cnst(mk, &[lu]);
    let eq_c = s.cnst(eq, &[lv]);
    let q = |s: &mut crate::Store, a: usize, r: usize| s.apps(quot_c, &[b[a], b[r]]);
    let quot_ty = pi(s, &[sort_u, rel], sort_u);
    let mk_body = q(s, 2, 1);
    let mk_ty = pi(s, &[sort_u, rel, b[1]], mk_body);
    let fa = s.app(b[3], b[2]);
    let fb = s.app(b[3], b[1]);
    let eq_ab = s.apps(eq_c, &[b[4], fa, fb]);
    let rab = s.apps(b[4], &[b[1], b[0]]);
    let h_ty = pi(s, &[b[3], b[4], rab], eq_ab);
    let f_ty = s.pi(b[2], b[1]);
    let q_lift = q(s, 4, 3);
    let lift_ty = pi(s, &[sort_u, rel, sort_v, f_ty, h_ty, q_lift], b[3]);
    let q_ind = q(s, 1, 0);
    let motive = s.pi(q_ind, prop);
    let mk_a = s.apps(mk_c, &[b[3], b[2], b[0]]);
    let mk_h_body = s.app(b[1], mk_a);
    let mk_h = s.pi(b[2], mk_h_body);
    let q_last = q(s, 3, 2);
    let ind_body = s.app(b[2], b[0]);
    let ind_ty = pi(s, &[sort_u, rel, motive, mk_h, q_last], ind_body);
    let decls = [
        (quot, vec![u], quot_ty, QuotKind::Type),
        (mk, vec![u], mk_ty, QuotKind::Mk),
        (lift, vec![u, v], lift_ty, QuotKind::Lift),
        (ind, vec![u], ind_ty, QuotKind::Ind),
    ];
    let base = env.consts.len();
    for (name, params, ty, kind) in &decls {
        env.insert(Const {
            name: *name,
            params: params.clone().into(),
            ty: *ty,
            kind: Kind::Quot(*kind),
        });
    }
    for (_, params, ty, _) in decls {
        if let Err(e) = Tc::new(env, params).check_type(ty) {
            env.truncate_consts(base);
            return Err(e);
        }
    }
    Ok(())
}
