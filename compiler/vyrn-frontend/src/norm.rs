//! A const type argument in normal form: [`Norm`].
//!
//! A `Norm` is a sum of monomials over [`Atom`]s with `i128` coefficients.
//! Only its constructors build one, and each keeps it canonical: atoms sorted
//! within a monomial, monomials sorted, like monomials merged, no zero
//! coefficient, constants folded. So derived equality is equality of
//! polynomials, which decides `+`, `-` and `*` exactly. Division, remainder,
//! `min` and `max` stay atoms unless their operands fold: `(2 * N) / 2` and
//! `N` differ, because a type reads no fact.

use std::fmt;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Norm(Vec<(Vec<Atom>, i128)>);

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Atom {
    Param(String),
    Div(Norm, Norm),
    Rem(Norm, Norm),
    /// Two or more arguments, sorted, at most one of them a constant, last.
    Min(Vec<Norm>),
    Max(Vec<Norm>),
    /// A constant past `i128`. It absorbs every operation and fits no kind.
    Overflow,
}

impl Norm {
    /// The words that spell the two extrema in a constant.
    pub const MIN: &'static str = "min";
    pub const MAX: &'static str = "max";

    pub fn lit(n: i128) -> Norm {
        Norm::sum(vec![(Vec::new(), n)])
    }

    pub fn param(p: impl Into<String>) -> Norm {
        Norm::atom(Atom::Param(p.into()))
    }

    fn atom(a: Atom) -> Norm {
        Norm(vec![(vec![a], 1)])
    }

    fn overflow() -> Norm {
        Norm::atom(Atom::Overflow)
    }

    /// Whether a step past `i128` made this; an overflow absorbs, so it sits
    /// at the top level.
    pub fn overflows(&self) -> bool {
        self.0.iter().any(|(m, _)| m.contains(&Atom::Overflow))
    }

    /// Sorts `terms`, merges like monomials and drops zero coefficients.
    fn sum(mut terms: Vec<(Vec<Atom>, i128)>) -> Norm {
        for (m, _) in &mut terms {
            m.sort();
        }
        terms.sort();
        let mut out: Vec<(Vec<Atom>, i128)> = Vec::with_capacity(terms.len());
        for (m, c) in terms {
            match out.last_mut() {
                Some((lm, lc)) if *lm == m => match lc.checked_add(c) {
                    Some(s) => *lc = s,
                    None => return Norm::overflow(),
                },
                _ => out.push((m, c)),
            }
        }
        out.retain(|(_, c)| *c != 0);
        Norm(out)
    }

    pub fn add(&self, o: &Norm) -> Norm {
        if self.overflows() || o.overflows() {
            return Norm::overflow();
        }
        Norm::sum(self.0.iter().chain(&o.0).cloned().collect())
    }

    pub fn sub(&self, o: &Norm) -> Norm {
        self.add(&o.mul(&Norm::lit(-1)))
    }

    pub fn mul(&self, o: &Norm) -> Norm {
        if self.overflows() || o.overflows() {
            return Norm::overflow();
        }
        let mut terms = Vec::with_capacity(self.0.len() * o.0.len());
        for (ma, ca) in &self.0 {
            for (mb, cb) in &o.0 {
                let Some(c) = ca.checked_mul(*cb) else {
                    return Norm::overflow();
                };
                terms.push(([ma.as_slice(), mb].concat(), c));
            }
        }
        Norm::sum(terms)
    }

    /// Truncated division, as `/` on integers: a divisor of 1 and two
    /// constants fold, and a zero divisor stays for the instance to refuse.
    pub fn div(&self, o: &Norm) -> Norm {
        self.fold(o, Atom::Div, |a, b| a.checked_div(b), |a| a.clone())
    }

    /// The truncated remainder, with the sign of the dividend.
    pub fn rem(&self, o: &Norm) -> Norm {
        self.fold(o, Atom::Rem, |a, b| a.checked_rem(b), |_| Norm::lit(0))
    }

    fn fold(
        &self,
        o: &Norm,
        atom: fn(Norm, Norm) -> Atom,
        op: fn(i128, i128) -> Option<i128>,
        by_one: fn(&Norm) -> Norm,
    ) -> Norm {
        if self.overflows() || o.overflows() {
            return Norm::overflow();
        }
        match (self.constant(), o.constant()) {
            (_, Some(1)) => by_one(self),
            (_, Some(0)) | (None, _) | (_, None) => Norm::atom(atom(self.clone(), o.clone())),
            (Some(a), Some(b)) => op(a, b).map_or_else(Norm::overflow, Norm::lit),
        }
    }

    pub fn min(first: Norm, rest: impl IntoIterator<Item = Norm>) -> Norm {
        Norm::extremum(first, rest, true)
    }

    pub fn max(first: Norm, rest: impl IntoIterator<Item = Norm>) -> Norm {
        Norm::extremum(first, rest, false)
    }

