//! The term model: hash-consed names, levels and expressions in one `Store`.
//!
//! Each node is interned, so two structurally equal terms have one id, and an
//! id comparison decides syntactic equality. Binder names and binder infos
//! are not stored: they never change a judgment, and dropping them makes
//! alpha-equivalent terms one node. Every expression carries its loose
//! bound-variable range and whether it holds a free variable or a level
//! parameter, so a substitution skips the subterms it cannot change.

use num_bigint::BigUint;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hash, Hasher};

/// The multiply-rotate hash of rustc; ids and small nodes hash well with it.
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);

impl Fx {
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.add(u64::from(b));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
}

pub type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;
pub type FxSet<K> = HashSet<K, BuildHasherDefault<Fx>>;

/// The most entries a list of `len` keeps room for once a proof is over. One large proof on each
/// thread would otherwise hold its memory until the process ends.
fn room(len: usize) -> usize {
    8 * len.max(1 << 16)
}

fn give_back<T>(items: &mut Vec<T>) {
    if items.capacity() > room(items.len()) {
        items.shrink_to(2 * items.len());
    }
}

/// Values in insertion order, each stored once; the map only answers "seen?".
pub(crate) struct Interner<T> {
    pub(crate) items: Vec<T>,
    map: FxMap<T, u32>,
}

impl<T: Hash + Eq + Clone> Interner<T> {
    fn new() -> Self {
        Interner {
            items: Vec::new(),
            map: FxMap::default(),
        }
    }
    /// Returns the value's id and whether this call added it.
    pub(crate) fn intern(&mut self, t: T) -> (u32, bool) {
        if let Some(&i) = self.map.get(&t) {
            return (i, false);
        }
        let i = u32::try_from(self.items.len()).expect("more than 2^32 nodes");
        self.items.push(t.clone());
        self.map.insert(t, i);
        (i, true)
    }
    fn truncate(&mut self, len: usize) {
        for t in self.items.drain(len..) {
            self.map.remove(&t);
        }
        give_back(&mut self.items);
        if self.map.capacity() > room(len) {
            self.map.shrink_to(2 * len);
        }
    }
}

macro_rules! ids {
    ($($n:ident),*) => {$(
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
        pub struct $n(pub(crate) u32);
    )*};
}
ids!(Name, LevelId, LevelsId, ExprId);

impl Name {
    pub const ANON: Name = Name(0);
}

/// A hierarchical name, as Lean's `Name`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum NamePart {
    Anon,
    Str(Name, Box<str>),
    Num(Name, u64),
}

/// A universe level.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Level {
    Zero,
    Succ(LevelId),
    Max(LevelId, LevelId),
    IMax(LevelId, LevelId),
    Param(Name),
}

/// A term node. `BVar` counts binders outward from 0 (de Bruijn); `FVar` names
/// an entry of the checker's local context; a binder's body has one more
/// bound variable in scope than its domain.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Expr {
    BVar(u32),
    FVar(u32),
    Sort(LevelId),
    Const(Name, LevelsId),
    App(ExprId, ExprId),
    Lam(ExprId, ExprId),
    Pi(ExprId, ExprId),
    /// Type, value, body.
    Let(ExprId, ExprId, ExprId),
    /// An index into the store's natural-number literals.
    Nat(u32),
    /// An index into the store's string literals.
    Str(u32),
    /// Structure name, field index, value.
    Proj(Name, u32, ExprId),
}

#[derive(Clone, Copy)]
struct Meta {
    /// One more than the largest loose bound variable; 0 when closed.
    bvars: u32,
    /// One more than the largest free variable; 0 when there is none.
    fvars: u32,
    param: bool,
}

/// The lengths of every arena but the names, taken before a check so the
/// check's temporary nodes can be released.
pub struct Mark([usize; 5]);

