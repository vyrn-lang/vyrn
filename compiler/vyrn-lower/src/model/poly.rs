//! Polynomials over the model's atoms, and claims over every index.

use super::*;

/// What atom `c` reads: a local, or the array, the kind of read (`0` the
/// length, `1` an element at a local, `2` an element) and the local or the
/// index.
pub enum Atomic {
    Local(usize),
    Read { a: usize, r: usize, j: usize },
}

pub fn atomic(c: usize) -> Atomic {
    match c.checked_sub(ATOMS) {
        None => Atomic::Local(c),
        Some(d) => Atomic::Read {
            a: d / 3 / WIDE,
            r: d % 3,
            j: d / 3 % WIDE,
        },
    }
}

/// Each part of a relation atom is an atom code below it.
pub const SPAN: usize = 1 << 24;

/// The atom that relation `k` on the words atoms `x` and `y` hold; `None`
/// where a part is past [`SPAN`] or the code past `usize`.
pub fn rel_at(k: usize, x: usize, y: usize) -> Option<usize> {
    if x >= SPAN || y >= SPAN {
        return None;
    }
    let q = k
        .checked_mul(SPAN)?
        .checked_add(x)?
        .checked_mul(SPAN)?
        .checked_add(y)?;
    let q = q.checked_mul(WIDE)?.checked_add(1)?;
    ATOMS.checked_add(q.checked_mul(3)?)
}

/// The relation and the parts
/// of relation atom `c`.
pub fn rel_parts(c: usize) -> Option<(usize, usize, usize)> {
    let d = c.checked_sub(ATOMS)?;
    (d % 3 == 0 && d / 3 % WIDE == 1).then(|| {
        let m = d / 3 / WIDE;
        (m / SPAN / SPAN, m / SPAN % SPAN, m % SPAN)
    })
}

/// Whether atom `c` reads local `x` other than as `x`: an element at it, or a
/// relation atom with a part that reads it.
fn dep(x: usize, c: usize) -> bool {
    let at = |c: usize| matches!(atomic(c), Atomic::Read { r: 1, j, .. } if j == x);
    at(c) || rel_parts(c).is_some_and(|(_, a, b)| [a, b].iter().any(|d| *d == x || at(*d)))
}

/// A polynomial `c + sum k * m` over the slots, and
/// the fact `0 <= c + ...` where it stands for one. No coefficient is zero.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Poly {
    pub c: i128,
    pub ts: BTreeMap<Mono, i128>,
}

impl Poly {
    pub fn constant(c: i128) -> Poly {
        Poly {
            c,
            ts: BTreeMap::new(),
        }
    }

    pub fn var(x: usize, k: i128) -> Poly {
        Poly::constant(0).plus_term(vec![x], k)
    }

    /// `self + k * m`; the empty monomial is the constant.
    fn plus_term(mut self, m: Mono, k: i128) -> Poly {
        if m.is_empty() {
            self.c += k;
            return self;
        }
        let v = self.ts.entry(m).or_insert(0);
        *v += k;
        if *v == 0 {
            self.ts.retain(|_, v| *v != 0);
        }
        self
    }

