//! Place projections: a `place` member yields a place inside its
//! receiver and is inlined at the access site, so the borrow never leaves the
//! caller's frame. [`Expansions::site`] expands `a[i]` (a call to [`AT`]) and
//! [`Expansions::store_index`] expands `a[i] = v`; a builtin container keeps
//! its own nodes and lowers to [`ELEM`], the unspellable addressing primitive.
//! A shared [`Expansions`] expands each site once, because the checker, the
//! ownership passes and the lowering key side tables by node.

use crate::ast::{
    Arg, ArmBody, At, Block, Expr, Function, Id, ImplBlock, Name, NodeId, NodeMap, Numbering,
    Program, Step, Stmt, Turns, Type, TypeDecl,
};
use crate::types::{Bound, Decls, Impls};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// The element-place primitive `@slot(container, index)`: the element or the
/// key a built-in container's `nth` reads, in place. Unspellable; a projection
/// that returns `x.nth(i)` returns it ([`positions`]).
pub const ELEM: &str = "@slot";

/// The element-access dispatch `@at(container, index)` that `a[i]` and
/// `x.at(i)` parse to. Unspellable, so the checker can refuse a free `at(..)`
/// written in source. It dispatches to the method named `at`.
pub const AT: &str = "@at";

/// A field read or an element read rooted in a name: a place, not a value the
/// reader owns. A part of a call's result (`mk().q.s`) is none.
pub fn is_place_read(e: &Expr) -> bool {
    match e {
        Expr::Field { expr, .. } => is_place_read(expr),
        Expr::Call { name, args, .. } => {
            (name == AT || name == ELEM) && args.len() == 2 && is_place_read(&args[0])
        }
        Expr::Var { .. } => true,
        _ => false,
    }
}

/// What the name of a temporary for an operand of a place starts with: an index,
/// or an argument of an inlined projection. Such a `let` reads the name or the
/// place it is given, as a call's `read` parameter does.
pub const OPERAND: &str = "@p";

/// One access site's lowering: statements to run first, then the place.
#[derive(Debug, Clone)]
pub struct Projection {
    /// The body's statements before the `yield`, substituted, run in the
    /// caller's frame.
    pub prologue: Vec<Stmt>,
    /// The yielded place, substituted: a variable, a field of one, or
    /// [`ELEM`]. For a `modify` projection it is also an `if` whose arms are
    /// such places ([`choice`]): a write runs in the arm that is taken.
    pub place: Expr,
}

/// What a `for` over a stream stands for ([`Expansions::pulled`]).
#[derive(Debug, Clone)]
pub struct Pulled {
    /// The loop.
    pub turns: Stmt,
    /// The loop with no body, for a walk that reads the body where the source has it.
    pub shell: Stmt,
}

/// The condition and the two arms of a place an `if` picks.
pub fn choice(e: &Expr) -> Option<(&Expr, [&Expr; 2])> {
    match e {
        Expr::IfExpr {
            cond,
            then_branch,
            else_branch: Some(els),
            ..
        } => Some((cond, [then_branch, els])),
        _ => None,
    }
}

/// Each place `e` may be: the arms of an `if`, nested ones too, or `e`.
pub fn arms(e: &Expr) -> Vec<&Expr> {
    match choice(e) {
        Some((_, [a, b])) => [arms(a), arms(b)].concat(),
        None => vec![e],
    }
}

/// Whether `ty` indexes through the seeded row rather than a user `impl`:
/// std/types/builtins implements `Index` for it. It allocates nothing, because
/// every `a[i]` asks it.
pub fn is_builtin_container(ty: &Type) -> bool {
    *ty == Type::Err || crate::prelude::keyed(crate::prelude::Role::Index, ty).is_some()
}

/// The projection expansions of one compile: one tree per access site, which
/// the checker, the ownership passes, the lowering and the emitter all walk.
/// [`crate::loader::LoadOptions`] carries it and the loader stamps it on the
/// program it links. A generator's load gets a table of its own, because a
/// generator program's node ids repeat its importer's. Trees are leaked,
/// because passes key side tables by their node ids.
///
/// A tree's ids and temporary names derive from its site. It is numbered in
/// the site's [`NodeId::expansion_unit`], after the trees made there before
/// it. One thread types a unit's body, in the body's order, so the ids do not
/// depend on the thread count. The lowering's walks and the placer's parallel
/// builds only read trees: they run under [`Expansions::seal`]. An unshared
/// table ([`Expansions::default`], the editor's) keeps no tree: each ask
/// builds one, [`Expansions::schema`] answers none, and the lowering inlines
/// no site.
#[derive(Default)]
pub struct Expansions {
    shared: bool,
    tables: std::sync::RwLock<Tables>,
    /// Whether some projection picks its place by an `if`.
    picks: std::sync::atomic::AtomicBool,
}

impl Expansions {
    /// A table that keeps every tree for the later asks, as a compile needs.
    pub fn shared() -> std::sync::Arc<Expansions> {
        std::sync::Arc::new(Expansions {
            shared: true,
            ..Default::default()
        })
    }

    /// An empty table that keeps its trees if this one does. The trees are keyed by node,
    /// so a table that two programs use answers one with a tree of the other.
    pub fn another(&self) -> std::sync::Arc<Expansions> {
        match self.shared {
            true => Expansions::shared(),
            false => Default::default(),
        }
    }

    /// Whether this table keeps its trees ([`Expansions::shared`]).
    pub fn is_shared(&self) -> bool {
        self.shared
    }

    /// Whether any place a call writes may be one of two, so a program with none asks
    /// no call which of its arguments picks.
    pub fn picks(&self) -> bool {
        self.picks.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the table holds the place of an array literal ([`Expansions::from_items`]).
    pub fn has_arrays(&self) -> bool {
        !self.read().arrays.is_empty()
    }

    /// Forbids making a tree until the guard drops, for a section that builds
    /// bodies on many threads: there a tree's ids would depend on the thread
    /// order, so a site typing did not expand is an error instead. An unshared
    /// table stays open: each ask builds a tree of its own, and no pass
    /// lowers through one, so its ids reach no output.
    pub fn seal(&self) -> Sealed<'_> {
        let was = std::mem::replace(&mut self.write().sealed, self.shared);
        Sealed { table: self, was }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Tables> {
        self.tables
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Tables> {
        self.tables
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Unseals what [`Expansions::seal`] sealed when it drops.
pub struct Sealed<'a> {
    table: &'a Expansions,
    was: bool,
}

impl Drop for Sealed<'_> {
    fn drop(&mut self) {
        self.table.write().sealed = self.was;
    }
}

/// Every program's table answers alike: a program's `Debug` text keys the
/// generator engine's artifacts, and its equality compares source.
impl std::fmt::Debug for Expansions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Expansions")
    }
}

impl PartialEq for Expansions {
    fn eq(&self, _: &Expansions) -> bool {
        true
    }
}

/// An access site: its anchor node, receiver type key, member name. A node
/// names one site because each program has a table of its own.
type Key = (NodeId, String, String);

#[derive(Default)]
struct Tables {
    sites: HashMap<Key, &'static Projection>,
    optional: HashMap<Key, &'static OptionalProjection>,
    /// Store expansions, keyed by the index node: `a[i] = v` has no receiver
    /// node, only the temporary [`Expansions::store_index`] synthesizes.
    stores: NodeMap<&'static Block>,
    /// The `Schema` literal each `schemaOf<T>()` node stands for, keyed by
    /// the call node. See [`Expansions::schema`].
    schemas: NodeMap<&'static Expr>,
    /// The calls each array literal of a type with a `FromItems` impl stands
    /// for, one per type it was expected as. See [`Expansions::from_items`].
    arrays: NodeMap<Vec<(Type, &'static Expr)>>,
    /// The loop each `for` over a stream stands for, keyed by its node. See
    /// [`Expansions::pulled`].
    pulls: NodeMap<&'static Pulled>,
    /// How many nodes each expansion unit holds.
    used: HashMap<u32, u32>,
    /// Whether [`Expansions::seal`] holds the table: no tree may be made.
    sealed: bool,
}

impl Tables {
    /// Builds a tree anchored at `anchor`, on `line`, and numbers it after
    /// the unit's earlier trees. `build` gets the tag that names the tree's
    /// temporaries, unique in the unit because it names the tree's first node.
    ///
    /// # Errors
    ///
    /// While the table is sealed ([`Expansions::seal`]): two threads that
    /// expand sites of one unit would number them in the order they run. Typing
    /// expands every site of a body it accepts, so the site is in a refused one.
    fn expand<T>(
        &mut self,
        anchor: NodeId,
        line: usize,
        build: impl FnOnce(&str) -> Result<T, String>,
        number: impl FnOnce(&mut T, &mut Numbering),
    ) -> Result<&'static T, String> {
        if self.sealed {
            return Err(format!(
                "line {line}: typing did not expand the projection site at node {anchor:?}"
            ));
        }
        let unit = anchor.expansion_unit();
        let used = self.used.get(&unit).copied().unwrap_or(0);
        let mut built = build(&format!("{}_{}", unit & !NodeId::EXPANDED, used + 1))?;
        let mut n = Numbering::resume(unit, used);
        number(&mut built, &mut n);
        self.used.insert(unit, n.used());
        Ok(Box::leak(Box::new(built)))
    }
}

