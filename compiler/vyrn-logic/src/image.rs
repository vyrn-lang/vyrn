//! A compact encoding of what an `Env`'s constants reach, for a binary to
//! embed an environment the kernel checked once, in a test.
//!
//! `write` keeps only the names, levels, level lists, literals, terms and
//! constants the constants reach, each in store order, so every record
//! refers to earlier ones. `load` interns each record straight into a fresh
//! store and checks nothing but the encoding: an image is trusted as far as
//! the test that wrote it from a checked export. Every number is an
//! unsigned LEB128 varint; a reference is an index into its own section.

use crate::expr::{Expr, ExprId, Level, LevelId, LevelsId, Name, NamePart};
use crate::{Const, Env, Kind, QuotKind, Rec, Rule};
use num_bigint::BigUint;

/// The image of the constants of `env` and everything they reach.
pub fn write(env: &Env) -> Vec<u8> {
    encode(env, None)
}

/// The image of the constants `roots` reach, each theorem kept as its
/// statement alone: it loads as an axiom and reaches nothing through its
/// proof. A check needs no proof's value, by proof irrelevance, and the test
/// that writes the image checked each proof first; a reduction that would
/// unfold one refuses instead of accepting.
pub fn statements(env: &Env, roots: &[Name]) -> Vec<u8> {
    encode(env, Some(roots))
}

