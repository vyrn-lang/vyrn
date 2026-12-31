//! The logic kernel's environment, and the terms a query builds.

use super::*;

impl Logic {
    /// Loads an image `vyrn_logic::image` wrote from a checked export.
    pub fn from_image(image: &[u8]) -> Result<Logic, String> {
        image::load(image).map(|env| Logic { env })
    }

    /// The value the definition `name` stands for.
    pub fn value(&mut self, name: &str) -> ExprId {
        let n = self.env.store.name(name);
        match self.env.get(n).map(|c| &c.kind) {
            Some(vyrn_logic::Kind::Def { value, .. }) => *value,
            _ => panic!("`{name}` is a definition of the model"),
        }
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

    /// `Bool.true` or `Bool.false`.
    pub fn bool(&mut self, b: bool) -> ExprId {
        self.k(if b { vyrn_logic::ON } else { vyrn_logic::OFF }, 0)
    }

    pub fn nat(&mut self, n: u64) -> ExprId {
        self.env.store.nat_lit(BigUint::from(n))
    }

    /// The natural `n`, which may pass `u64`.
    pub fn nat_wide(&mut self, n: u128) -> ExprId {
        self.env.store.nat_lit(BigUint::from(n))
    }

    pub fn int(&mut self, v: i128) -> ExprId {
        match v >= 0 {
            true => {
                let n = self.env.store.nat_lit(BigUint::from(v as u128));
                self.app(vyrn_logic::INT[1], 0, &[n])
            }
            false => {
                let n = self.env.store.nat_lit(BigUint::from((-1 - v) as u128));
                self.app(vyrn_logic::INT[2], 0, &[n])
            }
        }
    }

    /// The weak head normal form of `e` over locals of the types `locals`.
    pub fn whnf(&mut self, locals: &[ExprId], e: ExprId) -> Option<ExprId> {
        self.env.session_in(locals).whnf(e).ok()
    }

    /// Which argument the recursor `head` waits for.
    pub fn major(&self, head: ExprId) -> Option<usize> {
        let (n, _) = self.env.store.head_const(head)?;
        match &self.env.get(n)?.kind {
            vyrn_logic::Kind::Rec(r) => {
                Some((r.num_params + r.num_motives + r.num_minors + r.num_indices) as usize)
            }
            _ => None,
        }
    }

    /// The natural `e` evaluates to.
    pub fn nat_value(&mut self, locals: &[ExprId], e: ExprId) -> Option<i128> {
        let v = self.whnf(locals, e)?;
        if let Expr::Nat(i) = self.env.store.node(v) {
            return i128::try_from(self.env.store.nat_value(i)).ok();
        }
        let (head, args) = self.env.store.spine(v);
        let (head, _) = self.env.store.head_const(head)?;
        match self.env.store.show_name(head) {
            n if n == vyrn_logic::NAT[1] => Some(0),
            n if n == vyrn_logic::NAT[2] => Some(self.nat_value(locals, *args.first()?)? + 1),
            _ => None,
        }
    }

    pub fn nat_ty(&mut self) -> ExprId {
        self.k(vyrn_logic::NAT[0], 0)
    }

    /// `@Eq.refl Bool true`, the proof that a closed `Bool` evaluating to
    /// `true` is `true`.
    pub fn refl_true(&mut self) -> ExprId {
        let (bool, yes) = (self.k(vyrn_logic::BOOL, 0), self.k(vyrn_logic::ON, 0));
        self.refl(bool, yes)
    }

    /// Checks the closed `value` against the closed type `ty`.
    pub fn check(&mut self, ty: ExprId, value: ExprId) -> Result<(), String> {
        self.env.check(ty, value).map_err(|e| e.to_string())
    }

    /// `Equal.refl ty v`, for `ty` a type in `Type`.
    pub fn refl(&mut self, ty: ExprId, v: ExprId) -> ExprId {
        let st = &mut self.env.store;
        let z = st.zero();
        let refl = st.name(vyrn_logic::REFL);
        let refl = st.cnst(refl, &[z]);
        st.apps(refl, &[ty, v])
    }
}