/// Answers `key` from its table (`get`, `get_mut`), else builds it on `line`
/// through [`Tables::expand`] and keeps it when `ex` is shared.
fn memo<T>(
    ex: &Expansions,
    get: fn(&Tables) -> &HashMap<Key, &'static T>,
    get_mut: fn(&mut Tables) -> &mut HashMap<Key, &'static T>,
    key: Key,
    line: usize,
    build: impl FnOnce(&str) -> Result<T, String>,
    number: impl FnOnce(&mut T, &mut Numbering),
) -> Result<&'static T, String> {
    let hit = |t: &Tables| get(t).get(&key).copied();
    // A read lock first: after the checker, every ask is a hit.
    if let Some(tree) = hit(&ex.read()).filter(|_| ex.shared) {
        return Ok(tree);
    }
    let mut t = ex.write();
    if let Some(tree) = hit(&t).filter(|_| ex.shared) {
        return Ok(tree);
    }
    let tree = t.expand(key.0, line, build, number)?;
    if ex.shared {
        get_mut(&mut t).insert(key, tree);
    }
    Ok(tree)
}

/// The place `e` is a field or an element of.
fn inner(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Field { expr, .. } => Some(expr),
        Expr::Call { name, args, .. } if (name == AT || name == ELEM) && args.len() == 2 => {
            args.first()
        }
        _ => None,
    }
}

/// The operands of each `x[i]` step of the place `recv` a program wrote, the
/// last step first, with the number of steps after it.
fn indexed(recv: &Expr) -> impl Iterator<Item = (usize, &[Expr])> {
    (std::iter::successors(Some(recv), |e| inner(e)).enumerate()).filter_map(|(after, e)| match e {
        Expr::Call { name, args, .. } if name == AT && args.len() == 2 => Some((after, &args[..])),
        _ => None,
    })
}

