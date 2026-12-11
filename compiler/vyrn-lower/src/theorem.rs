//! Theorems: each theorem of the root module and the logic functions it
//! reads, as logic kernel terms, proved by its tactics ([`vyrn_prove`]) and
//! added to the kernel, whose acceptance alone counts.
//!
//! A logic function's body is `return e`, where `e` is built from its
//! parameters, literals, constructors, calls of logic functions, `+` and `*`
//! through `Add` and `Mul` impls, and `match` on a parameter whose arms call
//! the function again only on a field of the arm's constructor, with every
//! other argument its own parameter: the type's recursor, with the
//! recursive call as the induction hypothesis. A type declared in a
//! logic-only module is the inductive of the same name in std/logic's
//! export (`prove.ndjson`), and an impl member over it is the export's
//! definition of the same name: the kernel decides that the Vyrn body is
//! definitionally that definition, so the export's theorems about it hold.
//! A literal `n` at type `T` is `T.ofNat n`.

use std::collections::HashMap;

use vyrn_frontend::ast::{self, BinOp, Expr, Function, Program, Stmt, Type};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::prelude::Role;
use vyrn_logic::{export, Decl, Env, ExprId, Hint, Kind, Name, Session};

/// std/logic's export: the inductives, definitions and theorems the tactics
/// read. Loaded only for a program with a theorem.
static PROVE: &[u8] = include_bytes!("../../vyrn-logic/logic/prove.ndjson");

/// Every theorem of `program` its tactics do not prove, as a refusal at the
/// theorem's name.
pub fn check(program: &Program) -> Vec<Diagnostic> {
    if program.theorems.is_empty() {
        return Vec::new();
    }
    let _p = vyrn_frontend::prof::phase("theorems");
    let mut env = Env::default();
    let report = export::check(&mut env, PROVE).expect("the logic's export is well formed");
    debug_assert!(
        report.refused.is_empty(),
        "the kernel accepts the logic's export"
    );
    let mut e = Elab {
        program,
        env,
        fns: HashMap::new(),
        types: HashMap::new(),
        lctx: Vec::new(),
    };
    (program.theorems.iter())
        .filter_map(|t| {
            let why = match e.theorem(t).err()? {
                Fail::Elab(why) => why,
                Fail::Open(u) => e.unsolved(u),
            };
            let rule = vyrn_frontend::rule!(TheoremUnproved, name = t.name, why);
            Some(Diagnostic::refusal(t.line, t.col, "check", rule).at(t.col, t.col + t.name.len()))
        })
        .collect()
}

type Res<T> = Result<T, String>;

/// Why a theorem is not proved: its statement or a function it reads has no
/// meaning in the logic, or its tactics leave a goal open.
enum Fail {
    Elab(String),
    Open(vyrn_prove::Unsolved),
}

impl From<String> for Fail {
    fn from(why: String) -> Fail {
        Fail::Elab(why)
    }
}

/// The protocol and member an operator calls on a logic type: `+` is
/// `Add`'s `add`. The elaborator and the printer read this one table.
fn op_member(op: BinOp) -> Option<(&'static str, String)> {
    match vyrn_frontend::prelude::operator_role(op)? {
        (r @ (Role::Add | Role::Mul), false, false) => {
            Some((r.name(), r.name().to_ascii_lowercase()))
        }
        _ => None,
    }
}

/// The operators [`op_member`] answers.
const OPS: [BinOp; 2] = [BinOp::Add, BinOp::Mul];

struct Elab<'a> {
    program: &'a Program,
    env: Env,
    /// Each logic function elaborated, by its linked name: its constant.
    fns: HashMap<String, ExprId>,
    /// Each std/logic type elaborated, by its inductive: its linked name.
    types: HashMap<Name, String>,
    /// The type of each local the elaboration made: `FVar(i)` has type
    /// `lctx[i]`, in every session, across the declarations added between.
    lctx: Vec<ExprId>,
}

/// The names in scope of an expression: each local and its term, and the
/// recursion being elaborated, if any.
#[derive(Clone, Default)]
struct Scope<'s> {
    locals: Vec<(String, ExprId)>,
    rec: Option<&'s Rec>,
}

/// A structural recursion: the function's name, its parameters' names, the
/// one it recurses on, and each field local of the matched constructor with
/// its induction hypothesis.
struct Rec {
    name: String,
    params: Vec<String>,
    on: usize,
    ihs: Vec<(ExprId, ExprId)>,
}

