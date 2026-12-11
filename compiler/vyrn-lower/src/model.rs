//! The model: a core body of the toy fragment as a `Vyrn.Stmt` term of
//! std/logic (`vyrn-logic/logic/Logic.lean`), and the logic kernel that
//! evaluates such terms.
//!
//! The toy fragment: every name of the body is an `Int64` or a `Bool`; a
//! `Bool` is an `Int64` holding 0 or 1. Its rows are lets and stores of a
//! value or of `+ - * == != < <= > >= && || ! -`, `if`, loops, blocks,
//! `break`, `continue`, `return` of a value, traps, and checks of clauses
//! whose atoms compare sums with `< <= > >= ==` and no case of `or`. A
//! name's slot in `Vyrn.Env` is its index in [`Body::names`]. [`stmt`]
//! refuses any other body, naming the first row outside the fragment.
//!
//! A clause atom is a list of `Vyrn.Lin`, each meaning `0 <= l`: the
//! comparison, and where the atom is not two lone operands, each product and
//! partial sum within `Int64`, which the emitted check requires
//! (`vyrn_codegen::direct`'s `clause_sum`).
//!
//! [`Logic`] owns a logic kernel environment loaded from an export of
//! std/logic. Every term a query builds is released when the query ends
//! ([`Logic::scoped`]), so a held [`ExprId`] never outlives its query.

use std::io::BufRead;

use vyrn_frontend::ast::{BinOp, Type, UnOp};
use vyrn_frontend::core::check::{Atom, Guard, Side};
use vyrn_frontend::core::{Body, Lit, Op, Place, Rhs, St, Val};
pub use vyrn_logic::ExprId;
use vyrn_logic::{export, image, BigUint, Env, Expr};

/// The logic kernel with std/logic loaded.
pub struct Logic {
    env: Env,
}

/// A linear form `c + sum ts[i] * x_i` over the slots, and the fact
/// `0 <= c + ...` where it stands for one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lin {
    pub c: i128,
    pub ts: Vec<i128>,
}

impl Lin {
    fn var(x: usize, k: i128) -> Lin {
        let mut ts = vec![0; x + 1];
        ts[x] = k;
        Lin { c: 0, ts }
    }

    fn plus(&self, o: &Lin, k: i128) -> Lin {
        let mut ts = self.ts.clone();
        ts.resize(ts.len().max(o.ts.len()), 0);
        for (t, v) in ts.iter_mut().zip(&o.ts) {
            *t += k * v;
        }
        Lin {
            c: self.c + k * o.c,
            ts,
        }
    }

    fn shift(mut self, by: i128) -> Lin {
        self.c += by;
        self
    }
}

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// The facts that make atom `a` hold, as the emitted check decides it.
/// `None` for an atom outside the toy fragment.
pub fn atom_lins(a: &Atom) -> Option<Vec<Lin>> {
    if !matches!(a.ty, Type::Int | Type::Bool) {
        return None;
    }
    let (l, r) = (side_lin(&a.l)?, side_lin(&a.r)?);
    let mut out = match a.op {
        BinOp::LtEq => vec![r.plus(&l, -1)],
        BinOp::Lt => vec![r.plus(&l, -1).shift(-1)],
        BinOp::GtEq => vec![l.plus(&r, -1)],
        BinOp::Gt => vec![l.plus(&r, -1).shift(-1)],
        BinOp::Eq => vec![r.plus(&l, -1), l.plus(&r, -1)],
        _ => return None,
    };
    if a.l.alone().is_none() || a.r.alone().is_none() {
        for side in [&a.l, &a.r] {
            if side.alone().is_none() {
                out.extend(side_ranges(side)?);
            }
        }
    }
    Some(out)
}

fn operand_lin(k: i64, o: &vyrn_frontend::core::check::Operand) -> Option<Lin> {
    let k = i128::from(k);
    match (&o.of, &o.part) {
        (Val::Name(n), None) => Some(Lin::var(n.index(), k)),
        (Val::Lit(Lit::Int(v)), None) => Some(Lin {
            c: k * i128::from(*v),
            ts: Vec::new(),
        }),
        _ => None,
    }
}

fn side_lin(s: &Side) -> Option<Lin> {
    let zero = Lin {
        c: 0,
        ts: Vec::new(),
    };
    s.terms()
        .try_fold(zero, |acc, (k, o)| Some(acc.plus(&operand_lin(*k, o)?, 1)))
}

