//! Type inference, weak head normal form and definitional equality.
//!
//! One `Tc` checks one declaration. Its caches key on expression ids, which
//! is sound because a local (`FVar`) is never reused within a `Tc`: the
//! context only grows. Reduction is beta, zeta (`let`), delta (definitions
//! and theorems), iota (recursors on constructors, `Quot.lift` and
//! `Quot.ind` on `Quot.mk`), projections, and the `Nat` literal operations.
//! Definitional equality adds eta for functions and structures, proof
//! irrelevance, unit-like types and literal expansion, and unfolds lazily:
//! the side with the greater definitional height first.

use crate::expr::{Expr, ExprId, FxMap, FxSet, LevelId, LevelsId, Name};
use crate::{Env, KernelError, Kind, QuotKind, Res};
use num_bigint::BigUint;

/// `<` and the difference of two literals, past the operations Lean's names
/// index.
const LESS: usize = 14;
const APART: usize = 15;

pub(crate) struct Tc<'a> {
    pub env: &'a mut Env,
    /// The universe parameters in scope; `None` in a client's session, which
    /// checks no parameter's declaration.
    pub(crate) params: Option<Vec<Name>>,
    /// The type of each local, by `FVar` index.
    pub(crate) lctx: Vec<ExprId>,
    infer_cache: FxMap<(ExprId, bool), ExprId>,
    whnf_cache: FxMap<ExprId, ExprId>,
    core_cache: FxMap<ExprId, ExprId>,
    /// [`Tc::inst_const`] by the constant, the term and the levels.
    inst_cache: FxMap<(Name, ExprId, LevelsId), ExprId>,
    /// The operands [`Tc::literal`] found to be no literal.
    stuck: FxSet<ExprId>,
    /// A union-find forest of expressions proved equal.
    eqv: FxMap<ExprId, ExprId>,
    failed: FxSet<(ExprId, ExprId)>,
    /// The calls of [`Tc::whnf_core`] that have not returned.
    deep: u32,
}

/// The most calls of [`Tc::whnf_core`] inside one another before a check gives up. A term that
/// needs more would end the process at the end of its stack.
const DEEPEST: u32 = 50_000;

enum Lazy {
    Done(bool),
    Stuck(ExprId, ExprId),
}

impl<'a> Tc<'a> {
    pub fn new(env: &'a mut Env, params: Vec<Name>) -> Self {
        Tc {
            env,
            params: Some(params),
            lctx: Vec::new(),
            infer_cache: FxMap::default(),
            whnf_cache: FxMap::default(),
            core_cache: FxMap::default(),
            inst_cache: FxMap::default(),
            stuck: FxSet::default(),
            eqv: FxMap::default(),
            failed: FxSet::default(),
            deep: 0,
        }
    }

    fn node(&self, e: ExprId) -> Expr {
        self.env.store.node(e)
    }
    fn show(&self, e: ExprId) -> String {
        self.env.store.show(e)
    }
    pub fn mismatch(&self, expected: ExprId, found: ExprId) -> KernelError {
        KernelError::Mismatch {
            expected: self.show(expected),
            found: self.show(found),
        }
    }
    fn unknown(&self, n: Name) -> KernelError {
        KernelError::Unknown(self.env.store.show_name(n))
    }

    /// A fresh local of type `ty`.
    pub fn local(&mut self, ty: ExprId) -> ExprId {
        let i = self.lctx.len() as u32;
        self.lctx.push(ty);
        self.env.store.mk(Expr::FVar(i))
    }
    pub fn local_type(&self, f: ExprId) -> ExprId {
        self.lctx[self.fvar_index(f) as usize]
    }
    pub fn fvar_index(&self, f: ExprId) -> u32 {
        match self.node(f) {
            Expr::FVar(i) => i,
            _ => unreachable!("a local was expected"),
        }
    }
    /// `forall fvars, body` (or `fun` when `pi` is false), abstracting each local.
    pub fn bind(&mut self, pi: bool, fvars: &[ExprId], body: ExprId) -> ExprId {
        let ids: Vec<u32> = fvars.iter().map(|&f| self.fvar_index(f)).collect();
        let mut r = self.env.store.abstract_fvars(body, &ids);
        for i in (0..ids.len()).rev() {
            let ty = self
                .env
                .store
                .abstract_fvars(self.lctx[ids[i] as usize], &ids[..i]);
            r = self.env.store.mk(if pi {
                Expr::Pi(ty, r)
            } else {
                Expr::Lam(ty, r)
            });
        }
        r
    }

    /// Checks that `ty` is a type and returns its universe level.
    pub fn check_type(&mut self, ty: ExprId) -> Res<LevelId> {
        let s = self.infer(ty, false)?;
        self.ensure_sort(s, ty)
    }

    pub fn ensure_sort(&mut self, t: ExprId, of: ExprId) -> Res<LevelId> {
        if let Expr::Sort(l) = self.node(t) {
            return Ok(l);
        }
        let w = self.whnf(t)?;
        match self.node(w) {
            Expr::Sort(l) => Ok(l),
            _ => Err(KernelError::NotAType(self.show(of))),
        }
    }

    fn ensure_pi(&mut self, t: ExprId, of: ExprId) -> Res<ExprId> {
        if let Expr::Pi(..) = self.node(t) {
            return Ok(t);
        }
        let w = self.whnf(t)?;
        match self.node(w) {
            Expr::Pi(..) => Ok(w),
            _ => Err(KernelError::NotAFunction(self.show(of))),
        }
    }

    fn check_level(&self, l: LevelId) -> Res<()> {
        match self.env.store.level_node(l) {
            crate::Level::Zero => Ok(()),
            crate::Level::Succ(a) => self.check_level(a),
            crate::Level::Max(a, b) | crate::Level::IMax(a, b) => {
                self.check_level(a)?;
                self.check_level(b)
            }
            crate::Level::Param(n) if self.params.as_ref().is_none_or(|p| p.contains(&n)) => Ok(()),
            crate::Level::Param(n) => Err(KernelError::UnknownLevel(self.env.store.show_name(n))),
        }
    }

