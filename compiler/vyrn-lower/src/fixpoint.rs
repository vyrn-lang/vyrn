//! The fixpoint drivers every whole-program analysis over the call graph
//! runs on: [`solve`] raises values to the least fixpoint, [`descend`] lowers
//! them to the greatest.

use std::collections::BTreeSet;

use vyrn_frontend::ast::FnId;
use vyrn_frontend::par::in_parallel;

/// A join semilattice of finite height: the value an analysis keeps per body.
pub(crate) trait Lattice {
    /// Raises `self` to its join with `other` and returns whether `self`
    /// grew. A value that never grows past a finite height ends every loop.
    fn join(&mut self, other: &Self) -> bool;
}

/// Per row of `rows`, whether it is one of `seeds` or `next` leads to it from one. Each
/// row's own are pushed once.
pub(crate) fn closure<'a>(
    rows: usize,
    seeds: impl IntoIterator<Item = FnId>,
    next: impl Fn(FnId) -> &'a [FnId],
) -> Vec<bool> {
    let mut seen = vec![false; rows];
    let mut stack: Vec<FnId> = seeds.into_iter().collect();
    while let Some(f) = stack.pop() {
        if !std::mem::replace(&mut seen[f.index()], true) {
            stack.extend(next(f));
        }
    }
    seen
}

/// The strongly connected components of a call graph ([`components`]).
pub(crate) struct Components {
    /// The bodies, one component after another.
    bodies: Vec<usize>,
    /// Where each component ends in `bodies`.
    ends: Vec<usize>,
}

impl Components {
    /// Each component's bodies, sorted, after every component it reaches.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &[usize]> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        (starts.zip(&self.ends)).map(|(from, to)| &self.bodies[from..*to])
    }

    /// Whether a body of `comp` can call itself.
    pub(crate) fn cyclic(comp: &[usize], callees: &[Vec<usize>]) -> bool {
        comp.len() > 1 || callees[comp[0]].contains(&comp[0])
    }
}

/// Solves every body's value to the least fixpoint of
/// `values[i] = values[i] join (join of values[j] for j in callees[i])`.
/// `values` and `callees` hold one entry per body; `callees[i]` lists by
/// index the bodies body `i` calls, and `values` starts at each body's own
/// value.
///
/// Bodies are visited by strongly connected component, callees first. Each
/// round of a component joins every callee into each body in index order. A
/// component settles when a round grows nothing; one with no cycle runs one
/// round. The result is indexed as `values` is.
///
/// # Panics
///
/// If `values` is shorter than `callees` or an index in `callees` is not a
/// body.
pub(crate) fn solve<L: Lattice>(values: Vec<L>, callees: &[Vec<usize>]) -> Vec<L> {
    solve_over(&components(callees), values, callees)
}

/// [`solve`] over the components of `callees`, for a caller that holds them.
pub(crate) fn solve_over<L: Lattice>(
    components: &Components,
    mut values: Vec<L>,
    callees: &[Vec<usize>],
) -> Vec<L> {
    for comp in components.iter() {
        let cyclic = Components::cyclic(comp, callees);
        loop {
            let mut changed = false;
            for &i in comp {
                for &j in callees[i].iter().filter(|&&j| j != i) {
                    let (this, callee) = if i < j {
                        let (lo, hi) = values.split_at_mut(j);
                        (&mut lo[i], &hi[0])
                    } else {
                        let (lo, hi) = values.split_at_mut(i);
                        (&mut hi[0], &lo[j])
                    };
                    changed |= this.join(callee);
                }
            }
            if !(changed && cyclic) {
                break;
            }
        }
    }
    values
}