    /// `min` or `max`: nested ones of the same side flatten, the arguments
    /// sort and dedup, and their constants fold to one, last.
    fn extremum(first: Norm, rest: impl IntoIterator<Item = Norm>, is_min: bool) -> Norm {
        let mut todo: Vec<Norm> = std::iter::once(first).chain(rest).collect();
        let mut args: Vec<Norm> = Vec::with_capacity(todo.len());
        let mut k: Option<i128> = None;
        while let Some(a) = todo.pop() {
            if a.overflows() {
                return Norm::overflow();
            }
            if let Some(c) = a.constant() {
                k = Some(k.map_or(c, |k| if is_min { k.min(c) } else { k.max(c) }));
                continue;
            }
            match a.single_atom() {
                Some(Atom::Min(xs)) if is_min => todo.extend(xs.iter().cloned()),
                Some(Atom::Max(xs)) if !is_min => todo.extend(xs.iter().cloned()),
                _ => args.push(a),
            }
        }
        args.sort();
        args.dedup();
        args.extend(k.map(Norm::lit));
        match args.len() {
            1 => args.remove(0),
            _ if is_min => Norm::atom(Atom::Min(args)),
            _ => Norm::atom(Atom::Max(args)),
        }
    }

    /// The constant this is, once no atom is left.
    pub fn constant(&self) -> Option<i128> {
        match self.0.as_slice() {
            [] => Some(0),
            [(m, c)] if m.is_empty() => Some(*c),
            _ => None,
        }
    }

    /// The constant this is, when it fits a `usize`.
    pub fn size(&self) -> Option<usize> {
        self.constant().and_then(|c| usize::try_from(c).ok())
    }

    fn single_atom(&self) -> Option<&Atom> {
        match self.0.as_slice() {
            [(m, 1)] => match m.as_slice() {
                [a] => Some(a),
                _ => None,
            },
            _ => None,
        }
    }

    /// The parameter this is, when it stands alone.
    pub fn as_param(&self) -> Option<&String> {
        match self.single_atom() {
            Some(Atom::Param(p)) => Some(p),
            _ => None,
        }
    }

    /// Whether this is a constant or a lone parameter: arithmetic is neither.
    pub fn is_plain(&self) -> bool {
        self.constant().is_some() || self.as_param().is_some()
    }

    /// Calls `f` on each parameter, in order, repeats included.
    pub fn each_param(&self, f: &mut dyn FnMut(&String)) {
        for (m, _) in &self.0 {
            for a in m {
                match a {
                    Atom::Param(p) => f(p),
                    Atom::Div(x, y) | Atom::Rem(x, y) => {
                        x.each_param(f);
                        y.each_param(f);
                    }
                    Atom::Min(xs) | Atom::Max(xs) => xs.iter().for_each(|x| x.each_param(f)),
                    Atom::Overflow => {}
                }
            }
        }
    }

    pub fn mentions_param(&self) -> bool {
        let mut found = false;
        self.each_param(&mut |_| found = true);
        found
    }

    /// Replaces each parameter `bind` answers, and folds again.
    pub fn substitute(&self, bind: &dyn Fn(&str) -> Option<Norm>) -> Norm {
        let mut out = Norm::lit(0);
        for (m, c) in &self.0 {
            let mut t = Norm::lit(*c);
            for a in m {
                t = t.mul(&a.substitute(bind));
            }
            out = out.add(&t);
        }
        out
    }
}

impl Atom {
    fn substitute(&self, bind: &dyn Fn(&str) -> Option<Norm>) -> Norm {
        let all = |xs: &[Norm]| xs.iter().map(|x| x.substitute(bind)).collect::<Vec<_>>();
        match self {
            Atom::Param(p) => bind(p).unwrap_or_else(|| Norm::param(p.clone())),
            Atom::Div(x, y) => x.substitute(bind).div(&y.substitute(bind)),
            Atom::Rem(x, y) => x.substitute(bind).rem(&y.substitute(bind)),
            Atom::Min(xs) => {
                let mut xs = all(xs);
                Norm::min(xs.remove(0), xs)
            }
            Atom::Max(xs) => {
                let mut xs = all(xs);
                Norm::max(xs.remove(0), xs)
            }
            Atom::Overflow => Norm::overflow(),
        }
    }
}