impl Expansions {
    /// Returns the expansion an access site lowers through. `None` means the site keeps its
    /// own nodes: no user projection answers, the projection is optional
    /// ([`Expansions::optional_site`] expands it), or the seeded expansion is the identity.
    pub fn site(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        recv: Option<&Type>,
        method: &str,
        recv_expr: &Expr,
        args: &[Expr],
        line: usize,
    ) -> Result<Option<&'static Projection>, String> {
        let m = member(impls, decls, recv, method);
        self.site_at(recv_expr.id(), m, method, recv_expr, args, line)
    }

    /// The place the named part `field` of `recv`, a value of `ty`, is, expanded once for the
    /// node `anchor`.
    pub fn part(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        ty: &Type,
        field: &str,
        anchor: NodeId,
        recv: &Expr,
        line: usize,
    ) -> Option<&'static Expr> {
        let m = member_of(impls.part(ty, field, decls)?, ty)?;
        let p = self.site_at(anchor, Some(m), field, recv, &[], line);
        p.ok().flatten().map(|p| &p.place)
    }

    /// [`Expansions::site`] anchored at `anchor`, for a receiver the caller
    /// synthesized.
    #[allow(clippy::too_many_arguments)]
    fn site_at(
        &self,
        anchor: NodeId,
        m: Option<(String, Member)>,
        method: &str,
        recv_expr: &Expr,
        args: &[Expr],
        line: usize,
    ) -> Result<Option<&'static Projection>, String> {
        let Some((key, m)) = m.filter(|(_, m)| !is_optional(m.f)) else {
            return Ok(None);
        };
        // A store names its parts at one node, and each is as deep as its receiver.
        let deep = match m.of.as_ref().is_some_and(|(i, _)| i.holds_parts()) {
            true => format!(
                "{method}{}",
                std::iter::successors(Some(recv_expr), |e| inner(e)).count()
            ),
            false => method.to_string(),
        };
        memo(
            self,
            |t| &t.sites,
            |t| &mut t.sites,
            (anchor, key, deep),
            line,
            |tag| {
                let p = inline(&m, recv_expr, args, line, tag)?;
                if choice(&p.place).is_some() {
                    (self.picks).store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Ok(p)
            },
            |built, n| {
                built.prologue.iter_mut().for_each(|s| n.stmt(s));
                n.expr(&mut built.place);
            },
        )
        .map(Some)
    }

    /// [`Expansions::site`] for an optional projection. `Ok(None)` also
    /// covers a plain member, which the caller's own paths handle.
    pub fn optional_site(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        recv: Option<&Type>,
        method: &str,
        recv_expr: &Expr,
        args: &[Expr],
        line: usize,
    ) -> Result<Option<&'static OptionalProjection>, String> {
        let Some((key, m)) = member(impls, decls, recv, method).filter(|(_, m)| is_optional(m.f))
        else {
            return Ok(None);
        };
        memo(
            self,
            |t| &t.optional,
            |t| &mut t.optional,
            (recv_expr.id(), key, method.to_string()),
            line,
            |tag| optional_inline(&m, recv_expr, args, line, tag),
            |built, n| {
                built.prologue.iter_mut().for_each(|s| n.stmt(s));
                n.expr(&mut built.miss);
                built.hit.iter_mut().for_each(|s| n.stmt(s));
                n.expr(&mut built.place);
            },
        )
        .map(Some)
    }

    /// Returns the `Schema` literal `schemaOf<T>()` at `call` stands for,
    /// expanded once, so the checker types the nodes the lowering walks.
    /// `None` in an unshared table.
    pub fn schema(&self, call: &Expr, decl: &TypeDecl) -> Option<&'static Expr> {
        if !self.shared {
            return None;
        }
        let key = call.id();
        let found = |t: &Tables| t.schemas.get(&key).copied();
        if let Some(e) = found(&self.read()) {
            return Some(e);
        }
        let mut t = self.write();
        if let Some(e) = found(&t) {
            return Some(e);
        }
        let e = t
            .expand(
                key,
                call.line(),
                |_| Ok(crate::types::schema_struct_lit(decl)),
                |lit, n| n.expr(lit),
            )
            .ok()?;
        t.schemas.insert(key, e);
        Some(e)
    }

    /// Writes each kept tree of the expansion units `units` again through `f`, and each
    /// [`Expansions::pulled`] loop, which holds nodes of the source. A pass that rewrites the
    /// program's calls after the check meets those of the trees here. The nodes keep their ids.
    pub(crate) fn rewrite(
        &self,
        units: &std::collections::HashSet<u32>,
        mut f: impl FnMut(&mut Block),
    ) {
        fn put<T: Clone>(at: &mut &'static T, write: impl FnOnce(&mut T)) {
            let mut tree = (*at).clone();
            write(&mut tree);
            *at = Box::leak(Box::new(tree));
        }
        let stmts = |ss: &mut Vec<Stmt>, f: &mut dyn FnMut(&mut Block)| {
            let mut b = Block {
                id: Id::NEW,
                stmts: std::mem::take(ss),
            };
            f(&mut b);
            *ss = b.stmts;
        };
        let expr = |e: &mut Expr, f: &mut dyn FnMut(&mut Block)| {
            let mut one = vec![Stmt::expr(std::mem::replace(e, Expr::int(0)))];
            stmts(&mut one, f);
            if let Some(Stmt::Expr(back, _)) = one.pop() {
                *e = back;
            }
        };
        let mut t = self.write();
        if units.is_empty() && t.pulls.is_empty() {
            return;
        }
        let held = |anchor: &NodeId| units.contains(&anchor.expansion_unit());
        for (_, p) in t.sites.iter_mut().filter(|(k, _)| held(&k.0)) {
            put(p, |p| {
                stmts(&mut p.prologue, &mut f);
                expr(&mut p.place, &mut f);
            });
        }
        for (_, p) in t.optional.iter_mut().filter(|(k, _)| held(&k.0)) {
            put(p, |p| {
                stmts(&mut p.prologue, &mut f);
                expr(&mut p.miss, &mut f);
                stmts(&mut p.hit, &mut f);
                expr(&mut p.place, &mut f);
            });
        }
        for (_, b) in t.stores.iter_mut().filter(|(k, _)| held(k)) {
            put(b, &mut f);
        }
        for (_, s) in &mut t.pulls {
            put(s, |p| {
                for s in [&mut p.turns, &mut p.shell] {
                    let mut one = vec![s.clone()];
                    stmts(&mut one, &mut f);
                    if let Some(back) = one.pop() {
                        *s = back;
                    }
                }
            });
        }
        for (_, made) in t.arrays.iter_mut().filter(|(k, _)| held(k)) {
            for (_, e) in made {
                put(e, |e| expr(e, &mut f));
            }
        }
    }

    /// Returns the literal [`Expansions::schema`] expanded for `call`.
    pub fn schema_at(&self, call: &Expr) -> Option<&'static Expr> {
        self.read().schemas.get(&call.id()).copied()
    }

    /// Returns the call that builds the array literal `lit` as a value of the
    /// type `ty`: `fromItems([1, 2])` of its impl, `callee`, expanded once.
    /// Its argument is the literal as an `Array<Item, N>`, which owns no
    /// buffer. `args` are the type arguments of the impl that `ty` fixes.
    /// A body can be checked twice, and each check names an open parameter
    /// apart, so the table holds `ty` with the parameters as written.
    pub fn from_items(
        &self,
        lit: &Expr,
        ty: &Type,
        callee: String,
        args: Vec<Arg>,
    ) -> &'static Expr {
        let ty = (crate::types::written_params(ty)).map_or(Cow::Borrowed(ty), Cow::Owned);
        let known = |t: &Tables| {
            let made = t.arrays.get(&lit.id())?;
            made.iter().find(|(of, _)| *of == *ty).map(|(_, e)| *e)
        };
        if let Some(e) = known(&self.read()) {
            return e;
        }
        let build = |_: &str| {
            Ok(Expr::Call {
                id: Id::of(lit.id()),
                form: crate::ast::CallForm::Plain,
                given: crate::ast::Given::InOrder,
                mark: crate::ast::Mark::Plain,
                name: callee.into(),
                args: vec![lit.clone()],
                type_args: args,
                line: lit.line(),
            })
        };
        let mut t = self.write();
        let e = t
            .expand(lit.id(), lit.line(), build, |e, n| n.expr(e))
            .expect("a call is built from its literal alone");
        if self.shared {
            t.arrays
                .entry(lit.id())
                .or_default()
                .push((ty.into_owned(), e));
        }
        e
    }

    /// Returns the call [`Expansions::from_items`] expanded for `lit` as `ty`.
    /// An instance of a generic body has `ty` at its own arguments, so the
    /// last call of that head answers where none has the type itself.
    pub fn from_items_at(&self, lit: &Expr, ty: &Type) -> Option<&'static Expr> {
        let t = self.read();
        let made = t.arrays.get(&lit.id())?;
        let head = |t: &Type| crate::types::decl_name(t).map(str::to_string);
        (made.iter().find(|(of, _)| of == ty))
            .or_else(|| made.iter().rev().find(|(of, _)| head(of) == head(ty)))
            .map(|(_, e)| *e)
    }

    /// Returns the statements a store through a user `place atSet` lowers as:
    /// the prologue, then the store into the place `atSet` yields. The
    /// receiver is the place `name prefix..`, of type `aty`; `index` is the
    /// projected step's key, `rest` the steps after it up to the store's
    /// leaf, empty for `a[i] = v`. `None` is the seeded row, which the
    /// caller's element path writes.
    #[allow(clippy::too_many_arguments)]
    pub fn store_index(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        name: &str,
        prefix: &[Step],
        index: &Expr,
        rest: &[Step],
        value: &Expr,
        aty: &Type,
    ) -> Result<Option<&'static Block>, String> {
        if let Some(b) = self.stored(index) {
            return Ok(Some(b));
        }
        let line = index.line();
        // A projection can read `self` more than once, so each receiver index
        // that is not a literal or a name runs once, in place order, before it.
        let mut temps = Vec::new();
        let recv = prefix
            .iter()
            .fold(Expr::var(name, line), |e, step| match step {
                Step::Field(f, _) => Expr::field(e, f.as_str(), line),
                Step::Index(i @ (Expr::Int(..) | Expr::Var { .. })) => {
                    Expr::call(AT, vec![e, i.clone()], line)
                }
                Step::Index(i) => {
                    let tmp = format!("@r{}.{}", i.id().unit(), i.id().local());
                    temps.push(Stmt::let_(tmp.clone(), i.clone(), line));
                    Expr::call(AT, vec![e, Expr::var(tmp, line)], line)
                }
            });
        let m = member(impls, decls, Some(aty), "atSet");
        let args = std::slice::from_ref(index);
        let Some(p) = self.site_at(index.id(), m, "atSet", &recv, args, line)? else {
            return Ok(None);
        };
        let mut before = p.prologue.clone();
        // Each arm of a picked place stores the one scalar.
        let held = (choice(&p.place).is_some() && rest.is_empty())
            .then(|| member(impls, decls, Some(aty), "atSet")?.1.gives())
            .flatten()
            .filter(|t| t.is_scalar() && !t.is_string() && !is_plain(value))
            .map(|ty| {
                let tmp = format!("{HELD}{}.{}", index.id().unit(), index.id().local());
                let mut held = Stmt::let_(tmp.clone(), value.clone(), line);
                if let Stmt::Let { ty: t, .. } = &mut held {
                    *t = Some(ty);
                }
                before.push(held);
                Expr::var(tmp, line)
            });
        let value = held.as_ref().unwrap_or(value);
        let Some(store) = stored_at(&p.place, rest, value, line) else {
            return Err(format!(
                "line {line}: `{name}[..] = v` goes through an `atSet` projection whose \
                  result has no address \u{2014} a call result or a temporary. A projection \
                  returns a place: a binding, a field of one, or an element of one"
            ));
        };
        let mut out = temps;
        out.append(&mut before);
        out.push(store);
        let mut t = self.write();
        let blk = t.expand(
            index.id(),
            line,
            |_| {
                Ok(Block {
                    id: Id::NEW,
                    stmts: out,
                })
            },
            |b, n| n.block(b),
        )?;
        if self.shared {
            t.stores.insert(index.id(), blk);
        }
        Ok(Some(blk))
    }

    /// Returns the `atSet` expansion a removal's receiver `recv` lowers through, and
    /// the number of path steps after the projected one. The projected step is the
    /// last one that indexes a user container; the expansion's place, with those
    /// steps appended, is the place the removal shrinks. `ty` answers the type of a
    /// sub-expression of `recv`. `None` means every step is a builtin container's.
    pub fn modify_site(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        recv: &Expr,
        ty: impl Fn(&Expr) -> Option<Type>,
        line: usize,
    ) -> Result<Option<(usize, &'static Projection)>, String> {
        for (after, args) in indexed(recv) {
            if let Some(t) = ty(&args[0]) {
                let site =
                    self.site(impls, decls, Some(&t), "atSet", &args[0], &args[1..], line)?;
                if let Some(p) = site {
                    return Ok(Some((after, p)));
                }
            }
        }
        Ok(None)
    }

    /// The expansion [`Expansions::modify_site`] made for `recv`, if any: a
    /// reader that does not know whether a call writes its argument `recv`
    /// makes none.
    pub fn modified(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        recv: &Expr,
        ty: impl Fn(&Expr) -> Option<Type>,
    ) -> Option<&'static Projection> {
        indexed(recv).find_map(|(_, args)| {
            let (key, _) = member(impls, decls, Some(&ty(&args[0])?), "atSet")?;
            let at = (args[0].id(), key, "atSet".to_string());
            self.read().sites.get(&at).copied()
        })
    }

    /// Returns the store expansion the checker built for `index`, for a reader
    /// that has the statement but not the receiver's type.
    pub fn stored(&self, index: &Expr) -> Option<&'static Block> {
        self.read().stores.get(&index.id()).copied()
    }

    /// Returns the position in the store's path (`base` then `leaf`) of its
    /// projected step, and that step's expansion. The first element step with
    /// an expansion is the one.
    pub fn stored_step(&self, base: &[Step], leaf: &Step) -> Option<(usize, &'static Block)> {
        base.iter()
            .chain([leaf])
            .enumerate()
            .find_map(|(k, s)| match s {
                Step::Index(i) => self.stored(i).map(|b| (k, b)),
                Step::Field(..) => None,
            })
    }

    /// Returns the loop that `for var in iter { body }` at `at` stands for where `iter` is a
    /// stream, expanded once:
    ///
    /// ```text
    /// while true { match Stream.next(iter) { Some(var) => body, _ => break } }
    /// ```
    ///
    /// A place the program names is changed where it lies. Any other `iter`, and one after
    /// `consume`, is a variable of the loop, `let mut` [`FOR_RECV`], which ends with it. `body`
    /// keeps its ids, so a reader of the source's loop and one of this loop meet the same nodes.
    pub fn pulled(&self, at: &Stmt) -> Result<Option<&'static Pulled>, String> {
        let Stmt::ForIn {
            id,
            var,
            col,
            iter,
            body,
            line,
            turns,
            awaits,
        } = at
        else {
            return Ok(None);
        };
        if let Some(p) = self.pulled_at(at) {
            return Ok(Some(p));
        }
        // `turns` gets its body once `shell` has its ids.
        let build = |_: &str| {
            use crate::ast::{Binder, CallForm, Mark};
            use crate::prelude::Role::Stream;
            let held = match turns {
                Turns::Consume => Some(Expr::Consume {
                    place: Box::new(iter.clone()),
                    line: *line,
                    id: Id::NEW,
                }),
                _ => (crate::parser::place_steps(iter).is_none()).then(|| iter.clone()),
            };
            let recv = match &held {
                Some(_) => Expr::var(FOR_RECV, *line),
                None => iter.clone(),
            };
            let mut next = Expr::call(Stream.member(0), vec![recv], *line);
            if let Expr::Call { form, mark, .. } = &mut next {
                *form = CallForm::Protocol(Stream.name().into());
                *mark = match awaits {
                    true => Mark::Await,
                    false => Mark::Plain,
                };
            }
            let name = Binder {
                line: *line,
                col: *col,
                ..Binder::synthetic(var)
            };
            let some = crate::patterns::Written::Flat("Some".into(), vec![name], Id::NEW);
            let block = |stmts| Block { id: Id::NEW, stmts };
            let stop = block(vec![Stmt::Break {
                id: Id::NEW,
                line: *line,
            }]);
            let turn =
                crate::parser::if_let(some, next, (block(vec![]), 0), (stop, 0), *line, &mut 0);
            let walk = Stmt::While {
                id: Id::NEW,
                cond: Expr::Bool(true, Id::NEW),
                invariant: None,
                body: block(vec![turn]),
                line: *line,
            };
            let Some(held) = held else {
                return Ok(Pulled {
                    turns: walk.clone(),
                    shell: walk,
                });
            };
            let mut held = Stmt::let_(FOR_RECV, held, *line);
            if let Stmt::Let { mutable, .. } = &mut held {
                *mutable = true;
            }
            let walk = Stmt::If {
                id: Id::NEW,
                cond: Expr::Bool(true, Id::NEW),
                then_block: block(vec![held, walk]),
                else_block: None,
                line: *line,
            };
            Ok(Pulled {
                turns: walk.clone(),
                shell: walk,
            })
        };
        let mut t = self.write();
        let p = t.expand(id.0, *line, build, |p, n| {
            n.stmt(&mut p.shell);
            p.turns = p.shell.clone();
            if let Some(b) = turn_mut(&mut p.turns) {
                *b = body.clone();
            }
        })?;
        if self.shared {
            t.pulls.insert(id.0, p);
        }
        Ok(Some(p))
    }

    /// The loop [`Expansions::pulled`] expanded for the `for` at `at`; `None` where the check
    /// found no stream there.
    pub fn pulled_at(&self, at: &Stmt) -> Option<&'static Pulled> {
        self.read().pulls.get(&at.id()).copied()
    }

    /// Returns the element read of `for x in iter` over a user container: its
    /// `place nth` at [`FOR_RECV`] and [`FOR_INDEX`], expanded once per loop
    /// like [`Expansions::site`]. The loop is the index walk every container
    /// takes; only this read is the container's own.
    pub fn for_element(
        &self,
        impls: &Impls,
        decls: &dyn Decls,
        ty: &Type,
        iter: &Expr,
        line: usize,
    ) -> Result<Option<&'static Projection>, String> {
        let var = |name: &str| Expr::Var {
            id: Id::of(iter.id()),
            name: name.to_string(),
            line,
        };
        let nth = crate::prelude::Role::Iterate.member(1);
        self.site(
            impls,
            decls,
            Some(ty),
            nth,
            &var(FOR_RECV),
            &[var(FOR_INDEX)],
            line,
        )
    }
}

