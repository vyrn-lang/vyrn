//! Values between bounds: the clause that states them, and what a branch on one gives.

use super::*;

/// A bounded quantifier of a loop invariant or a result clause, `all(k in
/// lo..hi, P)`, or `any(..)` where `any`: `P` holds for each `Int64` `k` with
/// `lo <= k < hi`, or for one. `P` is a conjunction of comparisons over
/// [`Arm`]s; its names are numbered as an [`Atom`]'s. Nothing checks one at
/// run time, so `vyrn_lower::vcgen` proves the body that states one, or the
/// body is refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Bounded {
    /// What a result clause guards the quantifier by: it holds where the
    /// result is so.
    pub when: Option<Answer>,
    /// The comparisons `C` of `C ==> q`: the quantifier holds where each
    /// does.
    pub pre: Vec<Atom>,
    pub any: bool,
    pub lo: Side,
    pub hi: Side,
    pub atoms: Vec<(Arms, BinOp, Arms)>,
    pub says: Arc<str>,
}

/// What a result is where a guarded quantifier of its clause holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// `value ==>`, or `!value ==>`, of a `Bool`.
    Bool(bool),
    /// `value == N ==>`, the variant of an enum.
    Variant(String),
}

/// A sum of [`Arm`]s, each with its factor.
pub type Arms = Vec<(i64, Arm)>;

/// A term of a quantifier's comparison.
#[derive(Debug, Clone, PartialEq)]
pub enum Arm {
    /// The bound name.
    Bound,
    /// An operand that does not read the bound name.
    Of(Operand),
    /// The element of the array at the index.
    At(Operand, Arms),
    /// A call of the function linked under the name, at the type
    /// arguments, that answers `Bool`: `1` where it holds, else `0`. Each
    /// argument is the bound name, an element or an operand, of any type.
    Call(String, Vec<crate::ast::Bound>, Vec<Arm>),
}

impl Bounded {
    /// The type arguments of each call that writes none, as its arguments
    /// give them: `callee` answers the type parameters and the parameters'
    /// types of a function, `ty` the type of a name.
    pub fn solve(
        &mut self,
        callee: &dyn Fn(&str) -> Option<(Vec<String>, Vec<Type>)>,
        ty: &dyn Fn(Name) -> Option<Type>,
    ) {
        let named = |o: &Operand| match (&o.of, &o.part) {
            (Val::Name(n), None) => ty(*n),
            _ => None,
        };
        let of = |t: &Arm| match t {
            Arm::Bound => Some(Type::Int),
            Arm::Of(o) => named(o),
            Arm::At(xs, _) => named(xs)?.array_of().cloned(),
            Arm::Call(..) => None,
        };
        for (l, _, r) in &mut self.atoms {
            for (_, t) in l.iter_mut().chain(r) {
                let Arm::Call(n, ts, xs) = t else { continue };
                if !ts.is_empty() {
                    continue;
                }
                let Some((params, tys)) = callee(n) else {
                    continue;
                };
                let mut sub = std::collections::HashMap::new();
                for (p, x) in tys.iter().zip(&*xs) {
                    if let Some(x) = of(x) {
                        crate::types::solve_param(p, &x, &mut sub);
                    }
                }
                let solved = params.iter().map(|p| sub.get(p).cloned());
                if let Some(solved) = solved.collect::<Option<Vec<_>>>() {
                    *ts = solved;
                }
            }
        }
    }

    /// The quantifier in an instance of its function: each call it makes at
    /// the type arguments `subst` gives.
    pub fn instance(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        fn arm(t: &mut Arm, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
            match t {
                Arm::Call(_, ts, xs) => {
                    for t in ts {
                        *t = crate::types::substitute_bound(t, subst);
                    }
                    xs.iter_mut().for_each(|x| arm(x, subst));
                }
                Arm::At(_, i) => i.iter_mut().for_each(|(_, t)| arm(t, subst)),
                Arm::Bound | Arm::Of(_) => {}
            }
        }
        for (l, _, r) in &mut self.atoms {
            l.iter_mut().chain(r).for_each(|(_, t)| arm(t, subst));
        }
    }