/// The image of the constants of `env`, or of those `roots` reach without
/// their theorems' proofs.
fn encode(env: &Env, roots: Option<&[Name]>) -> Vec<u8> {
    let s = &env.store;
    let mut seen = Seen {
        names: vec![false; s.names.items.len()],
        levels: vec![false; s.levels.items.len()],
        lists: vec![false; s.lists.items.len()],
        nats: vec![false; s.nats.items.len()],
        strs: vec![false; s.strs.items.len()],
        exprs: vec![false; s.exprs.items.len()],
        met: Vec::new(),
    };
    seen.names[0] = true;
    let at_name: std::collections::HashMap<Name, usize> = (env.consts.iter().enumerate())
        .map(|(i, c)| (c.name, i))
        .collect();
    let index = |n: Name| at_name.get(&n).copied();
    let mut kept = vec![roots.is_none(); env.consts.len()];
    let mut todo: Vec<usize> = match roots {
        None => (0..env.consts.len()).collect(),
        Some(rs) => rs.iter().filter_map(|&n| index(n)).collect(),
    };
    while let Some(i) = todo.pop() {
        if roots.is_some() && std::mem::replace(&mut kept[i], true) {
            continue;
        }
        let c = &env.consts[i];
        seen.name(env, c.name);
        c.params.iter().for_each(|&n| seen.name(env, n));
        seen.expr(env, c.ty);
        match &c.kind {
            Kind::Axiom | Kind::Quot(_) => {}
            Kind::Theorem { .. } if roots.is_some() => {}
            Kind::Def { value, .. } | Kind::Theorem { value } | Kind::Opaque { value } => {
                seen.expr(env, *value)
            }
            Kind::Inductive { all, ctors, .. } => {
                seen.met.extend(all.iter().chain(ctors.iter()));
                all.iter()
                    .chain(ctors.iter())
                    .for_each(|&n| seen.name(env, n))
            }
            Kind::Ctor { induct, .. } => {
                seen.met.push(*induct);
                seen.name(env, *induct)
            }
            Kind::Rec(r) => {
                seen.met.extend(r.all.iter());
                r.all.iter().for_each(|&n| seen.name(env, n));
                seen.name(env, r.major);
                for rule in r.rules.iter() {
                    seen.met.push(rule.ctor);
                    seen.name(env, rule.ctor);
                    seen.expr(env, rule.rhs);
                }
            }
        }
        let met = seen.met.drain(..);
        match roots {
            Some(_) => todo.extend(met.filter_map(index)),
            None => drop(met),
        }
    }
    let at = |kept: &[bool]| {
        let mut next = 0u32;
        kept.iter()
            .map(|&k| {
                next += u32::from(k);
                next.wrapping_sub(1)
            })
            .collect::<Vec<u32>>()
    };
    let (names, levels, lists) = (at(&seen.names), at(&seen.levels), at(&seen.lists));
    let (nats, strs, exprs) = (at(&seen.nats), at(&seen.strs), at(&seen.exprs));
    let mut o = Vec::new();
    let count = |o: &mut Vec<u8>, kept: &[bool]| put(o, kept.iter().filter(|&&k| k).count() as u64);

    count(&mut o, &seen.names[1..]);
    for (i, part) in s.names.items.iter().enumerate().skip(1) {
        if !seen.names[i] {
            continue;
        }
        match part {
            NamePart::Anon => unreachable!("the anonymous name is name 0 alone"),
            NamePart::Str(p, t) => {
                put(&mut o, 0);
                put(&mut o, u64::from(names[p.0 as usize]));
                put(&mut o, t.len() as u64);
                o.extend_from_slice(t.as_bytes());
            }
            NamePart::Num(p, k) => {
                put(&mut o, 1);
                put(&mut o, u64::from(names[p.0 as usize]));
                put(&mut o, *k);
            }
        }
    }
    let name = |n: Name| u64::from(names[n.0 as usize]);
    count(&mut o, &seen.levels);
    for (i, l) in s.levels.items.iter().enumerate() {
        if !seen.levels[i] {
            continue;
        }
        let lv = |l: LevelId| u64::from(levels[l.0 as usize]);
        let rec: &[u64] = match *l {
            Level::Zero => &[0],
            Level::Succ(a) => &[1, lv(a)],
            Level::Max(a, b) => &[2, lv(a), lv(b)],
            Level::IMax(a, b) => &[3, lv(a), lv(b)],
            Level::Param(n) => &[4, name(n)],
        };
        rec.iter().for_each(|&x| put(&mut o, x));
    }
    count(&mut o, &seen.lists);
    for (i, ls) in s.lists.items.iter().enumerate() {
        if seen.lists[i] {
            put(&mut o, ls.len() as u64);
            ls.iter()
                .for_each(|l| put(&mut o, u64::from(levels[l.0 as usize])));
        }
    }
    count(&mut o, &seen.nats);
    for (i, n) in s.nats.items.iter().enumerate() {
        if seen.nats[i] {
            let b = n.to_bytes_le();
            put(&mut o, b.len() as u64);
            o.extend_from_slice(&b);
        }
    }
    count(&mut o, &seen.strs);
    for (i, t) in s.strs.items.iter().enumerate() {
        if seen.strs[i] {
            put(&mut o, t.len() as u64);
            o.extend_from_slice(t.as_bytes());
        }
    }
    let ex = |e: ExprId| u64::from(exprs[e.0 as usize]);
    count(&mut o, &seen.exprs);
    for (i, x) in s.exprs.items.iter().enumerate() {
        if !seen.exprs[i] {
            continue;
        }
        let rec: Vec<u64> = match *x {
            Expr::BVar(k) => vec![0, u64::from(k)],
            Expr::FVar(k) => vec![1, u64::from(k)],
            Expr::Sort(l) => vec![2, u64::from(levels[l.0 as usize])],
            Expr::Const(n, ls) => vec![3, name(n), u64::from(lists[ls.0 as usize])],
            Expr::App(f, a) => vec![4, ex(f), ex(a)],
            Expr::Lam(t, b) => vec![5, ex(t), ex(b)],
            Expr::Pi(t, b) => vec![6, ex(t), ex(b)],
            Expr::Let(t, v, b) => vec![7, ex(t), ex(v), ex(b)],
            Expr::Nat(k) => vec![8, u64::from(nats[k as usize])],
            Expr::Str(k) => vec![9, u64::from(strs[k as usize])],
            Expr::Proj(n, k, e) => vec![10, name(n), u64::from(k), ex(e)],
        };
        rec.iter().for_each(|&x| put(&mut o, x));
    }
    put(&mut o, kept.iter().filter(|&&k| k).count() as u64);
    let names_of = |o: &mut Vec<u8>, ns: &[Name]| {
        put(o, ns.len() as u64);
        ns.iter().for_each(|&n| put(o, name(n)));
    };
    for (c, _) in env.consts.iter().zip(&kept).filter(|(_, k)| **k) {
        put(&mut o, name(c.name));
        names_of(&mut o, &c.params);
        put(&mut o, ex(c.ty));
        match &c.kind {
            Kind::Axiom => put(&mut o, 0),
            Kind::Def { value, height } => [1, ex(*value), u64::from(*height)]
                .iter()
                .for_each(|&x| put(&mut o, x)),
            Kind::Theorem { .. } if roots.is_some() => put(&mut o, 0),
            Kind::Theorem { value } => [2, ex(*value)].iter().for_each(|&x| put(&mut o, x)),
            Kind::Opaque { value } => [3, ex(*value)].iter().for_each(|&x| put(&mut o, x)),
            Kind::Quot(q) => [4, *q as u64].iter().for_each(|&x| put(&mut o, x)),
            Kind::Inductive {
                num_params,
                num_indices,
                all,
                ctors,
                is_rec,
            } => {
                [5, u64::from(*num_params), u64::from(*num_indices)]
                    .iter()
                    .for_each(|&x| put(&mut o, x));
                names_of(&mut o, all);
                names_of(&mut o, ctors);
                put(&mut o, u64::from(*is_rec));
            }
            Kind::Ctor {
                induct,
                cidx,
                num_params,
                num_fields,
            } => [
                6,
                name(*induct),
                u64::from(*cidx),
                u64::from(*num_params),
                u64::from(*num_fields),
            ]
            .iter()
            .for_each(|&x| put(&mut o, x)),
            Kind::Rec(r) => {
                put(&mut o, 7);
                names_of(&mut o, &r.all);
                [
                    name(r.major),
                    u64::from(r.num_params),
                    u64::from(r.num_indices),
                ]
                .iter()
                .for_each(|&x| put(&mut o, x));
                [
                    u64::from(r.num_motives),
                    u64::from(r.num_minors),
                    u64::from(r.k),
                ]
                .iter()
                .for_each(|&x| put(&mut o, x));
                put(&mut o, r.rules.len() as u64);
                for rule in r.rules.iter() {
                    [name(rule.ctor), u64::from(rule.num_fields), ex(rule.rhs)]
                        .iter()
                        .for_each(|&x| put(&mut o, x));
                }
            }
        }
    }
    o
}