    /// Each term, the constant first as the empty monomial.
    fn terms(&self) -> impl Iterator<Item = (Mono, i128)> + '_ {
        std::iter::once((Vec::new(), self.c)).chain(self.ts.iter().map(|(m, k)| (m.clone(), *k)))
    }

    /// `self + k * o`.
    pub fn plus(&self, o: &Poly, k: i128) -> Poly {
        (o.terms()).fold(self.clone(), |p, (m, v)| p.plus_term(m, k * v))
    }

    pub fn scale(&self, k: i128) -> Poly {
        Poly::constant(0).plus(self, k)
    }

    pub fn shift(mut self, by: i128) -> Poly {
        self.c += by;
        self
    }

    /// `self * o`; `None` where a coefficient passes `i128`.
    pub fn mul(&self, o: &Poly) -> Option<Poly> {
        let mut out = Poly::constant(0);
        for (m, k) in self.terms() {
            for (n, j) in o.terms() {
                let mut mn: Mono = m.iter().chain(&n).copied().collect();
                mn.sort_unstable();
                out = out.plus_term(mn, k.checked_mul(j)?);
            }
        }
        Some(out)
    }

    /// What is at least zero where the integer `d` is not zero: its square,
    /// less one.
    pub fn apart(d: &Poly) -> Option<Poly> {
        Some(d.mul(d)?.shift(-1))
    }

    /// The linear `d` of which `self` is [`Poly::apart`].
    pub fn parted(&self) -> Option<Poly> {
        let square = |m: &Mono| matches!(m[..], [i, j] if i == j);
        let (first, k) = self.ts.iter().find(|(m, _)| square(m))?;
        let first = first[0];
        let lead = (1..=ROOT).find(|a| a * a == *k)?;
        // Each other term of `d` meets the first one twice in the square.
        let mut d = Poly::constant(0);
        for (m, k) in &self.ts {
            let rest: Mono = match m[..] {
                [i, j] if i == first => vec![j],
                [i, j] if j == first => vec![i],
                [i] if i == first => Vec::new(),
                _ => continue,
            };
            let by = if rest == [first] { lead } else { 2 * lead };
            d = d.plus_term(rest, k / by);
        }
        (Poly::apart(&d).as_ref() == Some(self)).then_some(d)
    }

    /// `self` with slot `x` replaced by `e`.
    pub fn subst(&self, x: usize, e: &Poly) -> Option<Poly> {
        let mut out = Poly::constant(self.c);
        for (m, k) in &self.ts {
            let mut t = Poly::constant(*k);
            for y in m {
                let f = match *y == x {
                    true => e.clone(),
                    false => Poly::var(*y, 1),
                };
                t = t.mul(&f)?;
            }
            out = out.plus(&t, 1);
        }
        Some(out)
    }

    /// `self` with each atom `c` read as `f(c)`.
    pub fn rename(&self, f: impl Fn(usize) -> usize) -> Option<Poly> {
        let mut out = Poly::constant(self.c);
        for (m, k) in &self.ts {
            let mut t = Poly::constant(*k);
            for y in m {
                t = t.mul(&Poly::var(f(*y), 1))?;
            }
            out = out.plus(&t, 1);
        }
        Some(out)
    }

    /// Whether a term reads local `x` or an element at it.
    pub fn reads(&self, x: usize) -> bool {
        (self.ts.keys().flatten()).any(|c| *c == x || dep(x, *c))
    }

    /// Whether it says only that an array's length is at least zero, or at
    /// most [`MAX`].
    pub(super) fn of_a_length(&self) -> bool {
        let len = |c: usize| matches!(atomic(c), Atomic::Read { a, .. } if len_at(a) == Some(c));
        let mut ts = self.ts.iter();
        match (ts.next(), ts.next()) {
            (Some((m, k)), None) if m.len() == 1 && m.iter().all(|c| len(*c)) => {
                (*k == 1 && self.c == 0) || (*k == -1 && self.c == MAX)
            }
            _ => false,
        }
    }

    /// Whether every monomial has one slot.
    pub fn linear(&self) -> bool {
        self.ts.keys().all(|m| m.len() == 1)
    }

    /// The value at the locals `env` with every array empty, as
    /// a sampled run starts; `None` past `i128`.
    pub fn eval(&self, env: &[i128]) -> Option<i128> {
        let at = |c: usize| match atomic(c) {
            Atomic::Local(x) => env[x],
            Atomic::Read { .. } => 0,
        };
        (self.ts.iter()).try_fold(self.c, |acc, (m, k)| {
            let v = (m.iter()).try_fold(*k, |v, x| v.checked_mul(at(*x)))?;
            acc.checked_add(v)
        })
    }
}

