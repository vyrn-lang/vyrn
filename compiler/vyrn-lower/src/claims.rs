//! What theorems show of a function to `Prop` that a clause calls on arrays,
//! an array read as the list of its elements ([`Claims`]). A theorem is read
//! by its statement alone, over std/logic/array-model's functions, which are the
//! logic's reading of an array, so the function itself is named nowhere.

use vyrn_frontend::ast::{
    Arg, BinOp, Bounds, Expr, FnId, Function, Kind, Program, Theorem, Type, TypeParam,
};
use vyrn_frontend::core::Claims;

// The logic's functions that read an array as a list.
const LENGTH: &str = "std.logic.array-model.lengthOf";
const ELEMENT: &str = "std.logic.array-model.elementAt";
const STORED: &str = "std.logic.array-model.replaceAt";
const BELOW: &str = "std.logic.array-model.below";

/// The claims of each function of `fns` to `Prop` that takes two lists.
pub(crate) fn of(program: &Program, fns: &[(String, FnId, Vec<String>)]) -> Vec<(FnId, Claims)> {
    let mut to_prop = fns.iter().filter(|(_, id, _)| {
        let f = &program.functions[id.index()];
        let [xs, ys] = &f.params[..] else {
            return false;
        };
        let v = whole(&f.type_params, &f.type_bounds);
        f.ret == Type::PROP && v.is_some_and(|v| lists(v, &xs.ty) && xs.ty == ys.ty)
    });
    // Most bodies call none.
    let Some(first) = to_prop.next() else {
        return Vec::new();
    };
    let std = crate::core::std_keys(program);
    let read = |(name, id, _): &(String, FnId, Vec<String>)| {
        let r = Reader {
            program,
            name,
            nat: nat(program),
        };
        // The root's theorems and std's are proved; no check proves another
        // module's unless a proof cites it.
        let proved = |t: &&Theorem| t.module.as_deref().is_some_and(|m| std.contains(m));
        let theorems = || (program.theorems.iter()).chain(program.lemmas.iter().filter(proved));
        let claims = Claims {
            same: theorems().any(|t| r.same(t).is_some()),
            trade: theorems().any(|t| r.trade(t).is_some()),
        };
        (*id, claims)
    };
    std::iter::once(first).chain(to_prop).map(read).collect()
}

struct Reader<'a> {
    program: &'a Program,
    /// The function's linked name.
    name: &'a str,
    /// The type of an index.
    nat: Option<Type>,
}