/// Every name, level and expression of one environment.
pub struct Store {
    pub(crate) names: Interner<NamePart>,
    pub(crate) levels: Interner<Level>,
    level_param: Vec<bool>,
    pub(crate) lists: Interner<Box<[LevelId]>>,
    pub(crate) exprs: Interner<Expr>,
    meta: Vec<Meta>,
    pub(crate) nats: Interner<BigUint>,
    pub(crate) strs: Interner<Box<str>>,
    /// Cleared caches for [`Store::replace`], which a nested replace pops.
    caches: Vec<Cache>,
    /// Each dotted name [`Store::name`] interned, so a second lookup
    /// allocates nothing. Names are never released, so no entry goes stale.
    dotted: FxMap<Box<str>, Name>,
}

impl Default for Store {
    fn default() -> Self {
        let mut s = Store {
            names: Interner::new(),
            levels: Interner::new(),
            level_param: Vec::new(),
            lists: Interner::new(),
            exprs: Interner::new(),
            meta: Vec::new(),
            nats: Interner::new(),
            strs: Interner::new(),
            caches: Vec::new(),
            dotted: FxMap::default(),
        };
        s.names.intern(NamePart::Anon);
        s.level(Level::Zero);
        s
    }
}

type Cache = FxMap<(ExprId, u32), ExprId>;

impl Store {
    // Names.

    pub fn name_str(&mut self, pre: Name, s: &str) -> Name {
        Name(self.names.intern(NamePart::Str(pre, s.into())).0)
    }
    pub fn name_num(&mut self, pre: Name, i: u64) -> Name {
        Name(self.names.intern(NamePart::Num(pre, i)).0)
    }
    /// Interns a dotted name, each component a string.
    pub fn name(&mut self, dotted: &str) -> Name {
        if let Some(&n) = self.dotted.get(dotted) {
            return n;
        }
        let n = dotted
            .split('.')
            .fold(Name::ANON, |n, c| self.name_str(n, c));
        self.dotted.insert(dotted.into(), n);
        n
    }
    pub fn name_part(&self, n: Name) -> &NamePart {
        &self.names.items[n.0 as usize]
    }
    pub fn show_name(&self, n: Name) -> String {
        match &self.names.items[n.0 as usize] {
            NamePart::Anon => "[anonymous]".into(),
            NamePart::Str(p, s) if *p == Name::ANON => s.to_string(),
            NamePart::Num(p, i) if *p == Name::ANON => i.to_string(),
            NamePart::Str(p, s) => format!("{}.{s}", self.show_name(*p)),
            NamePart::Num(p, i) => format!("{}.{i}", self.show_name(*p)),
        }
    }

    // Levels.

    pub fn level(&mut self, l: Level) -> LevelId {
        let param = match l {
            Level::Zero => false,
            Level::Param(_) => true,
            Level::Succ(a) => self.level_param[a.0 as usize],
            Level::Max(a, b) | Level::IMax(a, b) => {
                self.level_param[a.0 as usize] || self.level_param[b.0 as usize]
            }
        };
        let (i, new) = self.levels.intern(l);
        if new {
            self.level_param.push(param);
        }
        LevelId(i)
    }
    pub fn level_node(&self, l: LevelId) -> Level {
        self.levels.items[l.0 as usize]
    }
    pub fn zero(&self) -> LevelId {
        LevelId(0)
    }
    pub fn succ(&mut self, l: LevelId) -> LevelId {
        self.level(Level::Succ(l))
    }
    pub fn param(&mut self, n: Name) -> LevelId {
        self.level(Level::Param(n))
    }
    pub fn level_list(&mut self, ls: &[LevelId]) -> LevelsId {
        LevelsId(self.lists.intern(ls.into()).0)
    }
    pub fn levels(&self, ls: LevelsId) -> &[LevelId] {
        &self.lists.items[ls.0 as usize]
    }

