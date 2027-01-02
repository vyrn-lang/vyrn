//! One check of a body, apart from everything else the body does.
//!
//! A check in a `for` loop holds for reasons a few of the body's rows give:
//! the counter starts at zero, the loop runs while it is below the length, and
//! each turn adds one. [`alone`] cuts a reading to those rows, so the claim of
//! such a check is the same in every body, and is proved once.

use std::collections::BTreeSet;

use super::stmts::*;
use super::*;

/// `ss` with the checks of `row` its only goals and nothing assumed, and the
/// facts of `pre` about the locals and arrays left. Every other check,
/// assumption and loop clause goes, and so does each branch that returns
/// before a goal. A test that reads nothing the goals read may come out either
/// way. Each cut only adds runs, so a goal shown of every run left holds of
/// every run of `ss`.
///
/// `ss` must let an operation wrap ([`Mode::WrapsAll`]): a reading that takes
/// one to fit states that as a goal, which is cut here.
pub fn alone(ss: &[Stmt], pre: &[Poly], row: &[Site], test: usize) -> (Vec<Stmt>, Vec<Poly>) {
    cut(only(ss, row), pre, test)
}

/// [`alone`] in pieces, one for each loop or branch that holds a goal, with what
/// comes since the one before it, and one for the goals between two of them. A claim
/// holds from every state its facts allow, so with the facts of what the rows
/// before write gone, a goal shown of a piece holds of every run that gets to
/// it. `always` is what holds of every state of a run. `None` where the one piece
/// is all of `ss`.
pub fn pieces(
    ss: &[Stmt],
    (pre, always): (&[Poly], &[Poly]),
    row: &[Site],
    test: usize,
) -> Option<Vec<(Vec<Stmt>, Vec<Poly>)>> {
    let ss = only(ss, row);
    let turns = |s: &Stmt| matches!(s, Stmt::Loop { .. } | Stmt::Ite(..));
    let (mut from, mut split, mut out) = (0, false, Vec::new());
    let mut gone = BTreeSet::new();
    // The last row that holds a goal since `from`: its piece has every goal
    // before it too.
    let mut goal = None;
    for (i, s) in ss.iter().enumerate() {
        if asks(std::slice::from_ref(s)) {
            split |= from > 0 || i + 1 < ss.len();
            goal = Some(i);
        }
        if !turns(s) && i + 1 < ss.len() {
            continue;
        }
        if let Some(goal) = goal.take() {
            let mut pre = pre.to_vec();
            pre.retain(|p| {
                let mut of = BTreeSet::new();
                poly_units(p, &mut of);
                of.is_disjoint(&gone)
            });
            pre.extend_from_slice(always);
            out.push(cut(ss[from..=goal].to_vec(), &pre, test));
        }
        ss[from..=i].iter().for_each(|s| writes(s, &mut gone));
        from = i + 1;
    }
    split.then_some(out)
}

/// The rest of [`alone`], of rows whose other goals are gone.
fn cut(ss: Vec<Stmt>, pre: &[Poly], test: usize) -> (Vec<Stmt>, Vec<Poly>) {
    let ss = sliced(ss, test, Goals::Alone);
    let mut ss = ended(idle(ss, test), true);
    // No run of a body ends without a return, and a cut trap was the end of
    // some.
    if !returns(&ss) {
        ss.push(Stmt::Ret(Ex::Lit(0)));
    }
    let mut named = BTreeSet::new();
    names(&ss, &mut named);
    let mut pre = pre.to_vec();
    pre.retain(|p| {
        let mut of = BTreeSet::new();
        poly_units(p, &mut of);
        of.is_subset(&named)
    });
    (ss, pre)
}

/// The units `ss` reads or writes.
fn names(ss: &[Stmt], out: &mut BTreeSet<Unit>) {
    for s in ss {
        writes(s, out);
        match s {
            Stmt::Set(_, e) | Stmt::Push(_, e) => ex_units(e, out),
            Stmt::Store(_, i, e) => {
                ex_units(i, out);
                ex_units(e, out);
            }
            Stmt::Check(ps, ..) => ps.iter().for_each(|p| poly_units(p, out)),
            Stmt::Ite(c, a, b) => {
                ex_units(c, out);
                names(a, out);
                names(b, out);
            }
            Stmt::Loop { body, .. } | Stmt::Block(body) => names(body, out),
            _ => {}
        }
    }
}

/// The first cut, and each test read where it is made: the tests a reading adds
/// share one slot, which would make each a reason of the others.
fn only(ss: &[Stmt], row: &[Site]) -> Vec<Stmt> {
    let mut out = Vec::new();
    only_into(ss, row, &mut None, &mut out);
    out
}

/// A local, and what it was last set to.
type Met<'s> = Option<(usize, &'s Ex)>;

