//! How a builtin's clause says its result is made of its argument.

use super::*;

/// What the result clause of a call states about arrays: the shapes the
/// fact judgment reads by the laws an order predicate states
/// (`vyrn_lower::laws`), and a builtin's shape map
/// ([`crate::prelude::ShapeMap`]). Indices are the call's parameters. Each
/// is read by the shape of the clause alone: `same(xs, ys)` below spells
/// `all(k in 0..ys.length, xs[k] == ys[k])`, and `xs[from..] == ys` spells
/// `all(k in 0..ys.length, xs[from + k] == ys[k])`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// The result is parameter `from` followed by parameter `elem`:
    /// `same(value, xs) && value[xs.length] == v`.
    Extend { from: usize, elem: usize },
    /// The `modify` parameter `arr` loses its last element, which the variant
    /// with a value holds: under `value == C(y)`, `arr.length ==
    /// old(arr.length) - 1`, `same(arr, old(arr))` and `y ==
    /// old(arr)[arr.length]`; under `value == N` of a variant without one,
    /// `arr.length == 0`.
    Truncate { arr: usize },
    /// The result is parameter `from`, element for element:
    /// `value.length == xs.length && same(value, xs)`.
    Copy { from: usize },
    /// The result is the items a walk of parameter `from` meets, in order:
    /// `value.length == m.length && all(k in 0..value.length, value[k] ==
    /// m.nth(k))`.
    Items { from: usize },
    /// The result is parameter `from`, of any type: `value == x`. The
    /// fact judgment reads it as a substitution, so what holds of `x` holds
    /// of the result.
    Same { from: usize },
    /// The result is empty: `value.length == 0`.
    Empty,
    /// The result is parameter `from` followed by the elements of parameter
    /// `rest`: `same(value, xs) && value[xs.length..] == ys`.
    Append { from: usize, rest: usize },
    /// The `modify` parameter `arr` has the element at parameter `at`
    /// replaced by parameter `elem`: `xs[i] == v && all(k in 0..xs.length, k
    /// != i ==> xs[k] == old(xs)[k])`.
    Write { arr: usize, at: usize, elem: usize },
    /// The `modify` parameter `arr` loses its last element, which moves into
    /// the slot parameter `at` names: `all(k in 0..xs.length, k != i ==>
    /// xs[k] == old(xs)[k]) && (i < xs.length ==> xs[i] ==
    /// old(xs)[xs.length])`.
    SwapOut { arr: usize, at: usize },
}

impl Flow {
    /// The opaque atoms the flow states whatever the call answers, over
    /// [`Ensures`]' names for a call of `params` parameters. [`Flow::Truncate`]
    /// states its atoms under a variant, [`Flow::Empty`] an integer
    /// comparison, and [`Flow::SwapOut`] its moved element under a
    /// comparison ([`Flow::implied`]), so none of those states one here.
    pub fn atoms(self, params: usize) -> Vec<Opaque> {
        let old = |k: usize| 1 + params + k;
        let starts = |k: usize| same_window(0, None, k + 1);
        match self {
            Flow::Copy { from } => vec![starts(from)],
            Flow::Items { from } => vec![{
                let window = |arr| Term::Window {
                    arr,
                    from: None,
                    len: length(0),
                    skip: None,
                };
                eq(window(named(0, None)), window(named(from + 1, Some(ITEMS))))
            }],
            Flow::Same { from } => vec![eq(Term::Side(one(0)), Term::Side(one(from + 1)))],
            Flow::Extend { from, elem } => vec![
                starts(from),
                eq(
                    Term::At(named(0, None), length(from + 1)),
                    Term::Side(one(elem + 1)),
                ),
            ],
            Flow::Append { from, rest } => vec![
                starts(from),
                same_window(0, Some(length(from + 1)), rest + 1),
            ],
            Flow::Write { arr, at, elem } => vec![
                eq(
                    Term::At(named(arr + 1, None), one(at + 1)),
                    Term::Side(one(elem + 1)),
                ),
                kept(arr + 1, old(arr), at + 1),
            ],
            Flow::SwapOut { arr, at } => vec![kept(arr + 1, old(arr), at + 1)],
            Flow::Truncate { .. } | Flow::Empty => Vec::new(),
        }
    }

    /// The implication the flow states besides its atoms: the moved element
    /// of [`Flow::SwapOut`], `i < xs.length ==> xs[i] == old(xs)[xs.length]`.
    fn implied(self, params: usize) -> Option<(Opaque, Opaque)> {
        let Flow::SwapOut { arr, at } = self else {
            return None;
        };
        let (x, old) = (arr + 1, 1 + params + arr);
        let within = Opaque {
            neg: false,
            head: Head::Compare(BinOp::Lt),
            args: vec![Term::Side(one(at + 1)), Term::Side(length(x))],
        };
        let moved = eq(
            Term::At(named(x, None), one(at + 1)),
            Term::At(named(old, None), length(x)),
        );
        Some((within, moved))
    }
}

