//! The orders of `std/sorting`: `Asc`, `Desc`, `Then`, `Elem`, the `Order`
//! bound and `before`, which the compiler reads by their `std/sorting`
//! declarations, never by spelling, so a program that does not import them
//! may declare its own. An order predicate, such as `std/sorting`'s `sorted`,
//! is known by its signature alone ([`Names::pred`]).
//!
//! The loader records the linked names of those declarations ([`Names`]).
//! [`name`] then rewrites every written order into [`Type::Order`], its
//! normal form, and every `Elem<O>` into the element type, or into
//! [`Type::Elem`] where `O` is a type parameter. An [`Order`] is built only
//! by [`Order::asc`], [`Order::desc`] and [`Order::then`], so no other type
//! is an order.

use std::collections::HashMap;

use crate::ast::{Arg, Head, Program, Type};
use crate::rules::{rule, Rule};
use crate::types::Decls;

/// The `std/sorting` module, as an import names it.
pub const SPEC: &str = "std/sorting";

/// The builtin `before`'s body calls; only `std/sorting` may call it
/// ([`crate::prelude::Builtin::home`]). The core lowers each call into the
/// order's key reads and compares.
pub const BEFORE_BUILTIN: &str = "orderBefore";

/// One of `std/sorting`'s compiler-known declarations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    Asc,
    Desc,
    Then,
    Elem,
    /// The protocol a type parameter takes to stand for an order.
    Order,
    /// `before<O>(a, b)`: `a` strictly before `b` under `O`.
    Before,
}

impl Known {
    fn of(written: &str) -> Option<Known> {
        Some(match written {
            "Asc" => Known::Asc,
            "Desc" => Known::Desc,
            "Then" => Known::Then,
            "Elem" => Known::Elem,
            "Order" => Known::Order,
            "before" => Known::Before,
            _ => return None,
        })
    }
}

/// What a clause of one program reads of its declarations: the linked names of the
/// compiler-known ones of `std/sorting`, none where the program links it not, the order
/// predicates, and the generic predicates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names(Vec<(String, Known)>, Vec<String>, Vec<Generic>);

/// A generic function that answers `Bool`: its linked name, its type parameters and the
/// types of its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Generic(crate::ast::Name, Vec<String>, Vec<Type>);

impl Names {
    /// The declarations of `program` that `std/sorting` makes, where `ours`
    /// answers whether a declaration's module is it.
    pub fn of(program: &Program, ours: &dyn Fn(&Option<crate::ast::Name>) -> bool) -> Names {
        let known = |linked: &str| Known::of(program.spellings.written(linked));
        let types = (program.type_decls.iter())
            .filter(|d| ours(&d.module))
            .map(|d| d.name.as_str());
        let protocols = (program.protocols.iter())
            .filter(|p| ours(&p.module))
            .map(|p| p.name.as_str());
        let fns = (program.functions.iter().chain(program.intrinsics()))
            .filter(|f| ours(&f.module))
            .map(|f| f.name.as_str());
        let known: Vec<(String, Known)> = types
            .chain(protocols)
            .chain(fns)
            .filter_map(|n| Some((n.to_string(), known(n)?)))
            .collect();
        let bound = known
            .iter()
            .find(|(_, k)| *k == Known::Order)
            .map(|(n, _)| n);
        // An order predicate, by its signature alone: one type parameter
        // bound by `Order`, one array parameter, a `Bool` answer.
        let pred = |f: &crate::ast::Function| match (&f.type_params[..], &f.params[..], &f.ret) {
            ([tp], [p], Type::Bool) if p.ty.array_of().is_some() => (f.type_bounds.get(&tp.name))
                .is_some_and(|bs| bs.iter().any(|b| Some(&b.protocol) == bound)),
            _ => false,
        };
        let preds = (program.functions.iter())
            .filter(|f| pred(f))
            .map(|f| f.name.to_string())
            .collect();
        let generic = (program.functions.iter())
            .filter(|f| !f.type_params.is_empty() && f.ret == Type::Bool && !f.params.is_empty())
            .map(|f| {
                let params = f.type_params.iter().map(|p| p.name.to_string());
                let types = f.params.iter().map(|p| p.ty.clone());
                Generic(f.name.clone(), params.collect(), types.collect())
            })
            .collect();
        Names(known, preds, generic)
    }