/// The environment `image` holds, on a store holding nothing else.
///
/// # Errors
///
/// A truncated image, an unknown tag, a reference to a later record, or a
/// constant declared twice.
pub fn load(image: &[u8]) -> Result<Env, String> {
    let mut env = Env::default();
    let mut r = Bytes { b: image, i: 0 };
    let n = r.len()?;
    let mut names = Vec::with_capacity(n + 1);
    names.push(Name::ANON);
    for _ in 0..n {
        let tag = r.num()?;
        let pre = r.at(&names)?;
        let part = match tag {
            0 => {
                let t = r.text()?;
                env.store.name_str(pre, t)
            }
            1 => {
                let k = r.num()?;
                env.store.name_num(pre, k)
            }
            _ => return Err(format!("unknown name tag {tag}")),
        };
        names.push(part);
    }
    let n = r.len()?;
    let mut levels: Vec<LevelId> = Vec::with_capacity(n);
    for _ in 0..n {
        let l = match r.num()? {
            0 => Level::Zero,
            1 => Level::Succ(r.at(&levels)?),
            2 => Level::Max(r.at(&levels)?, r.at(&levels)?),
            3 => Level::IMax(r.at(&levels)?, r.at(&levels)?),
            4 => Level::Param(r.at(&names)?),
            t => return Err(format!("unknown level tag {t}")),
        };
        levels.push(env.store.level(l));
    }
    let n = r.len()?;
    let mut lists: Vec<LevelsId> = Vec::with_capacity(n);
    let mut list = Vec::new();
    for _ in 0..n {
        list.clear();
        for _ in 0..r.len()? {
            list.push(r.at(&levels)?);
        }
        lists.push(env.store.level_list(&list));
    }
    let n = r.len()?;
    let mut nats = Vec::with_capacity(n);
    for _ in 0..n {
        let len = r.len()?;
        let v = BigUint::from_bytes_le(r.take(len)?);
        nats.push(env.store.nats.intern(v).0);
    }
    let n = r.len()?;
    let mut strs = Vec::with_capacity(n);
    for _ in 0..n {
        let t = r.text()?;
        strs.push(env.store.strs.intern(t.into()).0);
    }
    let n = r.len()?;
    let mut exprs: Vec<ExprId> = Vec::with_capacity(n);
    for _ in 0..n {
        let x = match r.num()? {
            0 => Expr::BVar(r.small()?),
            1 => Expr::FVar(r.small()?),
            2 => Expr::Sort(r.at(&levels)?),
            3 => Expr::Const(r.at(&names)?, r.at(&lists)?),
            4 => Expr::App(r.at(&exprs)?, r.at(&exprs)?),
            5 => Expr::Lam(r.at(&exprs)?, r.at(&exprs)?),
            6 => Expr::Pi(r.at(&exprs)?, r.at(&exprs)?),
            7 => Expr::Let(r.at(&exprs)?, r.at(&exprs)?, r.at(&exprs)?),
            8 => Expr::Nat(r.at(&nats)?),
            9 => Expr::Str(r.at(&strs)?),
            10 => Expr::Proj(r.at(&names)?, r.small()?, r.at(&exprs)?),
            t => return Err(format!("unknown expression tag {t}")),
        };
        exprs.push(env.store.mk(x));
    }
    for _ in 0..r.len()? {
        let name = r.at(&names)?;
        let params = r.names(&names)?;
        let ty = r.at(&exprs)?;
        let kind = match r.num()? {
            0 => Kind::Axiom,
            1 => Kind::Def {
                value: r.at(&exprs)?,
                height: r.small()?,
            },
            2 => Kind::Theorem {
                value: r.at(&exprs)?,
            },
            3 => Kind::Opaque {
                value: r.at(&exprs)?,
            },
            4 => Kind::Quot(match r.num()? {
                0 => QuotKind::Type,
                1 => QuotKind::Mk,
                2 => QuotKind::Lift,
                3 => QuotKind::Ind,
                q => return Err(format!("unknown quotient constant {q}")),
            }),
            5 => Kind::Inductive {
                num_params: r.small()?,
                num_indices: r.small()?,
                all: r.names(&names)?,
                ctors: r.names(&names)?,
                is_rec: r.num()? != 0,
            },
            6 => Kind::Ctor {
                induct: r.at(&names)?,
                cidx: r.small()?,
                num_params: r.small()?,
                num_fields: r.small()?,
            },
            7 => {
                let all = r.names(&names)?;
                let (major, num_params, num_indices) = (r.at(&names)?, r.small()?, r.small()?);
                let (num_motives, num_minors, k) = (r.small()?, r.small()?, r.num()? != 0);
                let rules = (0..r.len()?)
                    .map(|_| {
                        Ok(Rule {
                            ctor: r.at(&names)?,
                            num_fields: r.small()?,
                            rhs: r.at(&exprs)?,
                        })
                    })
                    .collect::<Result<Box<[Rule]>, String>>()?;
                Kind::Rec(Rec {
                    all,
                    major,
                    num_params,
                    num_indices,
                    num_motives,
                    num_minors,
                    rules,
                    k,
                })
            }
            t => return Err(format!("unknown constant tag {t}")),
        };
        env.fresh(name).map_err(|e| e.to_string())?;
        env.insert(Const {
            name,
            params,
            ty,
            kind,
        });
    }
    match r.i == image.len() {
        true => Ok(env),
        false => Err(format!(
            "{} bytes after the last constant",
            image.len() - r.i
        )),
    }
}