impl<'a> Elab<'a> {
    fn s(&mut self) -> Session<'_> {
        self.env.session_in(&self.lctx)
    }

    fn local(&mut self, ty: ExprId) -> ExprId {
        let x = self.s().local(ty);
        self.lctx.push(ty);
        x
    }

    fn theorem(&mut self, t: &ast::Theorem) -> Result<(), Fail> {
        if !t.type_params.is_empty() {
            return Err(Fail::Elab(
                "a theorem over a type parameter is not elaborated".into(),
            ));
        }
        let mut scope = Scope::default();
        let mut xs = Vec::new();
        for p in &t.params {
            let ty = self.ty(&p.ty)?;
            let x = self.local(ty);
            scope.locals.push((p.name.as_str().to_string(), x));
            xs.push(x);
        }
        let prop = self.env.store.sort(self.env.store.zero());
        let claim = self.expr(&t.claim, Some(prop), &scope)?;
        let ty = self.s().bind(true, &xs, claim);
        let mut script = vec![vyrn_prove::Tactic::Intro(
            t.params
                .iter()
                .map(|p| p.name.as_str().to_string())
                .collect(),
        )];
        for tac in &t.tactics {
            script.push(self.tactic(tac)?);
        }
        let value = vyrn_prove::prove(&mut self.env, ty, &script).map_err(Fail::Open)?;
        let name = self.env.store.name(t.name.as_str());
        let decl = Decl::Theorem {
            name,
            params: Vec::new(),
            ty,
            value,
        };
        (self.env.add(decl))
            .map_err(|e| Fail::Elab(format!("the logic kernel refuses the proof: {e:?}")))
    }

    /// `u` in Vyrn: the reason, then each hypothesis and the target.
    fn unsolved(&self, u: vyrn_prove::Unsolved) -> String {
        let Some(g) = u.goal else {
            return u.reason;
        };
        let names: Vec<(ExprId, String)> = g.hyps.iter().map(|(n, x, _)| (*x, n.clone())).collect();
        let hyps: Vec<String> = (g.hyps.iter())
            .map(|(n, _, ty)| format!("{n}: {}", self.spelled(*ty, &names)))
            .collect();
        let target = format!("|- {}", self.spelled(g.target, &names));
        let shown = [hyps.join(", "), target].join(" ");
        let shown = shown.trim_start();
        format!("{}, at the goal `{shown}`", u.reason)
    }

    fn spelled(&self, e: ExprId, names: &[(ExprId, String)]) -> String {
        vyrn_frontend::core::check::spelled(&self.unelab(e, names))
    }

    /// The Vyrn expression the elaborator maps to `e`, where `names` names
    /// each local: the inverse of [`Elab::expr`]. A term no Vyrn expression
    /// maps to is spelled as the kernel prints it.
    fn unelab(&self, e: ExprId, names: &[(ExprId, String)]) -> Expr {
        let st = &self.env.store;
        if let Some((_, n)) = names.iter().find(|(x, _)| *x == e) {
            return Expr::var(n.clone(), 0);
        }
        if let vyrn_logic::Expr::Nat(i) = st.node(e) {
            return Expr::var(st.nat_value(i).to_string(), 0);
        }
        let (head, args) = st.spine(e);
        let Some((n, _)) = st.head_const(head) else {
            return Expr::var(format!("({})", st.show(e)), 0);
        };
        let binary = |op, l, r| Expr::Binary {
            op,
            lhs: Box::new(l),
            rhs: Box::new(r),
            line: 0,
            id: ast::Id::NEW,
        };
        if let (true, [_, a, b]) = (n == self.env.eq(), &args[..]) {
            let (a, b) = (self.unelab(*a, names), self.unelab(*b, names));
            return binary(BinOp::Eq, a, b);
        }
        let written = |linked: &str| self.program.spellings.written(linked).to_string();
        let (prefix, last) = match st.name_part(n) {
            vyrn_logic::NamePart::Str(p, s) => (*p, s.to_string()),
            _ => return Expr::var(format!("({})", st.show(e)), 0),
        };
        let spelled = if let Some(ty) = self.types.get(&n) {
            Some(written(ty))
        } else if let (Some(_), true, [x]) = (self.types.get(&prefix), last == "ofNat", &args[..]) {
            if let vyrn_logic::Expr::Nat(i) = st.node(*x) {
                return Expr::var(st.nat_value(i).to_string(), 0);
            }
            None
        } else if self.types.contains_key(&prefix)
            && matches!(self.env.get(n).map(|c| &c.kind), Some(Kind::Ctor { .. }))
        {
            Some(last)
        } else {
            let linked = (self.fns.iter())
                .find(|(_, c)| **c == head)
                .map(|(l, _)| l.clone());
            match linked {
                Some(l) => {
                    let op = OPS.into_iter().find(|op| {
                        let (role, member) = op_member(*op).expect("an operator of the table");
                        (self.types.values()).any(|key| {
                            l == vyrn_frontend::types::impl_method_name(role, key, &member)
                        })
                    });
                    if let (Some(op), [a, b]) = (op, &args[..]) {
                        let (a, b) = (self.unelab(*a, names), self.unelab(*b, names));
                        return binary(op, a, b);
                    }
                    Some(written(&l))
                }
                None => None,
            }
        };
        let Some(name) = spelled else {
            return Expr::var(format!("({})", self.env.store.show(e)), 0);
        };
        match args.is_empty() {
            true => Expr::var(name, 0),
            false => {
                let args = args.iter().map(|a| self.unelab(*a, names)).collect();
                Expr::call(name, args, 0)
            }
        }
    }

    fn tactic(&mut self, t: &ast::Tactic) -> Res<vyrn_prove::Tactic> {
        use vyrn_prove::Tactic as T;
        Ok(match t {
            ast::Tactic::Intro(xs) => T::Intro(xs.clone()),
            ast::Tactic::Exact(e) => T::Exact(self.term(e)?),
            ast::Tactic::Apply(e) => T::Apply(self.term(e)?),
            ast::Tactic::Rw(es) => T::Rw(es.iter().map(|e| self.term(e)).collect::<Res<_>>()?),
            ast::Tactic::Simp(es) => T::Simp(es.iter().map(|e| self.term(e)).collect::<Res<_>>()?),
            ast::Tactic::Ring => T::Ring,
            ast::Tactic::Rfl => T::Rfl,
            ast::Tactic::Induction(x, arms) => T::Induction(x.clone(), self.arms(arms)?),
            ast::Tactic::Cases(x, arms) => T::Cases(x.clone(), self.arms(arms)?),
        })
    }

    fn arms(&mut self, arms: &[ast::TacticArm]) -> Res<Vec<vyrn_prove::Case>> {
        (arms.iter())
            .map(|a| {
                Ok(vyrn_prove::Case {
                    ctor: a.ctor.clone(),
                    names: a.names.clone(),
                    tactics: a
                        .tactics
                        .iter()
                        .map(|t| self.tactic(t))
                        .collect::<Res<_>>()?,
                })
            })
            .collect()
    }

    /// A tactic's argument: a hypothesis by its name, or a logic function,
    /// which the tactic unfolds or applies by its constant.
    fn term(&mut self, e: &Expr) -> Res<vyrn_prove::Term> {
        let Expr::Var { name, .. } = e else {
            return Err("a tactic's argument is a name".into());
        };
        match self.function(name) {
            Some(f) => {
                let c = self.func(f)?;
                let (n, _) = self
                    .env
                    .store
                    .head_const(c)
                    .expect("a function is a constant");
                Ok(vyrn_prove::Term::Name(self.env.store.show_name(n)))
            }
            None => Ok(vyrn_prove::Term::Name(name.clone())),
        }
    }

    fn function(&self, name: &str) -> Option<&'a Function> {
        self.program
            .functions
            .iter()
            .find(|f| f.name.as_str() == name)
    }

    /// The kernel name of std/logic's declaration `linked`: `std.logic.`,
    /// then its written name.
    fn logic_name(&self, linked: &str) -> String {
        let spec = vyrn_frontend::loader::LOGIC_SPEC.replace('/', ".");
        format!("{spec}.{}", self.program.spellings.written(linked))
    }

    fn ty(&mut self, t: &Type) -> Res<ExprId> {
        let Type::Named(k) = t else {
            return Err(format!("`{t}` has no meaning in the logic"));
        };
        let d = (self.program.type_decls.iter())
            .find(|d| &d.name == k)
            .ok_or_else(|| format!("`{k}` names no declared type"))?;
        if !d.is_enum || !self.program.logic_only(&d.module) {
            return Err(format!("`{k}` is no type of the logic"));
        }
        let name = self.logic_name(&d.name);
        let n = self.env.store.name(&name);
        match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Inductive { .. }) => {
                self.types.insert(n, d.name.clone());
                Ok(self.env.store.cnst(n, &[]))
            }
            _ => Err(format!("the logic's export has no inductive `{name}`")),
        }
    }

    /// The constant of the logic function `f`, elaborated once.
    fn func(&mut self, f: &Function) -> Res<ExprId> {
        if let Some(c) = self.fns.get(f.name.as_str()) {
            return Ok(*c);
        }
        let shown = f.name.as_str();
        let body = match f.body.written().map(|b| &b.stmts[..]) {
            Some([Stmt::Return { value: Some(e), .. }]) => e,
            _ => return Err(format!("`{shown}`'s body is no single `return`")),
        };
        if !f.type_params.is_empty() {
            return Err(format!(
                "`{shown}` has type parameters, which the logic reads not yet"
            ));
        }
        let mut scope = Scope::default();
        let mut xs = Vec::new();
        let mut tys = Vec::new();
        for p in &f.params {
            let ty = self.ty(&p.ty)?;
            let x = self.local(ty);
            scope.locals.push((p.name.as_str().to_string(), x));
            xs.push(x);
            tys.push(ty);
        }
        let ret = self.ty(&f.ret)?;
        let value = self.body(f, body, ret, &scope)?;
        let mut s = self.s();
        let value = s.bind(false, &xs, value);
        let ty = s.bind(true, &xs, ret);
        let name = self.linked_name(f);
        let n = self.env.store.name(&name);
        let c = self.env.store.cnst(n, &[]);
        match self.env.get(n) {
            // The export defines it: the Vyrn body must be that definition.
            Some(_) => {
                let mut s = self.s();
                let known = s.infer(c).map_err(|e| format!("{e:?}"))?;
                if !s.is_def_eq(known, ty).unwrap_or(false)
                    || !s.is_def_eq(c, value).unwrap_or(false)
                {
                    return Err(format!("`{shown}` is not the logic's `{name}`"));
                }
            }
            None => {
                let decl = Decl::Def {
                    name: n,
                    params: Vec::new(),
                    ty,
                    value,
                    hint: Hint::Regular(0),
                };
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{shown}`: {e:?}"))?;
            }
        }
        self.fns.insert(f.name.as_str().to_string(), c);
        Ok(c)
    }

    /// `f`'s kernel name: a std/logic impl member's is its type's, then the
    /// member; any other function's is its linked name.
    fn linked_name(&self, f: &Function) -> String {
        let name = f.name.as_str();
        match (name.split_once('$'), name.rsplit_once('$')) {
            (Some((_, rest)), Some((_, member))) if self.program.logic_only(&f.module) => {
                let ty = &rest[..rest.len() - member.len() - 1];
                format!("{}.{member}", self.logic_name(ty))
            }
            _ => name.to_string(),
        }
    }

    /// The body `e` of `f`, of type `ret`: a `match` on a parameter is the
    /// recursor of its type; anything else is an expression.
    fn body(&mut self, f: &Function, e: &Expr, ret: ExprId, scope: &Scope) -> Res<ExprId> {
        let Expr::Match {
            scrutinee, arms, ..
        } = e
        else {
            return self.expr(e, Some(ret), scope);
        };
        let Expr::Var { name: x, .. } = &**scrutinee else {
            return Err("a `match` in the logic is on a parameter".into());
        };
        let on = (f.params.iter())
            .position(|p| p.name.as_str() == x)
            .ok_or_else(|| format!("`{x}` is no parameter of `{}`", f.name.as_str()))?;
        let major = scope.locals[on].1;
        let ind_ty = self.s().local_type(major);
        let (ind, _) =
            (self.env.store.head_const(ind_ty)).expect("a parameter's type is a constant");
        let Some(Kind::Inductive { ctors, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Err(format!("`{x}`'s type is no inductive"));
        };
        let ctors = ctors.to_vec();
        let level = self.sort_level(ret)?;
        let rec = self.env.store.name_str(ind, "rec");
        let rec = self.env.store.cnst(rec, &[level]);
        let motive = self.env.store.lam(ind_ty, ret);
        let mut minors = Vec::new();
        for k in ctors {
            let short = self.short(k);
            let arm = (arms.iter())
                .find(|a| matches!(&a.pattern, ast::Pattern::Variant(v, ..) if *v == short))
                .ok_or_else(|| format!("no arm matches `{short}`"))?;
            let ast::Pattern::Variant(_, binders, _) = &arm.pattern else {
                unreachable!()
            };
            let Some(arm_body) = arm.body.as_expr() else {
                return Err("an arm in the logic is an expression".into());
            };
            // The constructor's fields, then an induction hypothesis for each
            // field of the matched type.
            let mut ctor_ty = (self.env.get(k))
                .map(|c| c.ty)
                .expect("a constructor has a type");
            let mut fields = Vec::new();
            let mut inner = scope.clone();
            for b in binders {
                let ctor_whnf = self.s().whnf(ctor_ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(d, body) = self.env.store.node(ctor_whnf) else {
                    return Err(format!("`{short}` has fewer fields than the arm binds"));
                };
                let x = self.local(d);
                ctor_ty = self.env.store.instantiate(body, &[x]);
                inner.locals.push((b.name.clone(), x));
                fields.push(x);
            }
            let mut ihs = Vec::new();
            for &x in &fields {
                let t = self.s().local_type(x);
                if self.env.store.head_const(t).map(|h| h.0) == Some(ind) {
                    let ih_ty = self.env.store.app(motive, x);
                    let ih_ty = self.s().whnf_core(ih_ty).map_err(|e| format!("{e:?}"))?;
                    let ih = self.local(ih_ty);
                    ihs.push((x, ih));
                }
            }
            let r = Rec {
                name: f.name.as_str().to_string(),
                params: f
                    .params
                    .iter()
                    .map(|p| p.name.as_str().to_string())
                    .collect(),
                on,
                ihs: ihs.clone(),
            };
            inner.rec = Some(&r);
            let v = self.expr(arm_body, Some(ret), &inner)?;
            let bound: Vec<ExprId> = fields
                .iter()
                .copied()
                .chain(ihs.iter().map(|p| p.1))
                .collect();
            minors.push(self.s().bind(false, &bound, v));
        }
        let mut args = vec![motive];
        args.extend(minors);
        args.push(major);
        Ok(self.env.store.apps(rec, &args))
    }

    fn short(&self, n: Name) -> String {
        let shown = self.env.store.show_name(n);
        shown.rsplit('.').next().unwrap_or(&shown).to_string()
    }

    /// The level `u` of `Sort u`, the type of `ty`.
    fn sort_level(&mut self, ty: ExprId) -> Res<vyrn_logic::LevelId> {
        let mut s = self.s();
        let sort = s.infer(ty).map_err(|e| format!("{e:?}"))?;
        let sort = s.whnf(sort).map_err(|e| format!("{e:?}"))?;
        match self.env.store.node(sort) {
            vyrn_logic::Expr::Sort(l) => Ok(l),
            _ => Err("a type whose type is no sort".into()),
        }
    }

    /// `e` as a term of type `want` where it is known.
    fn expr(&mut self, e: &Expr, want: Option<ExprId>, scope: &Scope) -> Res<ExprId> {
        match e {
            Expr::Int(n, _) => {
                let t = want.ok_or("a literal needs a type the context gives")?;
                let (tn, _) = self
                    .env
                    .store
                    .head_const(t)
                    .ok_or("a literal at no named type")?;
                let of = self.env.store.name_str(tn, "ofNat");
                if self.env.get(of).is_none() {
                    return Err(format!(
                        "the logic's export has no `{}`",
                        self.env.store.show_name(of)
                    ));
                }
                let of = self.env.store.cnst(of, &[]);
                let lit = self.env.store.nat_lit((*n as u64).into());
                Ok(self.env.store.app(of, lit))
            }
            Expr::Var { name, .. } => {
                if let Some((_, x)) = scope.locals.iter().rev().find(|(n, _)| n == name) {
                    return Ok(*x);
                }
                self.call(name, &[], want, scope)
            }
            Expr::Call { name, args, .. } => self.call(name, args, want, scope),
            Expr::Binary { op, lhs, rhs, .. } => {
                // A literal operand takes the other operand's type.
                let (l, r) = if matches!(**lhs, Expr::Int(..)) {
                    let r = self.expr(rhs, want, scope)?;
                    let t = self.type_of(r)?;
                    (self.expr(lhs, Some(t), scope)?, r)
                } else {
                    let l = self.expr(lhs, want.filter(|_| *op != BinOp::Eq), scope)?;
                    let t = self.type_of(l)?;
                    (l, self.expr(rhs, Some(t), scope)?)
                };
                match op {
                    BinOp::Eq => {
                        let t = self.type_of(l)?;
                        let level = self.sort_level(t)?;
                        let eq = self.env.eq();
                        let eq = self.env.store.cnst(eq, &[level]);
                        Ok(self.env.store.apps(eq, &[t, l, r]))
                    }
                    op if op_member(*op).is_some() => {
                        let (role, member) = op_member(*op).expect("an operator of the table");
                        let t = self.type_of(l)?;
                        let (tn, _) = self
                            .env
                            .store
                            .head_const(t)
                            .ok_or("an operand of no named type")?;
                        let key = self.types.get(&tn).ok_or("an operand of no logic type")?;
                        let linked = vyrn_frontend::types::impl_method_name(role, key, &member);
                        self.apply(&linked, &[l, r], scope)
                    }
                    _ => Err(format!(
                        "the operator {op:?} has no meaning in the logic yet"
                    )),
                }
            }
            _ => Err("this expression has no meaning in the logic yet".into()),
        }
    }

    /// `name(args)`: a constructor of the wanted type, or a logic function.
    fn call(
        &mut self,
        name: &str,
        args: &[Expr],
        want: Option<ExprId>,
        scope: &Scope,
    ) -> Res<ExprId> {
        if self.function(name).is_none() {
            let ctor = self.ctor(name)?;
            let mut s = self.s();
            let mut ty = s.infer(ctor).map_err(|e| format!("{e:?}"))?;
            let mut out = ctor;
            for a in args {
                let ty_whnf = self.s().whnf(ty).map_err(|e| format!("{e:?}"))?;
                let vyrn_logic::Expr::Pi(d, b) = self.env.store.node(ty_whnf) else {
                    return Err(format!("`{name}` takes fewer arguments"));
                };
                let x = self.expr(a, Some(d), scope)?;
                ty = self.env.store.instantiate(b, &[x]);
                out = self.env.store.app(out, x);
            }
            let _ = want;
            return Ok(out);
        }
        let xs = (args.iter())
            .map(|a| self.expr(a, None, scope))
            .collect::<Res<Vec<_>>>()?;
        self.apply(name, &xs, scope)
    }

    /// The logic function `name` applied to `xs`; the function being
    /// elaborated, called on a field with its other parameters unchanged, is
    /// the field's induction hypothesis.
    fn apply(&mut self, name: &str, xs: &[ExprId], scope: &Scope) -> Res<ExprId> {
        if let Some(r) = scope.rec.filter(|r| r.name == name) {
            let own = |i: usize| {
                scope
                    .locals
                    .iter()
                    .find(|(n, _)| *n == r.params[i])
                    .map(|p| p.1)
            };
            let fixed = (0..xs.len()).all(|i| i == r.on || own(i) == Some(xs[i]));
            let ih = r.ihs.iter().find(|(x, _)| xs.get(r.on) == Some(x));
            return match (fixed, ih) {
                (true, Some((_, ih))) => Ok(*ih),
                _ => Err(format!(
                    "`{name}` recurses on no field of its matched parameter"
                )),
            };
        }
        let f = self
            .function(name)
            .ok_or_else(|| format!("`{name}` names no function"))?;
        let c = self.func(f)?;
        Ok(self.env.store.apps(c, xs))
    }

    /// The constructor `name` of a logic-only enum.
    fn ctor(&mut self, name: &str) -> Res<ExprId> {
        let d = (self.program.type_decls.iter())
            .filter(|d| d.is_enum && self.program.logic_only(&d.module))
            .find(|d| matches!(&d.base, Type::Enum(vs) if vs.iter().any(|v| v.name == name)))
            .ok_or_else(|| format!("`{name}` names no logic function or constructor"))?;
        let k = format!("{}.{name}", self.logic_name(&d.name));
        let n = self.env.store.name(&k);
        match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Ctor { .. }) => Ok(self.env.store.cnst(n, &[])),
            _ => Err(format!("the logic's export has no constructor `{k}`")),
        }
    }

    fn type_of(&mut self, e: ExprId) -> Res<ExprId> {
        let mut s = self.s();
        let t = s.infer(e).map_err(|e| format!("{e:?}"))?;
        s.whnf(t).map_err(|e| format!("{e:?}"))
    }
}
