//! The orders that answer "which entry has this name" and "which stands here" on an
//! [`Analysis`] without a walk over the document for each token.

use super::*;
use std::cmp::Ordering;

/// Indexes into a list, sorted by a key. Entries of one key keep the list's order.
#[derive(Debug, Clone)]
struct Sorted(Vec<u32>);

impl Sorted {
    fn by<'a, T, K: Ord>(list: &'a [T], key: impl Fn(&'a T) -> K) -> Sorted {
        let mut order: Vec<u32> = (0..list.len() as u32).collect();
        order.sort_by(|&a, &b| key(&list[a as usize]).cmp(&key(&list[b as usize])));
        Sorted(order)
    }

    /// The indexes of the entries `cmp` calls equal, in the list's order. `cmp` says how an
    /// entry's key compares with the one looked for.
    fn equal<'s, 'a, T>(&'s self, list: &'a [T], cmp: impl Fn(&'a T) -> Ordering) -> &'s [u32] {
        let from = (self.0).partition_point(|&i| cmp(&list[i as usize]).is_lt());
        let rest = &self.0[from..];
        &rest[..rest.partition_point(|&i| cmp(&list[i as usize]).is_eq())]
    }
}

/// Built at the first question and kept with the [`Analysis`].
#[derive(Debug, Clone)]
pub(super) struct Index {
    words: Sorted,
    symbols_by_name: Sorted,
    symbols_by_place: Sorted,
    locals_by_name: Sorted,
    locals_by_place: Sorted,
    fields_by_name: Sorted,
    fields_by_place: Sorted,
    impls_by_type: QuickMap<Option<String>, Vec<u32>>,
    impls_by_place: Sorted,
    protocols_by_name: Sorted,
    protocols_by_place: Sorted,
    bounds: Sorted,
    /// Of the namespaces, then of the homes: their order, and their members'.
    spaces: [(Sorted, Vec<Sorted>); 2],
    memory: Sorted,
}

/// Where the open document writes the name `site` is about.
fn place(site: &Option<Site>) -> Option<(usize, usize)> {
    (site.as_ref().filter(|s| s.is_here())).map(|s| (s.line, s.col))
}

fn symbol_place(s: &Symbol) -> Option<(usize, usize)> {
    s.file.is_none().then_some((s.line, s.col))
}

impl Index {
    fn of(a: &Analysis) -> Index {
        let space = |list: &[NamespaceInfo]| {
            let members = |n: &NamespaceInfo| Sorted::by(&n.members, |m| &m.name);
            (
                Sorted::by(list, |n| &n.name),
                list.iter().map(members).collect(),
            )
        };
        let mut impls_by_type: QuickMap<Option<String>, Vec<u32>> = QuickMap::default();
        for (i, (t, _)) in a.impl_members.iter().enumerate() {
            let key = crate::types::type_key(t).map(Cow::into_owned);
            impls_by_type.entry(key).or_default().push(i as u32);
        }
        Index {
            words: Sorted::by(&a.words, |&w| w),
            symbols_by_name: Sorted::by(&a.symbols, |s| &s.name),
            symbols_by_place: Sorted::by(&a.symbols, symbol_place),
            locals_by_name: Sorted::by(&a.locals, |b| (b.fn_line, &b.name)),
            locals_by_place: Sorted::by(&a.locals, |b| (b.line, b.col)),
            fields_by_name: Sorted::by(&a.record_fields, |f| (&f.of, &f.completion.label)),
            fields_by_place: Sorted::by(&a.record_fields, |f| place(&f.site)),
            impls_by_type,
            impls_by_place: Sorted::by(&a.impl_members, |(_, m)| place(&m.site)),
            protocols_by_name: Sorted::by(&a.protocol_members, |m| &m.protocol),
            protocols_by_place: Sorted::by(&a.protocol_members, |m| place(&m.site)),
            bounds: Sorted::by(&a.type_param_bounds, |(line, ..)| *line),
            spaces: [space(&a.namespaces), space(&a.homes)],
            memory: Sorted::by(&a.memory, |m| (m.line, &m.name)),
        }
    }
}

impl Analysis {
    fn index(&self) -> &Index {
        self.index.get_or_init(|| Index::of(self))
    }

    /// The tokens of `line`, in order.
    pub(super) fn tokens_on(&self, line: usize) -> &[TokenInfo] {
        let from = self.tokens.partition_point(|t| t.line < line);
        let rest = &self.tokens[from..];
        &rest[..rest.partition_point(|t| t.line == line)]
    }

    pub(super) fn is_word(&self, at: (usize, usize)) -> bool {
        let found = self.index().words.equal(&self.words, |w| w.cmp(&at));
        !found.is_empty()
    }

    /// Every top-level symbol named `name`.
    pub(super) fn symbols_named(&self, name: &str) -> impl Iterator<Item = &Symbol> {
        let order = &self.index().symbols_by_name;
        let found = order.equal(&self.symbols, |s| s.name.as_str().cmp(name));
        found.iter().map(|&i| &self.symbols[i as usize])
    }

    /// The symbol the open document declares at `at`.
    pub(super) fn symbol_at(&self, at: (usize, usize)) -> Option<&Symbol> {
        let order = &self.index().symbols_by_place;
        let found = order.equal(&self.symbols, |s| symbol_place(s).cmp(&Some(at)));
        found.first().map(|&i| &self.symbols[i as usize])
    }

    /// The bindings named `name` of the function that starts at `fn_line`.
    pub(super) fn locals_named(
        &self,
        fn_line: usize,
        name: &str,
    ) -> impl Iterator<Item = &LocalBinding> {
        let order = &self.index().locals_by_name;
        let found = order.equal(&self.locals, |b| {
            (b.fn_line, b.name.as_str()).cmp(&(fn_line, name))
        });
        found.iter().map(|&i| &self.locals[i as usize])
    }

    /// The binding whose name stands at `at`.
    pub(super) fn local_declared(&self, at: (usize, usize)) -> Option<&LocalBinding> {
        let order = &self.index().locals_by_place;
        let found = order.equal(&self.locals, |b| (b.line, b.col).cmp(&at));
        found.first().map(|&i| &self.locals[i as usize])
    }

    /// The field `name` of the record `of`.
    pub(super) fn field_named(&self, of: &str, name: &str) -> Option<&RecordField> {
        let order = &self.index().fields_by_name;
        let found = order.equal(&self.record_fields, |f| {
            (f.of.as_str(), f.completion.label.as_str()).cmp(&(of, name))
        });
        found.first().map(|&i| &self.record_fields[i as usize])
    }

    /// The field the open document declares at `at`.
    pub(super) fn field_at(&self, at: (usize, usize)) -> Option<&RecordField> {
        let order = &self.index().fields_by_place;
        let found = order.equal(&self.record_fields, |f| place(&f.site).cmp(&Some(at)));
        found.first().map(|&i| &self.record_fields[i as usize])
    }

    /// The method the open document declares at `at`, an impl's before a protocol's.
    pub(super) fn method_at(&self, at: (usize, usize)) -> Option<&MethodDecl> {
        let (i, p) = (
            &self.index().impls_by_place,
            &self.index().protocols_by_place,
        );
        let found = i.equal(&self.impl_members, |(_, m)| place(&m.site).cmp(&Some(at)));
        if let Some(&i) = found.first() {
            return Some(&self.impl_members[i as usize].1);
        }
        let found = p.equal(&self.protocol_members, |m| place(&m.site).cmp(&Some(at)));
        found.first().map(|&i| &self.protocol_members[i as usize])
    }

    /// The methods every impl for `ty` defines. A generic type's impl answers for
    /// each of its instances.
    pub(super) fn impls_for<'a>(
        &'a self,
        ty: &Type,
    ) -> impl Iterator<Item = &'a MethodDecl> + use<'a> {
        let key = crate::types::type_key(ty).map(Cow::into_owned);
        let found = self.index().impls_by_type.get(&key);
        let found = found.map_or(&[][..], Vec::as_slice);
        let of = key.is_none().then(|| ty.clone());
        (found.iter())
            .map(|&i| &self.impl_members[i as usize])
            .filter(move |(t, _)| of.as_ref().is_none_or(|of| t == of))
            .map(|(_, m)| m)
    }

    /// The members of the protocols `names` holds, in the order of the declarations.
    pub(super) fn members_of_protocols<'a>(
        &'a self,
        names: &[&str],
    ) -> impl Iterator<Item = &'a MethodDecl> + use<'a> {
        let order = &self.index().protocols_by_name;
        let of = |n: &&str| {
            let cmp = |m: &MethodDecl| m.protocol.as_str().cmp(n);
            order.equal(&self.protocol_members, cmp).iter().copied()
        };
        let mut found: Vec<u32> = names.iter().flat_map(of).collect();
        found.sort_unstable();
        found.dedup();
        (found.into_iter()).map(|i| &self.protocol_members[i as usize])
    }