    // Inference.

    /// The type of `e`. With `only`, `e` is assumed well-typed and only its
    /// type is computed.
    pub fn infer(&mut self, e: ExprId, only: bool) -> Res<ExprId> {
        if let Some(&t) = self
            .infer_cache
            .get(&(e, only))
            .or_else(|| self.infer_cache.get(&(e, false)))
        {
            return Ok(t);
        }
        let t = match self.node(e) {
            Expr::BVar(_) => return Err(KernelError::NotClosed(self.show(e))),
            Expr::FVar(i) => self.lctx[i as usize],
            Expr::Sort(l) => {
                if !only {
                    self.check_level(l)?;
                }
                let l = self.env.store.succ(l);
                self.env.store.sort(l)
            }
            Expr::Const(n, ls) => self.infer_const(n, ls, only)?,
            Expr::Lam(..) => self.infer_lambda(e, only)?,
            Expr::Pi(..) => self.infer_pi(e, only)?,
            Expr::App(f, a) if !only => {
                let ft = self.infer(f, false)?;
                let ft = self.ensure_pi(ft, f)?;
                let Expr::Pi(d, b) = self.node(ft) else {
                    unreachable!()
                };
                let at = self.infer(a, false)?;
                if !self.is_def_eq(at, d)? {
                    return Err(self.mismatch(d, at));
                }
                self.env.store.instantiate(b, &[a])
            }
            Expr::App(..) => self.infer_app(e)?,
            Expr::Let(ty, v, b) => {
                if !only {
                    self.check_type(ty)?;
                    let vt = self.infer(v, false)?;
                    if !self.is_def_eq(vt, ty)? {
                        return Err(self.mismatch(ty, vt));
                    }
                }
                let b = self.env.store.instantiate(b, &[v]);
                self.infer(b, only)?
            }
            Expr::Nat(_) => self.env.store.cnst(self.env.k.nat, &[]),
            Expr::Str(_) => match self.env.k.lean.as_ref().map(|l| l.string) {
                Some(string) => self.env.store.cnst(string, &[]),
                None => return Err(KernelError::Unknown("String".into())),
            },
            Expr::Proj(s, i, x) => self.infer_proj(e, s, i, x, only)?,
        };
        self.infer_cache.insert((e, only), t);
        Ok(t)
    }

    fn infer_const(&mut self, n: Name, ls: LevelsId, only: bool) -> Res<ExprId> {
        let levels: Vec<LevelId> = self.env.store.levels(ls).to_vec();
        let c = self.env.get(n).ok_or_else(|| self.unknown(n))?;
        if c.params.len() != levels.len() {
            return Err(KernelError::LevelCount(self.env.store.show_name(n)));
        }
        let ty = c.ty;
        if !only {
            for &l in &levels {
                self.check_level(l)?;
            }
        }
        Ok(self.inst_const(n, ty, ls))
    }

    fn infer_lambda(&mut self, mut e: ExprId, only: bool) -> Res<ExprId> {
        let mut fvars = Vec::new();
        while let Expr::Lam(d, b) = self.node(e) {
            let d = self.env.store.instantiate(d, &fvars);
            if !only {
                self.check_type(d)?;
            }
            fvars.push(self.local(d));
            e = b;
        }
        let body = self.env.store.instantiate(e, &fvars);
        let t = self.infer(body, only)?;
        Ok(self.bind(true, &fvars, t))
    }

    fn infer_pi(&mut self, mut e: ExprId, only: bool) -> Res<ExprId> {
        let mut fvars = Vec::new();
        let mut levels = Vec::new();
        while let Expr::Pi(d, b) = self.node(e) {
            let d = self.env.store.instantiate(d, &fvars);
            let s = self.infer(d, only)?;
            levels.push(self.ensure_sort(s, d)?);
            fvars.push(self.local(d));
            e = b;
        }
        let body = self.env.store.instantiate(e, &fvars);
        let s = self.infer(body, only)?;
        let mut l = self.ensure_sort(s, body)?;
        for &u in levels.iter().rev() {
            l = self.env.store.level(crate::Level::IMax(u, l));
        }
        Ok(self.env.store.sort(l))
    }

    /// The type of a well-typed application, instantiating the function type's
    /// binders in runs and reducing it only where it is not syntactically a Pi.
    fn infer_app(&mut self, e: ExprId) -> Res<ExprId> {
        let (f, args) = self.env.store.spine(e);
        let mut ft = self.infer(f, true)?;
        let mut j = 0;
        for i in 0..args.len() {
            match self.node(ft) {
                Expr::Pi(_, b) => ft = b,
                _ => {
                    let t = self.env.store.instantiate(ft, &args[j..i]);
                    let t = self.ensure_pi(t, f)?;
                    let Expr::Pi(_, b) = self.node(t) else {
                        unreachable!()
                    };
                    ft = b;
                    j = i;
                }
            }
        }
        Ok(self.env.store.instantiate(ft, &args[j..]))
    }

    /// A structure-like inductive: one constructor, no index, not recursive.
    pub fn structure_ctor(&self, ind: Name) -> Option<(Name, u32)> {
        match &self.env.get(ind)?.kind {
            Kind::Inductive {
                num_indices: 0,
                ctors,
                is_rec: false,
                num_params,
                ..
            } if ctors.len() == 1 => Some((ctors[0], *num_params)),
            _ => None,
        }
    }