/// The store of `value` at the steps `rest` below `place`. Where an `if` picks
/// the place, each arm stores into its own. `None` where a place has no address.
fn stored_at(place: &Expr, rest: &[Step], value: &Expr, line: usize) -> Option<Stmt> {
    if let Some((cond, [a, b])) = choice(place) {
        let arm = |p| {
            Some(Block {
                id: Id::NEW,
                stmts: vec![stored_at(p, rest, value, line)?],
            })
        };
        return Some(Stmt::If {
            id: Id::NEW,
            cond: cond.clone(),
            then_block: arm(a)?,
            else_block: Some(arm(b)?),
            line,
        });
    }
    let (_, root, path) = crate::parser::place_steps(place)?;
    let mut path: Vec<Step> = path.into_iter().map(At::to_step).collect();
    path.extend(rest.iter().cloned());
    let (value, id, name) = (value.clone(), Id::NEW, root.to_string());
    Some(match path.pop() {
        Some(leaf) => Stmt::Store {
            id,
            name,
            base: path,
            leaf,
            value,
            line,
        },
        None => Stmt::Assign {
            id,
            name,
            value,
            line,
        },
    })
}

/// The receiver's type key and its user projection named `method`; `None`
/// for a builtin container, which indexes through the seeded row.
fn member<'a>(
    impls: &'a Impls,
    decls: &dyn Decls,
    recv: Option<&Type>,
    method: &str,
) -> Option<(String, Member<'a>)> {
    member_of(impls.place(recv?, method, decls)?, recv?)
}

/// [`member`] of the projection `f` of `imp`.
fn member_of<'a>(
    (imp, f): (&'a ImplBlock, &'a Function),
    recv: &Type,
) -> Option<(String, Member<'a>)> {
    let key = crate::types::type_key(recv)?.into_owned();
    let recv = recv.clone();
    Some((
        key,
        Member {
            f,
            of: Some((imp, recv)),
        },
    ))
}

/// A projection and, where a site inlines it, its impl and the receiver's
/// type.
struct Member<'a> {
    f: &'a Function,
    of: Option<(&'a ImplBlock, Type)>,
}

/// The start of the name of a value bound before the arms that store it.
pub const HELD: &str = "@held";

/// A literal or a name: reading it twice costs and changes nothing.
fn is_plain(e: &Expr) -> bool {
    use Expr::{Bool, Float, Int, Var};
    matches!(e, Int(..) | Float(..) | Bool(..) | Var { .. })
}