/// The facts `l op r` states; `None` for an operator that states none.
pub(crate) fn compared(op: BinOp, l: &Poly, r: &Poly) -> Option<Vec<Poly>> {
    Some(match op {
        BinOp::LtEq => vec![r.plus(l, -1)],
        BinOp::Lt => vec![r.plus(l, -1).shift(-1)],
        BinOp::GtEq => vec![l.plus(r, -1)],
        BinOp::Gt => vec![l.plus(r, -1).shift(-1)],
        BinOp::Eq => vec![r.plus(l, -1), l.plus(r, -1)],
        _ => return None,
    })
}

/// The facts that make atom `a` hold, as the emitted check decides it.
/// `None` for an atom the model does not read.
pub fn atom_polys(a: &Atom, slots: &Slots) -> Option<Vec<Poly>> {
    // A comparison of another width compares two lone values, each its
    // integer, so its emitted check reads no sum.
    let lone = a.l.alone().is_some() && a.r.alone().is_some();
    let read = match &a.ty {
        Type::Int | Type::Bool => true,
        Type::IntN { .. } => lone,
        _ => false,
    };
    if !read {
        return None;
    }
    let w = window(&a.ty);
    let (l, r) = (side_poly(&a.l, slots, w)?, side_poly(&a.r, slots, w)?);
    let mut out = compared(a.op, &l, &r)?;
    if a.l.alone().is_none() || a.r.alone().is_none() {
        for side in [&a.l, &a.r] {
            if side.alone().is_none() {
                out.extend(side_ranges(side, slots)?);
            }
        }
    }
    Some(out)
}

/// The facts that make `p` hold. It is a fact of mathematical integers,
/// which no run-time check decides, so no range joins it.
pub fn product_polys(p: &Product, slots: &Slots) -> Option<Vec<Poly>> {
    let mono = |(k, m): &(i64, Vec<Operand>)| {
        (m.iter()).try_fold(Poly::constant(i128::from(*k)), |acc, o| {
            acc.mul(&operand_poly(1, o, slots, None)?)
        })
    };
    let sum = (p.sum.iter()).try_fold(Poly::constant(0), |acc, t| Some(acc.plus(&mono(t)?, 1)))?;
    Some(match p.op {
        BinOp::GtEq => vec![sum],
        BinOp::Gt => vec![sum.shift(-1)],
        BinOp::LtEq => vec![sum.scale(-1)],
        BinOp::Lt => vec![sum.scale(-1).shift(-1)],
        BinOp::Eq => vec![sum.clone(), sum.scale(-1)],
        _ => return None,
    })
}

/// The facts of a clause's comparisons and products.
pub(super) fn clause_polys(
    atoms: &[Atom],
    products: &[Product],
    slots: &Slots,
) -> Option<Vec<Poly>> {
    let atoms = atoms.iter().map(|a| atom_polys(a, slots));
    let products = products.iter().map(|p| product_polys(p, slots));
    Some(atoms.chain(products).collect::<Option<Vec<_>>>()?.concat())
}

/// Operand `o` times `k`, a literal read in the window `w` of the
/// comparison's type.
pub(super) fn operand_poly(
    k: i64,
    o: &Operand,
    slots: &Slots,
    w: Option<(i128, u128)>,
) -> Option<Poly> {
    let k = i128::from(k);
    match (&o.of, o.part.as_deref()) {
        (Val::Name(n), None) if !slots.whole(n.index()) => Some(Poly::var(n.index(), k)),
        (Val::Name(n), Some(f)) if is_length(f) && slots.list(n.index()) => {
            Some(Poly::var(len_at(n.index())?, k))
        }
        (Val::Name(n), Some(f)) => Some(Poly::var(slots.part(n.index(), f)?, k)),
        (Val::Lit(Lit::Int(v)), None) => Some(Poly::constant(k * lit_in(*v, w))),
        _ => None,
    }
}

