//! An array of which a body only asks the length: the read of it stands for a loop that
//! counts, which joins the code that makes the array as any other reader does.

use vyrn_frontend::ast::{BinOp, NodeId, Type};
use vyrn_frontend::core::{rows, Body, Lit, Name, Op, Place, Rhs, St, Val};

use super::{another, names, releases, set};

/// The last row of `list` from `list[a]` that changes the array `out`, if the rows after it
/// ask its length and name it nowhere else but in its release.
pub(super) fn asked(list: &[St], a: usize, out: Name) -> Option<usize> {
    let only = |s: &St| {
        let mut all = rows(std::slice::from_ref(s));
        all.all(|(s, _)| !names(s, out) || releases(s, out) || length(s, out).is_some())
    };
    let at = (a + 1..list.len()).rev().find(|i| !only(&list[*i]));
    let at = at.unwrap_or(a);
    let mut after = rows(&list[at + 1..]);
    after.any(|(s, _)| length(s, out).is_some()).then_some(at)
}

/// A row that reads the length of `out` to a name of its own, which [`answer`] then gives to
/// each row of `list` that asks it.
pub(super) fn ask(list: &[St], out: Name, body: &mut Body) -> Option<St> {
    let like = rows(list).find_map(|(s, _)| length(s, out))?;
    let of = Place::Field(Box::new(Place::Name(out)), "length".into());
    Some(St::Let(another(like, body), Rhs::Read(of)))
}

/// Gives each row of `list` that asks the length of `out` the counted `n`, and takes the
/// releases of `out` away.
pub(super) fn answer(list: &mut Vec<St>, out: Name, n: Name) {
    list.retain(|s| !releases(s, out));
    for s in list {
        if let Some(to) = length(s, out) {
            *s = St::Let(to, Rhs::Val(Val::Name(n)));
        }
        for l in s.lists_mut() {
            answer(l, out, n);
        }
    }
}

/// The name the row `s` binds to the length of `out`.
pub(super) fn length(s: &St, out: Name) -> Option<Name> {
    match s {
        St::Let(n, Rhs::Read(Place::Field(of, f))) if **of == Place::Name(out) && f == "length" => {
            Some(*n)
        }
        _ => None,
    }
}

/// The rows that bind `n` to the count of the items of `out`, as the core states
/// `for x in out { count = count + 1 }`.
pub(super) fn loops(n: Name, out: Name, body: &mut Body) -> Vec<St> {
    let mut name = || another(n, body);
    let [count, next, view, len, at, item, step, test] = std::array::from_fn(|_| name());
    body.names[test.index()].ty = Type::Bool;
    let int = |i| Val::Lit(Lit::Int(i));
    let add = |to: Name| {
        Rhs::Prim(
            Op::Bin(BinOp::Add),
            vec![Val::Name(to), int(1)],
            Default::default(),
        )
    };
    let site = NodeId::NONE;
    let ends = St::If {
        cond: Val::Name(test),
        then: Vec::new(),
        els: vec![St::Break { site, line: 0 }],
        site,
    };
    let turn = St::Block {
        site,
        body: vec![
            St::Let(
                item,
                Rhs::Read(Place::Elem(Box::new(Place::Name(view)), Val::Name(at))),
            ),
            St::Let(step, add(at)),
            set(at, Val::Name(step)),
            St::Let(next, add(count)),
            set(count, Val::Name(next)),
        ],
        memory: vyrn_frontend::core::Memory::Around,
    };
    let less = Rhs::Prim(
        Op::Bin(BinOp::Lt),
        vec![Val::Name(at), Val::Name(len)],
        Default::default(),
    );
    vec![
        St::Let(count, Rhs::Val(int(0))),
        St::Let(view, Rhs::Read(Place::Name(out))),
        St::Let(
            len,
            Rhs::Read(Place::Field(Box::new(Place::Name(view)), "length".into())),
        ),
        St::Let(at, Rhs::Val(int(0))),
        St::Loop {
            body: vec![St::Let(test, less), ends, turn],
            site,
            invariant: None,
            lanes: None,
        },
        St::Let(n, Rhs::Val(Val::Name(count))),
    ]
}