impl Member<'_> {
    /// The type of the place it yields at the receiver.
    fn gives(&self) -> Option<Type> {
        let (imp, recv) = self.of.as_ref()?;
        let mut solved: HashMap<String, Bound> = HashMap::new();
        crate::types::solve_param(&imp.ty, recv, &mut solved);
        Some(crate::types::substitute(&self.f.ret, &solved))
    }

    /// Writes the impl's type parameters in `body` as what the receiver's type
    /// fixes them to, and gives `map` the value of each const parameter: the
    /// caller's names do not include them.
    fn fix(&self, body: &mut Block, map: &mut HashMap<String, Expr>, line: usize) {
        let Some((imp, recv)) = self.of.as_ref().filter(|(i, _)| !i.type_params.is_empty()) else {
            return;
        };
        let mut solved: HashMap<String, Bound> = HashMap::new();
        crate::types::solve_param(&imp.ty, recv, &mut solved);
        for p in &imp.type_params {
            let value = match solved.get(&p.name) {
                Some(Bound::Const(n)) => n.to_expr(line),
                Some(Bound::Bool(b)) => Expr::Bool(*b, Id::NEW),
                Some(Bound::Variant(_, v)) => Expr::var(v.clone(), line),
                _ => continue,
            };
            map.insert(p.name.clone(), value);
        }
        crate::ctor::each_type_in(body, &mut |t| *t = crate::types::substitute(t, &solved));
    }
}

/// Inlines `f` at an access site. The indices of the receiver and then the
/// arguments run once each, in that order, before the body. One that the order
/// cannot tell apart is substituted: it calls nothing, nothing after it does, and
/// the body uses it exactly once. Any other binds a temporary. So does the root of
/// a receiver that is a value, as in `make(4)[0]`: a place needs one to lie in.
fn inline(
    m: &Member,
    recv: &Expr,
    args: &[Expr],
    line: usize,
    tag: &str,
) -> Result<Projection, String> {
    let f = m.f;
    let (mut prologue, body) = substituted(m, recv, args, line, tag)?;
    let mut stmts = body;
    let Some(Stmt::Return {
        value: Some(place), ..
    }) = stmts.last()
    else {
        return Err(format!(
            "line {line}: projection `{}` has no exit \u{2014} a projection ends by \
             returning the place it names",
            f.name
        ));
    };
    let mut place = place.clone();
    stmts.pop();
    prologue.extend(stmts);
    // A read names the place the `if` picks, as a `let` of it does. A write
    // needs the place itself, so its site branches.
    let reads = (f.params.first()).is_none_or(|p| p.capability != crate::ast::Capability::Modify);
    if reads && choice(&place).is_some() {
        let tmp = format!("{OPERAND}{tag}.@@");
        prologue.push(Stmt::let_(tmp.clone(), place, line));
        place = Expr::var(tmp, line);
    }
    Ok(Projection { prologue, place })
}

/// Whether the named part `f` gives one place inside `self`, its only parameter, to change.
pub fn is_part(f: &Function) -> bool {
    let only = f.params.len() == 1 && f.params[0].capability == crate::ast::Capability::Modify;
    let body = f.body.written().filter(|_| only);
    body.is_some_and(|b| match b.stmts.as_slice() {
        [Stmt::Return { value: Some(e), .. }] => {
            let root = crate::parser::place_steps(e);
            root.is_some_and(|(_, n, at)| n == "self" && !at.is_empty())
                && count_uses(b, "self", false) == 1
        }
        _ => false,
    })
}

/// Renames the body's own bindings, substitutes the receiver and arguments,
/// and returns the argument-temporary prologue and the substituted statements.
fn substituted(
    m: &Member,
    recv: &Expr,
    args: &[Expr],
    line: usize,
    tag: &str,
) -> Result<(Vec<Stmt>, Vec<Stmt>), String> {
    let f = m.f;
    if args.len() + 1 != f.params.len() {
        return Err(format!(
            "line {line}: projection `{}` takes {} argument(s), got {}",
            f.name,
            f.params.len() - 1,
            args.len()
        ));
    }
    let mut body = f.body.written().expect("a projection is written").clone();
    // One tag per inline: the prologue lands in the caller's block, so
    // `s[j] = s[k]` would otherwise bind one name twice and read the wrong
    // element.
    // A `let n` inside a projection must not capture a caller's `n`, or be
    // captured by it.
    let mut rename: HashMap<String, String> = HashMap::new();
    collect_bindings(&body, tag, &mut rename);
    if !rename.is_empty() {
        rename_uses(&mut body, &rename);
        rename_bindings(&mut body, &rename);
    }

    let mut map: HashMap<String, Expr> = HashMap::new();
    m.fix(&mut body, &mut map, line);

    // A use under a lambda or a loop runs once per call or turn, so only an
    // eager use outside both counts as exactly once.
    let once = |name: &str| {
        count_uses(&body, name, true) == 1
            && count_uses(&body, name, false) == 1
            && !is_under_loop(&body, name)
    };
    let mut prologue = Vec::new();
    let mut place = recv.clone();
    let later = args.iter().any(calls);
    // A named part is one place, which the access is written as, so it has no prologue.
    let part = (m.of.as_ref()).is_some_and(|(i, _)| i.holds_parts());
    if !(part && once("self")) {
        settle(&mut place, once("self"), later, tag, line, &mut prologue);
    }
    map.insert("self".to_string(), place);
    for (i, (p, a)) in f.params[1..].iter().zip(args).enumerate() {
        if once(&p.name) && !args[i..].iter().any(calls) {
            map.insert(p.name.to_string(), a.clone());
        } else {
            let tmp = format!("{OPERAND}{tag}.{}", p.name);
            prologue.push(Stmt::let_(tmp.clone(), a.clone(), line));
            map.insert(p.name.to_string(), Expr::var(tmp, line));
        }
    }
    subst_block(&mut body, &map);
    Ok((prologue, body.stmts))
}

/// One optional access site's lowering: the prologue, a miss test,
/// statements that run only on a hit, and the place a hit reads. Its consumer
/// is always an `if let`, so no `Option` is built on either path.
#[derive(Debug, Clone)]
pub struct OptionalProjection {
    pub prologue: Vec<Stmt>,
    pub miss: Expr,
    pub hit: Vec<Stmt>,
    pub place: Expr,
}

/// Whether `e` calls anything, so running it may change what is read after it.
pub fn calls(e: &Expr) -> bool {
    let mut found = false;
    crate::ast::each_expr_in(e, &mut |e| {
        found |= matches!(e, Expr::Call { name, .. } if name != AT && name != ELEM);
        !found
    });
    found
}

/// Makes `e`, a receiver, a place that reads the same each time: a root that is
/// a value binds a temporary in `out`, and so does each index that calls
/// something, that runs before something that does (`later`), or that the body
/// would run more than `once`. A place keeps its root, which a `let` would copy.
fn settle(e: &mut Expr, once: bool, later: bool, tag: &str, line: usize, out: &mut Vec<Stmt>) {
    let bind = |e: &mut Expr, out: &mut Vec<Stmt>| {
        let tmp = format!("{OPERAND}{tag}.@{}", out.len());
        let value = std::mem::replace(e, Expr::var(tmp.clone(), line));
        out.push(Stmt::let_(tmp, value, line));
    };
    match e {
        Expr::Var { .. } => {}
        Expr::Field { expr, .. } => settle(expr, once, later, tag, line, out),
        Expr::Call { name, args, .. } if (name == AT || name == ELEM) && args.len() == 2 => {
            let later_or_here = later || calls(&args[1]);
            settle(&mut args[0], once, later_or_here, tag, line, out);
            let again = !once && !matches!(args[1], Expr::Var { .. });
            if !matches!(args[1], Expr::Int(..)) && (later_or_here || again) {
                bind(&mut args[1], out);
            }
        }
        _ => bind(e, out),
    }
}

/// Whether a projection member is the optional kind: it declares an `Option<T>`
/// result, and its body tests for a miss. The checker enforces the shape. A body
/// whose one `return` names a place that holds the `Option` (`return self.m[k]`)
/// is a projection like any other.
pub fn is_optional(f: &Function) -> bool {
    crate::types::option_payload(&f.ret).is_some()
        && f.body.written().is_none_or(|b| {
            b.stmts.iter().any(is_miss_return)
                || !matches!(b.stmts.last(), Some(Stmt::Return { value: Some(v), .. }) if place_root(v).is_some())
        })
}