/// What the constants reach, by store id.
struct Seen {
    names: Vec<bool>,
    levels: Vec<bool>,
    lists: Vec<bool>,
    nats: Vec<bool>,
    strs: Vec<bool>,
    exprs: Vec<bool>,
    /// The constants the terms marked since the last drain name.
    met: Vec<Name>,
}

impl Seen {
    fn name(&mut self, env: &Env, mut n: Name) {
        while !std::mem::replace(&mut self.names[n.0 as usize], true) {
            match env.store.names.items[n.0 as usize] {
                NamePart::Str(p, _) | NamePart::Num(p, _) => n = p,
                NamePart::Anon => return,
            }
        }
    }
    fn level(&mut self, env: &Env, l: LevelId) {
        if std::mem::replace(&mut self.levels[l.0 as usize], true) {
            return;
        }
        match env.store.level_node(l) {
            Level::Zero => {}
            Level::Succ(a) => self.level(env, a),
            Level::Max(a, b) | Level::IMax(a, b) => {
                self.level(env, a);
                self.level(env, b);
            }
            Level::Param(n) => self.name(env, n),
        }
    }
    fn expr(&mut self, env: &Env, e: ExprId) {
        let mut stack = vec![e];
        while let Some(e) = stack.pop() {
            if std::mem::replace(&mut self.exprs[e.0 as usize], true) {
                continue;
            }
            match env.store.node(e) {
                Expr::BVar(_) | Expr::FVar(_) => {}
                Expr::Sort(l) => self.level(env, l),
                Expr::Const(n, ls) => {
                    self.met.push(n);
                    self.name(env, n);
                    self.lists[ls.0 as usize] = true;
                    env.store
                        .levels(ls)
                        .iter()
                        .for_each(|&l| self.level(env, l));
                }
                Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => stack.extend([a, b]),
                Expr::Let(t, v, b) => stack.extend([t, v, b]),
                Expr::Nat(i) => self.nats[i as usize] = true,
                Expr::Str(i) => self.strs[i as usize] = true,
                Expr::Proj(n, _, a) => {
                    self.met.push(n);
                    self.name(env, n);
                    stack.push(a);
                }
            }
        }
    }
}