    fn infer_proj(&mut self, e: ExprId, s: Name, idx: u32, x: ExprId, only: bool) -> Res<ExprId> {
        let bad = |tc: &Self| KernelError::BadProj(tc.show(e));
        let xt = self.infer(x, only)?;
        let xt = self.whnf(xt)?;
        let (h, args) = self.env.store.spine(xt);
        let Expr::Const(ind, ls) = self.node(h) else {
            return Err(bad(self));
        };
        let Some((ctor, np)) = self.structure_ctor(ind).filter(|_| ind == s) else {
            return Err(bad(self));
        };
        if args.len() != np as usize {
            return Err(bad(self));
        }
        let ctor_ty = self.infer_const(ctor, ls, true)?;
        let mut t = ctor_ty;
        for &a in &args {
            let p = self.ensure_pi(t, e)?;
            let Expr::Pi(_, b) = self.node(p) else {
                unreachable!()
            };
            t = self.env.store.instantiate(b, &[a]);
        }
        let is_prop = self.is_prop(xt)?;
        for i in 0..idx {
            let p = self.whnf(t)?;
            let Expr::Pi(d, b) = self.node(p) else {
                return Err(bad(self));
            };
            if self.env.store.bvars(b) > 0 {
                if is_prop && !self.is_prop(d)? {
                    return Err(bad(self));
                }
                let pr = self.env.store.mk(Expr::Proj(s, i, x));
                t = self.env.store.instantiate(b, &[pr]);
            } else {
                t = b;
            }
        }
        let p = self.whnf(t)?;
        let Expr::Pi(d, _) = self.node(p) else {
            return Err(bad(self));
        };
        if is_prop && !self.is_prop(d)? {
            return Err(bad(self));
        }
        Ok(d)
    }

    /// Whether the type `t` is a proposition.
    pub fn is_prop(&mut self, t: ExprId) -> Res<bool> {
        let s = self.infer(t, true)?;
        let s = self.whnf(s)?;
        Ok(matches!(self.node(s), Expr::Sort(l) if self.env.store.level_is_zero(l)))
    }

    // Reduction.

    /// Weak head normal form without delta: beta, zeta, iota, projections.
    /// With `cheap`, a projection's structure is reduced by `whnf_core` only.
    pub fn whnf_core(&mut self, e: ExprId, cheap: bool) -> Res<ExprId> {
        match self.node(e) {
            Expr::App(..) | Expr::Let(..) | Expr::Proj(..) => {}
            _ => return Ok(e),
        }
        if let Some(&r) = self.core_cache.get(&e) {
            return Ok(r);
        }
        // A recursion over a large literal runs in unary, one call inside another.
        self.deep += 1;
        let r = match self.deep > DEEPEST {
            true => Err(KernelError::Deep),
            false => self.head(e, cheap),
        };
        self.deep -= 1;
        let r = r?;
        if !cheap {
            self.core_cache.insert(e, r);
        }
        Ok(r)
    }

    /// [`Tc::whnf_core`] of an application, a `let` or a projection no cache holds.
    fn head(&mut self, e: ExprId, cheap: bool) -> Res<ExprId> {
        Ok(match self.node(e) {
            Expr::Let(_, v, b) => {
                let x = self.env.store.instantiate(b, &[v]);
                self.whnf_core(x, cheap)?
            }
            Expr::Proj(_, i, x) => match self.reduce_proj(i, x, cheap)? {
                Some(r) => self.whnf_core(r, cheap)?,
                None => e,
            },
            _ => {
                let (f0, args) = self.env.store.spine(e);
                let f = self.whnf_core(f0, cheap)?;
                if let Expr::Lam(..) = self.node(f) {
                    let (mut b, mut m) = (f, 0);
                    while let (Expr::Lam(_, body), true) = (self.node(b), m < args.len()) {
                        b = body;
                        m += 1;
                    }
                    let r = self.env.store.instantiate(b, &args[..m]);
                    let r = self.env.store.apps(r, &args[m..]);
                    self.whnf_core(r, cheap)?
                } else if f == f0 {
                    match self.reduce_rec(f, &args)? {
                        Some(r) => self.whnf_core(r, cheap)?,
                        None => e,
                    }
                } else {
                    let r = self.env.store.apps(f, &args);
                    self.whnf_core(r, cheap)?
                }
            }
        })
    }