/// Each product and each partial sum of `s` within `Int64`.
fn side_ranges(s: &Side) -> Option<Vec<Lin>> {
    let mut out = Vec::new();
    let mut sum: Option<Lin> = None;
    let within = |l: &Lin, out: &mut Vec<Lin>| {
        out.push(l.clone().shift(-MIN));
        out.push(Lin { c: MAX, ts: vec![] }.plus(l, -1));
    };
    for (k, o) in s.terms() {
        let t = operand_lin(*k, o)?;
        if *k != 1 {
            within(&t, &mut out);
        }
        sum = Some(match sum {
            None => t,
            Some(acc) => {
                let acc = acc.plus(&t, 1);
                within(&acc, &mut out);
                acc
            }
        });
    }
    Some(out)
}

/// Why a body has no model: the first construct outside the toy fragment.
pub type Unfit = &'static str;

/// The `Vyrn.Stmt` of `body`, built in `logic`'s store, with each loop's
/// invariant taken from its row.
pub fn stmt(logic: &mut Logic, body: &Body) -> Result<ExprId, Unfit> {
    if !body.lambdas.is_empty() {
        return Err("a lambda");
    }
    if !(body.names.iter()).all(|n| matches!(n.ty, Type::Int | Type::Bool)) {
        return Err("a name of a type other than Int64 and Bool");
    }
    rows(logic, &body.stmts)
}

fn rows(lg: &mut Logic, ss: &[St]) -> Result<ExprId, Unfit> {
    let mut out = lg.k("Vyrn.Stmt.skip", 0);
    for s in ss.iter().rev() {
        let s = row(lg, s)?;
        out = lg.app("Vyrn.Stmt.seq", 0, &[s, out]);
    }
    Ok(out)
}

fn row(lg: &mut Logic, s: &St) -> Result<ExprId, Unfit> {
    Ok(match s {
        St::Let(n, rhs) => set(lg, n.index(), rhs)?,
        St::Store {
            place: Place::Name(n),
            value,
            ..
        } => set(lg, n.index(), &Rhs::Val(value.clone()))?,
        St::If {
            cond, then, els, ..
        } => {
            let c = val(lg, cond)?;
            let (a, b) = (rows(lg, then)?, rows(lg, els)?);
            lg.app("Vyrn.Stmt.ite", 0, &[c, a, b])
        }
        St::Loop {
            body, invariant, ..
        } => {
            let inv = match invariant {
                None => Vec::new(),
                Some(inv) if inv.opaque.is_empty() => (inv.atoms.iter())
                    .map(atom_lins)
                    .collect::<Option<Vec<_>>>()
                    .ok_or("an invariant outside the fragment")?
                    .concat(),
                Some(_) => return Err("an invariant with an opaque atom"),
            };
            let inv = lg.lins(&inv);
            let b = rows(lg, body)?;
            lg.app("Vyrn.Stmt.loop", 0, &[inv, b])
        }
        St::Block { body, .. } => rows(lg, body)?,
        St::Break { .. } => lg.k("Vyrn.Stmt.brk", 0),
        St::Continue { .. } => lg.k("Vyrn.Stmt.cont", 0),
        St::Return {
            value: Some(v),
            is_try: false,
            ..
        } => {
            let e = val(lg, v)?;
            lg.app("Vyrn.Stmt.ret", 0, &[e])
        }
        St::Trap => lg.k("Vyrn.Stmt.trap", 0),
        St::Check(c) => match &c.guard {
            Guard::Clause { atoms, or, .. } if or.is_empty() => {
                let ls = (atoms.iter())
                    .map(atom_lins)
                    .collect::<Option<Vec<_>>>()
                    .ok_or("a clause outside the fragment")?
                    .concat();
                let ls = lg.lins(&ls);
                lg.app("Vyrn.Stmt.check", 0, &[ls])
            }
            _ => return Err("a check other than a clause"),
        },
        _ => return Err("a row outside the fragment"),
    })
}

fn set(lg: &mut Logic, x: usize, rhs: &Rhs) -> Result<ExprId, Unfit> {
    let e = ex(lg, rhs)?;
    let x = lg.nat(x as u64);
    Ok(lg.app("Vyrn.Stmt.set", 0, &[x, e]))
}