fn put(o: &mut Vec<u8>, mut x: u64) {
    while x >= 0x80 {
        o.push((x as u8) | 0x80);
        x >>= 7;
    }
    o.push(x as u8);
}

struct Bytes<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Bytes<'a> {
    fn num(&mut self) -> Result<u64, String> {
        let mut x = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.b.get(self.i).ok_or("a truncated image")?;
            self.i += 1;
            x |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                return Ok(x);
            }
        }
        Err("a number above 2^64".into())
    }
    fn small(&mut self) -> Result<u32, String> {
        u32::try_from(self.num()?).map_err(|e| e.to_string())
    }
    fn len(&mut self) -> Result<usize, String> {
        usize::try_from(self.num()?).map_err(|e| e.to_string())
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.i..self.i + n).ok_or("a truncated image")?;
        self.i += n;
        Ok(s)
    }
    fn text(&mut self) -> Result<&'a str, String> {
        let n = self.len()?;
        std::str::from_utf8(self.take(n)?).map_err(|e| e.to_string())
    }
    /// The record `xs` holds at the index read next.
    fn at<T: Copy>(&mut self, xs: &[T]) -> Result<T, String> {
        let i = self.len()?;
        xs.get(i)
            .copied()
            .ok_or_else(|| format!("a reference to record {i} before it"))
    }
    fn names(&mut self, names: &[Name]) -> Result<Box<[Name]>, String> {
        (0..self.len()?).map(|_| self.at(names)).collect()
    }
}