/// [`inline`] for an optional projection: splits the body into the prologue,
/// the one `if <miss> { return None }`, the hit statements, and the trailing
/// `return Some(<place>)`. The checker (`check_places`) enforces the shape, so
/// a mismatch here is its defect and errs rather than mis-lowers.
fn optional_inline(
    m: &Member,
    recv: &Expr,
    args: &[Expr],
    line: usize,
    tag: &str,
) -> Result<OptionalProjection, String> {
    let f = m.f;
    let (mut prologue, mut stmts) = substituted(m, recv, args, line, tag)?;
    let bad = || {
        format!(
            "line {line}: optional projection `{}` must end with \
             `if <miss> {{ return None }}` then `return Some(<place>)`",
            f.name
        )
    };
    let Some(Stmt::Return { value: Some(v), .. }) = stmts.last() else {
        return Err(bad());
    };
    let Expr::Call { name, args: sa, .. } = v else {
        return Err(bad());
    };
    if name != crate::sums::option().success() || sa.len() != 1 {
        return Err(bad());
    }
    let place = sa[0].clone();
    stmts.pop();
    let Some(at) = stmts.iter().position(is_miss_return) else {
        return Err(bad());
    };
    let Some(Stmt::If { cond, .. }) = stmts.get(at) else {
        unreachable!("positioned just above");
    };
    let miss = cond.clone();
    let hit: Vec<Stmt> = stmts.split_off(at + 1);
    stmts.pop();
    prologue.extend(stmts);
    Ok(OptionalProjection {
        prologue,
        miss,
        hit,
        place,
    })
}

/// Whether `s` is the optional shape's miss exit: `if <cond> { return None }`
/// with no `else`.
pub fn is_miss_return(s: &Stmt) -> bool {
    let Stmt::If {
        then_block,
        else_block: None,
        ..
    } = s
    else {
        return false;
    };
    then_block.stmts.len() == 1
        && matches!(
            &then_block.stmts[0],
            Stmt::Return { value: Some(Expr::Var { name, .. }), .. }
                if name == crate::sums::option().failure()
        )
}

/// The receiver and the counter a `for` over a user container binds for its
/// element read ([`for_element`]). Unspellable, so no source name collides.
pub const FOR_RECV: &str = "@i.c";
pub const FOR_INDEX: &str = "@i.i";

/// The block that runs for each value in a loop [`Expansions::pulled`] built.
fn turn_mut(walk: &mut Stmt) -> Option<&mut Block> {
    let body = match walk {
        Stmt::If { then_block, .. } => return turn_mut(then_block.stmts.last_mut()?),
        Stmt::While { body, .. } => body,
        _ => return None,
    };
    let Stmt::Expr(Expr::Match { arms, .. }, _) = body.stmts.first_mut()? else {
        return None;
    };
    match &mut arms.first_mut()?.body {
        ArmBody::Block(b) => Some(b),
        ArmBody::Expr(_) => None,
    }
}

/// Maps every binding a projection body introduces to an unspellable name.
/// Lambda parameters and pattern binders count: [`subst_block`] walks through
/// lambdas, so an unrenamed `|i| i + 1` would have its `i` substituted.
fn collect_bindings(b: &Block, tag: &str, out: &mut HashMap<String, String>) {
    crate::ast::each_binding(b, &mut |n| {
        out.insert(n.to_string(), format!("@b{tag}.{n}"));
    });
}

/// Renames each read and store of a name through `map` where a binding of the
/// body holds the name, so a parameter of the same spelling keeps its name.
/// Runs before [`rename_bindings`], whose scopes it reads by the old names.
fn rename_uses(b: &mut Block, map: &HashMap<String, String>) {
    crate::body_scope_descent!(UseVisit, use_block, use_stmt, use_expr, mut);

    struct Uses<'a>(&'a HashMap<String, String>);

    impl Uses<'_> {
        fn put(&self, n: &mut String, locals: &std::collections::HashSet<String>) {
            if !locals.contains(n.as_str()) {
                return;
            }
            if let Some(r) = self.0.get(n.as_str()) {
                *n = r.clone();
            }
        }
    }

    impl UseVisit for Uses<'_> {
        fn stmt(&mut self, s: &mut Stmt, locals: &std::collections::HashSet<String>) {
            match s {
                Stmt::Assign { name, .. } | Stmt::Store { name, .. } | Stmt::Drop { name, .. } => {
                    self.put(name, locals)
                }
                _ => {}
            }
        }

        fn expr(&mut self, e: &mut Expr, locals: &std::collections::HashSet<String>) -> bool {
            if let Expr::Var { name, .. } = e {
                self.put(name, locals);
            }
            true
        }
    }

    use_block(b, &mut std::collections::HashSet::new(), &mut Uses(map));
}

/// Renames the declaration side of each binding through `map`; [`rename_uses`]
/// renames the uses.
fn rename_bindings(b: &mut Block, map: &HashMap<String, String>) {
    crate::body_scope_descent!(RenameVisit, ren_block, ren_stmt, ren_expr, mut);

    /// A name the map does not hold (module state) is left alone.
    struct Rename<'a>(&'a HashMap<String, String>);

    impl Rename<'_> {
        fn put(&self, n: &mut String) {
            if let Some(r) = self.0.get(n.as_str()) {
                *n = r.clone();
            }
        }
    }

    impl RenameVisit for Rename<'_> {
        // `collect_bindings` already tagged every name, so no scope is needed.
        const SCOPED: bool = false;

        fn stmt(&mut self, s: &mut Stmt, _: &std::collections::HashSet<String>) {
            match s {
                Stmt::Let { name, .. } => self.put(name),
                Stmt::ForIn { var, .. } => self.put(var),
                _ => {}
            }
        }

        fn expr(&mut self, e: &mut Expr, _: &std::collections::HashSet<String>) -> bool {
            if let Expr::Lambda { params, .. } = e {
                for p in params.iter_mut() {
                    self.put(&mut p.binder.name);
                }
            }
            true
        }

        fn arm(
            &mut self,
            a: &mut crate::ast::MatchArm,
            _: usize,
            _: &std::collections::HashSet<String>,
        ) {
            for (b, of) in &mut a.alias {
                self.put(&mut b.name);
                self.put(of);
            }
            for n in a.pattern.binders_mut() {
                self.put(&mut n.name);
            }
        }
    }

    ren_block(b, &mut std::collections::HashSet::new(), &mut Rename(map));
}

/// How many times `name` is read in `b`; a read in a lambda body counts only
/// when `through_lambdas` is set.
fn count_uses(b: &Block, name: &str, through_lambdas: bool) -> usize {
    let mut n = 0;
    crate::ast::each_expr(b, &mut |e| {
        match e {
            Expr::Var { name: v, .. } => n += usize::from(v == name),
            Expr::Lambda { .. } => return through_lambdas,
            _ => {}
        }
        true
    });
    n
}

/// Whether `name` is read inside a loop body.
fn is_under_loop(b: &Block, name: &str) -> bool {
    b.stmts.iter().any(|s| match s {
        Stmt::While { body, .. } | Stmt::ForIn { body, .. } => count_uses(body, name, true) > 0,
        _ => crate::ast::sub_blocks(s)
            .into_iter()
            .any(|b| is_under_loop(b, name)),
    })
}

fn subst_block(b: &mut Block, map: &HashMap<String, Expr>) {
    let mut f = |e: &mut Expr| {
        if let Expr::Var { name, .. } = e {
            if let Some(r) = map.get(name) {
                *e = r.clone();
            }
        }
    };
    walk_block(b, &mut f);
    crate::body_scope_descent!(StoreVisit, into_block, into_stmt, into_expr, mut);

    /// A store's root is a name of the statement, not an expression.
    struct Into<'a>(&'a HashMap<String, Expr>);

    impl StoreVisit for Into<'_> {
        const SCOPED: bool = false;
        fn stmt(&mut self, s: &mut Stmt, _: &std::collections::HashSet<String>) {
            if let Stmt::Assign { name, .. } | Stmt::Store { name, .. } = s {
                if let Some((_, root, steps)) =
                    (self.0.get(name)).and_then(crate::parser::place_steps)
                {
                    reroot(s, root, steps.into_iter().map(At::to_step));
                }
            }
        }
    }

    into_block(b, &mut std::collections::HashSet::new(), &mut Into(map));
}

