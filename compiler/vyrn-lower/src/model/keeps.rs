//! What a row leaves of an array: its elements, its length, and the invariant of the record that holds it.

use super::*;

impl Arrays<'_> {
    pub(super) fn obliges(&self) -> bool {
        self.contract.is_some_and(|c| c.oblige)
    }

    /// The record invariants of name `x` over its slots: of its type's
    /// declaration and of each record field's, less any naming a field the
    /// model does not hold.
    pub(super) fn invariant(&self, x: usize) -> Vec<Poly> {
        let of = self.contract.map(|c| c.contracts);
        self.invariants(of, x, "").into_iter().flatten().collect()
    }

    /// The check that the part of name `x` whose fields' flat names start
    /// with `part` holds its record invariants, the whole name for an empty
    /// `part`. One the model cannot state fails, so no body shows an
    /// invariant it left unread.
    fn showing(&self, x: usize, part: &str) -> Option<Stmt> {
        let of = self.contract.map(|c| c.shows);
        let ps: Vec<Poly> = (self.invariants(of, x, part).into_iter())
            .map(|p| p.unwrap_or(Poly::constant(-1)))
            .collect();
        (!ps.is_empty()).then(|| self.goals(ps))
    }

    /// Each record invariant `of` gives the records of name `x` under the
    /// flat prefix `part`, `None` for one naming a field the model does not
    /// hold.
    fn invariants(&self, of: Option<&Contracts>, x: usize, part: &str) -> Vec<Option<Poly>> {
        let (Some(c), Some(of)) = (self.contract, of.filter(|c| !c.is_empty())) else {
            return Vec::new();
        };
        let Some(info) = self.body.names.get(x) else {
            return Vec::new();
        };
        let record = matches!(self.slots.kind(x), Kind::Record { .. });
        let mut decls = Vec::new();
        record_decls(&info.ty, c.types, "", &mut decls);
        let mut out = Vec::new();
        decls.retain(|(prefix, _)| prefix.starts_with(part));
        for (prefix, d) in decls {
            for inv in of.of.get(&d).into_iter().flatten() {
                if !record {
                    out.push(None);
                    continue;
                }
                out.push(inv.iter().try_fold(Poly::constant(0), |p, (part, k)| {
                    let at = match part {
                        Part::One => return Some(p.shift(i128::from(*k))),
                        Part::Val(f) => {
                            let y = self.slots.field(x, &format!("{prefix}{f}"))?;
                            (!self.slots.list(y)).then_some(y)?
                        }
                        Part::Len(f) => {
                            let y = self.slots.field(x, &format!("{prefix}{f}"))?;
                            match self.slots.list(y) {
                                true => len_at(y)?,
                                // A field of a string or an array of words
                                // holds its length.
                                false => y,
                            }
                        }
                        Part::Elem(f) => {
                            let y = self.slots.field(x, &format!("{prefix}{f}"))?;
                            get_at(self.tracked(y)?, self.slots.bound())?
                        }
                    };
                    Some(p.plus(&Poly::var(at, i128::from(*k)), 1))
                }));
            }
        }
        out
    }

    /// Whether a record value at place `p` is held by no name: an element,
    /// a key's value or module state, or a field of one.
    pub(super) fn held_elsewhere(p: &Place) -> bool {
        match p {
            Place::Name(_) => false,
            Place::Field(b, _) => Self::held_elsewhere(b),
            Place::Elem(..) | Place::Key(..) | Place::Global(_) => true,
        }
    }

    /// The type of place `p`, a named array's as the array; `None` for a place
    /// of module state or a key.
    pub(super) fn place_type(&self, p: &Place) -> Option<Type> {
        let types = self.contract?.types;
        let ty = match p {
            Place::Name(n) => self.body.names[n.index()].ty.clone(),
            Place::Elem(b, _) => match self.place_type(b)? {
                t if t.as_intrinsic().is_some() => t.as_intrinsic()?.1.clone(),
                t => t.array_of()?.clone(),
            },
            Place::Field(b, f) => {
                let fs = record_fields(&self.place_type(b)?, types)?;
                fs.into_iter().find(|x| &x.name == f)?.ty
            }
            Place::Key(..) | Place::Global(_) => return None,
        };
        let array = |t: &Type| t.array_of().is_some() || t.as_intrinsic().is_some();
        let base = vyrn_frontend::types::resolved(&ty, types);
        Some(match array(&base) {
            true => base.into_owned(),
            false => ty,
        })
    }

    /// The declaration of the record whose field place `p` writes, where
    /// the model can name it; `None` for a place of module state or a key.
    fn written_decl(&self, p: &Place) -> Option<Option<String>> {
        let Place::Field(b, _) = p else {
            return Some(None);
        };
        match self.place_type(b) {
            Some(Type::Named(d) | Type::App(vyrn_frontend::ast::Head::Decl(d), _)) => {
                Some(Some(d.to_string()))
            }
            Some(_) => Some(None),
            None => None,
        }
    }

    /// What row `s` must show of the record invariants before it runs: each
    /// record name it hands on or passes to a call holds its type's, and a
    /// write into a field of a record no name holds shows nothing of it, so
    /// it obliges what no proof closes where that record's type has any.
    pub(super) fn obliged(&mut self, s: &St) -> Vec<Stmt> {
        let Some(c) = self.contract else {
            return Vec::new();
        };
        let mut names = Vec::new();
        let mut parts = Vec::new();
        let mut broken = false;
        let mut place = |p: &Place, writes: bool| {
            // A write into an element of the field breaks what bounds each.
            let mut of = p;
            while let Place::Elem(q, _) = of {
                of = q;
            }
            let inside = of != p;
            let counts = |v: &Vec<Invariant>| {
                let elem = |i: &Invariant| i.iter().any(|(p, _)| matches!(p, Part::Elem(_)));
                v.iter().any(|i| !inside || elem(i))
            };
            if writes && Self::held_elsewhere(of) && matches!(of, Place::Field(..)) {
                broken |= match self.written_decl(of) {
                    Some(Some(d)) => c.shows.of.get(&d).is_some_and(counts),
                    Some(None) => false,
                    None => c.shows.of.values().any(counts),
                };
            }
        };
        match s {
            // A record parameter must hold its invariants again where the
            // body returns: a write may have changed it.
            St::Return { .. } => names.extend(&self.body.params),
            St::Store { place: p, .. } => place(p, true),
            St::Let(_, Rhs::Call { args, .. })
            | St::Do {
                rhs: Rhs::Call { args, .. },
                ..
            } => {
                for (a, cap) in args {
                    match a {
                        Arg::Val(Val::Name(n)) => names.push(*n),
                        Arg::Place(Place::Name(n)) => names.push(*n),
                        // The callee sees the field alone.
                        Arg::Place(p) if !Self::held_elsewhere(p) => {
                            parts.extend(p.root().zip(field_path(p)))
                        }
                        Arg::Place(p) => place(p, *cap == vyrn_frontend::ast::Capability::Modify),
                        Arg::Val(_) => {}
                    }
                }
            }
            // A stored lambda reads its captures as they are here.
            St::Let(_, Rhs::Prim(vyrn_frontend::core::Op::Closure(_), caps, _)) => {
                names.extend(caps.iter().filter_map(|v| match v {
                    Val::Name(n) => Some(*n),
                    Val::Lit(_) => None,
                }));
            }
            _ => {}
        }
        s.operands(&mut |v, u| {
            if let (Val::Name(n), Use::Hand) = (v, u) {
                names.push(*n);
            }
        });
        names.sort();
        names.dedup();
        names.retain(|n| self.dirty[n.index()] && !self.shown[n.index()]);
        parts.retain(|(n, _)| self.dirty[n.index()] && !self.shown[n.index()]);
        for n in &names {
            self.shown[n.index()] = true;
        }
        let whole = names.iter().map(|n| (*n, String::new()));
        let mut out: Vec<Stmt> = (whole.chain(parts))
            .filter_map(|(n, part)| self.showing(n.index(), &part))
            .collect();
        if broken {
            out.push(Stmt::Check(
                vec![Poly::constant(-1)],
                Raises::Where,
                Vec::new(),
            ));
        }
        out.extend(self.entry_shown(s));
        if let St::Return { value, is_try, .. } = s {
            let value = value.as_ref().filter(|_| !is_try);
            out.extend(self.post_shown(value));
            out.extend(self.keeps_shown(value));
        }
        out
    }

    /// What a call of a body with entry facts shows of its arguments: each
    /// fact over the argument values and lengths.
    fn entry_shown(&self, s: &St) -> Option<Stmt> {
        use crate::facts::Term;
        let (St::Let(_, rhs) | St::Do { rhs, .. }) = s else {
            return None;
        };
        let Rhs::Call { args, .. } = rhs else {
            return None;
        };
        let contracts = self.contract?.shows;
        let g = contracts.runs(rhs)?;
        let facts = contracts.pre.get(&g)?;
        let arg = |t: &Term| -> Option<Poly> {
            let k = t.name()?.index().checked_sub(1)?;
            let a = match &args.get(k)?.0 {
                Arg::Val(v) => v.clone(),
                Arg::Place(Place::Name(m)) => Val::Name(*m),
                Arg::Place(_) => return None,
            };
            self.arg_poly(g, k, t, &a)
        };
        Some(self.facts_shown(facts, arg))
    }

    /// The array that holds the elements of field slot `y`, if one does.
    pub(super) fn tracked(&self, y: usize) -> Option<usize> {
        self.fields.contains(&y).then_some(y)
    }

    /// The array that holds the elements of the integer array at `p`, if one
    /// does.
    pub(super) fn elems_of(&self, p: &Place) -> Option<usize> {
        match p {
            Place::Name(n) if self.view(*n).is_some() => self.holds[n.index()],
            Place::Name(n) if self.slots.words(n.index()) => Some(self.root[n.index()]),
            Place::Field(q, f) => self.tracked(self.field_list(q, f)?.0),
            _ => None,
        }
    }

    /// Array `a` holds any elements, as many as slot `x` says.
    pub(super) fn any_elems(&self, a: usize, x: usize) -> Vec<Stmt> {
        vec![Stmt::Forget(a), Stmt::Assume(tied(a, x), Vec::new())]
    }

    /// Array `a` holds the elements of `from`, as many as slot `x` says, or
    /// any where no array holds them.
    fn elems_from(&self, a: usize, x: usize, from: Option<usize>) -> Vec<Stmt> {
        if from == Some(a) {
            return Vec::new();
        }
        let mut out = self.any_elems(a, x);
        out.extend(self.elems_same(a, from));
        out
    }

    /// Each element of array `a` is the one of `from` at its index.
    fn elems_same(&self, a: usize, from: Option<usize>) -> Option<Stmt> {
        let k = self.slots.bound();
        let d = Poly::var(get_at(a, k)?, 1).plus(&Poly::var(get_at(from?, k)?, 1), -1);
        let same = Quant {
            any: false,
            k,
            lo: Poly::constant(0),
            hi: Poly::var(len_at(a)?, 1),
            inner: Vec::new(),
            body: vec![d.scale(-1), d],
            guard: Vec::new(),
        };
        Some(Stmt::Assume(Vec::new(), vec![same]))
    }

    /// Array `x` of a name whose slot holds its length holds the elements of
    /// `from`, or any, and no other name's row writes it.
    fn elems_own(&mut self, x: usize, from: Option<usize>) -> Vec<Stmt> {
        if !self.fresh.contains(&x) {
            self.fresh.push(x);
        }
        self.elems_from(x, x, from)
    }

    /// Row `s` where it reads or writes an element of an integer array whose
    /// name's or field's slot holds its length and whose elements an array
    /// holds.
    pub(super) fn element(&mut self, s: &St) -> Option<Stmt> {
        let beside = |p: &Place| match p {
            Place::Name(n) => self.view(*n).is_some(),
            _ => true,
        };
        match s {
            St::Let(n, Rhs::Read(Place::Elem(p, i))) if beside(p) => {
                let a = self.elems_of(p)?;
                let i = self.index(self.val(i).ok()?);
                Some(Stmt::Set(n.index(), Ex::Get(a, Box::new(i))))
            }
            St::Store {
                place: Place::Elem(p, i),
                value,
                ..
            } if beside(p) => {
                let a = self.elems_of(p)?;
                let v = val(value, self.slots, self.slots.elem_type(a).and_then(window));
                Some(match (self.val(i), v) {
                    (Ok(i), Ok(v)) => Stmt::Store(a, i, v),
                    _ => Stmt::Block(self.any_elems(a, self.length_slot(p)?)),
                })
            }
            _ => None,
        }
    }

    /// The slot that holds the length of the array at `p`.
    fn length_slot(&self, p: &Place) -> Option<usize> {
        match p {
            Place::Name(n) => self.view(*n).map(|_| n.index()),
            Place::Field(q, f) => self.field_list(q, f).map(|(x, _)| x),
            _ => None,
        }
    }

    /// The elements row `s` leaves in each array beside a slot that holds
    /// its length: the ones it moves, or any where the model reads no more.
    pub(super) fn elems_after(&mut self, s: &St) -> Vec<Stmt> {
        let mut out = Vec::new();
        if self.contract.is_none() {
            return out;
        }
        // Every tracked field of name `x` whose flat name `of` admits, from
        // the array `from` gives for that name.
        let fields = |m: &Self, x: Name, from: &dyn Fn(&str) -> Option<usize>| {
            let of: Vec<(usize, String)> = (m.slots.fields(x.index()))
                .filter(|(y, _)| m.fields.contains(y))
                .map(|(y, f)| (y, f.name.clone()))
                .collect();
            of.into_iter()
                .flat_map(|(y, f)| m.elems_from(y, y, from(&f)))
                .collect::<Vec<_>>()
        };
        let field = |m: &Self, x: Name, f: &str| m.tracked(m.slots.field(x.index(), f)?);
        match s {
            St::Let(n, rhs) if self.slots.words(n.index()) && self.view(*n).is_some() => {
                let x = n.index();
                let whole = self.once[x] && !self.reassigned[x] && self.needed[x];
                let of = |m: &Self, p: &Place| m.elems_of(p).filter(|_| whole);
                // An array a name is stored over holds its own elements, so
                // only a borrow, which ends before the store, may share them.
                let moves = |m: &Self, v: &Arg| match v {
                    Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) => m.own[n.index()],
                    _ => false,
                };
                let from = match rhs {
                    Rhs::Read(p) | Rhs::Take(p) if self.own[x] => Some(self.elems_of(p)),
                    Rhs::Val(v @ Val::Name(m))
                        if self.own[x] || moves(self, &Arg::Val(v.clone())) =>
                    {
                        Some(self.elems_of(&Place::Name(*m)))
                    }
                    Rhs::Call { callee, args, .. } if whole || self.own[x] => {
                        match prelude::shape_map(callee, args) {
                            ShapeMap::Copies(k) => match args.get(k) {
                                Some((Arg::Val(Val::Name(m)), _)) => {
                                    self.elems_of(&Place::Name(*m)).map(Some)
                                }
                                Some((Arg::Place(p), _)) => self.elems_of(p).map(Some),
                                _ => None,
                            },
                            _ => None,
                        }
                    }
                    _ => None,
                };
                self.holds[x] = match rhs {
                    _ if from.is_some() => {
                        out.extend(self.elems_own(x, from.flatten()));
                        Some(x)
                    }
                    Rhs::Read(p) => of(self, p),
                    Rhs::Val(Val::Name(m)) => of(self, &Place::Name(*m)),
                    Rhs::Take(p) => of(self, p).filter(|a| self.stable.contains(a)),
                    Rhs::Call { callee, args, .. } if pushes(callee) => match &args[..] {
                        [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] => {
                            let mut a =
                                of(self, &Place::Name(*m)).filter(|_| self.view(*m).is_some());
                            if let Some(from) = a.filter(|_| self.own[m.index()]) {
                                if !self.fresh.contains(&x) {
                                    self.fresh.push(x);
                                }
                                let of = len_at(x).zip(len_at(from));
                                let of =
                                    of.map(|(x, y)| Poly::var(x, 1).plus(&Poly::var(y, 1), -1));
                                out.push(Stmt::Forget(x));
                                out.extend(
                                    of.map(|d| Stmt::Assume(vec![d.scale(-1), d], Vec::new())),
                                );
                                out.extend(self.elems_same(x, Some(from)));
                                a = Some(x);
                            }
                            if let Some(a) = a {
                                let w = self.slots.elem_type(a).and_then(window);
                                let v = match v {
                                    Arg::Val(v) => val(v, self.slots, w).ok(),
                                    Arg::Place(Place::Name(x)) => Some(Ex::Var(x.index())),
                                    Arg::Place(_) => None,
                                };
                                match v {
                                    Some(v) => out.push(Stmt::Push(a, v)),
                                    None => out.extend(self.any_elems(a, x)),
                                }
                            }
                            a
                        }
                        _ => None,
                    },
                    Rhs::Call { .. } if whole && self.bounds_result(rhs) => {
                        out.extend(self.elems_own(x, None));
                        Some(x)
                    }
                    _ if self.own[x] => {
                        out.extend(self.elems_own(x, None));
                        Some(x)
                    }
                    _ => None,
                };
            }
            St::Let(n, rhs) if self.slots.record(n.index()) => {
                let from = |f: &str| match rhs {
                    Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)) => field(self, *m, f),
                    Rhs::Make(Ctor::Record(_, fs), vs) => {
                        let (head, rest) = match f.split_once('.') {
                            Some((head, rest)) => (head, Some(rest)),
                            None => (f, None),
                        };
                        let Val::Name(m) = vs.get(fs.iter().position(|g| *g == head)?)? else {
                            return None;
                        };
                        match rest {
                            Some(rest) => field(self, *m, rest),
                            None => self.elems_of(&Place::Name(*m)),
                        }
                    }
                    _ => None,
                };
                out.extend(fields(self, *n, &from));
            }
            St::Store { place, value, .. } => {
                if let (Some((n, prefix)), false) = (path(place), self.fields.is_empty()) {
                    // The field itself, or each field of the record there.
                    let whole = prefix.strip_suffix('.').unwrap_or(&prefix);
                    let of: Vec<(usize, String)> = (self.slots.fields(n.index()))
                        .filter(|(y, f)| {
                            self.fields.contains(y)
                                && (f.name == whole || f.name.starts_with(&prefix))
                        })
                        .map(|(y, f)| (y, f.name.clone()))
                        .collect();
                    for (y, f) in of {
                        let from = match value {
                            Val::Name(m) if f == whole => self.elems_of(&Place::Name(*m)),
                            Val::Name(m) => field(self, *m, &f[prefix.len()..]),
                            Val::Lit(_) => None,
                        };
                        out.extend(self.elems_from(y, y, from));
                    }
                }
                if let (Place::Name(n), Val::Name(m)) = (place, value) {
                    let mine = self.holds[n.index()].filter(|_| self.view(*n).is_some());
                    let from = self.elems_of(&Place::Name(*m));
                    if let Some(a) = mine.filter(|a| from != Some(*a)) {
                        let from = from.filter(|_| self.own[n.index()]);
                        out.extend(self.elems_from(a, n.index(), from));
                    }
                }
            }
            _ => {}
        }
        // A call leaves any elements in what it modifies.
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, cap) in args {
                if *cap != vyrn_frontend::ast::Capability::Modify {
                    continue;
                }
                let p = match a {
                    Arg::Val(Val::Name(n)) => Place::Name(*n),
                    Arg::Place(p) => p.clone(),
                    Arg::Val(Val::Lit(_)) => continue,
                };
                out.extend(self.elems_modified(&p));
            }
        }
        out
    }

    /// Any elements in each array beside a slot of what `p` names a part of.
    fn elems_modified(&self, p: &Place) -> Vec<Stmt> {
        let mut p = p;
        while let Place::Elem(q, _) | Place::Key(q, _) = p {
            p = q;
        }
        if let Place::Name(n) = p {
            let a = self.holds[n.index()].filter(|_| self.view(*n).is_some());
            if let Some(a) = a {
                return self.any_elems(a, n.index());
            }
        }
        let Some((n, prefix)) = path(p) else {
            return Vec::new();
        };
        let whole = prefix.strip_suffix('.').unwrap_or(&prefix);
        let under = |f: &Field| f.name == whole || f.name.starts_with(&prefix);
        (self.slots.fields(n.index()))
            .filter(|(y, f)| self.fields.contains(y) && under(f))
            .flat_map(|(y, _)| self.any_elems(y, y))
            .collect()
    }

    /// The slots for what is kept of parameter `k`: this body's own, or, where
    /// `call`, a callee's. `None` past [`MARKED`] and where ghosts take them.
    pub(super) fn marks(&self, k: usize, call: bool) -> Option<Marks> {
        (k < MARKED && self.ghosts.known.is_empty()).then_some(())?;
        // The last two serve [`Arrays::spare`] and [`Arrays::goals`].
        let of = 3 * (k + usize::from(call) * MARKED);
        let last = self.slots.ghost + GHOSTS + REGHOSTS - 3 - of;
        Some(Marks {
            least: last,
            most: last - 1,
            length: last - 2,
        })
    }

    /// `least <= e` and `e <= most` for each element `e` of array `a`.
    fn between(&self, a: usize, m: Marks) -> Option<Vec<Poly>> {
        let e = Poly::var(get_at(a, self.slots.bound())?, 1);
        let least = e.plus(&Poly::var(m.least, 1), -1);
        Some(vec![least, Poly::var(m.most, 1).plus(&e, -1)])
    }

    /// What this body must keep of its parameters, each with the parameter
    /// and the slots it takes.
    fn keeps(&self) -> Vec<(Keep, Option<(Name, Marks)>)> {
        let of = (self.contract.filter(|c| c.oblige).zip(self.body.id))
            .and_then(|(c, f)| c.shows.keeps.get(&f));
        (of.into_iter().flatten())
            .map(|k| {
                let j = k.param();
                (
                    *k,
                    self.body.params.get(j).copied().zip(self.marks(j, false)),
                )
            })
            .collect()
    }

    /// Where the body starts, each element of a parameter it keeps lies
    /// between any two marks that hold of all, and its length is its mark.
    pub(super) fn keeps_marked(&self) -> Vec<Stmt> {
        let mut ps = Vec::new();
        for (k, of) in self.keeps() {
            let Some((p, m)) = of else { continue };
            let p = Place::Name(p);
            match k {
                Keep::Elems(_) | Keep::Result(_) => ps.extend(
                    self.elems_of(&p)
                        .and_then(|a| self.between(a, m))
                        .into_iter()
                        .flatten(),
                ),
                Keep::Fields(..) | Keep::Longer(..) => {}
                Keep::Grows(_) | Keep::Shrinks(_) => {
                    ps.extend(self.length_moves(&p, m).into_iter().flatten())
                }
            }
        }
        for (x, m) in self.own_longer().into_iter().flatten().flatten() {
            let past = Poly::var(x, 1).plus(&Poly::var(m, 1), -1);
            ps.extend([past.scale(-1), past]);
        }
        for k in 0..self.body.params.len() {
            let p = Place::Name(self.body.params[k]);
            let m = self.steady(self.body.id, k).then(|| self.marks(k, false));
            ps.extend(
                m.flatten()
                    .and_then(|m| self.length_moves(&p, m))
                    .into_iter()
                    .flatten(),
            );
        }
        match ps.is_empty() {
            true => Vec::new(),
            false => vec![self.given(ps)],
        }
    }

    /// Whether the facts `f` shows read the length of its parameter `k` as it
    /// was at entry.
    fn steady(&self, f: Option<FnId>, k: usize) -> bool {
        (self.contract.zip(f)).is_some_and(|(c, f)| c.contracts.steady.contains(&(f, k)))
    }

    /// How far the length of the array at `p` lies past its mark, and short
    /// of it.
    fn length_moves(&self, p: &Place, m: Marks) -> Option<[Poly; 2]> {
        let len = match p {
            Place::Name(n) => self.length_of(*n).ok()?,
            p => Ex::Var(self.length_slot(p)?),
        };
        let past = crate::vcgen::ex_poly(&len)?.plus(&Poly::var(m.length, 1), -1);
        Some([past.clone(), past.scale(-1)])
    }

    /// What a return of `value` shows of what the body keeps.
    pub(super) fn keeps_shown(&self, value: Option<&Val>) -> Vec<Stmt> {
        let mut ps = Vec::new();
        for (k, of) in self.keeps() {
            // Its model shows it whole ([`leaves_fields`]).
            if matches!(k, Keep::Fields(..) | Keep::Longer(..)) {
                continue;
            }
            let goal = of.and_then(|(p, m)| {
                let p = Place::Name(p);
                match k {
                    Keep::Elems(_) => self.between(self.elems_of(&p)?, m),
                    Keep::Result(_) => {
                        let Val::Name(v) = value? else { return None };
                        self.between(self.elems_of(&Place::Name(*v))?, m)
                    }
                    Keep::Grows(_) => Some(vec![self.length_moves(&p, m)?[0].clone()]),
                    Keep::Shrinks(_) => Some(vec![self.length_moves(&p, m)?[1].clone()]),
                    Keep::Fields(..) | Keep::Longer(..) => None,
                }
            });
            ps.extend(goal.unwrap_or_else(|| vec![Poly::constant(-1)]));
        }
        for of in self.own_longer() {
            let past = |(x, m)| Poly::var(x, 1).plus(&Poly::var(m, 1), -1);
            let goal = of.map(|of| of.into_iter().map(past).collect());
            ps.extend(goal.unwrap_or_else(|| vec![Poly::constant(-1)]));
        }
        match ps.is_empty() {
            true => Vec::new(),
            false => vec![self.goals(ps)],
        }
    }

    /// The slot of the length of each field a [`Keep::Longer`] of `ks` names,
    /// in the record at the place `at` says its parameter is, and the slot
    /// that marks it: of a call's argument where `call`. `None` for one the
    /// model holds no such slot of, or past [`LONGER`].
    fn longer(
        &self,
        ks: impl IntoIterator<Item = Keep>,
        at: impl Fn(usize) -> Option<Place>,
        call: bool,
    ) -> Vec<Option<Vec<(usize, usize)>>> {
        let mut marks = 0..LONGER;
        let first = self.slots.ghost + OLDS + usize::from(call) * LONGER;
        (ks.into_iter())
            .filter_map(|k| match k {
                Keep::Longer(k, of) => Some((k, of)),
                _ => None,
            })
            .map(|(k, of)| {
                self.ghosts.known.is_empty().then_some(())?;
                let p = at(k)?;
                let (n, part) = path(&p)?;
                let (ty, types) = (self.place_type(&p)?, self.contract?.types);
                let xs = field_lengths(self.slots, types, &ty, n.index(), &part, of)?;
                (xs.into_iter())
                    .map(|x| Some((x, first + marks.next()?)))
                    .collect()
            })
            .collect()
    }

    /// [`Arrays::longer`] of what this body shows of its parameters.
    fn own_longer(&self) -> Vec<Option<Vec<(usize, usize)>>> {
        let at = |k: usize| self.body.params.get(k).copied().map(Place::Name);
        self.longer(self.keeps().into_iter().map(|(k, _)| k), at, false)
    }

    /// What the callee of row `s` keeps of the arrays the call modifies: the
    /// rows that mark them before the call, and what holds after it. A mark
    /// is an element of the array, where it has one, so what held of each
    /// element before holds of each after.
    pub(super) fn keeps_assumed(&self, s: &St) -> (Vec<Stmt>, Vec<Stmt>) {
        let (mut before, mut after) = (Vec::new(), Vec::new());
        let (St::Let(_, rhs @ Rhs::Call { args, .. })
        | St::Do {
            rhs: rhs @ Rhs::Call { args, .. },
            ..
        }) = s
        else {
            return (before, after);
        };
        let mut marked = Vec::new();
        for k in self.kept(rhs) {
            let j = k.param();
            let p = match args.get(j) {
                Some((Arg::Val(Val::Name(n)), _)) => Place::Name(*n),
                Some((Arg::Place(p), _)) => p.clone(),
                _ => continue,
            };
            let Some(m) = self.marks(j, true) else {
                continue;
            };
            let Some(moves) = self.length_moves(&p, m) else {
                continue;
            };
            match k {
                Keep::Elems(_) | Keep::Result(_) => {
                    let of = self.elems_of(&p);
                    let Some((a, ps)) = of.and_then(|a| Some((a, self.between(a, m)?))) else {
                        continue;
                    };
                    if *k == Keep::Elems(j) {
                        after.push(self.given(ps.clone()));
                    }
                    if marked.contains(&j) {
                        continue;
                    }
                    marked.push(j);
                    // Any value an element may hold.
                    let mark = || any(self.slots.elems(a));
                    before.extend([Stmt::Set(m.least, mark()), Stmt::Set(m.most, mark())]);
                    before.push(self.given(ps.clone()));
                    let some = |p: &Poly| {
                        let q = Quant::each(&p.scale(-1), self.slots.bound())?;
                        let guard = vec![q.hi.clone().shift(-1)];
                        Some(Quant {
                            any: true,
                            guard,
                            ..q
                        })
                    };
                    let met: Vec<Quant> = ps.iter().filter_map(some).collect();
                    before.push(Stmt::Assume(Vec::new(), met));
                }
                Keep::Grows(_) | Keep::Shrinks(_) => {
                    let set = Stmt::Set(m.length, any(Some((0, LENGTHS + 1))));
                    if !before.contains(&set) {
                        before.push(set);
                        before.push(Stmt::Assume(moves.to_vec(), Vec::new()));
                    }
                    let i = usize::from(matches!(k, Keep::Shrinks(_)));
                    after.push(Stmt::Assume(vec![moves[i].clone()], Vec::new()));
                }
                // The call writes no slot of it ([`Arrays::modified_any`]).
                Keep::Fields(..) | Keep::Longer(..) => {}
            }
        }
        let at = |k: usize| match &args.get(k)?.0 {
            Arg::Val(Val::Name(n)) => Some(Place::Name(*n)),
            Arg::Place(p) => Some(p.clone()),
            Arg::Val(Val::Lit(_)) => None,
        };
        let longer = self.longer(self.kept(rhs).iter().copied(), at, true);
        for (x, m) in longer.into_iter().flatten().flatten() {
            let past = Poly::var(x, 1).plus(&Poly::var(m, 1), -1);
            before.push(Stmt::Set(m, any(Some((0, LENGTHS + 1)))));
            before.push(Stmt::Assume(vec![past.scale(-1), past.clone()], Vec::new()));
            after.push(Stmt::Assume(vec![past], Vec::new()));
        }
        (before, after)
    }

    /// What the callee of `rhs` keeps, where it lies outside this body's
    /// recursion.
    pub(super) fn kept(&self, rhs: &Rhs) -> &[Keep] {
        let of = self.contract.and_then(|c| {
            let g = c.contracts.runs(rhs)?;
            let ks = c.contracts.keeps.get(&g)?;
            (!self.recursive(c.contracts, g)).then_some(ks)
        });
        of.map_or(&[], Vec::as_slice)
    }

    /// What the callee of row `s` keeps of an argument in the array it
    /// answers, over the marks [`Arrays::keeps_assumed`] set.
    pub(super) fn keeps_answered(&self, s: &St) -> Vec<Stmt> {
        let St::Let(n, rhs @ Rhs::Call { .. }) = s else {
            return Vec::new();
        };
        let Some(a) = self.elems_of(&Place::Name(*n)) else {
            return Vec::new();
        };
        (self.kept(rhs).iter())
            .filter(|k| matches!(k, Keep::Result(_)))
            .filter_map(|k| Some(self.given(self.between(a, self.marks(k.param(), true)?)?)))
            .collect()
    }

    /// Whether the contract of the call `rhs` bounds each element of the
    /// array it answers.
    fn bounds_result(&self, rhs: &Rhs) -> bool {
        use crate::facts::Term;
        let of = self.contract.and_then(|c| {
            let g = c.contracts.runs(rhs)?;
            c.contracts.post.get(&g)
        });
        let kept = (self.kept(rhs).iter()).any(|k| matches!(k, Keep::Result(_)));
        kept || of.is_some_and(|(post, _)| {
            (post.iter().flat_map(|f| &f.terms))
                .any(|(t, _)| matches!(t, Term::Val(n) if n.index() == 0))
        })
    }

    /// The goals `ps`. One over each element of an array is a goal of the
    /// element at any one index within its length.
    fn goals(&self, ps: Vec<Poly>) -> Stmt {
        let bound = self.slots.bound();
        let (mut plain, every) = Quant::split(ps, bound);
        self.every.borrow_mut().extend(every.iter().cloned());
        // A body with ghosts has no slot left for the index.
        if !every.is_empty() && !self.ghosts.known.is_empty() {
            plain.push(Poly::constant(-1));
        }
        let (at, spare) = (self.slots.ghost + GHOSTS + REGHOSTS - 2, self.spare());
        let mut of: BTreeMap<usize, Vec<Poly>> = BTreeMap::new();
        for q in every {
            let a = q.hi.ts.keys().flatten().map(|c| atomic(*c));
            let named = q.body.iter().map(|p| {
                p.rename(|c| match atomic(c) {
                    Atomic::Read { a, r: 1, j } if j == bound => get_at(a, at).unwrap_or(c),
                    _ => c,
                })
            });
            match (a.last(), named.collect::<Option<Vec<_>>>()) {
                (Some(Atomic::Read { a, .. }), Some(ps)) => of.entry(a).or_default().extend(ps),
                _ => plain.push(Poly::constant(-1)),
            }
        }
        let mut out = Vec::new();
        if !plain.is_empty() {
            out.push(Stmt::Check(plain, Raises::Where, Vec::new()));
        }
        for (a, ps) in of {
            let below = Ex::Op(Calc::Lt, vec![Ex::Var(at), Ex::Len(a)]);
            let within = vec![
                Stmt::Set(spare, below),
                Stmt::Ite(
                    Ex::Var(spare),
                    vec![Stmt::Check(ps, Raises::Where, Vec::new())],
                    Vec::new(),
                ),
            ];
            out.extend([
                Stmt::Set(at, any(Some((INT64.0, INT64.0 + INT64.1 as i128)))),
                Stmt::Set(spare, Ex::Op(Calc::Le, vec![Ex::Lit(0), Ex::Var(at)])),
                Stmt::Ite(Ex::Var(spare), within, Vec::new()),
            ]);
        }
        match out.len() {
            1 => out.remove(0),
            _ => Stmt::Block(out),
        }
    }

    /// What the model assumes of facts `ps`, as [`Arrays::goals`] shows them.
    pub(super) fn given(&self, ps: Vec<Poly>) -> Stmt {
        let (ps, qs) = Quant::split(ps, self.slots.bound());
        self.every.borrow_mut().extend(qs.iter().cloned());
        Stmt::Assume(ps, qs)
    }

    /// What a fact's term `t` reads of value `v`: its value, or its length.
    /// The value of an array is each of its elements, at [`Slots::bound`].
    fn term_poly(&self, t: &crate::facts::Term, v: &Val) -> Option<Poly> {
        use crate::facts::Term;
        match (t, v) {
            (Term::Val(_), Val::Lit(Lit::Int(c))) => Some(Poly::constant(i128::from(*c))),
            (Term::Val(_), Val::Name(m))
                if !self.slots.whole(m.index())
                    && !self.slots.list(m.index())
                    && self.view(*m).is_none() =>
            {
                Some(Poly::var(m.index(), 1))
            }
            (Term::Val(_), Val::Name(m)) if self.slots.words(m.index()) => {
                let at = get_at(self.elems_of(&Place::Name(*m))?, self.slots.bound())?;
                Some(Poly::var(at, 1))
            }
            (Term::Len(_), Val::Lit(Lit::Str(text))) => Some(Poly::constant(text.len() as i128)),
            (Term::Len(_), Val::Name(m)) => crate::vcgen::ex_poly(&self.length_of(*m).ok()?),
            (Term::Field(r, i), Val::Name(m)) if r.index() == 0 => {
                let (t, p) = crate::elide::payload(*i)?;
                let (tag, variants) = self.slots.sum(m.index())?;
                let v = variants.get(usize::try_from(t).ok()?)?;
                bounds(v.held.get(p)?)?;
                Some(Poly::var(tag + v.past + p, 1))
            }
            (t, Val::Name(m)) => {
                let types = self.contract?.types;
                let y = field_slot(self.body, self.slots, types, m.index(), t)?;
                Some(Poly::var(y, 1))
            }
            _ => None,
        }
    }

    /// [`Arrays::term_poly`] of a fact of `g`'s about its parameter `k`, of
    /// the call's argument `v`: a field's only of an argument of the
    /// parameter's type.
    fn arg_poly(&self, g: FnId, k: usize, t: &crate::facts::Term, v: &Val) -> Option<Poly> {
        use crate::facts::Term;
        if let (Term::Field(..) | Term::Col(..), Val::Name(m)) = (t, v) {
            let c = self.contract?;
            let resolved = |ty| vyrn_frontend::types::resolved(ty, c.types);
            let ty = c.contracts.params.get(&g)?.get(k)?;
            if resolved(&self.body.names[m.index()].ty) != resolved(ty) {
                return None;
            }
        }
        self.term_poly(t, v)
    }

    /// Fact `f` over the values `at` gives each named term, or `None` where it
    /// gives a term none.
    fn fact_poly(
        f: &crate::facts::Lin,
        at: impl Fn(&crate::facts::Term) -> Option<Poly>,
    ) -> Option<Poly> {
        (f.terms.iter()).try_fold(Poly::constant(i128::from(f.c)), |p, (t, k)| {
            Some(p.plus(&at(t)?.scale(i128::from(*k)), 1))
        })
    }

    /// The goals that `fs` hold ([`Arrays::fact_poly`]). One the model cannot
    /// state is a goal no proof closes, and leaves the others theirs.
    fn facts_shown(
        &self,
        fs: &[crate::facts::Lin],
        at: impl Fn(&crate::facts::Term) -> Option<Poly>,
    ) -> Stmt {
        let goal = |f| Self::fact_poly(f, &at).unwrap_or(Poly::constant(-1));
        self.goals(fs.iter().map(goal).collect())
    }

    /// Whether a call of `g` from this body lies in the body's recursion,
    /// where it assumes no `post` of `g`.
    fn recursive(&self, c: &Contracts, g: FnId) -> bool {
        match (self.body.id, c.group.get(&g)) {
            (Some(f), Some(k)) => c.group.get(&f) == Some(k),
            _ => true,
        }
    }

    /// A slot no oracle's value passes through, which holds a condition
    /// between its set and the branch on it: the last temporary a ghost
    /// may take ([`reghost`]), where the body has no ghost; the test slot,
    /// where it has.
    pub(super) fn spare(&self) -> usize {
        match self.ghosts.known.is_empty() {
            true => self.slots.ghost + GHOSTS + REGHOSTS - 1,
            false => self.slots.test,
        }
    }

    /// `yes` where `test` holds and `no` where it does not.
    pub(super) fn by_test(&self, test: Ex, yes: Vec<Stmt>, no: Vec<Stmt>) -> Stmt {
        let spare = self.spare();
        let branch = Stmt::Ite(Ex::Var(spare), yes, no);
        Stmt::Block(vec![Stmt::Set(spare, test), branch])
    }

    /// The word a check reads.
    pub(super) fn word(&self, v: &Val) -> Result<Poly, Unfit> {
        match self.val(v)? {
            Ex::Var(x) => Ok(Poly::var(x, 1)),
            Ex::Lit(v) => Ok(Poly::constant(v)),
            _ => Err("an index other than a name or a literal"),
        }
    }

    /// The length the type of the array at `p` states.
    pub(super) fn stated_length(&self, p: &Place) -> Option<usize> {
        let ty = match (self.place_type(p), p) {
            (Some(ty), _) => ty,
            (None, Place::Name(n)) => self.body.names[n.index()].ty.clone(),
            _ => return None,
        };
        let (k, _, n) = ty.as_inline()?;
        (k == vyrn_frontend::ast::Intrinsic::ArrayN).then_some(n)
    }

    /// The length of the array at `p`, which a check reads.
    pub(super) fn place_length(&self, p: &Place) -> Result<Poly, Unfit> {
        if let Some(n) = self.stated_length(p) {
            return Ok(Poly::constant(n as i128));
        }
        match self.inner_len(p) {
            Some(e) => crate::vcgen::ex_poly(&e).ok_or("an index past the atoms"),
            None => {
                let len = len_at(self.of(p)?).ok_or("an array past a clause's atoms")?;
                Ok(Poly::var(len, 1))
            }
        }
    }

    /// `then` where result name `n` is at least zero.
    fn where_natural(&self, n: Name, then: Vec<Stmt>) -> Stmt {
        let spare = self.spare();
        let ge = Ex::Op(Calc::Le, vec![Ex::Lit(0), Ex::Var(n.index())]);
        Stmt::Block(vec![
            Stmt::Set(spare, ge),
            Stmt::Ite(Ex::Var(spare), then, Vec::new()),
        ])
    }

    /// Facts `fs` of the result name `n`, each as `state` puts it: one over
    /// what a variant holds only where `n` is that variant, and `None` where
    /// `state` or the model has no reading of one.
    fn by_variant(
        &self,
        n: Name,
        fs: &[crate::facts::Lin],
        state: impl Fn(&[crate::facts::Lin]) -> Option<Stmt>,
    ) -> Option<Vec<Stmt>> {
        use crate::facts::Term;
        let variant = |f: &crate::facts::Lin| {
            f.terms.iter().find_map(|(t, _)| match t {
                Term::Field(r, i) if r.index() == 0 => crate::elide::payload(*i).map(|(t, _)| t),
                _ => None,
            })
        };
        let mut of: BTreeMap<Option<u64>, Vec<crate::facts::Lin>> = BTreeMap::new();
        for f in fs {
            of.entry(variant(f)).or_default().push(f.clone());
        }
        (of.iter())
            .map(|(t, fs)| {
                let then = state(fs)?;
                let Some(t) = t else {
                    return Some(then);
                };
                let (tag, _) = self.slots.sum(n.index())?;
                let spare = self.spare();
                let is = Ex::Op(Calc::Eq, vec![Ex::Var(tag), Ex::Lit(i128::from(*t))]);
                Some(Stmt::Block(vec![
                    Stmt::Set(spare, is),
                    Stmt::Ite(Ex::Var(spare), vec![then], Vec::new()),
                ]))
            })
            .collect()
    }

    /// What a return of `ret` shows of this body's `post`: its facts,
    /// where a Bool result returns `true`, and its `when` facts, where an
    /// integer result is at least zero.
    pub(super) fn post_shown(&self, ret: Option<&Val>) -> Vec<Stmt> {
        use crate::facts::{Lin, Term};
        let Some((post, when)) = (self.contract)
            .filter(|c| c.oblige)
            .zip(self.body.id)
            .and_then(|(c, f)| c.shows.post.get(&f))
        else {
            return Vec::new();
        };
        let at = |t: &Term| -> Option<Poly> {
            match t.name()?.index().checked_sub(1) {
                None => self.term_poly(t, ret?),
                Some(k) if matches!(t, Term::Len(_)) && self.steady(self.body.id, k) => {
                    Some(Poly::var(self.marks(k, false)?.length, 1))
                }
                Some(k) => self.term_poly(t, &Val::Name(*self.body.params.get(k)?)),
            }
        };
        let show = |fs: &[Lin]| self.facts_shown(fs, at);
        let never = || show(&[Lin::k(-1)]);
        let boolean = match ret {
            Some(Val::Lit(Lit::Bool(_))) => true,
            Some(Val::Name(n)) => self.body.names[n.index()].ty == Type::Bool,
            _ => false,
        };
        let mut out = Vec::new();
        if !post.is_empty() {
            out.extend(match (boolean, ret) {
                (false, Some(Val::Name(n))) => {
                    match self.by_variant(*n, post, |fs| Some(show(fs))) {
                        Some(ss) => Some(Stmt::Block(ss)),
                        None => Some(never()),
                    }
                }
                (false, _) => Some(show(post)),
                (true, Some(Val::Lit(Lit::Bool(b)))) => b.then(|| show(post)),
                (true, Some(Val::Name(n))) => Some(Stmt::Ite(
                    self.index(Ex::Var(n.index())),
                    vec![show(post)],
                    Vec::new(),
                )),
                (true, _) => Some(never()),
            });
        }
        if !when.is_empty() {
            out.extend(match ret {
                Some(Val::Lit(Lit::Int(c))) => (*c >= 0).then(|| show(when)),
                Some(Val::Name(n)) if !boolean && !self.slots.list(n.index()) => {
                    Some(self.where_natural(*n, vec![show(when)]))
                }
                _ => Some(never()),
            });
        }
        out
    }

    /// What call row `s` lets the model assume of its callee's `post`,
    /// after the call: each fact over the result and over arguments the
    /// call only reads, where the call lies outside this body's recursion.
    fn post_assumed(&self, s: &St) -> Vec<Stmt> {
        use crate::facts::Term;
        use vyrn_frontend::ast::Capability;
        let (n, rhs) = match s {
            St::Let(n, rhs) => (Some(*n), rhs),
            St::Do { rhs, .. } => (None, rhs),
            _ => return Vec::new(),
        };
        let Rhs::Call { args, .. } = rhs else {
            return Vec::new();
        };
        let Some(c) = self.contract else {
            return Vec::new();
        };
        let Some(g) = c.contracts.runs(rhs) else {
            return Vec::new();
        };
        let Some((post, when)) = c.contracts.post.get(&g) else {
            return Vec::new();
        };
        if self.recursive(c.contracts, g) {
            return Vec::new();
        }
        // A name the call may write holds another value after it, and so
        // does every name of its array.
        let written: Vec<usize> = (args.iter())
            .filter(|(_, cap)| *cap != Capability::Read)
            .filter_map(|(a, _)| match a {
                Arg::Place(p) => p.root(),
                Arg::Val(Val::Name(m)) => Some(*m),
                Arg::Val(_) => None,
            })
            .map(|m| self.root[m.index()])
            .collect();
        let at = |t: &Term| -> Option<Poly> {
            let k = t.name()?.index().checked_sub(1);
            // No row of the model writes the slots of a name a call takes.
            if let (Some(k), Term::Len(_)) = (k, t) {
                if self.steady(Some(g), k) {
                    let (Arg::Val(v), Capability::Consume) = args.get(k)? else {
                        return None;
                    };
                    return self.term_poly(t, v);
                }
            }
            let v = match k {
                None => Val::Name(n?),
                Some(k) => match args.get(k)? {
                    (_, cap) if *cap != Capability::Read => return None,
                    (Arg::Val(v), _) => v.clone(),
                    (Arg::Place(Place::Name(m)), _) => Val::Name(*m),
                    (Arg::Place(_), _) => return None,
                },
            };
            match v {
                Val::Name(m) if Some(m) != n && written.contains(&self.root[m.index()]) => None,
                v => match k {
                    Some(k) => self.arg_poly(g, k, t, &v),
                    None => self.term_poly(t, &v),
                },
            }
        };
        let each = |fs: &[crate::facts::Lin]| -> Vec<Poly> {
            (fs.iter()).filter_map(|f| Self::fact_poly(f, at)).collect()
        };
        // What a variant of the result holds is known only where it is that
        // variant.
        let (held, post): (Vec<_>, Vec<_>) = (post.iter().cloned()).partition(|f| {
            (f.terms.iter()).any(|(t, _)| matches!(t, Term::Field(r, _) if r.index() == 0))
        });
        let (ps, ws) = (each(&post), each(when));
        let boolean = n.is_some_and(|n| self.body.names[n.index()].ty == Type::Bool);
        let mut out = Vec::new();
        if !ps.is_empty() {
            let a = self.given(ps);
            out.push(match (boolean, n) {
                (true, Some(n)) => Stmt::Ite(Ex::Var(n.index()), vec![a], Vec::new()),
                _ => a,
            });
        }
        let assume = |fs: &[crate::facts::Lin]| Some(self.given(each(fs)));
        let held = n.and_then(|n| self.by_variant(n, &held, assume));
        out.extend(held.into_iter().flatten());
        if let (false, Some(n)) = (ws.is_empty(), n) {
            if !boolean && !self.slots.list(n.index()) && !self.slots.whole(n.index()) {
                out.push(self.where_natural(n, vec![self.given(ws)]));
            }
        }
        out
    }

    /// What a return shows: each record parameter it may have changed.
    pub(super) fn at_return(&mut self) -> Vec<Stmt> {
        let params: Vec<Name> = (self.body.params.iter())
            .filter(|p| self.dirty[p.index()] && !self.shown[p.index()])
            .copied()
            .collect();
        (params.into_iter())
            .filter_map(|p| self.showing(p.index(), ""))
            .collect()
    }

    /// What row `s` lets the model assume of the record invariants after it
    /// runs: a record a call answers, or one read from an element, a key or
    /// module state, holds its type's, and so does a record name a call
    /// modifies, or the record in its field, which the callee shows at its
    /// return.
    pub(super) fn assumed(&mut self, s: &St) -> Vec<Stmt> {
        if self.contract.is_none() {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut parts = Vec::new();
        match s {
            St::Let(n, Rhs::Call { .. }) => names.push(*n),
            St::Let(n, Rhs::Read(p) | Rhs::Take(p)) if Self::held_elsewhere(p) => names.push(*n),
            _ => {}
        }
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, cap) in args {
                if *cap != vyrn_frontend::ast::Capability::Modify {
                    continue;
                }
                match a {
                    Arg::Place(Place::Name(m)) | Arg::Val(Val::Name(m)) => names.push(*m),
                    Arg::Place(p) => parts.extend(p.root().zip(field_path(p))),
                    Arg::Val(_) => {}
                }
            }
        }
        let mut out = self.arrives(&names);
        let of = self.contract.map(|c| c.contracts);
        for (n, part) in parts {
            let ps: Vec<Poly> = (self.invariants(of, n.index(), &part).into_iter())
                .flatten()
                .collect();
            if !ps.is_empty() {
                out.push(self.given(ps));
            }
        }
        out.extend(self.post_assumed(s));
        out
    }

    /// That each record of `names` holds its invariants as a row binds it,
    /// where the row that made it showed them: a call's result, an element, or
    /// a payload, which no row writes in place.
    pub(super) fn arrives(&mut self, names: &[Name]) -> Vec<Stmt> {
        if self.contract.is_none() {
            return Vec::new();
        }
        for n in names {
            self.shown[n.index()] = true;
        }
        (names.iter())
            .map(|n| self.invariant(n.index()))
            .filter(|ps| !ps.is_empty())
            .map(|ps| self.given(ps))
            .collect()
    }

    /// [`Arrays::shown`] after row `s`: a write into a name, a take or a
    /// modifying call of a part of it, or a new binding of it leaves it
    /// unshown, and so does every row that holds rows, for each name.
    pub(super) fn unshow(&mut self, s: &St) {
        if self.contract.is_none() {
            return;
        }
        match s {
            St::If { .. } | St::Loop { .. } | St::Switch { .. } | St::Block { .. } => {
                self.shown.fill(false);
            }
            St::Store { place, .. } | St::Let(_, Rhs::Take(place)) => {
                if let Some(n) = place.root() {
                    self.shown[n.index()] = false;
                }
            }
            _ => {}
        }
        if let St::Let(n, _) = s {
            self.shown[n.index()] = false;
        }
        if let St::Let(_, Rhs::Call { args, .. })
        | St::Do {
            rhs: Rhs::Call { args, .. },
            ..
        } = s
        {
            for (a, _) in args {
                if let Arg::Place(p) = a {
                    if let Some(n) = p.root() {
                        self.shown[n.index()] = false;
                    }
                }
            }
        }
    }
}
