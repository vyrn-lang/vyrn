//! What the walk holds at a point: each word, each array and the facts on the way there.

use super::*;

/// The words and arrays of a point of the walk.
#[derive(Clone, Debug)]
pub(super) struct State {
    pub(super) words: Vec<Val>,
    pub(super) arrays: Vec<usize>,
    pub(super) clock: ExprId,
}

impl State {
    /// Whether both hold the same words and arrays.
    pub(super) fn same(&self, other: &State) -> bool {
        self.arrays == other.arrays
            && (self.words.iter())
                .map(|v| v.e)
                .eq(other.words.iter().map(|v| v.e))
    }
}

impl<'a> Walk<'a> {
    /// A local state, each word and array of it read by its place.
    pub(super) fn any_state(&mut self) -> (ExprId, State) {
        let t = self.local(self.n.state);
        let state = self.lg.store().name(&format!("{MODEL}.State"));
        let [words, arrays, clock] = [0, 1, 2].map(|i| self.lg.store().mk(Expr::Proj(state, i, t)));
        let zero = self.num(0);
        let words = (0..self.slots.len())
            .map(|k| {
                let k = self.path(k, self.slots.len());
                let pick = format!("{MODEL}.pick");
                let e = (self.lg).app(&pick, 1, &[self.n.int, words, k, zero.e]);
                self.atom(e, What::Word)
            })
            .collect();
        let arrays = (0..self.arrays.len())
            .map(|k| {
                let k = self.path(k, self.arrays.len());
                let e = self.model("arrayAt", &[arrays, k]);
                self.seq(e, Write::Base)
            })
            .collect();
        let s = State {
            words,
            arrays,
            clock,
        };
        (t, s)
    }

    pub(super) fn state(&mut self, s: &State) -> ExprId {
        if self.unread() {
            return self.n.refl;
        }
        let words: Vec<ExprId> = s.words.iter().map(|v| v.e).collect();
        let zero = self.num(0);
        let words = self.tree(self.n.int, &words, zero.e);
        let arrays: Vec<ExprId> = s.arrays.iter().map(|a| self.seqs[*a].0).collect();
        let nil = self.items(self.n.int, &[]);
        let arrays = self.tree(self.n.list_int, &arrays, nil);
        self.model("State.mk", &[words, arrays, s.clock])
    }

    /// The tree whose leaves are `xs`, half on each side of a fork, or the
    /// one leaf `none`.
    fn tree(&mut self, ty: ExprId, xs: &[ExprId], none: ExprId) -> ExprId {
        fn grow(st: &mut Store, leaf: ExprId, fork: ExprId, xs: &[ExprId]) -> ExprId {
            if let [x] = xs {
                return st.app(leaf, *x);
            }
            let (l, r) = xs.split_at(xs.len() / 2);
            let (l, r) = (grow(st, leaf, fork, l), grow(st, leaf, fork, r));
            let low = st.app(fork, l);
            st.app(low, r)
        }
        let [leaf, fork] =
            ["Leaf", "Fork"].map(|c| self.lg.app(&format!("{MODEL}.Tree.{c}"), 1, &[ty]));
        let xs = if xs.is_empty() { &[none] } else { xs };
        grow(self.lg.store(), leaf, fork, xs)
    }

    /// The place of leaf `i` in the tree of `n` leaves.
    pub(super) fn path(&mut self, i: usize, n: usize) -> ExprId {
        let half = n / 2;
        if n < 2 {
            return self.model("Path.Here", &[]);
        }
        let (name, i, n) = match i < half {
            true => ("Path.Low", i, half),
            false => ("Path.High", i - half, n - half),
        };
        let rest = self.path(i, n);
        self.model(name, &[rest])
    }

    pub(super) fn array_path(&mut self, a: usize) -> Res<ExprId> {
        let a = self.array(a)?;
        Some(self.path(a, self.arrays.len()))
    }

    pub(super) fn items(&mut self, ty: ExprId, xs: &[ExprId]) -> ExprId {
        let nil = self.lg.app("std.logic.List.Nil", 1, &[ty]);
        (xs.iter().rev()).fold(nil, |l, x| {
            self.lg.app("std.logic.List.Cons", 1, &[ty, *x, l])
        })
    }

    // The steps.

    /// The marks of the leaves of `all` that `of` names.
    pub(super) fn marks(&mut self, of: &[usize], all: &[usize]) -> ExprId {
        if !all.iter().any(|x| of.contains(x)) {
            return self.model("Marks.Unmarked", &[]);
        }
        if all.len() == 1 {
            return self.model("Marks.Marked", &[]);
        }
        let (l, r) = all.split_at(all.len() / 2);
        let (l, r) = (self.marks(of, l), self.marks(of, r));
        self.model("Marks.Halves", &[l, r])
    }
}