impl Reader<'_> {
    /// `theorem t(xs) where p(xs, xs)`.
    fn same(&self, t: &Theorem) -> Option<()> {
        let [x, y] = call(&t.claim, self.name)? else {
            return None;
        };
        let [xs] = &t.params[..] else { return None };
        lists(self.elem(t)?, &xs.ty).then_some(())?;
        (var(x)? == xs.name && var(y)? == xs.name).then_some(())
    }

    /// `theorem t(xs, ys, i, j, d) where below(i, lengthOf(xs)) == true ==>
    /// below(j, lengthOf(xs)) == true ==> p(xs, ys) ==>
    /// p(replaceAt(replaceAt(xs, i, elementAt(xs, j, d)), j, elementAt(xs, i, d)), ys)`.
    fn trade(&self, t: &Theorem) -> Option<()> {
        let (first, rest) = implies(&t.claim)?;
        let (second, rest) = implies(rest)?;
        let (given, shown) = implies(rest)?;
        let ([xs, ys], [traded, zs]) = (call(given, self.name)?, call(shown, self.name)?) else {
            return None;
        };
        let (xs, ys) = (var(xs)?, var(ys)?);
        let (i, j) = (self.within(first, xs)?, self.within(second, xs)?);
        let [once, at_j, was_i] = self.seq(traded, STORED)? else {
            return None;
        };
        let [whole, at_i, was_j] = self.seq(once, STORED)? else {
            return None;
        };
        let d = self.element(was_i, xs, i)?;
        let distinct = |a: &[&str]| (1..a.len()).all(|k| !a[..k].contains(&a[k]));
        let same = var(zs)? == ys
            && var(whole)? == xs
            && var(at_i)? == i
            && var(at_j)? == j
            && self.element(was_j, xs, j)? == d;
        // Each is a parameter, so the statement holds of any.
        let each = [xs, ys, i, j, d];
        let ty = |n: &str| (t.params.iter().find(|p| p.name == *n)).map(|p| &p.ty);
        let [xs, ys, i, j, d] = each.map(ty);
        let v = self.elem(t)?;
        let nat = |t: Option<&Type>| t.is_some_and(|t| Some(t) == self.nat.as_ref());
        let of_any = lists(v, xs?) && xs == ys && nat(i) && nat(j) && *d? == Type::Param(v.into());
        (same && distinct(&each) && of_any).then_some(())
    }

    /// The one type parameter of `t`, which holds of every type.
    fn elem<'t>(&self, t: &'t Theorem) -> Option<&'t str> {
        let free = t.of.is_none() && t.params.iter().all(|p| p.clause.is_none());
        whole(&t.type_params, &t.type_bounds).filter(|_| free)
    }

    /// `i` of `below(i, lengthOf(xs)) == true`.
    fn within<'e>(&self, e: &'e Expr, xs: &str) -> Option<&'e str> {
        let Expr::Binary {
            op: BinOp::Eq,
            lhs,
            rhs,
            ..
        } = e
        else {
            return None;
        };
        let (Expr::Bool(true, _), [i, n]) = (&**rhs, self.seq(lhs, BELOW)?) else {
            return None;
        };
        let [of] = self.seq(n, LENGTH)? else {
            return None;
        };
        (var(of)? == xs).then(|| var(i))?
    }

    /// `d` of `elementAt(xs, i, d)`.
    fn element<'e>(&self, e: &'e Expr, xs: &str, i: &str) -> Option<&'e str> {
        let [of, at, d] = self.seq(e, ELEMENT)? else {
            return None;
        };
        (var(of)? == xs && var(at)? == i).then(|| var(d))?
    }

    /// The arguments of a call of the logic's constant `name`.
    fn seq<'e>(&self, e: &'e Expr, name: &str) -> Option<&'e [Expr]> {
        let Expr::Call { name: n, args, .. } = e else {
            return None;
        };
        let f = self.program.functions.iter().find(|f| f.name == *n)?;
        (constant(self.program, f)? == name).then_some(&args[..])
    }
}

/// The one type parameter of a declaration that takes any type for it.
fn whole<'t>(params: &'t [TypeParam], bounds: &Bounds) -> Option<&'t str> {
    match params {
        [v] if v.kind == Kind::Type && bounds.is_empty() => Some(&v.name),
        _ => None,
    }
}

/// Whether `ty` is the list of `v`s, whose one argument is the parameter.
fn lists(v: &str, ty: &Type) -> bool {
    matches!(ty, Type::App(_, xs) if xs[..] == [Arg::Type(Type::Param(v.into()))])
}

/// The type of `below`'s index.
fn nat(program: &Program) -> Option<Type> {
    let below = |f: &&Function| constant(program, f).as_deref() == Some(BELOW);
    Some(
        program
            .functions
            .iter()
            .find(below)?
            .params
            .first()?
            .ty
            .clone(),
    )
}

/// The logic's constant for std's function `f`, as `std.logic.array-model.below`.
fn constant(program: &Program, f: &Function) -> Option<String> {
    let home = f.module.as_deref()?;
    let of = |((_, to), _): &(&(String, String), &String)| to == home;
    let (_, path) = program.spellings.paths.iter().find(of)?;
    let written = program.spellings.written(&f.name);
    Some(format!("{}.{written}", path.replace('/', ".")))
}

/// The arguments of a call of `name`.
fn call<'e>(e: &'e Expr, name: &str) -> Option<&'e [Expr]> {
    match e {
        Expr::Call { name: n, args, .. } if n == name => Some(args),
        _ => None,
    }
}

fn var(e: &Expr) -> Option<&str> {
    match e {
        Expr::Var { name, .. } => Some(name),
        _ => None,
    }
}

fn implies(e: &Expr) -> Option<(&Expr, &Expr)> {
    match e {
        Expr::Binary {
            op: BinOp::Implies,
            lhs,
            rhs,
            ..
        } => Some((lhs, rhs)),
        _ => None,
    }
}