    /// The bounds of the type parameter `param` of the function that starts at `fn_line`.
    pub(super) fn bounds_of<'a>(
        &'a self,
        fn_line: usize,
        param: &'a str,
    ) -> impl Iterator<Item = &'a String> {
        let order = &self.index().bounds;
        let found = order.equal(&self.type_param_bounds, |(line, ..)| line.cmp(&fn_line));
        (found.iter())
            .map(|&i| &self.type_param_bounds[i as usize])
            .filter(move |(_, p, _)| p == param)
            .flat_map(|(.., bounds)| bounds)
    }

    /// The namespace `name`, or with `home` the home of the type `name`, and its member
    /// `member`, where it has one.
    pub(super) fn space(
        &self,
        home: bool,
        name: &str,
        member: &str,
    ) -> Option<(&NamespaceInfo, Option<&Symbol>)> {
        let list = match home {
            true => &self.homes,
            false => &self.namespaces,
        };
        let (order, members) = &self.index().spaces[usize::from(home)];
        let &at = (order.equal(list, |n| n.name.as_str().cmp(name))).first()?;
        let ns = &list[at as usize];
        let found = members[at as usize].equal(&ns.members, |m| m.name.as_str().cmp(member));
        Some((ns, found.first().map(|&i| &ns.members[i as usize])))
    }

    /// Whether the value bound to `b` stops being live on `line`.
    pub(super) fn ends_on(&self, b: &LocalBinding, line: usize) -> bool {
        let order = &self.index().memory;
        let found = order.equal(&self.memory, |m| (m.line, &m.name).cmp(&(b.line, &b.name)));
        (found.iter()).any(|&i| self.memory[i as usize].last_use == Some(line))
    }
}