/// Lowers values until no update lowers one: the greatest fixpoint over a
/// finite set of candidates. Visits each body of `start`, then each body an
/// update returns, in rounds. A round runs `visit(i, values)` for every
/// pending body on every thread, heaviest by `weight` first
/// ([`vyrn_frontend::par::in_parallel`]), each against the values the round
/// started from. Then `update(i, out, values)` stores each visit's `out`, in
/// index order, and returns the bodies to visit because of it. No visit sees
/// another of its round, so the result does not depend on the thread count.
///
/// The caller bounds the rounds: an update returns bodies only when it
/// lowered a value, bodies no update returned before, or a body on a
/// dependency it states for the first time. Then the count of live
/// candidates, then the count of bodies never returned, then the count of
/// dependencies not yet stated, then the pending count, decrease: no round
/// cap is needed.
///
/// # Panics
///
/// If `start` or an update returns an index that is not a body.
pub(crate) fn descend<L: Sync, T: Send>(
    mut values: Vec<L>,
    start: impl IntoIterator<Item = usize>,
    weight: impl Fn(usize) -> usize,
    visit: impl Fn(usize, &[L]) -> T + Sync,
    mut update: impl FnMut(usize, T, &mut [L]) -> Vec<usize>,
) -> Vec<L> {
    let mut pending: BTreeSet<usize> = start.into_iter().collect();
    while !pending.is_empty() {
        let round: Vec<usize> = std::mem::take(&mut pending).into_iter().collect();
        let outs = in_parallel(&round, |&i| weight(i), || (), |(), &i| visit(i, &values));
        for (i, out) in round.into_iter().zip(outs) {
            pending.extend(update(i, out, &mut values));
        }
    }
    values
}

/// Returns the strongly connected components of `callees`, each sorted, a
/// component after every component it reaches (Tarjan's algorithm, with an
/// explicit stack so a deep call chain cannot overflow the native one).
pub(crate) fn components(callees: &[Vec<usize>]) -> Components {
    const UNSEEN: usize = usize::MAX;
    let n = callees.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut out = Components {
        bodies: Vec::with_capacity(n),
        ends: Vec::with_capacity(n),
    };
    // (body, position of its next callee)
    let mut work: Vec<(usize, usize)> = Vec::new();
    let mut next = 0;
    for root in 0..n {
        if index[root] != UNSEEN {
            continue;
        }
        work.push((root, 0));
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(top) = work.last_mut() {
            let (v, e) = *top;
            if let Some(&w) = callees[v].get(e) {
                top.1 += 1;
                if index[w] == UNSEEN {
                    index[w] = next;
                    low[w] = next;
                    next += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    work.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            work.pop();
            if let Some(&(u, _)) = work.last() {
                low[u] = low[u].min(low[v]);
            }
            if low[v] == index[v] {
                let at = (stack.iter().rposition(|&x| x == v))
                    .expect("a component's root stays on the stack until it is closed");
                stack[at..].sort_unstable();
                for &x in &stack[at..] {
                    on_stack[x] = false;
                }
                out.bodies.extend(stack.drain(at..));
                out.ends.push(out.bodies.len());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{components, descend, solve, Lattice};

    /// A bit set, joined by union.
    struct Bits(u32);

    impl Lattice for Bits {
        fn join(&mut self, other: &Bits) -> bool {
            let before = self.0;
            self.0 |= other.0;
            self.0 != before
        }
    }

    #[test]
    fn a_component_follows_every_component_it_calls() {
        // 0 -> 1 <-> 2 -> 3, and 4 alone
        let callees = vec![vec![1], vec![2], vec![1, 3], vec![], vec![]];
        assert_eq!(
            components(&callees).iter().collect::<Vec<_>>(),
            vec![vec![3], vec![1, 2], vec![0], vec![4]]
        );
    }

    #[test]
    fn a_cycle_joins_to_the_least_fixpoint() {
        // Reachable bodies, as a bit set per body.
        let callees = vec![vec![1], vec![2], vec![1, 3], vec![]];
        let reach = solve((0..4).map(|i| Bits(1 << i)).collect(), &callees);
        let reach: Vec<u32> = reach.into_iter().map(|b| b.0).collect();
        assert_eq!(reach, vec![0b1111, 0b1110, 0b1110, 0b1000]);
    }

    #[test]
    fn a_lowered_value_revisits_what_its_update_returns() {
        // Body i keeps the bits of its callee (i + 1) and its own mask; 3
        // has no callee. A round reads the values it started from, so each
        // lowered body sends its caller to the next round.
        let masks = [0b111, 0b111, 0b111, 0b001];
        let out = descend(
            vec![0b111u32; 4],
            0..4,
            |_| 1,
            |i, v| v[i] & masks[i] & v.get(i + 1).copied().unwrap_or(u32::MAX),
            |i, new, v| {
                let lowered = new != v[i];
                v[i] = new;
                match lowered {
                    true => i.checked_sub(1).into_iter().collect(),
                    false => vec![],
                }
            },
        );
        assert_eq!(out, vec![0b001; 4]);
    }
}