    /// Replaces each parameter `names[i]` by `levels[i]`.
    pub fn inst_level(&mut self, l: LevelId, names: &[Name], levels: &[LevelId]) -> LevelId {
        if !self.level_param[l.0 as usize] {
            return l;
        }
        match self.level_node(l) {
            Level::Zero => l,
            Level::Succ(a) => {
                let a = self.inst_level(a, names, levels);
                self.succ(a)
            }
            Level::Max(a, b) => {
                let (a, b) = (
                    self.inst_level(a, names, levels),
                    self.inst_level(b, names, levels),
                );
                self.level(Level::Max(a, b))
            }
            Level::IMax(a, b) => {
                let (a, b) = (
                    self.inst_level(a, names, levels),
                    self.inst_level(b, names, levels),
                );
                self.level(Level::IMax(a, b))
            }
            Level::Param(n) => names.iter().position(|&m| m == n).map_or(l, |i| levels[i]),
        }
    }

    // Expressions.

    pub fn mk(&mut self, x: Expr) -> ExprId {
        let m = |s: &Store, e: ExprId| s.meta[e.0 as usize];
        let join = |a: Meta, b: Meta, under: u32| Meta {
            bvars: a.bvars.max(b.bvars.saturating_sub(under)),
            fvars: a.fvars.max(b.fvars),
            param: a.param || b.param,
        };
        let none = Meta {
            bvars: 0,
            fvars: 0,
            param: false,
        };
        let meta = match x {
            Expr::BVar(i) => Meta {
                bvars: i + 1,
                ..none
            },
            Expr::FVar(i) => Meta {
                fvars: i + 1,
                ..none
            },
            Expr::Sort(l) => Meta {
                param: self.level_param[l.0 as usize],
                ..none
            },
            Expr::Const(_, ls) => Meta {
                param: self
                    .levels(ls)
                    .iter()
                    .any(|l| self.level_param[l.0 as usize]),
                ..none
            },
            Expr::App(f, a) => join(m(self, f), m(self, a), 0),
            Expr::Lam(t, b) | Expr::Pi(t, b) => join(m(self, t), m(self, b), 1),
            Expr::Let(t, v, b) => join(join(m(self, t), m(self, v), 0), m(self, b), 1),
            Expr::Nat(_) | Expr::Str(_) => none,
            Expr::Proj(_, _, e) => m(self, e),
        };
        let (i, new) = self.exprs.intern(x);
        if new {
            self.meta.push(meta);
        }
        ExprId(i)
    }
    pub fn node(&self, e: ExprId) -> Expr {
        self.exprs.items[e.0 as usize]
    }
    /// One more than the largest loose bound variable of `e`; 0 when closed.
    pub fn bvars(&self, e: ExprId) -> u32 {
        self.meta[e.0 as usize].bvars
    }
    pub fn has_fvar(&self, e: ExprId) -> bool {
        self.meta[e.0 as usize].fvars > 0
    }
    pub fn has_param(&self, e: ExprId) -> bool {
        self.meta[e.0 as usize].param
    }
    pub fn nat_lit(&mut self, n: BigUint) -> ExprId {
        let i = self.nats.intern(n).0;
        self.mk(Expr::Nat(i))
    }
    pub fn nat_value(&self, i: u32) -> &BigUint {
        &self.nats.items[i as usize]
    }
    pub fn str_lit(&mut self, s: &str) -> ExprId {
        let i = self.strs.intern(s.into()).0;
        self.mk(Expr::Str(i))
    }
    pub fn str_value(&self, i: u32) -> &str {
        &self.strs.items[i as usize]
    }

