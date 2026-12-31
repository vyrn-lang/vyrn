//! The holes a match may fill, and what fills them.

use super::*;

/// Metavariables of first-order matching: locals that stand for terms and
/// universe parameters that stand for levels, each assigned at most once.
/// The tactics match a lemma's conclusion with it, and the elaborator a
/// generic call's parameter types.
#[derive(Clone, Default)]
pub struct Metas {
    vars: Vec<(ExprId, Option<ExprId>)>,
    levels: Vec<(Name, Option<LevelId>)>,
}

impl Metas {
    pub fn var(&mut self, x: ExprId) {
        self.vars.push((x, None));
    }

    pub fn level(&mut self, n: Name) {
        self.levels.push((n, None));
    }

    /// The value assigned to the variable `x`.
    pub fn get(&self, x: ExprId) -> Option<ExprId> {
        self.vars
            .iter()
            .find(|(m, _)| *m == x)
            .and_then(|(_, v)| *v)
    }

    /// Whether every variable and level has a value.
    pub fn solved(&self) -> bool {
        self.vars.iter().all(|v| v.1.is_some()) && self.levels.iter().all(|l| l.1.is_some())
    }

    /// Whether `pat` matches `t` up to the metavariables, which it assigns;
    /// where it does not, the assignment is as before.
    pub fn matches(&mut self, st: &Store, pat: ExprId, t: ExprId) -> bool {
        let saved = self.clone();
        let hit = self.go(st, pat, t);
        if !hit {
            *self = saved;
        }
        hit
    }

    fn go(&mut self, st: &Store, pat: ExprId, t: ExprId) -> bool {
        if let Some(i) = self.vars.iter().position(|(m, _)| *m == pat) {
            return match self.vars[i].1 {
                Some(v) => v == t,
                None => {
                    self.vars[i].1 = Some(t);
                    true
                }
            };
        }
        match (st.node(pat), st.node(t)) {
            _ if pat == t => true,
            (Expr::App(f, a), Expr::App(g, b))
            | (Expr::Pi(f, a), Expr::Pi(g, b))
            | (Expr::Lam(f, a), Expr::Lam(g, b)) => self.go(st, f, g) && self.go(st, a, b),
            (Expr::Proj(n, i, a), Expr::Proj(m, j, b)) => n == m && i == j && self.go(st, a, b),
            (Expr::Sort(l), Expr::Sort(m)) => self.level_go(st, l, m),
            (Expr::Const(n, ls), Expr::Const(m, ms)) if n == m => {
                let (ls, ms) = (st.levels(ls), st.levels(ms));
                ls.len() == ms.len() && ls.iter().zip(ms).all(|(l, m)| self.level_go(st, *l, *m))
            }
            _ => false,
        }
    }

    fn level_go(&mut self, st: &Store, l: LevelId, m: LevelId) -> bool {
        let at = match st.level_node(l) {
            Level::Param(n) => self.levels.iter().position(|(k, _)| *k == n),
            _ => None,
        };
        match (
            at.map(|i| (i, self.levels[i].1)),
            st.level_node(l),
            st.level_node(m),
        ) {
            (Some((_, Some(v))), ..) => v == m,
            (Some((i, None)), ..) => {
                self.levels[i].1 = Some(m);
                true
            }
            (None, Level::Succ(a), Level::Succ(b)) => self.level_go(st, a, b),
            (None, Level::Max(a, b), Level::Max(c, d)) => {
                self.level_go(st, a, c) && self.level_go(st, b, d)
            }
            _ => l == m,
        }
    }

    fn fill(&self, st: &mut Store, e: ExprId) -> ExprId {
        let value = |y| self.vars.iter().find(|(m, _)| *m == y).and_then(|v| v.1);
        st.replace(e, &mut |s, y, _| {
            if !s.has_fvar(y) {
                return Some(y);
            }
            if let Expr::App(..) = s.node(y) {
                let mut f = y;
                while let Expr::App(g, _) = s.node(f) {
                    f = g;
                }
                let v = value(f).filter(|v| matches!(s.node(*v), Expr::Lam(..)))?;
                let (_, args) = s.spine(y);
                let args: Vec<ExprId> = args.iter().map(|a| self.fill(s, *a)).collect();
                let y = s.apps(v, &args);
                return Some(beta(s, y));
            }
            value(y)
        })
    }

    /// `e` with each assigned metavariable replaced by its value, and each
    /// one a lambda took applied to the arguments it has there.
    pub fn subst(&self, st: &mut Store, e: ExprId) -> ExprId {
        let e = self.fill(st, e);
        let (names, levels): (Vec<Name>, Vec<LevelId>) = (self.levels.iter())
            .filter_map(|(n, v)| Some((*n, (*v)?)))
            .unzip();
        st.inst_params(e, &names, &levels)
    }
}

/// `e` with every lambda applied to an argument it stands before.
pub(super) fn betas(st: &mut Store, e: ExprId) -> ExprId {
    st.replace(e, &mut |s, y, _| {
        let (f, args) = s.spine(y);
        if args.is_empty() || !matches!(s.node(f), Expr::Lam(..)) {
            return None;
        }
        let y = beta(s, y);
        Some(betas(s, y))
    })
}

/// `e` with a lambda at its head applied to its arguments.
pub(super) fn beta(st: &mut Store, e: ExprId) -> ExprId {
    let (mut f, args) = st.spine(e);
    let mut used = 0;
    while let (Expr::Lam(_, b), true) = (st.node(f), used < args.len()) {
        f = b;
        used += 1;
    }
    let f = st.instantiate(f, &args[..used]);
    st.apps(f, &args[used..])
}