/// The [`Flow`]s the result clause of `f` states, each where every atom of
/// its shape is a conjunct, in either order of its sides.
pub fn flows(f: &Function, decls: &dyn Decls, orders: &crate::order::Names) -> Vec<Flow> {
    let params = f.params.len();
    let opaque: Vec<Opaque> = (opaques(f, decls, orders).unwrap_or_default().into_iter())
        .filter(|(k, _)| k.is_none())
        .map(|(_, s)| s.atom)
        .collect();
    let implied = implications(f, decls, orders).unwrap_or_default();
    let ensures = Ensures::of(f, decls, orders, &f.name).ok().flatten();
    let all = |_: usize| true;
    let on = |held: bool| -> Vec<Opaque> {
        let when = |i: &&Implied| Implied::variant(&i.when).map(|(_, n)| n == 1) == Some(held);
        let then = implied.iter().filter(when).flat_map(|i| &i.then);
        then.map(|s| s.atom.clone()).collect()
    };
    let (some, none) = (on(true), on(false));
    let guarded = |(when, then): (Opaque, Opaque)| {
        let atom = |ss: &[Stated], o: &Opaque| matches!(ss, [s] if s.atom == *o);
        implied
            .iter()
            .any(|i| atom(&i.when, &when) && atom(&i.then, &then))
    };
    let holds = |atoms: &[Opaque], o: &Opaque| {
        let flipped = Opaque {
            args: o.args.iter().rev().cloned().collect(),
            ..o.clone()
        };
        atoms.contains(o) || atoms.contains(&flipped)
    };
    let mut out = Vec::new();
    let exact = Some((0, Some(0)));
    let span = |p: usize, q: Option<usize>| {
        let e = ensures.as_ref()?;
        let length = Some(crate::prelude::LENGTH);
        e.span(p, q, length, length, &all)
    };
    if span(0, None) == exact {
        out.push(Flow::Empty);
    }
    for (k, p) in f.params.iter().enumerate() {
        let mut shapes = Vec::new();
        if span(0, Some(k + 1)) == exact {
            shapes.push(Flow::Copy { from: k });
            shapes.push(Flow::Items { from: k });
        }
        shapes.push(Flow::Same { from: k });
        for j in (0..params).filter(|j| *j != k) {
            shapes.push(Flow::Extend { from: k, elem: j });
            shapes.push(Flow::Append { from: k, rest: j });
        }
        if p.capability == Capability::Modify {
            for i in (0..params).filter(|i| *i != k) {
                shapes.push(Flow::SwapOut { arr: k, at: i });
                for j in (0..params).filter(|j| *j != k && *j != i) {
                    shapes.push(Flow::Write {
                        arr: k,
                        at: i,
                        elem: j,
                    });
                }
            }
        }
        let stated = |s: &Flow| {
            s.atoms(params).iter().all(|o| holds(&opaque, o))
                && s.implied(params).is_none_or(guarded)
        };
        out.extend(shapes.into_iter().filter(stated));
        if p.capability != Capability::Modify {
            continue;
        }
        let (x, old) = (k + 1, 1 + params + k);
        let mut shrunk = length(old);
        shrunk.rest.push((
            -1,
            Operand {
                of: Val::Lit(Lit::Int(1)),
                part: None,
            },
        ));
        let truncate = [
            eq(Term::Side(length(x)), Term::Side(shrunk)),
            windows(x, None, old, length(x), None),
            eq(
                Term::Payload(named(0, None), 0),
                Term::At(named(old, None), length(x)),
            ),
        ];
        let zero = Side::one(Operand {
            of: Val::Lit(Lit::Int(0)),
            part: None,
        });
        let emptied = eq(Term::Side(length(x)), Term::Side(zero));
        if truncate.iter().all(|o| holds(&some, o)) && holds(&none, &emptied) {
            out.push(Flow::Truncate { arr: k });
        }
    }
    out
}

/// Whether the clause `e` may state an opaque atom or an implication: some
/// part of it is an atom ([`is_opaque`]), where `orders` names the fact
/// words, or a `==>`, whose sides may only compare integers. Allocates
/// nothing.
pub fn opaque_in(e: &Expr, orders: &crate::order::Names) -> bool {
    let mut found = false;
    crate::ast::each_expr_in(e, &mut |x| {
        found |= is_opaque(x, orders) || names_eq(x) || implies(x);
        !found
    });
    found
}