/// The expression of side `s`: its terms summed left to right.
pub(super) fn side_ex(s: &Side, slots: &Slots) -> Option<Ex> {
    let term = |(k, o): &(i64, Operand)| -> Option<Ex> {
        let e = match (&o.of, o.part.as_deref()) {
            (Val::Name(n), None) if !slots.whole(n.index()) => Ex::Var(n.index()),
            (Val::Name(n), Some(f)) if is_length(f) && slots.list(n.index()) => Ex::Len(n.index()),
            (Val::Name(n), Some(f)) => Ex::Var(slots.part(n.index(), f)?),
            (Val::Lit(Lit::Int(v)), None) => return Some(Ex::Lit(i128::from(*k) * i128::from(*v))),
            _ => return None,
        };
        Some(match k {
            1 => e,
            k => Ex::Op(Calc::Mul, vec![Ex::Lit(i128::from(*k)), e]),
        })
    };
    let mut out: Option<Ex> = None;
    for t in s.terms() {
        let t = term(t)?;
        out = Some(match out {
            None => t,
            Some(acc) => Ex::Op(Calc::Add, vec![acc, t]),
        });
    }
    Some(out.unwrap_or(Ex::Lit(0)))
}

pub(super) fn side_poly(s: &Side, slots: &Slots, w: Option<(i128, u128)>) -> Option<Poly> {
    s.terms().try_fold(Poly::constant(0), |acc, (k, o)| {
        Some(acc.plus(&operand_poly(*k, o, slots, w)?, 1))
    })
}