fn ex(lg: &mut Logic, rhs: &Rhs) -> Result<ExprId, Unfit> {
    let (op, args) = match rhs {
        Rhs::Val(v) => return val(lg, v),
        Rhs::Prim(op, args, _) => (op, args),
        _ => return Err("a right-hand side other than a value or an operator"),
    };
    let args = (args.iter())
        .map(|a| val(lg, a))
        .collect::<Result<Vec<_>, _>>()?;
    let (head, args) = match (op, &args[..]) {
        (Op::Un(UnOp::Neg), [a]) => ("Vyrn.Ex.neg", vec![*a]),
        (Op::Un(UnOp::Not), [a]) => ("Vyrn.Ex.not", vec![*a]),
        (Op::Bin(b), [a, c]) => match b {
            BinOp::Add => ("Vyrn.Ex.add", vec![*a, *c]),
            BinOp::Sub => ("Vyrn.Ex.sub", vec![*a, *c]),
            BinOp::Mul => ("Vyrn.Ex.mul", vec![*a, *c]),
            BinOp::Eq => ("Vyrn.Ex.eq", vec![*a, *c]),
            BinOp::NotEq => ("Vyrn.Ex.ne", vec![*a, *c]),
            BinOp::Lt => ("Vyrn.Ex.lt", vec![*a, *c]),
            BinOp::LtEq => ("Vyrn.Ex.le", vec![*a, *c]),
            BinOp::Gt => ("Vyrn.Ex.lt", vec![*c, *a]),
            BinOp::GtEq => ("Vyrn.Ex.le", vec![*c, *a]),
            BinOp::And => ("Vyrn.Ex.and", vec![*a, *c]),
            BinOp::Or => ("Vyrn.Ex.or", vec![*a, *c]),
            _ => return Err("an operator outside the fragment"),
        },
        _ => return Err("an operator outside the fragment"),
    };
    Ok(lg.app(head, 0, &args))
}

fn val(lg: &mut Logic, v: &Val) -> Result<ExprId, Unfit> {
    let lit = match v {
        Val::Name(n) => {
            let x = lg.nat(n.index() as u64);
            return Ok(lg.app("Vyrn.Ex.var", 0, &[x]));
        }
        Val::Lit(Lit::Int(i)) => i128::from(*i),
        Val::Lit(Lit::Bool(b)) => i128::from(*b),
        Val::Lit(_) => return Err("a literal other than an integer or a Boolean"),
    };
    let i = lg.int(lit);
    Ok(lg.app("Vyrn.Ex.lit", 0, &[i]))
}

impl Logic {
    /// Loads and re-checks the export `input`; refuses it whole if the
    /// kernel refuses any declaration.
    pub fn load(input: impl BufRead) -> Result<Logic, String> {
        let mut env = Env::default();
        let report = export::check(&mut env, input)?;
        match report.refused.first() {
            Some((name, e)) => Err(format!("`{name}`: {e}")),
            None => Ok(Logic { env }),
        }
    }

    /// Loads an image `vyrn_logic::image` wrote from a checked export.
    pub fn from_image(image: &[u8]) -> Result<Logic, String> {
        image::load(image).map(|env| Logic { env })
    }

    /// The store terms are built in, for a term no method here builds.
    pub fn store(&mut self) -> &mut vyrn_logic::Store {
        &mut self.env.store
    }

    /// Runs `f`, then drops every term it built.
    pub fn scoped<T>(&mut self, f: impl FnOnce(&mut Logic) -> T) -> T {
        let mark = self.env.store.mark();
        let out = f(self);
        self.env.store.release(mark);
        out
    }

    /// The constant `name` at universe level 0 for each of its `levels`
    /// parameters.
    pub fn k(&mut self, name: &str, levels: usize) -> ExprId {
        let s = &mut self.env.store;
        let n = s.name(name);
        let z = s.zero();
        s.cnst(n, &vec![z; levels])
    }

    pub fn app(&mut self, f: &str, levels: usize, args: &[ExprId]) -> ExprId {
        let f = self.k(f, levels);
        self.env.store.apps(f, args)
    }

    pub fn nat(&mut self, n: u64) -> ExprId {
        self.env.store.nat_lit(BigUint::from(n))
    }

    pub fn int(&mut self, v: i128) -> ExprId {
        match v >= 0 {
            true => {
                let n = self.env.store.nat_lit(BigUint::from(v as u128));
                self.app("Int.ofNat", 0, &[n])
            }
            false => {
                let n = self.env.store.nat_lit(BigUint::from((-1 - v) as u128));
                self.app("Int.negSucc", 0, &[n])
            }
        }
    }

    /// The list of `xs`, each of type `ty`, a type in `Type`.
    pub fn list(&mut self, ty: ExprId, xs: &[ExprId]) -> ExprId {
        let nil = self.k("List.nil", 1);
        let mut out = self.env.store.app(nil, ty);
        for x in xs.iter().rev() {
            out = self.app("List.cons", 1, &[ty, *x, out]);
        }
        out
    }

    pub fn lin(&mut self, l: &Lin) -> ExprId {
        let int = self.k("Int", 0);
        let c = self.int(l.c);
        let ts: Vec<ExprId> = l.ts.iter().map(|t| self.int(*t)).collect();
        let ts = self.list(int, &ts);
        self.app("Vyrn.Lin.mk", 0, &[c, ts])
    }