    pub fn sort(&mut self, l: LevelId) -> ExprId {
        self.mk(Expr::Sort(l))
    }
    pub fn cnst(&mut self, n: Name, ls: &[LevelId]) -> ExprId {
        let ls = self.level_list(ls);
        self.mk(Expr::Const(n, ls))
    }
    pub fn bvar(&mut self, i: u32) -> ExprId {
        self.mk(Expr::BVar(i))
    }
    pub fn app(&mut self, f: ExprId, a: ExprId) -> ExprId {
        self.mk(Expr::App(f, a))
    }
    pub fn apps(&mut self, f: ExprId, args: &[ExprId]) -> ExprId {
        args.iter().fold(f, |f, &a| self.app(f, a))
    }
    pub fn pi(&mut self, d: ExprId, b: ExprId) -> ExprId {
        self.mk(Expr::Pi(d, b))
    }
    pub fn lam(&mut self, d: ExprId, b: ExprId) -> ExprId {
        self.mk(Expr::Lam(d, b))
    }
    /// The head of an application spine and its arguments in order.
    pub fn spine(&self, mut e: ExprId) -> (ExprId, Vec<ExprId>) {
        let mut args = Vec::new();
        while let Expr::App(f, a) = self.node(e) {
            args.push(a);
            e = f;
        }
        args.reverse();
        (e, args)
    }
    pub fn head(&self, mut e: ExprId) -> ExprId {
        while let Expr::App(f, _) = self.node(e) {
            e = f;
        }
        e
    }
    /// The constant at the head of `e`'s spine, with its levels.
    pub fn head_const(&self, e: ExprId) -> Option<(Name, LevelsId)> {
        match self.node(self.head(e)) {
            Expr::Const(n, ls) => Some((n, ls)),
            _ => None,
        }
    }

    pub fn mark(&self) -> Mark {
        Mark([
            self.levels.items.len(),
            self.lists.items.len(),
            self.exprs.items.len(),
            self.nats.items.len(),
            self.strs.items.len(),
        ])
    }
    /// Drops every level, expression and literal made after `m`. No id made
    /// after `m` may be held by the caller.
    pub fn release(&mut self, m: Mark) {
        let [l, ls, e, n, s] = m.0;
        self.levels.truncate(l);
        self.level_param.truncate(l);
        self.lists.truncate(ls);
        self.exprs.truncate(e);
        self.meta.truncate(e);
        give_back(&mut self.meta);
        self.nats.truncate(n);
        self.strs.truncate(s);
    }

    /// Rebuilds `e` bottom-up; `f` answers a node at a binder depth first.
    pub fn replace<F>(&mut self, e: ExprId, f: &mut F) -> ExprId
    where
        F: FnMut(&mut Store, ExprId, u32) -> Option<ExprId>,
    {
        let mut cache = self.caches.pop().unwrap_or_default();
        let r = self.replace_at(e, 0, f, &mut cache);
        // Clearing a map costs its capacity, not what it holds, so one large
        // replacement would slow every small one after it.
        const KEPT: usize = 1 << 10;
        if cache.capacity() <= KEPT {
            cache.clear();
            self.caches.push(cache);
        }
        r
    }

    fn replace_at<F>(&mut self, e: ExprId, d: u32, f: &mut F, cache: &mut Cache) -> ExprId
    where
        F: FnMut(&mut Store, ExprId, u32) -> Option<ExprId>,
    {
        if let Some(r) = f(self, e, d) {
            return r;
        }
        if let Some(&r) = cache.get(&(e, d)) {
            return r;
        }
        let x = self.node(e);
        let y = match x {
            Expr::App(a, b) => Expr::App(
                self.replace_at(a, d, f, cache),
                self.replace_at(b, d, f, cache),
            ),
            Expr::Lam(a, b) => Expr::Lam(
                self.replace_at(a, d, f, cache),
                self.replace_at(b, d + 1, f, cache),
            ),
            Expr::Pi(a, b) => Expr::Pi(
                self.replace_at(a, d, f, cache),
                self.replace_at(b, d + 1, f, cache),
            ),
            Expr::Let(t, v, b) => Expr::Let(
                self.replace_at(t, d, f, cache),
                self.replace_at(v, d, f, cache),
                self.replace_at(b, d + 1, f, cache),
            ),
            Expr::Proj(n, i, a) => Expr::Proj(n, i, self.replace_at(a, d, f, cache)),
            _ => x,
        };
        let r = if y == x { e } else { self.mk(y) };
        cache.insert((e, d), r);
        r
    }