/// [`only`] of `ss` onto `out`, where `met` holds as it starts.
fn only_into<'s>(ss: &'s [Stmt], row: &[Site], met: &mut Met<'s>, out: &mut Vec<Stmt>) {
    let of = |ss: &'s [Stmt], mut met: Met<'s>| {
        let mut out = Vec::new();
        only_into(ss, row, &mut met, &mut out);
        out
    };
    for s in ss {
        let known = met.take();
        match s {
            Stmt::Set(x, e) => {
                out.push(s.clone());
                let mut of = BTreeSet::new();
                ex_units(e, &mut of);
                *met = (!of.contains(&Unit::Name(*x))).then_some((*x, e));
            }
            Stmt::Check(_, _, at) if at != row => *met = known,
            Stmt::Assume(..) => *met = known,
            Stmt::Ret(_) | Stmt::Trap => out.push(Stmt::Ret(Ex::Lit(0))),
            Stmt::Block(b) => {
                *met = known;
                only_into(b, row, met, out);
            }
            Stmt::Ite(c, a, b) => {
                let c = match (c, &known) {
                    (Ex::Var(x), Some((y, e))) if x == y => (*e).clone(),
                    _ => c.clone(),
                };
                let (a, b) = (of(a, known), of(b, known));
                let gone = |ss: &[Stmt]| returns(ss) && !asks(ss);
                match (gone(&a), gone(&b)) {
                    (true, true) => out.push(Stmt::Ret(Ex::Lit(0))),
                    (true, false) => out.extend(b),
                    (false, true) => out.extend(a),
                    (false, false) => out.push(Stmt::Ite(c, a, b)),
                }
            }
            Stmt::Loop {
                body, line, heads, ..
            } => out.push(Stmt::Loop {
                inv: Vec::new(),
                quants: Vec::new(),
                body: only(body, row),
                line: *line,
                heads: heads.clone(),
                elems: Vec::new(),
            }),
            s => {
                let (mut w, mut of) = (BTreeSet::new(), BTreeSet::new());
                writes(s, &mut w);
                if let Some((x, e)) = &known {
                    of.insert(Unit::Name(*x));
                    ex_units(e, &mut of);
                }
                *met = known.filter(|_| w.is_disjoint(&of));
                out.push(s.clone());
            }
        }
    }
}