/// Each product and each partial sum of `s` within `Int64`.
fn side_ranges(s: &Side, slots: &Slots) -> Option<Vec<Poly>> {
    let mut out = Vec::new();
    let mut sum: Option<Poly> = None;
    let within = |l: &Poly, out: &mut Vec<Poly>| {
        out.push(l.clone().shift(-MIN));
        out.push(Poly::constant(MAX).plus(l, -1));
    };
    for (k, o) in s.terms() {
        let t = operand_poly(*k, o, slots, None)?;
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

/// A bounded quantifier: `body`, a conjunction, holds for each
/// value of local `k` in `lo..hi`, or for one where `any`.
#[derive(Clone, Debug, PartialEq)]
pub struct Quant {
    pub any: bool,
    pub k: usize,
    pub lo: Poly,
    pub hi: Poly,
    /// The inner binders, each local `j` over the one value of its sum, as
    /// `k - 1`, the body inside the last.
    pub inner: Vec<(usize, Poly)>,
    pub body: Vec<Poly>,
    /// The premises the quantifier holds under: the `Bool` result true, or
    /// false, then each comparison of `C ==> q`.
    pub guard: Vec<Poly>,
}

impl Quant {
    /// `k` of a quantifier that binds nothing: its body under its guard.
    pub const NONE: usize = usize::MAX;

    /// The body under the guard, binding nothing, as a law's call assumes
    /// its conclusion under its premises.
    pub fn plain(body: Vec<Poly>, guard: Vec<Poly>) -> Quant {
        Quant {
            any: false,
            k: Quant::NONE,
            lo: Poly::constant(0),
            hi: Poly::constant(1),
            inner: Vec::new(),
            body,
            guard,
        }
    }

    /// `p` for each element of the one array it reads an element of at
    /// local `k`; `None` where it reads none so.
    pub fn each(p: &Poly, k: usize) -> Option<Quant> {
        let a = p.ts.keys().flatten().find_map(|c| match atomic(*c) {
            Atomic::Read { a, r: 1, j } if j == k => Some(a),
            _ => None,
        })?;
        Some(Quant {
            any: false,
            k,
            lo: Poly::constant(0),
            hi: Poly::var(len_at(a)?, 1),
            inner: Vec::new(),
            body: vec![p.clone()],
            guard: Vec::new(),
        })
    }

    /// What it states of each element of one array, of array `x` instead, as
    /// it reads the length and the slot of that array of `x` too.
    pub(super) fn over(&self, x: usize) -> Option<Quant> {
        let Atomic::Read { a, .. } = self.hi.ts.keys().flatten().map(|c| atomic(*c)).last()? else {
            return None;
        };
        let to = |p: &Poly| {
            p.rename(|c| match atomic(c) {
                Atomic::Read { a: b, r, j } if b == a => code(x, j, r).unwrap_or(c),
                Atomic::Local(b) if b == a => x,
                _ => c,
            })
        };
        let all = |ps: &[Poly]| ps.iter().map(to).collect::<Option<Vec<_>>>();
        Some(Quant {
            hi: to(&self.hi)?,
            body: all(&self.body)?,
            guard: all(&self.guard)?,
            ..self.clone()
        })
    }

    /// `ps`, those over an element at local `k` apart as [`Quant::each`].
    pub(super) fn split(ps: Vec<Poly>, k: usize) -> (Vec<Poly>, Vec<Quant>) {
        let (mut plain, mut every) = (Vec::new(), Vec::new());
        for p in ps {
            match Quant::each(&p, k) {
                Some(q) => every.push(q),
                None => plain.push(p),
            }
        }
        (plain, every)
    }
}

/// The quantifier `q` over slots, `at` the slot of each name it reads.
pub(super) fn quant(
    q: &Bounded,
    slots: &Slots,
    at: &dyn Fn(Name) -> Option<usize>,
    sub: &QuickMap<String, Bound>,
) -> Option<Quant> {
    let k = slots.bound();
    let by = |n: usize| Some(Val::Name(Name(at(Name(n as u32))? as u32)));
    let pre = (q.pre.iter())
        .map(|a| a.with(&by))
        .collect::<Option<Vec<_>>>();
    let pre = pre.and_then(|atoms| clause_polys(&atoms, &[], slots));
    let name = |o: &Operand| match &o.of {
        Val::Name(n) => Some(Operand {
            of: Val::Name(Name(at(*n)? as u32)),
            part: o.part.clone(),
        }),
        _ => Some(o.clone()),
    };
    let inner = std::cell::RefCell::new(Vec::<(usize, Poly)>::new());
    // The local that holds index `i`: the bound name, a name, a literal, or
    // an inner binder over a sum of the bound name, lengths, names and
    // literals, as `k - 1` or `xs.length - 1`.
    let index = |i: &Arms| -> Option<Result<usize, i128>> {
        if let [(1, Arm::Of(o))] = &i[..] {
            return match name(o)? {
                Operand {
                    of: Val::Name(j),
                    part: None,
                } => Some(Ok(j.index())),
                Operand {
                    of: Val::Name(j),
                    part: Some(f),
                } if !is_length(&f) => Some(Ok(slots.part(j.index(), &f)?)),
                Operand {
                    of: Val::Lit(Lit::Int(j)),
                    part: None,
                } => Some(Err(i128::from(j))),
                _ => None,
            };
        }
        let lo = i.iter().try_fold(Poly::constant(0), |acc, (f, t)| {
            let t = match t {
                Arm::Bound => Poly::var(k, i128::from(*f)),
                Arm::Of(o) => operand_poly(*f, &name(o)?, slots, None)?,
                _ => return None,
            };
            Some(acc.plus(&t, 1))
        })?;
        if lo == Poly::var(k, 1) {
            return Some(Ok(k));
        }
        let mut inner = inner.borrow_mut();
        Some(match inner.iter().find(|(_, e)| *e == lo) {
            Some((j, _)) => Ok(*j),
            None if inner.len() < INNER => {
                let j = k + 1 + inner.len();
                inner.push((j, lo));
                Ok(j)
            }
            None => return None,
        })
    };
    // The atom of the word an argument of a call holds.
    let word = |t: &Arm| -> Option<usize> {
        match t {
            Arm::Bound => Some(k),
            Arm::Of(o) => match name(o)? {
                Operand {
                    of: Val::Name(n),
                    part: None,
                } if slots.word(n.index()) => Some(n.index()),
                _ => None,
            },
            Arm::At(xs, i) => {
                let Val::Name(xs) = name(xs)?.of else {
                    return None;
                };
                if !slots.elem_word(xs.index()) {
                    return None;
                }
                match index(i)? {
                    Ok(j) => get_at(xs.index(), j),
                    Err(j) => lit_at(xs.index(), j),
                }
            }
            Arm::Call(..) => None,
        }
    };
    let arms = |a: &Arms| -> Option<Poly> {
        a.iter().try_fold(Poly::constant(0), |acc, (f, t)| {
            let t = match t {
                Arm::Bound => Poly::var(k, i128::from(*f)),
                Arm::Of(o) => operand_poly(*f, &name(o)?, slots, None)?,
                Arm::At(..) => Poly::var(word(t)?, i128::from(*f)),
                Arm::Call(n, ts, xs) => {
                    let [x, y] = &xs[..] else { return None };
                    let ts: Vec<Bound> = ts.iter().map(|b| substitute_bound(b, sub)).collect();
                    let c = rel_at(slots.rel(n, &ts)?, word(x)?, word(y)?)?;
                    Poly::var(c, i128::from(*f))
                }
            };
            Some(acc.plus(&t, 1))
        })
    };
    let side = |s: &Side| {
        let by = |j: usize| Some(Val::Name(Name(at(Name(j as u32))? as u32)));
        side_poly(&s.with(&by)?, slots, None)
    };
    let mut body = Vec::new();
    // What `x` before `y` says where the order compares integers.
    let before = |t: &Arm| -> Option<Poly> {
        let Arm::Call(n, ts, xs) = t else { return None };
        let ts: Vec<Bound> = ts.iter().map(|b| substitute_bound(b, sub)).collect();
        let desc = slots.compares[slots.rel(n, &ts)?]?;
        let [x, y] = &xs[..] else { return None };
        let (x, y) = if desc { (y, x) } else { (x, y) };
        let past = |t: &Arm| Some(Poly::var(word(t)?, 1));
        Some(past(y)?.plus(&past(x)?, -1).shift(-1))
    };
    for (l, op, r) in &q.atoms {
        let held = match &l[..] {
            [(1, call)] => before(call),
            _ => None,
        };
        if let Some(p) = held {
            let bit = arms(r)?;
            body.push(match op {
                BinOp::GtEq if bit == Poly::constant(1) => p,
                BinOp::LtEq if bit == Poly::constant(0) => p.scale(-1).shift(-1),
                _ => return None,
            });
            continue;
        }
        let (l, r) = (arms(l)?, arms(r)?);
        body.extend(match op {
            BinOp::LtEq => vec![r.plus(&l, -1)],
            BinOp::Lt => vec![r.plus(&l, -1).shift(-1)],
            BinOp::GtEq => vec![l.plus(&r, -1)],
            BinOp::Gt => vec![l.plus(&r, -1).shift(-1)],
            BinOp::Eq => vec![r.plus(&l, -1), l.plus(&r, -1)],
            BinOp::NotEq => vec![Poly::apart(&l.plus(&r, -1))?],
            _ => return None,
        });
    }
    Some(Quant {
        any: q.any,
        k,
        lo: side(&q.lo)?,
        hi: side(&q.hi)?,
        inner: inner.into_inner(),
        body,
        guard: match &q.when {
            None => Vec::new(),
            Some(Answer::Bool(true)) => vec![Poly::var(at(Name(0))?, 1).shift(-1)],
            Some(Answer::Bool(false)) => vec![Poly::var(at(Name(0))?, -1)],
            Some(Answer::Variant(c)) => {
                let x = at(Name(0))?;
                let ((tag, _), v) = (slots.sum(x)?, slots.variant(x, c)? as i128);
                vec![Poly::var(tag, 1).shift(-v), Poly::var(tag, -1).shift(v)]
            }
        }
        .into_iter()
        .chain(pre?)
        .collect(),
    })
}

/// The quantifiers of `body`'s result clause over `slots`: the result is
/// slot `r`, parameter `k` its own slot.
pub fn post(body: &Body, slots: &Slots) -> Result<Vec<Quant>, Unfit> {
    let at = |n: Name| match n.index().checked_sub(1) {
        None => Some(slots.r),
        Some(k) => body.params.get(k).map(|p| p.index()),
    };
    (body.post.iter())
        .map(|q| {
            quant(q, slots, &at, &QuickMap::default())
                .ok_or("a result quantifier outside the fragment")
        })
        .collect()
}