    /// Replaces loose `BVar(j)` by `subst[n - 1 - j]`, so the last element is
    /// `BVar(0)`, and lowers the loose variables past `n` by `n`.
    pub fn instantiate(&mut self, e: ExprId, subst: &[ExprId]) -> ExprId {
        let n = subst.len() as u32;
        if n == 0 || self.bvars(e) == 0 {
            return e;
        }
        self.replace(e, &mut |s, x, d| {
            if s.bvars(x) <= d {
                return Some(x);
            }
            match s.node(x) {
                Expr::BVar(i) if i - d < n => Some(s.lift(subst[(n - 1 - (i - d)) as usize], d)),
                Expr::BVar(i) => Some(s.bvar(i - n)),
                _ => None,
            }
        })
    }

    /// Raises every loose bound variable of `e` by `by`.
    pub fn lift(&mut self, e: ExprId, by: u32) -> ExprId {
        if by == 0 || self.bvars(e) == 0 {
            return e;
        }
        self.replace(e, &mut |s, x, d| {
            if s.bvars(x) <= d {
                return Some(x);
            }
            match s.node(x) {
                Expr::BVar(i) => Some(s.bvar(i + by)),
                _ => None,
            }
        })
    }

    /// Replaces `FVar(fvars[i])` by the bound variable that `instantiate`
    /// would replace with it: the last of `fvars` becomes `BVar(0)`.
    pub fn abstract_fvars(&mut self, e: ExprId, fvars: &[u32]) -> ExprId {
        let n = fvars.len() as u32;
        let Some(&oldest) = fvars.iter().min() else {
            return e;
        };
        // A term that mentions only older variables mentions none of these,
        // and most of what a binder closes over is older than it.
        let older = |s: &Store, x: ExprId| s.meta[x.0 as usize].fvars <= oldest;
        if older(self, e) {
            return e;
        }
        self.replace(e, &mut |s, x, d| {
            if older(s, x) {
                return Some(x);
            }
            match s.node(x) {
                Expr::FVar(v) => Some(match fvars.iter().position(|&w| w == v) {
                    Some(p) => s.bvar(d + n - 1 - p as u32),
                    None => x,
                }),
                _ => None,
            }
        })
    }

    /// Replaces each level parameter `names[i]` by `levels[i]`.
    pub fn inst_params(&mut self, e: ExprId, names: &[Name], levels: &[LevelId]) -> ExprId {
        if names.is_empty() || !self.has_param(e) {
            return e;
        }
        self.replace(e, &mut |s, x, _| {
            if !s.has_param(x) {
                return Some(x);
            }
            match s.node(x) {
                Expr::Sort(l) => {
                    let l = s.inst_level(l, names, levels);
                    Some(s.sort(l))
                }
                Expr::Const(c, ls) => {
                    let ls: Vec<LevelId> = s.levels(ls).to_vec();
                    let ls: Vec<LevelId> =
                        ls.iter().map(|&l| s.inst_level(l, names, levels)).collect();
                    Some(s.cnst(c, &ls))
                }
                _ => None,
            }
        })
    }

    /// Whether `e` mentions its loose bound variable `i`.
    pub fn mentions_bvar(&self, e: ExprId, i: u32) -> bool {
        if self.bvars(e) <= i {
            return false;
        }
        match self.node(e) {
            Expr::BVar(j) => j == i,
            Expr::App(a, b) => self.mentions_bvar(a, i) || self.mentions_bvar(b, i),
            Expr::Lam(a, b) | Expr::Pi(a, b) => {
                self.mentions_bvar(a, i) || self.mentions_bvar(b, i + 1)
            }
            Expr::Let(t, v, b) => {
                self.mentions_bvar(t, i) || self.mentions_bvar(v, i) || self.mentions_bvar(b, i + 1)
            }
            Expr::Proj(_, _, a) => self.mentions_bvar(a, i),
            _ => false,
        }
    }