    /// The quantifier with each name replaced as [`Atom::with`] replaces it.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Bounded> {
        let name = |o: &Operand| Some(Side::one(o.clone()).with(by)?.first.1);
        fn arms(a: &Arms, name: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Arms> {
            a.iter().map(|(k, t)| Some((*k, arm(t, name)?))).collect()
        }
        fn arm(t: &Arm, name: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Arm> {
            Some(match t {
                Arm::Bound => Arm::Bound,
                Arm::Of(o) => Arm::Of(name(o)?),
                Arm::At(o, i) => Arm::At(name(o)?, arms(i, name)?),
                Arm::Call(n, ts, xs) => Arm::Call(
                    n.clone(),
                    ts.clone(),
                    xs.iter().map(|x| arm(x, name)).collect::<Option<_>>()?,
                ),
            })
        }
        let atoms = (self.atoms.iter())
            .map(|(l, op, r)| Some((arms(l, &name)?, *op, arms(r, &name)?)))
            .collect::<Option<_>>()?;
        let pre = (self.pre.iter())
            .map(|a| a.with(by))
            .collect::<Option<_>>()?;
        Some(Bounded {
            lo: self.lo.with(by)?,
            hi: self.hi.with(by)?,
            atoms,
            pre,
            ..self.clone()
        })
    }
}

impl Bounded {
    /// The atom the quantifier states of every element of the result,
    /// `all(k in 0..value.length, f(value[k], ..))`, and the position of the
    /// element in it, where the atom holds the result itself, a placeholder
    /// no reader takes. `None` for any other quantifier.
    pub fn each(&self) -> Option<(Opaque, usize)> {
        let result = Operand::of(Val::Name(Name(0)));
        let whole = !self.any
            && self.when.is_none()
            && self.pre.is_empty()
            && self.lo.alone() == Some(&Operand::of(Val::Lit(Lit::Int(0))))
            && self.hi == length(0);
        let [(call, op, _)] = &self.atoms[..] else {
            return None;
        };
        // A call's truth compares with a literal ([`holds`]).
        let [(1, Arm::Call(name, types, args))] = &call[..] else {
            return None;
        };
        let element = |a: &Arm| matches!(a, Arm::At(xs, i) if *xs == result && matches!(i[..], [(1, Arm::Bound)]));
        let mut at = args.iter().enumerate().filter(|(_, a)| element(a));
        let (key, _) = at.next().filter(|_| whole)?;
        let args = (args.iter().enumerate())
            .map(|(i, a)| match a {
                _ if i == key => Some(Term::Side(Side::one(result.clone()))),
                Arm::Of(o) => Some(Term::Side(Side::one(o.clone()))),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let atom = Opaque {
            neg: *op == BinOp::LtEq,
            head: Head::Call(name.clone(), types.clone()),
            args,
        };
        Some((atom, key))
    }
}

/// `e` as a bounded quantifier of the clause `of`; `None` where it is none.
pub(super) fn bounded(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
) -> Result<Option<Bounded>, crate::rules::Rule> {
    let Expr::Bounded {
        any,
        var,
        lo,
        hi,
        body,
        ..
    } = e
    else {
        return Ok(None);
    };
    let mut parts = Vec::new();
    split(body, &mut parts);
    let atoms = (parts.into_iter())
        .map(|p| holds(of, p, false, var, decls))
        .collect::<Result<_, _>>()?;
    let int = |x: &Expr| {
        let (mut s, mut ty) = (None, None);
        side(of, x, 1, decls, &mut s, &mut ty)?;
        match (s, ty) {
            (Some(s), None | Some(Type::Int)) => Ok(s),
            _ => Err(of.form()),
        }
    };
    Ok(Some(Bounded {
        when: None,
        pre: Vec::new(),
        any: *any,
        lo: int(lo)?,
        hi: int(hi)?,
        atoms,
        says: spelled(e).into(),
    }))
}

/// `e`, a part of a quantifier of the clause `of` that binds `var` under
/// `neg`: a comparison, or a call that answers `Bool`, as the comparison of
/// its value with `1`, or with `0` where `neg`.
pub(super) fn holds(
    of: Of,
    e: &Expr,
    neg: bool,
    var: &str,
    decls: &dyn Decls,
) -> Result<(Arms, BinOp, Arms), crate::rules::Rule> {
    let (name, type_args, args) = match e {
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } => return holds(of, expr, !neg, var, decls),
        Expr::Binary { op, lhs, rhs, .. } if op.compare().is_some() => {
            let op = if neg { negated(*op) } else { *op };
            return Ok((
                arms(of, lhs, var, 1, decls)?,
                op,
                arms(of, rhs, var, 1, decls)?,
            ));
        }
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } if name != OLD && name != DECREASES && name != AT => (name, type_args, args),
        _ => return Err(of.form()),
    };
    let arg = |a: &Expr| match a {
        Expr::Var { name, .. } if name == var => Ok(Arm::Bound),
        Expr::Var { name, .. } => {
            let (j, _) = sibling(of, name, false)?;
            Ok(Arm::Of(Operand {
                of: Val::Name(Name(j as u32)),
                part: None,
            }))
        }
        Expr::Call { name, args, .. } if name == AT => {
            let [Expr::Var { name: xs, .. }, i] = args.as_slice() else {
                return Err(of.form());
            };
            let (j, _) = sibling(of, xs, false)?;
            let xs = Operand {
                of: Val::Name(Name(j as u32)),
                part: None,
            };
            // The index is an `Int64` sum of the bound name, names, lengths
            // and literals, as `k - 1` or `xs.length - 1`.
            let at = arms(of, i, var, 1, decls)?;
            if at
                .iter()
                .any(|(_, a)| !matches!(a, Arm::Bound | Arm::Of(_)))
            {
                return Err(of.form());
            }
            Ok(Arm::At(xs, at))
        }
        _ => Err(of.form()),
    };
    let args = args.iter().map(arg).collect::<Result<_, _>>()?;
    let ts = type_args.iter().cloned().map(Into::into).collect();
    let lit = |v: i64| {
        let o = Operand {
            of: Val::Lit(Lit::Int(v)),
            part: None,
        };
        vec![(1, Arm::Of(o))]
    };
    let call = vec![(1, Arm::Call(name.clone(), ts, args))];
    Ok(match neg {
        false => (call, BinOp::GtEq, lit(1)),
        true => (call, BinOp::LtEq, lit(0)),
    })
}

/// `e` times `k`, one side of a comparison of a quantifier of the clause
/// `of` that binds `var`: a sum of the bound name, elements `xs[i]` with an
/// index sum `i`, and `Int64` sums that do not read `var`.
fn arms(
    of: Of,
    e: &Expr,
    var: &str,
    k: i64,
    decls: &dyn Decls,
) -> Result<Arms, crate::rules::Rule> {
    let mut reads = false;
    crate::ast::each_expr_in(e, &mut |x| {
        reads |= matches!(x, Expr::Var { name, .. } if name == var);
        !reads
    });
    let neg = |k: i64| k.checked_neg().ok_or_else(|| of.form());
    let at = matches!(e, Expr::Call { name, .. } if name == AT);
    match e {
        _ if !reads && !at => {
            let (mut s, mut ty) = (None, None);
            side(of, e, k, decls, &mut s, &mut ty)?;
            match (s, ty) {
                (Some(s), None | Some(Type::Int)) => {
                    Ok(s.terms().map(|(f, o)| (*f, Arm::Of(o.clone()))).collect())
                }
                _ => Err(of.form()),
            }
        }
        Expr::Var { .. } => Ok(vec![(k, Arm::Bound)]),
        Expr::Call { name, args, .. } if name == AT => {
            let [Expr::Var { name: xs, .. }, i] = args.as_slice() else {
                return Err(of.form());
            };
            let (j, ty) = sibling(of, xs, false)?;
            if crate::types::resolve(ty, decls).elem() != Some(&Type::Int) {
                return Err(of.form());
            }
            let xs = Operand {
                of: Val::Name(Name(j as u32)),
                part: None,
            };
            Ok(vec![(k, Arm::At(xs, arms(of, i, var, 1, decls)?))])
        }
        Expr::Binary {
            op: op @ (BinOp::Add | BinOp::Sub),
            lhs,
            rhs,
            ..
        } => {
            let r = match op {
                BinOp::Add => k,
                _ => neg(k)?,
            };
            Ok([arms(of, lhs, var, k, decls)?, arms(of, rhs, var, r, decls)?].concat())
        }
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => arms(of, expr, var, neg(k)?, decls),
        _ => Err(of.form()),
    }
}