    /// The type arguments of a clause's call `name(..)` that writes none, as `args`, the
    /// types of its arguments that are names, give them. None where they leave one open.
    pub fn solve(
        &self,
        name: &str,
        args: impl Iterator<Item = Option<Type>>,
    ) -> Option<Vec<crate::ast::Bound>> {
        let Generic(_, params, types) = self.2.iter().find(|g| g.0 == name)?;
        let mut sub = std::collections::HashMap::new();
        for (p, a) in types.iter().zip(args) {
            if let Some(a) = a {
                crate::types::solve_param(p, &a, &mut sub);
            }
        }
        params.iter().map(|p| sub.get(p).cloned()).collect()
    }

    /// Whether the function linked as `name` is an order predicate: a fact
    /// clause `name<O>(value)` states it of a sequence.
    pub fn pred(&self, name: &str) -> bool {
        self.1.iter().any(|n| n == name)
    }

    /// The order predicates' linked names ([`Names::pred`]).
    pub fn preds(&self) -> &[String] {
        &self.1
    }

    /// What the declaration linked as `name` is, if `std/sorting` made it.
    pub fn known(&self, name: &str) -> Option<Known> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, k)| *k)
    }

    /// The linked name of `k`, where the program links it.
    pub fn name(&self, k: Known) -> Option<&str> {
        self.0
            .iter()
            .find(|(_, x)| *x == k)
            .map(|(n, _)| n.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// An order in its normal form: the type it compares and its keys, most
/// significant first. Two orders with one normal form are one order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Order {
    pub(crate) elem: Type,
    keys: Vec<Key>,
    /// The type parameters the [`Leaf::Param`] keys index, each a
    /// [`Type::Param`] bound by `Order` until an instance replaces it: a
    /// walk of the order's types sees them.
    pub(crate) params: Vec<Type>,
}

/// One key of an [`Order`]: what it compares, and whether it runs
/// descending.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub leaf: Leaf,
    pub desc: bool,
}

/// What a key compares: the element itself, one of its fields, or the order
/// the type parameter at that index of [`Order::params`] stands for, whose
/// keys an instance splices in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Leaf {
    Value,
    Field(String),
    Param(usize),
}

impl Key {
    /// The field the key reads, where it reads one.
    pub fn field(&self) -> Option<&str> {
        match &self.leaf {
            Leaf::Field(f) => Some(f),
            Leaf::Value | Leaf::Param(_) => None,
        }
    }
}

impl Order {
    /// The order these parts, read from a stored one, make. `None` where a key
    /// names no parameter of `params`.
    pub fn stored(elem: Type, keys: Vec<Key>, params: Vec<Type>) -> Option<Order> {
        let held = |k: &Key| !matches!(k.leaf, Leaf::Param(i) if i >= params.len());
        (keys.iter().all(held)).then_some(Order { elem, keys, params })
    }

    /// `Asc<elem, fields..>`: by each field in turn, or by the element's own
    /// order with no field. Each field is an integer, a `Bool` or a `String`
    /// field of the record `elem`, and with no field `elem` is one of those.
    pub fn asc(elem: Type, fields: &[String], decls: &dyn Decls) -> Result<Order, Rule> {
        let keys: Vec<Key> = match fields {
            [] => vec![Key {
                leaf: Leaf::Value,
                desc: false,
            }],
            fs => fs
                .iter()
                .map(|f| Key {
                    leaf: Leaf::Field(f.clone()),
                    desc: false,
                })
                .collect(),
        };
        let o = Order {
            elem,
            keys,
            params: Vec::new(),
        }
        .normal();
        for k in &o.keys {
            o.key_type(k, decls)?;
        }
        Ok(o)
    }