/// Writes the term as source spells it, the constant last: `N + 1`.
impl fmt::Display for Norm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("0");
        }
        let (k, rest): (Vec<_>, Vec<_>) = self.0.iter().partition(|(m, _)| m.is_empty());
        for (i, (m, c)) in rest.into_iter().chain(k).enumerate() {
            let sign = match (i, *c < 0) {
                (0, true) => "-",
                (0, false) => "",
                (_, true) => " - ",
                (_, false) => " + ",
            };
            f.write_str(sign)?;
            let mag = c.unsigned_abs();
            if m.is_empty() {
                write!(f, "{mag}")?;
                continue;
            }
            if mag != 1 {
                write!(f, "{mag} * ")?;
            }
            for (j, a) in m.iter().enumerate() {
                if j > 0 {
                    f.write_str(" * ")?;
                }
                write!(f, "{a}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let operand = |f: &mut fmt::Formatter<'_>, n: &Norm| match n.single_atom().is_some()
            || n.constant().is_some_and(|c| c >= 0)
        {
            true => write!(f, "{n}"),
            false => write!(f, "({n})"),
        };
        let list = |f: &mut fmt::Formatter<'_>, name: &str, xs: &[Norm]| {
            write!(f, "{name}(")?;
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{x}")?;
            }
            f.write_str(")")
        };
        match self {
            Atom::Param(p) => f.write_str(p),
            Atom::Div(x, y) | Atom::Rem(x, y) => {
                operand(f, x)?;
                f.write_str(if matches!(self, Atom::Div(..)) {
                    " / "
                } else {
                    " % "
                })?;
                operand(f, y)
            }
            Atom::Min(xs) => list(f, Norm::MIN, xs),
            Atom::Max(xs) => list(f, Norm::MAX, xs),
            Atom::Overflow => f.write_str("overflow"),
        }
    }
}

/// `Debug` of a type keys its synthesized symbols (`types::struct_key`), so a
/// constant prints as `Norm(4)` and a parameter as `Norm("N")`.
impl fmt::Debug for Norm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.constant(), self.as_param()) {
            (Some(c), _) => f.debug_tuple("Norm").field(&c).finish(),
            (_, Some(p)) => f.debug_tuple("Norm").field(p).finish(),
            _ => write!(f, "Norm({self})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Norm;

    fn n() -> Norm {
        Norm::param("N")
    }
    fn m() -> Norm {
        Norm::param("M")
    }
    fn k(c: i128) -> Norm {
        Norm::lit(c)
    }

    #[test]
    fn equal_polynomials_are_one_norm() {
        assert_eq!(n().add(&m()), m().add(&n()));
        assert_eq!(n().add(&k(2)).add(&k(2)), k(4).add(&n()));
        assert_eq!(
            n().add(&m()).mul(&k(2)),
            n().mul(&k(2)).add(&m().mul(&k(2)))
        );
        assert_eq!(n().sub(&n()), k(0));
        assert_eq!(n().mul(&m()).sub(&m().mul(&n())), k(0));
        assert_eq!(n().div(&k(1)), n());
        assert_eq!(n().rem(&k(1)), k(0));
        assert_eq!(Norm::min(n(), [k(3), n(), k(5)]), Norm::min(k(3), [n()]));
        assert_eq!(
            Norm::max(n(), [Norm::max(m(), [n()])]),
            Norm::max(m(), [n()])
        );
        assert_eq!(Norm::min(n(), [n()]), n());
    }

    #[test]
    fn identities_that_need_a_fact_stay_unequal() {
        assert_ne!(n().mul(&k(2)).div(&k(2)), n());
        assert_ne!(Norm::min(n(), [n().add(&k(1))]), n());
        assert_ne!(n().div(&k(2)).add(&n().div(&k(2))), n());
    }

    #[test]
    fn a_substitution_folds() {
        let e = Norm::min(n().add(&m()).mul(&k(3)).div(&k(2)), [k(100)]);
        let bind = |p: &str| match p {
            "N" => Some(k(4)),
            "M" => Some(k(5)),
            _ => None,
        };
        assert_eq!(e.substitute(&bind), k(13));
        assert_eq!(k(-7).div(&k(2)), k(-3));
        assert_eq!(k(-7).rem(&k(2)), k(-1));
        let zero = n().div(&k(0));
        assert_eq!(zero.substitute(&bind).constant(), None);
        assert!(!zero.substitute(&bind).mentions_param());
    }

    #[test]
    fn past_i128_is_an_overflow_that_absorbs() {
        let big = k(i128::MAX).add(&k(1));
        assert!(big.overflows());
        assert!(big.sub(&big).overflows());
        assert!(Norm::min(big, [k(0)]).overflows());
        assert!(k(i128::MIN).div(&k(-1)).overflows());
    }

    #[test]
    fn it_prints_as_written() {
        assert_eq!(n().add(&k(1)).to_string(), "N + 1");
        assert_eq!(n().sub(&k(1)).to_string(), "N - 1");
        assert_eq!(
            n().mul(&m()).add(&n().mul(&k(2))).to_string(),
            "M * N + 2 * N"
        );
        assert_eq!(n().add(&m()).div(&k(2)).to_string(), "(M + N) / 2");
        assert_eq!(Norm::max(n(), [k(1)]).to_string(), "max(N, 1)");
        assert_eq!(format!("{:?}", k(4)), "Norm(4)");
        assert_eq!(format!("{:?}", n()), "Norm(\"N\")");
    }
}