    /// Whether `e` mentions a constant `pred` accepts.
    pub fn mentions(&self, e: ExprId, pred: &dyn Fn(Name) -> bool) -> bool {
        let mut seen = FxSet::default();
        let mut todo = vec![e];
        while let Some(x) = todo.pop() {
            if !seen.insert(x) {
                continue;
            }
            match self.node(x) {
                Expr::Const(n, _) if pred(n) => return true,
                Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => todo.extend([a, b]),
                Expr::Let(t, v, b) => todo.extend([t, v, b]),
                Expr::Proj(_, _, a) => todo.push(a),
                _ => {}
            }
        }
        false
    }

    pub fn show_level(&self, l: LevelId) -> String {
        match self.level_node(l) {
            Level::Zero => "0".into(),
            Level::Succ(a) => format!("{}+1", self.show_level(a)),
            Level::Max(a, b) => format!("(max {} {})", self.show_level(a), self.show_level(b)),
            Level::IMax(a, b) => format!("(imax {} {})", self.show_level(a), self.show_level(b)),
            Level::Param(n) => self.show_name(n),
        }
    }

    /// Prints `e` with de Bruijn indices, cut at about 600 bytes.
    pub fn show(&self, e: ExprId) -> String {
        self.show_named(e, &|_| None)
    }

    /// [`Store::show`], with each subterm `named` answers printed as that name:
    /// a local by the name its source wrote, not its index.
    pub fn show_named(&self, e: ExprId, named: &dyn Fn(ExprId) -> Option<String>) -> String {
        let mut out = String::new();
        self.show_into(e, named, &mut out);
        if out.len() > 600 {
            let cut = (0..=600)
                .rev()
                .find(|&i| out.is_char_boundary(i))
                .unwrap_or(0);
            out.truncate(cut);
            out.push_str("...");
        }
        out
    }

    fn show_into(&self, e: ExprId, named: &dyn Fn(ExprId) -> Option<String>, out: &mut String) {
        if out.len() > 600 {
            return;
        }
        if let Some(n) = named(e) {
            out.push_str(&n);
            return;
        }
        match self.node(e) {
            Expr::BVar(i) => out.push_str(&format!("#{i}")),
            Expr::FVar(i) => out.push_str(&format!("x{i}")),
            Expr::Sort(l) => out.push_str(&format!("Sort {}", self.show_level(l))),
            Expr::Const(n, _) => out.push_str(&self.show_name(n)),
            Expr::App(f, a) => {
                out.push('(');
                self.show_into(f, named, out);
                out.push(' ');
                self.show_into(a, named, out);
                out.push(')');
            }
            Expr::Lam(t, b) | Expr::Pi(t, b) => {
                out.push_str(if matches!(self.node(e), Expr::Lam(..)) {
                    "(fun "
                } else {
                    "(forall "
                });
                self.show_into(t, named, out);
                out.push_str(", ");
                self.show_into(b, named, out);
                out.push(')');
            }
            Expr::Let(t, v, b) => {
                out.push_str("(let ");
                self.show_into(t, named, out);
                out.push_str(" := ");
                self.show_into(v, named, out);
                out.push_str("; ");
                self.show_into(b, named, out);
                out.push(')');
            }
            Expr::Nat(i) => out.push_str(&self.nat_value(i).to_string()),
            Expr::Str(i) => out.push_str(&format!("{:?}", self.str_value(i))),
            Expr::Proj(_, i, a) => {
                self.show_into(a, named, out);
                out.push_str(&format!(".{i}"));
            }
        }
    }
}