/// Makes the store `s` write below the place `steps` name from `root`.
fn reroot(s: &mut Stmt, root: &str, steps: impl Iterator<Item = Step>) {
    match s {
        Stmt::Store { name, base, .. } => {
            *name = root.to_string();
            base.splice(..0, steps);
        }
        Stmt::Assign { name, .. } => {
            *name = root.to_string();
            let mut base: Vec<Step> = steps.collect();
            let Some(leaf) = base.pop() else { return };
            let Stmt::Assign {
                name, value, line, ..
            } = std::mem::replace(s, Stmt::expr(Expr::int(0)))
            else {
                unreachable!("matched just above")
            };
            *s = Stmt::Store {
                id: Id::NEW,
                name,
                base,
                leaf,
                value,
                line,
            };
        }
        _ => {}
    }
}

/// Applies `f` to every expression in `b`, each after its children, so a
/// substituted expression is never re-walked.
pub fn walk_block(b: &mut Block, f: &mut impl FnMut(&mut Expr)) {
    crate::body_scope_descent!(ExprVisit, expr_block, expr_stmt, expr_expr, mut);

    struct Innermost<'f, F: FnMut(&mut Expr)>(&'f mut F);

    impl<F: FnMut(&mut Expr)> ExprVisit for Innermost<'_, F> {
        const SCOPED: bool = false;
        fn after_expr(&mut self, e: &mut Expr, _: &std::collections::HashSet<String>) {
            (self.0)(e)
        }
    }

    expr_block(b, &mut std::collections::HashSet::new(), &mut Innermost(f));
}

/// [`walk_block`] over every expression a program holds: functions, impl
/// methods and `place` members (never in `Program::functions`), tests,
/// benches, module-state initializers and refinement predicates.
pub(crate) fn walk_program(program: &mut Program, f: &mut impl FnMut(&mut Expr)) {
    for fun in &mut program.functions {
        if let Some(b) = fun.body.written_mut() {
            walk_block(b, f);
        }
    }
    for imp in &mut program.impls {
        for m in imp.methods.iter_mut().chain(imp.places.iter_mut()) {
            if let Some(b) = m.body.written_mut() {
                walk_block(b, f);
            }
        }
    }
    for t in &mut program.tests {
        walk_block(&mut t.body, f);
    }
    for b in &mut program.benches {
        walk_block(&mut b.body, f);
    }
    for g in &mut program.globals {
        walk_bare(&mut g.init, f);
    }
    for t in &mut program.type_decls {
        if let Some(p) = &mut t.predicate {
            walk_bare(p, f);
        }
    }
}

/// [`walk_block`] over a bare expression.
pub fn walk_bare(e: &mut Expr, f: &mut impl FnMut(&mut Expr)) {
    let mut b = Block {
        id: Id::NEW,
        stmts: vec![Stmt::expr(std::mem::replace(e, Expr::int(0)))],
    };
    walk_block(&mut b, f);
    let Some(Stmt::Expr(back, _)) = b.stmts.pop() else {
        unreachable!("one statement in, one statement out")
    };
    *e = back;
}

/// Writes each `x.nth(i)` on the way to the place each projection of `p`
/// returns as [`ELEM`]: the check refuses one whose `x` has no built-in `nth`.
pub(crate) fn positions(p: &mut Program) {
    let nth = crate::prelude::Role::Iterate.member(1);
    for f in p.impls.iter_mut().flat_map(|i| &mut i.places) {
        let Some(Stmt::Return { value: Some(e), .. }) =
            f.body.written_mut().and_then(|b| b.stmts.last_mut())
        else {
            continue;
        };
        let mut left = vec![e];
        while let Some(at) = left.pop() {
            match at {
                Expr::IfExpr {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    left.push(then_branch);
                    left.extend(else_branch.as_deref_mut());
                }
                Expr::Field { expr, .. } => left.push(expr),
                Expr::Call { name, args, .. } if args.len() == 2 && (name == AT || name == nth) => {
                    if name == nth {
                        *name = ELEM.to_string();
                    }
                    left.push(&mut args[0]);
                }
                _ => {}
            }
        }
    }
}

/// The variable a place is rooted at, e.g. `self` for `self.data[i]`. `None`
/// when `e` has no address: a variable, and a field or element of a place, have
/// one.
pub fn place_root(e: &Expr) -> Option<String> {
    match e {
        Expr::Var { name, .. } => Some(name.clone()),
        Expr::Field { expr, .. } => place_root(expr),
        Expr::Call { name, args, .. } if (name == AT || name == ELEM) && args.len() == 2 => {
            place_root(&args[0])
        }
        _ => None,
    }
}

/// Whether `b` uses `?`. A projection may not: inlined, it has no frame to
/// return from.
pub fn has_try(b: &Block) -> bool {
    let mut found = false;
    crate::ast::each_expr(b, &mut |e| {
        found |= matches!(e, Expr::Try { .. });
        !found
    });
    found
}

/// Whether any impl declares a `place` member. Ask it before working to name a
/// receiver's type: the direct backend's type probe takes `&mut self`.
pub fn any(impls: &[ImplBlock]) -> bool {
    impls.iter().any(|i| !i.places.is_empty())
}

pub fn all(p: &Program) -> impl Iterator<Item = (&ImplBlock, &Function)> {
    p.impls
        .iter()
        .flat_map(|i| i.places.iter().map(move |f| (i, f)))
}

/// `@at`, or one of `places`, the program's user projection names
/// ([`crate::own::Ownership::place_names`]): an element read either way. A
/// name is an element read at every site, whatever the receiver: that only
/// widens a borrow verdict.
pub fn projection_call(name: &str, places: &HashSet<String>) -> bool {
    name == AT || places.contains(name)
}

/// Returns the place an element read looks into, as `(root name, quoted
/// path)`: `xs[i].key` is `("xs", "xs[i].key")`. [`crate::ast::place_path`]
/// answers `None` for these, because `xs[i]` is a call to `@at`.
pub fn element_path(e: &Expr, places: &HashSet<String>) -> Option<(String, String)> {
    match e {
        Expr::Call { name, args, .. } if projection_call(name, places) => {
            let a = args.first()?;
            let (root, path) = crate::ast::place_path(a).or_else(|| element_path(a, places))?;
            // Quoted as the reader wrote it: `xs[i]`, or `xs.name(..)`.
            if name == AT {
                Some((root, format!("{path}[{}]", index_text(args.get(1)))))
            } else {
                Some((root, format!("{path}.{name}(..)")))
            }
        }
        // A field of an element, `fs[0].key`, which `place_path` cannot reach.
        Expr::Field { expr, field, .. } => {
            let (root, path) = element_path(expr, places)?;
            Some((root, format!("{path}.{field}")))
        }
        _ => None,
    }
}

/// The place `root` followed by `steps` as the reader wrote it (`ps[0]`,
/// `r.xs`, `m[..]`), as a diagnostic quotes a place with no node of its own.
pub fn path_text(root: &str, steps: &[Step]) -> String {
    let mut text = root.to_string();
    for step in steps {
        match step {
            Step::Field(f, _) => text.push_str(&format!(".{f}")),
            Step::Index(i) => text.push_str(&format!("[{}]", index_text(Some(i)))),
        }
    }
    text
}

/// The container the last element step of `path` reads from (`b.xs` for
/// `b.xs[0]`), where `swapRemove` takes the element out. `path` itself where
/// it has no element step.
pub fn element_container(path: &str) -> &str {
    path.rfind('[').map_or(path, |i| &path[..i])
}

/// An index as the reader wrote it: a name or an integer, else `..`, where
/// `vyrn fix` refuses rather than guessing.
fn index_text(e: Option<&Expr>) -> String {
    match e {
        Some(Expr::Var { name, .. }) if !name.starts_with('@') => name.clone(),
        Some(Expr::Int(n, _)) => n.to_string(),
        _ => "..".to_string(),
    }
}