    fn reduce_proj(&mut self, i: u32, x: ExprId, cheap: bool) -> Res<Option<ExprId>> {
        let mut c = if cheap {
            self.whnf_core(x, cheap)?
        } else {
            self.whnf(x)?
        };
        if let Some(expanded) = self.str_to_ctor(c) {
            c = self.whnf(expanded)?;
        }
        let (h, args) = self.env.store.spine(c);
        let Expr::Const(n, _) = self.node(h) else {
            return Ok(None);
        };
        match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Ctor { num_params, .. }) => Ok(args.get((num_params + i) as usize).copied()),
            _ => Ok(None),
        }
    }

    /// Iota for a recursor or a quotient eliminator at the head of `f args`.
    fn reduce_rec(&mut self, f: ExprId, args: &[ExprId]) -> Res<Option<ExprId>> {
        let Expr::Const(n, ls) = self.node(f) else {
            return Ok(None);
        };
        let (np, nm, nmin, ni, k, major_ind, nlevels) =
            match self.env.get(n).map(|c| (&c.kind, c.params.len())) {
                Some((Kind::Rec(r), nlevels)) => (
                    r.num_params,
                    r.num_motives,
                    r.num_minors,
                    r.num_indices,
                    r.k,
                    r.major,
                    nlevels,
                ),
                Some((Kind::Quot(q @ (QuotKind::Lift | QuotKind::Ind)), _)) => {
                    let mk_pos = if *q == QuotKind::Lift { 5 } else { 4 };
                    return self.reduce_quot(args, mk_pos);
                }
                _ => return Ok(None),
            };
        let major_idx = (np + nm + nmin + ni) as usize;
        let Some(&major) = args.get(major_idx) else {
            return Ok(None);
        };
        let major = if k {
            self.ctor_when_k(major_ind, major)?
        } else {
            major
        };
        let mut major = self.whnf(major)?;
        match self.node(major) {
            Expr::Nat(i) => major = self.nat_to_ctor(i),
            _ => match self.str_to_ctor(major) {
                Some(x) => major = self.whnf(x)?,
                None => major = self.ctor_when_structure(major_ind, major)?,
            },
        }
        let (mh, margs) = self.env.store.spine(major);
        let Expr::Const(ctor, _) = self.node(mh) else {
            return Ok(None);
        };
        let Some(Kind::Rec(r)) = self.env.get(n).map(|c| &c.kind) else {
            unreachable!()
        };
        let Some(rule) = r.rules.iter().find(|r| r.ctor == ctor) else {
            return Ok(None);
        };
        let (fields, rhs) = (rule.num_fields as usize, rule.rhs);
        if margs.len() < fields {
            return Ok(None);
        }
        let levels: Vec<LevelId> = self.env.store.levels(ls).to_vec();
        if levels.len() != nlevels {
            return Ok(None);
        }
        let rhs = self.inst_const(n, rhs, ls);
        let s = &mut self.env.store;
        let rhs = s.apps(rhs, &args[..(np + nm + nmin) as usize]);
        let rhs = s.apps(rhs, &margs[margs.len() - fields..]);
        Ok(Some(s.apps(rhs, &args[major_idx + 1..])))
    }

    fn reduce_quot(&mut self, args: &[ExprId], mk_pos: usize) -> Res<Option<ExprId>> {
        let Some(&mk) = args.get(mk_pos) else {
            return Ok(None);
        };
        let mk = self.whnf(mk)?;
        let (h, margs) = self.env.store.spine(mk);
        match self.node(h) {
            Expr::Const(n, _)
                if margs.len() == 3
                    && (self.env.k.lean.as_ref()).is_some_and(|l| l.quot[1] == n) =>
            {
                let r = self.env.store.app(args[3], margs[2]);
                Ok(Some(self.env.store.apps(r, &args[mk_pos + 1..])))
            }
            _ => Ok(None),
        }
    }

    /// For a K-like recursor (`Eq`): the constructor whose type is the major's.
    fn ctor_when_k(&mut self, ind: Name, major: ExprId) -> Res<ExprId> {
        let t = self.infer(major, true)?;
        let t = self.whnf(t)?;
        let (h, args) = self.env.store.spine(t);
        let Expr::Const(n, ls) = self.node(h) else {
            return Ok(major);
        };
        let Some(Kind::Inductive {
            ctors, num_params, ..
        }) = self.env.get(ind).map(|c| &c.kind)
        else {
            return Ok(major);
        };
        if n != ind || ctors.len() != 1 || args.len() < *num_params as usize {
            return Ok(major);
        }
        let (ctor, np) = (ctors[0], *num_params as usize);
        let c = self.env.store.mk(Expr::Const(ctor, ls));
        let c = self.env.store.apps(c, &args[..np]);
        let ct = self.infer(c, true)?;
        Ok(if self.is_def_eq(t, ct)? { c } else { major })
    }

    fn ctor_when_structure(&mut self, ind: Name, e: ExprId) -> Res<ExprId> {
        if self.structure_ctor(ind).is_none() || self.is_ctor_app(e) {
            return Ok(e);
        }
        let t = self.infer(e, true)?;
        let t = self.whnf(t)?;
        if self.env.store.head_const(t).map(|c| c.0) != Some(ind) || self.is_prop(t)? {
            return Ok(e);
        }
        Ok(self.eta_expand_struct(t, e))
    }

    fn is_ctor_app(&self, e: ExprId) -> bool {
        let h = self.env.store.head_const(e);
        matches!(
            h.and_then(|(n, _)| self.env.get(n)).map(|c| &c.kind),
            Some(Kind::Ctor { .. })
        )
    }

    /// `S.mk params e.0 ... e.(n-1)` for `e` of structure type `t`.
    fn eta_expand_struct(&mut self, t: ExprId, e: ExprId) -> ExprId {
        let (h, args) = self.env.store.spine(t);
        let Expr::Const(ind, ls) = self.node(h) else {
            unreachable!()
        };
        let (ctor, np) = self.structure_ctor(ind).expect("a structure");
        let Some(Kind::Ctor { num_fields, .. }) = self.env.get(ctor).map(|c| &c.kind) else {
            unreachable!()
        };
        let nf = *num_fields;
        let s = &mut self.env.store;
        let c = s.mk(Expr::Const(ctor, ls));
        let mut r = s.apps(c, &args[..np as usize]);
        for i in 0..nf {
            let p = s.mk(Expr::Proj(ind, i, e));
            r = s.app(r, p);
        }
        r
    }

    fn nat_to_ctor(&mut self, i: u32) -> ExprId {
        let n = self.env.store.nat_value(i).clone();
        if n == BigUint::ZERO {
            return self.env.store.cnst(self.env.k.nat_zero, &[]);
        }
        let succ = self.env.store.cnst(self.env.k.nat_succ, &[]);
        let pred = self.env.store.nat_lit(n - 1u32);
        self.env.store.app(succ, pred)
    }

    /// `String.ofList [Char.ofNat c0, ...]` for a string literal.
    fn str_to_ctor(&mut self, e: ExprId) -> Option<ExprId> {
        let Expr::Str(i) = self.node(e) else {
            return None;
        };
        let chars: Vec<char> = self.env.store.str_value(i).chars().collect();
        let k = self.env.k.lean.as_ref()?;
        let (ch, of_nat, nil, cons, of_list) = (
            k.char,
            k.char_of_nat,
            k.list_nil,
            k.list_cons,
            k.string_of_list,
        );
        let s = &mut self.env.store;
        let zero = s.zero();
        let char_ty = s.cnst(ch, &[]);
        let of_nat = s.cnst(of_nat, &[]);
        let nil = s.cnst(nil, &[zero]);
        let cons = s.cnst(cons, &[zero]);
        let cons = s.app(cons, char_ty);
        let mut list = s.app(nil, char_ty);
        for &c in chars.iter().rev() {
            let n = s.nat_lit(BigUint::from(u32::from(c)));
            let c = s.app(of_nat, n);
            list = s.apps(cons, &[c, list]);
        }
        let of_list = s.cnst(of_list, &[]);
        Some(s.app(of_list, list))
    }

    /// Weak head normal form.
    pub fn whnf(&mut self, e: ExprId) -> Res<ExprId> {
        match self.node(e) {
            Expr::BVar(_) | Expr::FVar(_) | Expr::Sort(_) | Expr::Pi(..) | Expr::Lam(..) => {
                return Ok(e)
            }
            Expr::Nat(_) | Expr::Str(_) => return Ok(e),
            _ => {}
        }
        if let Some(&r) = self.whnf_cache.get(&e) {
            return Ok(r);
        }
        let mut t = e;
        let r = loop {
            let c = self.whnf_core(t, false)?;
            if let Some(v) = self.reduce_nat(c)? {
                break v;
            }
            match self.unfold(c) {
                Some(u) => t = u,
                None => break c,
            }
        };
        self.whnf_cache.insert(e, r);
        Ok(r)
    }

    /// The definitional height of the definition or theorem at `e`'s head.
    fn delta_height(&self, e: ExprId) -> Option<(Name, u32)> {
        let (n, _) = self.env.store.head_const(e)?;
        match self.env.get(n)?.kind {
            Kind::Def { height, .. } => Some((n, height)),
            Kind::Theorem { .. } => Some((n, 0)),
            _ => None,
        }
    }

    /// `e`, of constant `n`, with `n`'s universe parameters replaced by `ls`.
    fn inst_const(&mut self, n: Name, e: ExprId, ls: LevelsId) -> ExprId {
        // Most constants have none, and stay as they are.
        if self.env.store.levels(ls).is_empty() {
            return e;
        }
        if let Some(&r) = self.inst_cache.get(&(n, e, ls)) {
            return r;
        }
        let levels = self.env.store.levels(ls).to_vec();
        let r = self.env.inst_const(n, e, &levels);
        self.inst_cache.insert((n, e, ls), r);
        r
    }

    /// One delta step at the head of `e`.
    fn unfold(&mut self, e: ExprId) -> Option<ExprId> {
        let (h, args) = self.env.store.spine(e);
        let Expr::Const(n, ls) = self.node(h) else {
            return None;
        };
        let c = self.env.get(n)?;
        let value = match c.kind {
            Kind::Def { value, .. } | Kind::Theorem { value } => value,
            _ => return None,
        };
        let levels: Vec<LevelId> = self.env.store.levels(ls).to_vec();
        if levels.len() != c.params.len() {
            return None;
        }
        let v = self.inst_const(n, value, ls);
        Some(self.env.store.apps(v, &args))
    }

    /// Whether `e` is a local, or an operand found to wait for one.
    fn waits(&self, e: ExprId) -> bool {
        matches!(self.node(e), Expr::FVar(_)) || self.stuck.contains(&e)
    }

    /// The literal `e` evaluates to, an operand of one of Vyrn's operations.
    /// Unlike [`Tc::nat_value`] it unfolds no operation of one that is none:
    /// `x * 1000000` of a local `x` would unroll to a million additions. A
    /// successor it evaluates to is read only where `succ`.
    fn literal(&mut self, e: ExprId, succ: bool) -> Res<Option<BigUint>> {
        if !self.env.store.has_fvar(e) {
            return self.nat_value(e);
        }
        if self.waits(e) {
            return Ok(None);
        }
        let mut t = e;
        loop {
            t = self.whnf_core(t, false)?;
            let head = self.env.store.head_const(t).map(|(n, _)| n);
            if !succ && head == Some(self.env.k.nat_succ) {
                return Ok(None);
            }
            if let Some(v) = self.reduce_nat(t)? {
                return self.nat_value(v);
            }
            let k = &self.env.k;
            let stops = head.is_none_or(|n| n == k.nat_succ || k.own_ops.contains(&n));
            match self.unfold(t).filter(|_| !stops) {
                Some(u) => t = u,
                None => break,
            }
        }
        // `t` is a literal or `Zero`, or waits for a local.
        if !self.env.store.has_fvar(t) {
            return self.nat_value(t);
        }
        self.stuck.insert(e);
        Ok(None)
    }

    fn nat_value(&mut self, e: ExprId) -> Res<Option<BigUint>> {
        let e = self.whnf(e)?;
        Ok(match self.node(e) {
            Expr::Nat(i) => Some(self.env.store.nat_value(i).clone()),
            Expr::Const(n, _) if n == self.env.k.nat_zero => Some(BigUint::ZERO),
            _ => None,
        })
    }

    /// Whether `f`, the value a declaration gives the `op`th name of
    /// [`crate::NAT_OPS`], satisfies the operation's defining equations: by
    /// induction on the operands they fix its value at every two literals.
    pub fn computes(&mut self, op: usize, f: ExprId) -> Res<bool> {
        let k = &self.env.k;
        let (nat, zero, succ) = (k.nat, k.nat_zero, k.nat_succ);
        let (add, truth) = (k.own_ops[0], [k.bool_false, k.bool_true]);
        let int = k.int;
        let st = &mut self.env.store;
        let nat = st.cnst(nat, &[]);
        let (zero, succ) = (st.cnst(zero, &[]), st.cnst(succ, &[]));
        let add = st.cnst(add, &[]);
        let [ff, tt] = truth.map(|b| st.cnst(b, &[]));
        let [above, below] = int.map(|c| st.cnst(c, &[]));
        let (x, y) = (self.local(nat), self.local(nat));
        let st = &mut self.env.store;
        let (sx, sy) = (st.app(succ, x), st.app(succ, y));
        let mut at = |a: ExprId, b: ExprId| st.apps(f, &[a, b]);
        let (xy, x0, xs) = (at(x, y), at(x, zero), at(x, sy));
        let (zz, zs, sz, ss) = (at(zero, zero), at(zero, sy), at(sx, zero), at(sx, sy));
        let equations = match op {
            0 => vec![(x0, x), (xs, st.app(succ, xy))],
            1 => vec![(x0, zero), (xs, st.apps(add, &[xy, x]))],
            2 => vec![(zz, tt), (zs, ff), (sz, ff), (ss, xy)],
            3 => vec![(zz, ff), (zs, tt), (sz, ff), (ss, xy)],
            _ => vec![(x0, st.app(above, x)), (zs, st.app(below, y)), (ss, xy)],
        };
        for (l, r) in equations {
            if !self.is_def_eq(l, r)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The `Nat` literal operations, on arguments that evaluate to literals.
    /// Lean's are tried on closed ones alone, as its kernel does; Vyrn's also
    /// where an argument reads a local it does not depend on, as a run in an
    /// unknown world does, since their definitions count one at a time.
    fn reduce_nat(&mut self, e: ExprId) -> Res<Option<ExprId>> {
        let Some((n, _)) = self.env.store.head_const(e) else {
            return Ok(None);
        };
        let own = n == self.env.k.nat_succ || self.env.k.own_ops.contains(&n);
        if !own && self.env.store.has_fvar(e) {
            return Ok(None);
        }
        let k = &self.env.k;
        let lean = k.lean.as_ref();
        // Vyrn's `+`, `*` and `==` are Lean's operations 0, 2 and 6, and Lean
        // has no name for its `<` and its difference.
        let own = |o: usize| [0, 2, 6, LESS, APART][o];
        let op = (lean.and_then(|l| l.nat_ops.iter().position(|&o| o == n)))
            .or_else(|| k.own_ops.iter().position(|&o| o == n).map(own));
        let unary = n == k.nat_succ || lean.is_some_and(|l| l.nat_log2 == n);
        if op.is_none() && !unary {
            return Ok(None);
        }
        let Expr::App(f, last) = self.node(e) else {
            return Ok(None);
        };
        if unary {
            if matches!(self.node(f), Expr::App(..)) {
                return Ok(None);
            }
            // A successor of a successor is a count under way, as an unfolded
            // `x + 1000000` is: following it would take a step for each.
            let Some(a) = self.literal(last, false)? else {
                return Ok(None);
            };
            let r = if n == self.env.k.nat_succ {
                a + 1u32
            } else {
                BigUint::from(a.bits().saturating_sub(1))
            };
            return Ok(Some(self.env.store.nat_lit(r)));
        }
        let Expr::App(g, first) = self.node(f) else {
            return Ok(None);
        };
        // The second is asked first where it is known to wait.
        if matches!(self.node(g), Expr::App(..)) || self.waits(last) {
            return Ok(None);
        }
        let Some(a) = self.literal(first, true)? else {
            return Ok(None);
        };
        let Some(b) = self.literal(last, true)? else {
            return Ok(None);
        };
        let small = |b: &BigUint| u32::try_from(b).ok().filter(|&b| b <= 1 << 24);
        let bool_of = |tc: &mut Self, v: bool| {
            let n = if v {
                tc.env.k.bool_true
            } else {
                tc.env.k.bool_false
            };
            Ok(Some(tc.env.store.cnst(n, &[])))
        };
        let r = match op.expect("an operation") {
            0 => a + b,
            1 => {
                if a > b {
                    a - b
                } else {
                    BigUint::ZERO
                }
            }
            2 => a * b,
            3 if b == BigUint::ZERO => BigUint::ZERO,
            3 => a / b,
            4 if b == BigUint::ZERO => a,
            4 => a % b,
            5 => gcd(a, b),
            6 => return bool_of(self, a == b),
            7 => return bool_of(self, a <= b),
            8 => a & b,
            9 => a | b,
            10 => a ^ b,
            11 => match small(&b) {
                Some(b) => a << b,
                None => return Ok(None),
            },
            12 => match u32::try_from(&b) {
                Ok(b) => a >> b,
                Err(_) => BigUint::ZERO,
            },
            LESS => return bool_of(self, a < b),
            APART => {
                let [above, below] = self.env.k.int;
                let (c, n) = if a < b {
                    (below, b - a - 1u32)
                } else {
                    (above, a - b)
                };
                let st = &mut self.env.store;
                let (c, n) = (st.cnst(c, &[]), st.nat_lit(n));
                return Ok(Some(st.app(c, n)));
            }
            _ => match small(&b) {
                Some(b) => a.pow(b),
                None => return Ok(None),
            },
        };
        Ok(Some(self.env.store.nat_lit(r)))
    }

    // Definitional equality.

    /// The one term that stands for every term found equal to `e`. Each
    /// step taken is halved for the next search: a term as common as
    /// `true == true` is found equal to a new one at every goal, and its
    /// chain would grow by a step each time.
    fn find(&mut self, mut e: ExprId) -> ExprId {
        while let Some(&p) = self.eqv.get(&e) {
            let Some(&up) = self.eqv.get(&p) else {
                return p;
            };
            self.eqv.insert(e, up);
            e = up;
        }
        e
    }

    pub fn is_def_eq(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        if t == s || self.find(t) == self.find(s) {
            return Ok(true);
        }
        let r = self.def_eq_core(t, s)?;
        if r {
            let (a, b) = (self.find(t), self.find(s));
            if a != b {
                self.eqv.insert(a, b);
            }
        }
        Ok(r)
    }

    fn quick(&mut self, t: ExprId, s: ExprId) -> Res<Option<bool>> {
        if t == s || self.find(t) == self.find(s) {
            return Ok(Some(true));
        }
        Ok(match (self.node(t), self.node(s)) {
            (Expr::Lam(..), Expr::Lam(..)) | (Expr::Pi(..), Expr::Pi(..)) => {
                Some(self.def_eq_binding(t, s)?)
            }
            (Expr::Sort(a), Expr::Sort(b)) => Some(self.env.store.level_eq(a, b)),
            (Expr::Nat(_), Expr::Nat(_)) | (Expr::Str(_), Expr::Str(_)) => Some(false),
            _ => None,
        })
    }

    fn def_eq_core(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        if let Some(r) = self.quick(t, s)? {
            return Ok(r);
        }
        let tru = self.env.k.bool_true;
        if !self.env.store.has_fvar(t) && self.env.store.head_const(s).map(|c| c.0) == Some(tru) {
            let w = self.whnf(t)?;
            if self.env.store.head_const(w).map(|c| c.0) == Some(tru) {
                return Ok(true);
            }
        }
        let tn = self.whnf_core(t, true)?;
        let sn = self.whnf_core(s, true)?;
        if tn != t || sn != s {
            if let Some(r) = self.quick(tn, sn)? {
                return Ok(r);
            }
        }
        if let Some(r) = self.proof_irrel(tn, sn)? {
            return Ok(r);
        }
        let (tn, sn) = match self.lazy_delta(tn, sn)? {
            Lazy::Done(r) => return Ok(r),
            Lazy::Stuck(a, b) => (a, b),
        };
        match (self.node(tn), self.node(sn)) {
            (Expr::Const(a, la), Expr::Const(b, lb)) if a == b && self.levels_eq(la, lb) => {
                return Ok(true)
            }
            (Expr::FVar(a), Expr::FVar(b)) if a == b => return Ok(true),
            (Expr::Proj(_, i, a), Expr::Proj(_, j, b)) if i == j && self.is_def_eq(a, b)? => {
                return Ok(true)
            }
            _ => {}
        }
        let tw = self.whnf_core(tn, false)?;
        let sw = self.whnf_core(sn, false)?;
        if tw != tn || sw != sn {
            return self.is_def_eq(tw, sw);
        }
        if self.def_eq_app(tn, sn)? || self.eta(tn, sn)? || self.eta(sn, tn)? {
            return Ok(true);
        }
        if self.eta_struct(tn, sn)? || self.eta_struct(sn, tn)? {
            return Ok(true);
        }
        match (self.node(tn), self.node(sn)) {
            (Expr::Str(_), Expr::Str(_)) => return Ok(false),
            _ => {
                if let Some(x) = self.str_to_ctor(tn) {
                    return self.is_def_eq(x, sn);
                }
                if let Some(x) = self.str_to_ctor(sn) {
                    return self.is_def_eq(tn, x);
                }
            }
        }
        self.unit_like(tn, sn)
    }

    fn levels_eq(&self, a: LevelsId, b: LevelsId) -> bool {
        let (a, b) = (self.env.store.levels(a), self.env.store.levels(b));
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(&x, &y)| self.env.store.level_eq(x, y))
    }

    fn def_eq_binding(&mut self, mut t: ExprId, mut s: ExprId) -> Res<bool> {
        let mut fvars = Vec::new();
        while let (Expr::Lam(dt, bt), Expr::Lam(ds, bs)) | (Expr::Pi(dt, bt), Expr::Pi(ds, bs)) =
            (self.node(t), self.node(s))
        {
            let dt_open = self.env.store.instantiate(dt, &fvars);
            if dt != ds {
                let ds = self.env.store.instantiate(ds, &fvars);
                if !self.is_def_eq(dt_open, ds)? {
                    return Ok(false);
                }
            }
            fvars.push(self.local(dt_open));
            (t, s) = (bt, bs);
        }
        let t = self.env.store.instantiate(t, &fvars);
        let s = self.env.store.instantiate(s, &fvars);
        self.is_def_eq(t, s)
    }

    fn proof_irrel(&mut self, t: ExprId, s: ExprId) -> Res<Option<bool>> {
        let tt = self.infer(t, true)?;
        if !self.is_prop(tt)? {
            return Ok(None);
        }
        let st = self.infer(s, true)?;
        Ok(Some(self.is_def_eq(tt, st)?))
    }

    /// `Nat` literals against `Nat.zero` and `Nat.succ`.
    fn nat_eq(&mut self, t: ExprId, s: ExprId) -> Res<Option<bool>> {
        enum V {
            Lit(BigUint),
            Succ(ExprId),
        }
        let view = |tc: &Self, e: ExprId| match tc.node(e) {
            Expr::Nat(i) => Some(V::Lit(tc.env.store.nat_value(i).clone())),
            Expr::Const(n, _) if n == tc.env.k.nat_zero => Some(V::Lit(BigUint::ZERO)),
            Expr::App(f, a) if matches!(tc.node(f), Expr::Const(n, _) if n == tc.env.k.nat_succ) => {
                Some(V::Succ(a))
            }
            _ => None,
        };
        let (Some(a), Some(b)) = (view(self, t), view(self, s)) else {
            return Ok(None);
        };
        let pred = |tc: &mut Self, n: BigUint| tc.env.store.nat_lit(n - 1u32);
        Ok(Some(match (a, b) {
            (V::Lit(a), V::Lit(b)) => a == b,
            (V::Succ(x), V::Succ(y)) => self.is_def_eq(x, y)?,
            (V::Succ(_), V::Lit(n)) | (V::Lit(n), V::Succ(_)) if n == BigUint::ZERO => false,
            (V::Succ(x), V::Lit(n)) | (V::Lit(n), V::Succ(x)) => {
                let p = pred(self, n);
                self.is_def_eq(x, p)?
            }
        }))
    }

    fn lazy_delta(&mut self, mut t: ExprId, mut s: ExprId) -> Res<Lazy> {
        loop {
            if let Some(r) = self.nat_eq(t, s)? {
                return Ok(Lazy::Done(r));
            }
            if let Some(v) = self.reduce_nat(t)? {
                return Ok(Lazy::Done(self.is_def_eq(v, s)?));
            }
            if let Some(v) = self.reduce_nat(s)? {
                return Ok(Lazy::Done(self.is_def_eq(t, v)?));
            }
            let (dt, ds) = (self.delta_height(t), self.delta_height(s));
            let unfold = |tc: &mut Self, e: ExprId| -> Res<ExprId> {
                let u = tc.unfold(e).expect("a delta head unfolds");
                tc.whnf_core(u, true)
            };
            match (dt, ds) {
                (None, None) => return Ok(Lazy::Stuck(t, s)),
                (Some(_), None) => match self.unfold_proj_app(s)? {
                    Some(w) => s = w,
                    None => t = unfold(self, t)?,
                },
                (None, Some(_)) => match self.unfold_proj_app(t)? {
                    Some(w) => t = w,
                    None => s = unfold(self, s)?,
                },
                (Some((nt, ht)), Some((ns, hs))) => {
                    if ht > hs {
                        t = unfold(self, t)?;
                    } else if ht < hs {
                        s = unfold(self, s)?;
                    } else {
                        // Only a regular definition compares arguments first, as
                        // in Lean: a matcher is an abbreviation whose arguments
                        // are every case's body, and comparing them can run a
                        // recursion in unary on a large literal.
                        let regular = ht != 0 && ht != u32::MAX;
                        let apps =
                            matches!((self.node(t), self.node(s)), (Expr::App(..), Expr::App(..)));
                        if apps && regular && nt == ns && !self.failed.contains(&(t, s)) {
                            if self.same_head_args(t, s)? {
                                return Ok(Lazy::Done(true));
                            }
                            self.failed.insert((t, s));
                        }
                        t = unfold(self, t)?;
                        s = unfold(self, s)?;
                    }
                }
            }
            if let Some(r) = self.quick(t, s)? {
                return Ok(Lazy::Done(r));
            }
        }
    }

    /// Reduces a projection applied to arguments, as Lean does before it
    /// unfolds the definition on the other side: unfolding that side first can
    /// run a structural recursion in unary on a large literal.
    fn unfold_proj_app(&mut self, e: ExprId) -> Res<Option<ExprId>> {
        let (h, _) = self.env.store.spine(e);
        if !matches!(self.node(h), Expr::Proj(..)) {
            return Ok(None);
        }
        let w = self.whnf_core(e, false)?;
        Ok((w != e).then_some(w))
    }

    /// Whether two applications of one constant have equal levels and arguments.
    fn same_head_args(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        let (ht, at) = self.env.store.spine(t);
        let (hs, as_) = self.env.store.spine(s);
        let (Expr::Const(_, lt), Expr::Const(_, ls)) = (self.node(ht), self.node(hs)) else {
            return Ok(false);
        };
        if at.len() != as_.len() || !self.levels_eq(lt, ls) {
            return Ok(false);
        }
        for (a, b) in at.into_iter().zip(as_) {
            if !self.is_def_eq(a, b)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn def_eq_app(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        let (Expr::App(..), Expr::App(..)) = (self.node(t), self.node(s)) else {
            return Ok(false);
        };
        let (ht, at) = self.env.store.spine(t);
        let (hs, as_) = self.env.store.spine(s);
        if at.len() != as_.len() || !self.is_def_eq(ht, hs)? {
            return Ok(false);
        }
        for (a, b) in at.into_iter().zip(as_) {
            if !self.is_def_eq(a, b)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `fun x => b =?= s` as `fun x => b =?= fun x => s x`.
    fn eta(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        if !matches!(self.node(t), Expr::Lam(..)) || matches!(self.node(s), Expr::Lam(..)) {
            return Ok(false);
        }
        let st = self.infer(s, true)?;
        let st = self.whnf(st)?;
        let Expr::Pi(d, _) = self.node(st) else {
            return Ok(false);
        };
        let v = self.env.store.bvar(0);
        let body = self.env.store.app(s, v);
        let x = self.env.store.lam(d, body);
        self.is_def_eq(t, x)
    }

    /// `t =?= S.mk a0 ... an` as `t.i =?= ai` for every field.
    fn eta_struct(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        let (h, args) = self.env.store.spine(s);
        let Expr::Const(c, _) = self.node(h) else {
            return Ok(false);
        };
        let Some(Kind::Ctor {
            induct,
            num_params,
            num_fields,
            ..
        }) = self.env.get(c).map(|c| &c.kind)
        else {
            return Ok(false);
        };
        let (ind, np, nf) = (*induct, *num_params, *num_fields);
        if args.len() != (np + nf) as usize || self.structure_ctor(ind).is_none() {
            return Ok(false);
        }
        let (tt, st) = (self.infer(t, true)?, self.infer(s, true)?);
        if !self.is_def_eq(tt, st)? {
            return Ok(false);
        }
        for i in 0..nf {
            let p = self.env.store.mk(Expr::Proj(ind, i, t));
            if !self.is_def_eq(p, args[(np + i) as usize])? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Two terms of one inductive type with one field-less constructor and no index.
    fn unit_like(&mut self, t: ExprId, s: ExprId) -> Res<bool> {
        let tt = self.infer(t, true)?;
        let tt = self.whnf(tt)?;
        let Some((ind, _)) = self.env.store.head_const(tt) else {
            return Ok(false);
        };
        let Some(Kind::Inductive {
            ctors,
            num_indices: 0,
            ..
        }) = self.env.get(ind).map(|c| &c.kind)
        else {
            return Ok(false);
        };
        if ctors.len() != 1 {
            return Ok(false);
        }
        match self.env.get(ctors[0]).map(|c| &c.kind) {
            Some(Kind::Ctor { num_fields: 0, .. }) => {
                let st = self.infer(s, true)?;
                self.is_def_eq(tt, st)
            }
            _ => Ok(false),
        }
    }
}

fn gcd(mut a: BigUint, mut b: BigUint) -> BigUint {
    while b != BigUint::ZERO {
        let r = &a % &b;
        a = b;
        b = r;
    }
    a
}