    /// `Desc<o>`: every key reversed.
    pub fn desc(mut o: Order) -> Order {
        o.keys.iter_mut().for_each(|k| k.desc = !k.desc);
        o
    }

    /// The order the type parameter `p`, bound by `Order`, stands for.
    pub fn param(p: &str) -> Order {
        Order {
            elem: Type::Elem(Box::new(Type::Param(p.into()))),
            keys: vec![Key {
                leaf: Leaf::Param(0),
                desc: false,
            }],
            params: vec![Type::Param(p.into())],
        }
    }

    /// `Then<a, b>`: `a`, then `b` among the values `a` ties. Both order one
    /// type; where one's element is a type parameter's, each instance
    /// answers for it ([`Order::instance`]).
    pub fn then(mut a: Order, b: Order) -> Result<Order, Rule> {
        a.elem = match (generic(&a.elem), generic(&b.elem)) {
            (false, false) if a.elem != b.elem => {
                let (a, b) = (Type::Order(Box::new(a)), Type::Order(Box::new(b)));
                return Err(rule!(OrderThen, a, b));
            }
            (true, false) => b.elem.clone(),
            _ => a.elem,
        };
        let at = a.params.len();
        a.keys.extend(b.keys.into_iter().map(|k| match k.leaf {
            Leaf::Param(i) => Key {
                leaf: Leaf::Param(at + i),
                desc: k.desc,
            },
            _ => k,
        }));
        a.params.extend(b.params);
        Ok(a.normal())
    }

    /// The type parameters the order's parameter keys stand for.
    pub fn params(&self) -> &[Type] {
        &self.params
    }

    /// Whether a key is a type parameter's order.
    pub fn is_generic(&self) -> bool {
        !self.params.is_empty()
    }

    /// Whether an instance may join orders of two types: another key beside a
    /// type parameter's. One parameter's order, reversed or not, joins none.
    pub fn joins(&self) -> bool {
        self.is_generic() && self.keys.len() > 1
    }

    /// The order an instance makes of `self`: each parameter key the keys of
    /// the order `bound` gives it, reversed where the key runs descending.
    /// `None` where a parameter's order compares another type than the
    /// rest. Answers the parameter itself where the instance is a lone
    /// parameter's ascending order.
    pub fn instance(&self, bound: &dyn Fn(&Type) -> Type) -> Option<Type> {
        let mut elems: Vec<Type> = Vec::new();
        let mut keys = Vec::new();
        let mut params = Vec::new();
        for k in &self.keys {
            let Leaf::Param(i) = k.leaf else {
                keys.push(k.clone());
                continue;
            };
            let o = match bound(&self.params[i]) {
                Type::Order(o) => *o,
                Type::Param(q) => Order::param(&q),
                _ => return None,
            };
            elems.push(o.elem.clone());
            let o = if k.desc { Order::desc(o) } else { o };
            let at = params.len();
            keys.extend(o.keys.into_iter().map(|k| match k.leaf {
                Leaf::Param(j) => Key {
                    leaf: Leaf::Param(at + j),
                    desc: k.desc,
                },
                _ => k,
            }));
            params.extend(o.params);
        }
        let own = (self.keys.iter()).any(|k| !matches!(k.leaf, Leaf::Param(_)));
        if own {
            elems.push(self.elem.clone());
        }
        let mut fixed = elems.iter().filter(|e| !generic(e));
        let elem = match fixed.next() {
            Some(e) if fixed.all(|x| x == e) => e.clone(),
            Some(_) => return None,
            None => elems.first().cloned().unwrap_or_else(|| self.elem.clone()),
        };
        let o = Order { elem, keys, params }.normal();
        Some(match (&o.keys[..], &o.params[..]) {
            (
                [Key {
                    leaf: Leaf::Param(0),
                    desc: false,
                }],
                [p],
            ) => p.clone(),
            _ => Type::Order(Box::new(o)),
        })
    }

    /// The type the order compares.
    pub fn elem(&self) -> &Type {
        &self.elem
    }