    pub fn lins(&mut self, ls: &[Lin]) -> ExprId {
        let ty = self.k("Vyrn.Lin", 0);
        let ls: Vec<ExprId> = ls.iter().map(|l| self.lin(l)).collect();
        self.list(ty, &ls)
    }

    /// Whether the closed `Bool` term `e` evaluates to `true`.
    pub fn holds(&mut self, e: ExprId) -> bool {
        let yes = self.k("Bool.true", 0);
        self.env.whnf(e).is_ok_and(|v| v == yes)
    }

    /// The constructor `e` evaluates to, by name, and its arguments;
    /// `None` where its head is no constant.
    pub fn ctor(&mut self, e: ExprId) -> Option<(String, Vec<ExprId>)> {
        let v = self.env.whnf(e).ok()?;
        let (head, args) = self.env.store.spine(v);
        let (name, _) = self.env.store.head_const(head)?;
        Some((self.env.store.show_name(name), args))
    }

    /// The value of the closed `Int` term `e`; `None` where it does not
    /// evaluate to a literal.
    pub fn int_value(&mut self, e: ExprId) -> Option<i128> {
        let (head, args) = self.ctor(e)?;
        let n = self.nat_value(*args.first()?)?;
        match &*head {
            "Int.ofNat" => Some(n),
            "Int.negSucc" => Some(-1 - n),
            _ => None,
        }
    }

    fn nat_value(&mut self, e: ExprId) -> Option<i128> {
        let v = self.env.whnf(e).ok()?;
        if let Expr::Nat(i) = self.env.store.node(v) {
            return i128::try_from(self.env.store.nat_value(i)).ok();
        }
        match self.ctor(v)? {
            (head, _) if head == "Nat.zero" => Some(0),
            (head, args) if head == "Nat.succ" => Some(self.nat_value(*args.first()?)? + 1),
            _ => None,
        }
    }

    /// The elements of the closed list `e`.
    pub fn list_value(&mut self, mut e: ExprId) -> Option<Vec<ExprId>> {
        let mut out = Vec::new();
        loop {
            match self.ctor(e)? {
                (head, _) if head == "List.nil" => return Some(out),
                (head, args) if head == "List.cons" && args.len() == 3 => {
                    out.push(args[1]);
                    e = args[2];
                }
                _ => return None,
            }
        }
    }

    /// The value of the closed `Vyrn.Lin` term `e`.
    pub fn lin_value(&mut self, e: ExprId) -> Option<Lin> {
        let (head, args) = self.ctor(e)?;
        let [c, ts] = args[..] else { return None };
        if head != "Vyrn.Lin.mk" {
            return None;
        }
        let c = self.int_value(c)?;
        let ts = (self.list_value(ts)?.into_iter())
            .map(|t| self.int_value(t))
            .collect::<Option<Vec<_>>>()?;
        Some(Lin { c, ts })
    }

    /// Checks the closed `value` against the closed type `ty`.
    pub fn check(&mut self, ty: ExprId, value: ExprId) -> Result<(), String> {
        self.env.check(ty, value).map_err(|e| e.to_string())
    }

    /// The `Vyrn.Env` with each `(slot, value)` of `args` set and 0 elsewhere.
    pub fn state(&mut self, args: &[(usize, i64)]) -> ExprId {
        let mut env = self.k("Vyrn.Env.zero", 0);
        for (x, v) in args {
            let (x, v) = (self.nat(*x as u64), self.int(i128::from(*v)));
            let v = self.app("Vyrn.Int64.wrap", 0, &[v]);
            env = self.app("Vyrn.Env.set", 0, &[env, x, v]);
        }
        env
    }

    /// What `Vyrn.exec p` gives from [`Logic::state`] of `args`, with `fuel`
    /// turns for each loop: `Ok(Some(v))` for a return of `v`, `Ok(None)`
    /// for a trap, `Err` for out of fuel or a term that does not evaluate.
    pub fn exec(
        &mut self,
        p: ExprId,
        args: &[(usize, i64)],
        fuel: u64,
    ) -> Result<Option<i128>, String> {
        let env = self.state(args);
        let fuel = self.nat(fuel);
        let run = self.app("Vyrn.exec", 0, &[p, env, fuel]);
        let (head, args) = self.ctor(run).ok_or("the run does not evaluate")?;
        match &*head {
            "Vyrn.Outcome.ok" => {
                let v = *args.last().ok_or("an ok without a value")?;
                self.int_value(v)
                    .map(Some)
                    .ok_or_else(|| "a result that is no literal".into())
            }
            "Vyrn.Outcome.trap" => Ok(None),
            "Vyrn.Outcome.out" => Err("out of fuel".into()),
            other => Err(format!("`{other}` is no outcome")),
        }
    }
}