/// Returns the names a call can read as a user projection: `program`'s
/// projection names that no function has. The checker types `x.f(..)` as an
/// access only where no function is named `f`, so a function always wins.
pub fn place_names(program: &Program) -> HashSet<String> {
    let fns: HashSet<&str> = program.functions.iter().map(|f| f.name.as_str()).collect();
    (all(program).map(|(_, f)| &f.name))
        .filter(|n| !fns.contains(n.as_str()))
        .map(Name::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Program {
        crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()
    }

    #[test]
    fn a_projection_parses_and_is_not_a_function() {
        let p = parse(
            "type Ring = { data: Array<Int64> }\n\
             impl Index for Ring {\n\
                 fn at(read self, i: Int64) -> read Int64 { return self.data[i] }\n\
             }\n\
             fn main() { print(1) }\n",
        );
        assert_eq!(p.impls[0].places.len(), 1);
        assert_eq!(p.impls[0].methods.len(), 0);
        assert!(!p.functions.iter().any(|f| f.name.contains("__at")));
    }

    /// A ring with a user `at`, and the site `r[0]` on line 1.
    fn ring_site(ex: &Expansions) -> Result<Option<&'static Projection>, String> {
        let p = parse(
            "type Ring = { data: Array<Int64> }
             impl Index for Ring {
                 fn at(read self, i: Int64) -> read Int64 { return self.data[i] }
             }
             fn main() { print(1) }
",
        );
        let recv = Expr::var("r", 1);
        let ring = Type::Named("Ring".into());
        ex.site(
            &p.impls,
            &p.type_decls,
            Some(&ring),
            "at",
            &recv,
            &[Expr::int(0)],
            1,
        )
    }

    #[test]
    fn a_sealed_table_makes_no_tree() {
        let ex = Expansions::shared();
        let _sealed = ex.seal();
        assert!(ring_site(&ex).is_err());
    }

    #[test]
    fn a_sealed_table_answers_a_site_typing_expanded() {
        let ex = Expansions::shared();
        let typed = ring_site(&ex).unwrap().unwrap();
        let _sealed = ex.seal();
        assert!(std::ptr::eq(ring_site(&ex).unwrap().unwrap(), typed));
    }

    #[test]
    fn a_single_use_argument_substitutes_in_place() {
        let p = parse(
            "type Ring = { data: Array<Int64> }\n\
             impl Index for Ring {\n\
                 fn at(read self, i: Int64) -> read Int64 { return self.data[i] }\n\
             }\n\
             fn main() { print(1) }\n",
        );
        let (_, f) = p
            .impls
            .place(&Type::Named("Ring".into()), "at", &p.type_decls)
            .unwrap();
        let recv = Expr::var("r", 1);
        let idx = Expr::Binary {
            id: Id::NEW,
            op: crate::ast::BinOp::Add,
            lhs: Box::new(Expr::var("k", 1)),
            rhs: Box::new(Expr::int(1)),
            line: 1,
        };
        let pr = inline(
            &Member { f, of: None },
            &recv,
            std::slice::from_ref(&idx),
            1,
            "t",
        )
        .unwrap();
        assert!(pr.prologue.is_empty(), "no temp for a single use");
        let Expr::Call { name, args, .. } = &pr.place else {
            panic!("expected the yielded place to stay a call")
        };
        assert_eq!(name, "@at");
        assert!(matches!(&args[0], Expr::Field { field, .. } if field == "data"));
        assert_eq!(args[1], idx, "the index substituted in place");
    }

    #[test]
    fn an_argument_used_only_under_a_lambda_binds_a_temporary() {
        let p = parse(
            "type Ring = { data: Array<Int64> }\n\
             impl Index for Ring {\n\
                 fn at(read self, i: Int64) -> read Int64 {\n\
                     let g = k -> self.data[i]\n\
                     return g(0)\n\
                 }\n\
             }\n\
             fn main() { print(1) }\n",
        );
        let (_, f) = p
            .impls
            .place(&Type::Named("Ring".into()), "at", &p.type_decls)
            .unwrap();
        let pr = inline(
            &Member { f, of: None },
            &Expr::var("r", 5),
            &[Expr::var("side", 5)],
            5,
            "t",
        )
        .unwrap();
        assert!(
            pr.prologue
                .iter()
                .any(|s| matches!(s, Stmt::Let { name, .. } if name.starts_with("@p"))),
            "a lambda-lazy use must hoist the argument into a temporary: {:?}",
            pr.prologue
        );
    }

    #[test]
    fn a_builtin_container_expands_to_nothing() {
        let recv = Expr::var("a", 3);
        let args = [Expr::int(2)];
        let ex = Expansions::shared();
        for ty in [
            Type::array(Type::Int),
            Type::string(),
            Type::map(Type::string(), Type::Int),
        ] {
            for method in ["at", "atSet"] {
                assert!(
                    (ex.site(
                        &Impls::default(),
                        &Vec::<TypeDecl>::new(),
                        Some(&ty),
                        method,
                        &recv,
                        &args,
                        3
                    ))
                    .unwrap()
                    .is_none(),
                    "{ty} took an expansion at `{method}`"
                );
            }
        }
        assert!(ex
            .site(
                &Impls::default(),
                &Vec::<TypeDecl>::new(),
                None,
                "at",
                &recv,
                &args,
                3
            )
            .unwrap()
            .is_none());
    }

    #[test]
    fn iterate_needs_both_halves() {
        let p = parse(
            "type Ring = { data: Array<Int64> }\n\
             impl Iterate for Ring {\n\
                 fn size(self) -> Int64 { return self.data.length }\n\
             }\n\
             fn main() { print(1) }\n",
        );
        assert!(
            crate::types::iterate_impl(&p.impls, &Type::Named("Ring".into()), &p.type_decls)
                .is_none()
        );
    }

    #[test]
    fn a_prologue_binding_cannot_capture_a_caller_name() {
        let p = parse(
            "type Ring = { data: Array<Int64> }\n\
             impl Index for Ring {\n\
                 fn at(read self, i: Int64) -> read Int64 {\n\
                     let j = i * 2\n\
                     return self.data[j]\n\
                 }\n\
             }\n\
             fn main() { print(1) }\n",
        );
        let (_, f) = p
            .impls
            .place(&Type::Named("Ring".into()), "at", &p.type_decls)
            .unwrap();
        let pr = inline(
            &Member { f, of: None },
            &Expr::var("r", 1),
            &[Expr::int(3)],
            1,
            "t",
        )
        .unwrap();
        assert_eq!(pr.prologue.len(), 1);
        assert!(
            matches!(&pr.prologue[0], Stmt::Let { name, .. } if name.starts_with("@b") && name.ends_with(".j"))
        );
    }

    #[test]
    fn a_lambda_parameter_is_renamed_out_of_the_callers_namespace() {
        let p = parse(
            "type Ring = { data: Array<Int64> }\n\
             impl Index for Ring {\n\
                 fn at(read self, i: Int64) -> read Int64 {\n\
                     let g = i -> i + 1\n\
                     return self.data[g(0)]\n\
                 }\n\
             }\n\
             fn main() { print(1) }\n",
        );
        let (_, f) = p
            .impls
            .place(&Type::Named("Ring".into()), "at", &p.type_decls)
            .unwrap();
        let mut pr = inline(
            &Member { f, of: None },
            &Expr::var("r", 1),
            &[Expr::int(1)],
            1,
            "t",
        )
        .unwrap();
        // After renaming, `i` has no use outside the lambda, so the argument
        // binds a temporary.
        assert!(
            matches!(&pr.place, Expr::Call { name, .. } if name == "@at"),
            "the yielded place survived inlining"
        );
        assert!(
            pr.prologue.iter().any(
                |s| matches!(s, Stmt::Let { name, value: Expr::Int(1, _), .. } if name.starts_with("@p"))
            ),
            "the caller's argument binds a temporary, not a capture"
        );
        let mut seen_lambda = false;
        let mut prologue = Block {
            id: Id::NEW,
            stmts: std::mem::take(&mut pr.prologue),
        };
        {
            walk_block(&mut prologue, &mut |e: &mut Expr| match e {
                Expr::Lambda { params, body, .. } => {
                    seen_lambda = true;
                    assert_eq!(params.len(), 1);
                    assert!(
                        params[0].name.starts_with("@b"),
                        "binder renamed: {}",
                        params[0].name
                    );
                    if let crate::ast::LambdaBody::Expr(inner) = body {
                        assert!(
                            matches!(inner.as_ref(), Expr::Binary { .. }),
                            "the lambda body still computes from its own binder"
                        );
                    }
                }
                Expr::Var { name, .. } => {
                    assert!(name != "i", "a bare lambda-parameter use survived: {name}")
                }
                _ => {}
            });
        }
        pr.prologue = prologue.stmts;
        assert!(seen_lambda, "the lambda should have been walked");
    }
}