/// `ss` without the loops that write nothing and hold no goal, each test back
/// in its slot.
fn idle(ss: Vec<Stmt>, test: usize) -> Vec<Stmt> {
    let mut out = Vec::new();
    for s in ss {
        match s {
            Stmt::Loop {
                inv,
                quants,
                body,
                line,
                heads,
                elems,
            } => {
                let mut w = BTreeSet::new();
                body.iter().for_each(|s| writes(s, &mut w));
                w.remove(&Unit::Name(test));
                if asks(&body) || !w.is_empty() {
                    out.push(Stmt::Loop {
                        inv,
                        quants,
                        body: idle(body, test),
                        line,
                        heads,
                        elems,
                    });
                }
            }
            Stmt::Block(b) => out.extend(idle(b, test)),
            Stmt::Ite(c, a, b) => {
                let (a, b) = (idle(a, test), idle(b, test));
                if a.is_empty() && b.is_empty() {
                    continue;
                }
                match c {
                    Ex::Var(_) => out.push(Stmt::Ite(c, a, b)),
                    c => out.push(Stmt::Block(vec![
                        Stmt::Set(test, c),
                        Stmt::Ite(Ex::Var(test), a, b),
                    ])),
                }
            }
            s => out.push(s),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST: usize = 90;

    fn row(line: usize) -> Vec<Site> {
        vec![Site { line, ordinal: 0 }]
    }

    fn below(x: usize, y: usize) -> Stmt {
        let test = Ex::Op(Calc::Lt, vec![Ex::Var(x), Ex::Var(y)]);
        Stmt::Block(vec![
            Stmt::Set(TEST, test),
            Stmt::Ite(Ex::Var(TEST), Vec::new(), vec![Stmt::Brk]),
        ])
    }

    /// `for x in a { check a[i]; then }`, its counter `i` and its length `n`.
    fn counting(a: usize, (n, i): (usize, usize), line: usize, then: Vec<Stmt>) -> Vec<Stmt> {
        let len = Poly::var(len_at(a).expect("an array's length"), 1);
        let within = vec![Poly::var(i, 1), len.plus(&Poly::var(i, 1), -1)];
        let next = Ex::Op(Calc::Add, vec![Ex::Var(i), Ex::Lit(1)]);
        let mut body = vec![
            below(i, n),
            Stmt::Check(within, Raises::Where, row(line)),
            Stmt::Set(i, next),
        ];
        body.extend(then);
        let turns = Stmt::Loop {
            inv: Vec::new(),
            quants: Vec::new(),
            body,
            line: None,
            heads: Vec::new(),
            elems: Vec::new(),
        };
        vec![Stmt::Set(n, Ex::Len(a)), Stmt::Set(i, Ex::Lit(0)), turns]
    }

    #[test]
    fn a_counting_loop_is_the_same_claim_whatever_runs_beside_it() {
        let one = counting(0, (1, 2), 7, Vec::new());
        // Another loop before it and one inside it, each with a check, and a
        // local that every one of them writes.
        let sum = |i| Stmt::Set(3, Ex::Op(Calc::Add, vec![Ex::Var(3), Ex::Var(i)]));
        let inner = counting(20, (21, 22), 8, vec![sum(22)]);
        let mut all = counting(10, (11, 12), 6, vec![sum(12)]);
        all.extend(counting(0, (1, 2), 7, inner));
        all.push(Stmt::Ret(Ex::Var(3)));
        let of = |ss: &[Stmt], line| alone(ss, &[], &row(line), TEST).0;
        assert_eq!(of(&all, 7), of(&one, 7));
        assert_eq!(of(&all, 6), of(&counting(10, (11, 12), 6, Vec::new()), 6));
    }

    #[test]
    fn a_loop_is_the_same_piece_whatever_runs_before_it() {
        // Every loop but the last writes the array the last one reads.
        let grows = |a, at, line| counting(a, at, line, vec![Stmt::Push(0, Ex::Lit(1))]);
        let last = counting(0, (1, 2), 7, Vec::new());
        let mut all = grows(10, (11, 12), 5);
        all.extend(grows(20, (21, 22), 6));
        all.extend(last.clone());
        let len = Poly::var(len_at(0).expect("an array's length"), 1);
        // A fact of what the first loops write goes, and one of every state stays.
        let (pre, always) = ([len.clone().shift(-5)], [len]);
        let of = |ss: &[Stmt]| pieces(ss, (&pre, &always), &row(7), TEST);
        assert_eq!(of(&all), Some(vec![alone(&last, &always, &row(7), TEST)]));
        assert_eq!(of(&last), None);
    }

    #[test]
    fn a_goal_that_reads_what_came_before_has_no_proof_in_its_piece() {
        let goal = |x| Stmt::Check(vec![Poly::var(x, 1)], Raises::Where, row(7));
        let returns = |x| Stmt::Ite(Ex::Var(9), vec![goal(x), Stmt::Ret(Ex::Lit(0))], Vec::new());
        let set = Stmt::Set(3, Ex::Lit(4));
        // Both returns are of the same goal, and each is a piece of its own.
        let ss = [set.clone(), returns(3), returns(3), Stmt::Ret(Ex::Lit(0))];
        let cut = pieces(&ss, (&[], &[]), &row(7), TEST).expect("two pieces");
        let writes = |(ss, _): &(Vec<Stmt>, Vec<Poly>)| ss.contains(&set);
        assert_eq!(cut.iter().map(writes).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn a_check_keeps_the_write_that_breaks_it() {
        let skip = Stmt::Set(2, Ex::Op(Calc::Add, vec![Ex::Var(2), Ex::Var(5)]));
        let ss = counting(0, (1, 2), 7, vec![skip.clone()]);
        let (cut, _) = alone(&ss, &[], &row(7), TEST);
        let kept = |s: &Stmt| matches!(s, Stmt::Loop { body, .. } if body.contains(&skip));
        assert!(cut.iter().any(kept), "{cut:?}");
    }

    /// `a / b` overflows only where `b` is -1, which `b > 0` rules out: the
    /// goal reads `a` alone, and holds by the test before it.
    #[test]
    fn a_test_of_nothing_but_a_check_stays() {
        let (a, b) = (0, 1);
        let least = Poly::var(a, 1).plus(&Poly::constant(i128::from(i64::MAX)), 1);
        let ss = vec![
            Stmt::Set(TEST, Ex::Op(Calc::Eq, vec![Ex::Var(b), Ex::Lit(-1)])),
            Stmt::Ite(
                Ex::Var(TEST),
                vec![Stmt::Check(vec![least], Raises::Where, row(7))],
                Vec::new(),
            ),
            Stmt::Ret(Ex::Lit(0)),
        ];
        let (cut, _) = alone(&ss, &[], &row(7), TEST);
        assert!(
            format!("{cut:?}").contains("Eq, [Var(1), Lit(-1)]"),
            "{cut:?}"
        );
    }

    #[test]
    fn a_precondition_of_a_local_that_is_cut_goes() {
        let ss = counting(0, (1, 2), 7, Vec::new());
        let pre = [Poly::var(5, 1), Poly::var(1, 1)];
        let (_, left) = alone(&ss, &pre, &row(7), TEST);
        assert_eq!(left, [Poly::var(1, 1)]);
    }
}