    /// The keys, most significant first.
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// The type of key `k`'s value: the element's or its field's, resolved.
    pub fn key_type(&self, k: &Key, decls: &dyn Decls) -> Result<Type, Rule> {
        let order = Type::Order(Box::new(self.clone()));
        let ty = match &k.leaf {
            Leaf::Param(_) => return Err(rule!(OrderElem, order, elem = self.elem.clone())),
            Leaf::Value => crate::types::resolve(&self.elem, decls),
            Leaf::Field(f) => {
                let fields = crate::types::record_fields(&self.elem, decls);
                let found = fields
                    .as_deref()
                    .and_then(|fs| fs.iter().find(|x| x.name == *f));
                let Some(x) = found else {
                    let elem = self.elem.clone();
                    return Err(rule!(OrderField, order, field = f.as_str(), elem));
                };
                crate::types::resolve(&x.ty, decls)
            }
        };
        match (&ty, k.field()) {
            (t, _) if t.is_integral() || *t == Type::Bool => Ok(ty),
            (t, _) if t.is_string() => Ok(ty),
            (_, None) => Err(rule!(OrderElem, order, elem = self.elem.clone())),
            (_, Some(f)) => Err(rule!(OrderKey, order, field = f, ty)),
        }
    }

    /// The order with each key after the first of its field dropped: a later
    /// key of a field an earlier key compares sees only ties.
    fn normal(self) -> Order {
        #[derive(PartialEq)]
        enum Seen<'a> {
            Leaf(&'a Leaf),
            Param(&'a Type),
        }
        let mut seen: Vec<Seen> = Vec::new();
        let (mut keys, mut params) = (Vec::new(), Vec::new());
        for k in &self.keys {
            let s = match &k.leaf {
                Leaf::Param(i) => Seen::Param(&self.params[*i]),
                l => Seen::Leaf(l),
            };
            if seen.contains(&s) {
                continue;
            }
            seen.push(s);
            keys.push(match k.leaf {
                Leaf::Param(i) => {
                    params.push(self.params[i].clone());
                    Key {
                        leaf: Leaf::Param(params.len() - 1),
                        desc: k.desc,
                    }
                }
                _ => k.clone(),
            });
        }
        Order {
            elem: self.elem,
            keys,
            params,
        }
    }

    /// The order's canonical direction, and whether it is `self` reversed:
    /// the first key ascending. `a <= b` under `self` is `b <= a` under the
    /// reverse, so a comparison is stated once for both.
    pub fn canonical(&self) -> (Order, bool) {
        match self.keys.first().is_some_and(|k| k.desc) {
            true => (Order::desc(self.clone()), true),
            false => (self.clone(), false),
        }
    }

    /// Whether `self`'s keys start with all of `o`'s: a sequence sorted by
    /// `self` is sorted by `o`.
    pub fn refines(&self, o: &Order) -> bool {
        let same = |a: &Key, b: &Key| match (&a.leaf, &b.leaf) {
            (Leaf::Param(i), Leaf::Param(j)) => a.desc == b.desc && self.params[*i] == o.params[*j],
            _ => a == b,
        };
        self.elem == o.elem
            && self.keys.len() >= o.keys.len()
            && self.keys.iter().zip(&o.keys).all(|(a, b)| same(a, b))
    }

    /// Each way `o` reads as `self`, an order whose parameter keys stand for
    /// any orders: the order each parameter then stands for, by its type,
    /// extending `bound`. A parameter key stands for one key of `o` or more,
    /// reversed where the key runs descending. A theorem of orders of type
    /// parameters applies to an instance by these bindings, so no order is
    /// read by its name.
    pub fn bindings(&self, o: &Order, bound: &[(Type, Order)]) -> Vec<Vec<(Type, Order)>> {
        fn same(a: &Key, ao: &Order, b: &Key, bo: &Order) -> bool {
            a.desc == b.desc
                && match (&a.leaf, &b.leaf) {
                    (Leaf::Param(i), Leaf::Param(j)) => ao.params[*i] == bo.params[*j],
                    (x, y) => x == y,
                }
        }
        fn go(
            p: &Order,
            i: usize,
            o: &Order,
            j: usize,
            bound: Vec<(Type, Order)>,
            out: &mut Vec<Vec<(Type, Order)>>,
        ) {
            let Some(k) = p.keys.get(i) else {
                if j == o.keys.len() {
                    out.push(bound);
                }
                return;
            };
            let Leaf::Param(n) = k.leaf else {
                if o.keys.get(j).is_some_and(|x| same(k, p, x, o)) {
                    go(p, i + 1, o, j + 1, bound, out);
                }
                return;
            };
            let ty = &p.params[n];
            let sub = |l: usize| {
                let keys = o.keys[j..j + l].to_vec();
                let s = Order {
                    elem: o.elem.clone(),
                    keys,
                    params: o.params.clone(),
                };
                if k.desc {
                    Order::desc(s)
                } else {
                    s
                }
            };
            match bound.iter().find(|(t, _)| t == ty) {
                Some((_, b)) => {
                    let b = if k.desc {
                        Order::desc(b.clone())
                    } else {
                        b.clone()
                    };
                    let l = b.keys.len();
                    let fits = j + l <= o.keys.len()
                        && (b.keys.iter().zip(&o.keys[j..j + l])).all(|(x, y)| same(x, &b, y, o));
                    if fits {
                        go(p, i + 1, o, j + l, bound, out);
                    }
                }
                None => {
                    for l in 1..=o.keys.len().saturating_sub(j) {
                        let mut more = bound.clone();
                        more.push((ty.clone(), sub(l).normal()));
                        go(p, i + 1, o, j + l, more, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        go(self, 0, o, 0, bound.to_vec(), &mut out);
        out
    }

    /// The keys of `self` past `o`'s, as an order, where `self` refines `o`
    /// and has more: `self` is `Then<o, rest>`.
    pub fn rest(&self, o: &Order) -> Option<Order> {
        (self.refines(o) && self.keys.len() > o.keys.len()).then(|| {
            Order {
                elem: self.elem.clone(),
                keys: self.keys[o.keys.len()..].to_vec(),
                params: self.params.clone(),
            }
            .normal()
        })
    }

    /// Writes the order as `std/sorting` spells it: each run of keys of one
    /// direction an `Asc`, reversed by `Desc`, the runs joined by `Then`.
    pub(crate) fn write(
        &self,
        f: &mut std::fmt::Formatter<'_>,
        elem: &dyn std::fmt::Display,
    ) -> std::fmt::Result {
        let mut runs: Vec<(bool, Vec<&Key>)> = Vec::new();
        for k in &self.keys {
            match runs.last_mut() {
                Some((d, ks)) if *d == k.desc && k.field().is_some() => ks.push(k),
                _ => runs.push((k.desc, vec![k])),
            }
        }
        let n = runs.len();
        for (i, (desc, ks)) in runs.iter().enumerate() {
            if i + 1 < n {
                write!(f, "Then<")?;
            }
            if *desc {
                write!(f, "Desc<")?;
            }
            match &ks[0].leaf {
                Leaf::Param(i) => write!(f, "{}", self.params[*i])?,
                _ => {
                    write!(f, "Asc<{elem}")?;
                    for k in ks.iter().filter_map(|k| k.field()) {
                        write!(f, ", {k}")?;
                    }
                    write!(f, ">")?;
                }
            }
            if *desc {
                write!(f, ">")?;
            }
            if i + 1 < n {
                write!(f, ", ")?;
            }
        }
        (1..n).try_for_each(|_| write!(f, ">"))
    }
}

/// Whether `t` is the element of a type parameter's order.
fn generic(t: &Type) -> bool {
    matches!(t, Type::Elem(_))
}

/// Rewrites every order and `Elem` that `program` writes, in declarations,
/// signatures, clauses and bodies, into [`Type::Order`] and the element
/// type, and an alias of an order into the order. Answers each refusal with
/// its line. Allocates nothing for a program that does not link
/// `std/sorting`.
pub fn name(program: &mut Program) -> Vec<(usize, Rule)> {
    if program.orders.is_empty() {
        return Vec::new();
    }
    let names = program.orders.clone();
    let decls = crate::types::decl_map(program);
    // Each alias's parameters, empty for a plain alias, and the order it
    // names: a generic alias, `type Lex<A, B> = Then<A, B>`, is an order of
    // its parameters, which each use instantiates.
    let mut aliases: HashMap<String, (Vec<String>, Type)> = HashMap::new();
    let mut refused = Vec::new();
    // An alias may name another alias, so each round settles one more level;
    // the decls bound the rounds.
    for _ in 0..=program.type_decls.len() {
        let mut more = false;
        for d in &program.type_decls {
            if names.known(&d.name).is_some() || aliases.contains_key(&d.name) {
                continue;
            }
            let ps: Vec<String> = d.type_params.iter().map(|p| p.name.clone()).collect();
            let param = |p: &str| ps.iter().any(|q| q == p);
            if let Ok(Some(t)) = convert(&d.base, &names, &aliases, &decls, &param) {
                if !ps.is_empty() && !matches!(&t, Type::Order(o) if o.is_generic()) {
                    continue;
                }
                aliases.insert(d.name.clone(), (ps, t));
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    // A generic alias's own declaration writes its parameters as orders.
    for d in &mut program.type_decls {
        if let Some((ps, t)) = aliases.get(&d.name) {
            if !ps.is_empty() {
                d.base = t.clone();
            }
        }
    }
    let mut each = |t: &mut Type, line: usize, params: &dyn Fn(&str) -> bool| match convert(
        t, &names, &aliases, &decls, params,
    ) {
        Ok(Some(o)) => *t = o,
        Ok(None) => {}
        Err(r) => {
            refused.push((line, r));
            *t = Type::Err;
        }
    };
    let bound = names.name(Known::Order).map(str::to_string);
    let orders = |b: &crate::ast::Bounds, p: &str| {
        (b.get(p)).is_some_and(|bs| bs.iter().any(|x| Some(&x.protocol) == bound.as_ref()))
    };
    // A function's own `Order` parameters are orders in its signature,
    // clauses and body.
    let mut param_orders = HashMap::new();
    for f in (program.functions.iter_mut()).chain(program.intrinsics.iter_mut().flatten()) {
        let b = f.type_bounds.clone();
        let mut written: Vec<Order> = Vec::new();
        crate::ctor::each_type_of(f, &mut |t, line| {
            each(t, line, &|p| orders(&b, p));
            if let Type::Order(o) = t {
                if o.is_generic() && !written.contains(o) {
                    written.push((**o).clone());
                }
            }
        });
        if !written.is_empty() {
            param_orders.insert(f.name.to_string(), written);
        }
    }
    // So are those of a protocol's member, in its signature and in each impl's.
    // An operand's type is part of the member's name ([`ImplBlock::member`]).
    let mut renamed: HashMap<String, String> = HashMap::new();
    for i in program.impls.iter_mut() {
        let named = |i: &crate::ast::ImplBlock| -> Vec<Option<String>> {
            i.methods.iter().map(|m| i.member(&m.name)).collect()
        };
        let before = named(i);
        for f in i.methods.iter_mut().chain(&mut i.places) {
            let b = f.type_bounds.clone();
            crate::ctor::each_type_of(f, &mut |t, line| each(t, line, &|p| orders(&b, p)));
        }
        let moved = before.into_iter().zip(named(i));
        renamed.extend(moved.filter_map(|(a, b)| a.zip(b).filter(|(a, b)| a != b)));
    }
    for f in program.functions.iter_mut() {
        if let Some(to) = renamed.get(&*f.name) {
            if let Some(o) = param_orders.remove(&*f.name) {
                param_orders.insert(to.clone(), o);
            }
            f.name = to.as_str().into();
        }
    }
    for m in (program.protocols.iter_mut()).flat_map(|p| &mut p.methods) {
        let (b, line) = (m.type_bounds.clone(), m.line);
        for t in m.types_mut() {
            crate::types::walk_type_mut(t, &mut |t| each(t, line, &|p| orders(&b, p)));
        }
    }
    crate::ctor::each_written_type(program, &mut |t, line| each(t, line, &|_| false));
    program.param_orders = param_orders;
    refused
}

/// `t` as an order or an element type, where it writes one: `None` where it
/// writes neither.
fn convert(
    t: &Type,
    names: &Names,
    aliases: &HashMap<String, (Vec<String>, Type)>,
    decls: &dyn Decls,
    params: &dyn Fn(&str) -> bool,
) -> Result<Option<Type>, Rule> {
    let order = |a: &Arg| -> Result<Order, Rule> {
        let t = match a {
            Arg::Type(Type::Param(p)) if params(p) => return Ok(Order::param(p)),
            Arg::Type(t) => t,
            a => return Err(rule!(NotAnOrder, ty = a)),
        };
        match convert(t, names, aliases, decls, params)? {
            Some(Type::Order(o)) => Ok(*o),
            _ => Err(rule!(NotAnOrder, ty = t.clone())),
        }
    };
    let (n, args) = match t {
        Type::Order(_) => return Ok(Some(t.clone())),
        Type::Named(n) => match aliases.get(n.as_str()) {
            Some((ps, a)) if ps.is_empty() => return Ok(Some(a.clone())),
            _ => (n, &[][..]),
        },
        Type::App(Head::Decl(n), args) => match aliases.get(n.as_str()) {
            Some((ps, Type::Order(a))) if !ps.is_empty() => {
                if ps.len() != args.len() {
                    let want = "one order for each of its parameters";
                    return Err(rule!(OrderArity, name = crate::rules::DeclName(n), want));
                }
                let given = (args.iter()).map(&order).collect::<Result<Vec<_>, _>>()?;
                let bound = |t: &Type| match t {
                    Type::Param(p) => match ps.iter().position(|q| q == p) {
                        Some(i) => Type::Order(Box::new(given[i].clone())),
                        None => t.clone(),
                    },
                    t => t.clone(),
                };
                return match a.instance(&bound) {
                    Some(o) => Ok(Some(o)),
                    None => Err(rule!(NotAnOrder, ty = t.clone())),
                };
            }
            _ => (n, args.as_slice()),
        },
        _ => return Ok(None),
    };
    let Some(k) = names.known(n) else {
        return Ok(None);
    };
    let arity = |want: &'static str| rule!(OrderArity, name = crate::rules::DeclName(n), want);
    let o = match (k, args) {
        (Known::Asc, [Arg::Type(elem), fields @ ..]) => {
            let fs = (fields.iter())
                .map(|f| match f {
                    Arg::Type(Type::Named(f) | Type::Param(f)) => Ok(f.to_string()),
                    _ => Err(arity("a type and field names")),
                })
                .collect::<Result<Vec<_>, _>>()?;
            Order::asc(elem.clone(), &fs, decls)?
        }
        (Known::Desc, [o]) => Order::desc(order(o)?),
        (Known::Then, [a, b]) => Order::then(order(a)?, order(b)?)?,
        (Known::Elem, [Arg::Type(Type::Param(p))]) => {
            return Ok(Some(Type::Elem(Box::new(Type::Param(p.clone())))))
        }
        (Known::Elem, [o]) => return Ok(Some(order(o)?.elem)),
        (Known::Asc, _) => return Err(arity("a type and field names")),
        (Known::Desc | Known::Elem, _) => return Err(arity("one order")),
        (Known::Then, _) => return Err(arity("two orders")),
        (Known::Order | Known::Before, _) => return Ok(None),
    };
    Ok(Some(
        o.instance(&|t| t.clone())
            .expect("`Order::then` checked the elements"),
    ))
}
