//! What a trap leaves of a value with a `where` rule.
//!
//! A program that serves runs on after a trap ([`TRAPPED_EXPORT`]). A `modify` parameter may
//! name module state, and a group of stores into its fields breaks the rule until the check
//! after the last one. So a trap in between, the check's own included, would leave state that
//! later code reads with no check, because the rule removed it.
//!
//! Before the first store of such a group the function notes the old value of each part that
//! the rule reads and the group writes, and after the check it forgets them. The next call of
//! the host's ([`Undo::enter`]) puts noted values back. A group calls no function of the
//! program, so one note holds all there is. Where a part cannot be put back, as an array that
//! got shorter, that call ends the program.

use super::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use vyrn_frontend::core::Place as At;

/// The note: how many parts it holds, then two words for each, its address below its
/// [`Part::op`] and its value.
const HEAD: u32 = 16;
const ROW: u32 = 16;
const MOST: usize = 8;
const OP: u32 = 56;

/// The address of the note and of the sentence that ends a program, and the function that puts
/// the values back.
#[derive(Clone, Copy)]
pub(super) struct Undo {
    note: u32,
    says: u32,
    mend: u32,
}

/// One part of a value, by its offset.
enum Part {
    /// This many bytes with no heap.
    Bytes(u32, u32),
    /// An array that only grows: its length.
    Len(u32),
    /// A block the group replaces: its word. The old block lives until the check.
    Word(u32, Type, Cell<u32>),
    /// What no note can put back.
    Lost,
}

impl Part {
    fn op(&self) -> i64 {
        match self {
            Part::Lost => 0,
            Part::Bytes(_, n) => i64::from(*n),
            Part::Len(_) => 16,
            Part::Word(..) => 17,
        }
    }

    fn off(&self) -> u32 {
        match self {
            Part::Bytes(o, _) | Part::Len(o) | Part::Word(o, ..) => *o,
            Part::Lost => 0,
        }
    }
}

/// A group of stores into the parameter `of`.
pub(super) struct Group {
    of: Name,
    parts: Vec<Part>,
    line: usize,
}

/// The groups of a body by the rows they start before and end after, and the stores whose old
/// block waits for the end, each with its part.
#[derive(Default)]
pub(super) struct Groups {
    opens: HashMap<*const St, Rc<Group>>,
    closes: HashMap<*const St, Rc<Group>>,
    keeps: HashMap<*const St, (Rc<Group>, usize)>,
    /// The rows that rebuild a parameter that is one array, whose new block the place names
    /// from then on.
    moves: HashMap<*const St, Name>,
}

/// How a row writes a field.
#[derive(Clone, Copy, PartialEq)]
enum Write {
    Scalar,
    Replaced,
    Grown,
    Other,
}

/// Whether some function of `program` takes a value with a rule as `modify`.
fn lends(program: &Program, types: &QuickMap<String, TypeDecl>) -> bool {
    program.functions.iter().any(|f| {
        f.params.iter().any(|p| {
            p.capability == Capability::Modify
                && ftypes::decl_name(&p.ty)
                    .and_then(|n| types.get(n))
                    .is_some_and(|d| d.predicate.is_some())
        })
    })
}

impl Undo {
    /// The note of a program that runs on after a trap and lends values with a rule.
    pub fn of(
        m: &mut Module,
        rt: &Rt,
        program: &Program,
        types: &QuickMap<String, TypeDecl>,
    ) -> Option<Undo> {
        lends(program, types).then(|| {
            let says = vyrn_frontend::trap::line(
                "an earlier trap left a value of the module's state with a broken `where` rule",
            );
            let says = rt.intern(m, &says);
            let note = m.reserve(HEAD + ROW * MOST as u32, 8);
            let mend = m.func(&[], &[], &[], 0, |b| mend(b, note, says, rt.trap));
            Undo { note, says, mend }
        })
    }

    /// Puts back what a trap left noted: the start of each function the host calls.
    pub fn enter(&self, b: &mut Frame) {
        b.addr(self.note)
            .ins(&Instruction::I32Load(word_at(0)))
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::Call(self.mend))
            .ins(&Instruction::End);
    }

    /// `index` with [`Undo::enter`] before it.
    pub fn entry(
        &self,
        m: &mut Module,
        index: u32,
        params: &[ValType],
        results: &[ValType],
    ) -> u32 {
        m.func(params, results, &[], 0, |b| {
            self.enter(b);
            for i in 0..params.len() as u32 {
                b.ins(&Instruction::LocalGet(i));
            }
            b.ins(&Instruction::Call(index));
        })
    }
}

/// The body of [`Undo::mend`]. A part on the stack was the trapped call's own, so it is left.
fn mend(b: &mut Frame, note: u32, says: u32, trap: u32) {
    use Instruction as I;
    let (row, at, p) = (b.addr_local(), b.addr_local(), b.addr_local());
    let (left, op) = (b.local(ValType::I32), b.local(ValType::I32));
    let v = b.local(ValType::I64);
    let lost = |b: &mut Frame| {
        b.addr(says).ins(&I::Call(trap)).ins(&I::Unreachable);
    };
    b.addr(note + HEAD).ins(&I::LocalSet(row));
    b.addr(note)
        .ins(&I::I32Load(word_at(0)))
        .ins(&I::LocalSet(left));
    b.ins(&I::Loop(BlockType::Empty));
    b.ins(&I::LocalGet(row))
        .ins(&I::I64Load(at_(0)))
        .ins(&I::LocalTee(v))
        .ins(&I::I64Const(i64::from(OP)))
        .ins(&I::I64ShrU)
        .ins(&I::I32WrapI64)
        .ins(&I::LocalSet(op));
    b.ins(&I::LocalGet(v))
        .ins(&I::I64Const((1 << OP) - 1))
        .ins(&I::I64And)
        .addr_of_i64()
        .ins(&I::LocalSet(at));
    b.ins(&I::LocalGet(row))
        .ins(&I::I64Load(at_(8)))
        .ins(&I::LocalSet(v));
    b.addr(wasm::DATA_BASE)
        .ins(&I::LocalGet(at))
        .addr_le()
        .ins(&I::If(BlockType::Empty));
    let case = |b: &mut Frame, n: i32, f: &dyn Fn(&mut Frame)| {
        b.ins(&I::LocalGet(op))
            .ins(&I::I32Const(n))
            .ins(&I::I32Eq)
            .ins(&I::If(BlockType::Empty));
        f(b);
        b.ins(&I::End);
    };
    case(b, 0, &lost);
    for (n, store) in [
        (1, I::I64Store8(mem_arg(0, 0))),
        (2, I::I64Store16(mem_arg(0, 1))),
        (4, I::I64Store32(mem_arg(0, 2))),
        (8, I::I64Store(at_(0))),
    ] {
        case(b, n, &|b| {
            b.ins(&I::LocalGet(at)).ins(&I::LocalGet(v)).ins(&store);
        });
    }
    case(b, 16, &|b| {
        b.ins(&I::LocalGet(at)).load_addr(0).ins(&I::LocalTee(p));
        b.ins(&I::I64Load(at_(arr_len())))
            .ins(&I::LocalGet(v))
            .ins(&I::I64LtS)
            .ins(&I::If(BlockType::Empty));
        lost(b);
        b.ins(&I::End);
        b.ins(&I::LocalGet(p))
            .ins(&I::I64Load(at_(arr_len())))
            .ins(&I::LocalGet(v))
            .ins(&I::I64GtS)
            .ins(&I::If(BlockType::Empty))
            .ins(&I::LocalGet(p))
            .ins(&I::LocalGet(v))
            .ins(&I::I64Store(at_(arr_len())))
            .ins(&I::End);
    });
    case(b, 17, &|b| {
        b.ins(&I::LocalGet(at))
            .ins(&I::LocalGet(v))
            .addr_of_i64()
            .store_addr(0);
    });
    b.ins(&I::End);
    b.ins(&I::LocalGet(row))
        .addr(ROW)
        .addr_add()
        .ins(&I::LocalSet(row));
    b.ins(&I::LocalGet(left))
        .ins(&I::I32Const(1))
        .ins(&I::I32Sub)
        .ins(&I::LocalTee(left))
        .ins(&I::BrIf(0))
        .ins(&I::End);
    b.addr(note)
        .ins(&I::I32Const(0))
        .ins(&I::I32Store(word_at(0)));
}

fn at_(off: u32) -> MemArg {
    super::at(off)
}

/// The name `p` is a part of, and the steps to it.
fn root(mut p: &At) -> Option<(Name, Vec<&At>)> {
    let mut steps = Vec::new();
    loop {
        match p {
            At::Name(n) => {
                steps.reverse();
                return Some((*n, steps));
            }
            At::Global(_) => return None,
            At::Field(q, _) | At::Elem(q, _) | At::Key(q, _) => {
                steps.push(p);
                p = q;
            }
        }
    }
}

/// Each write `s` makes through `of`, its lists included, with the row: the field and how.
fn writes(s: &St, of: Name, f: &mut dyn FnMut(&St, &str, Write)) {
    let mut told = |p: &At, w: Write| {
        if let Some((_, steps)) = root(p).filter(|r| r.0 == of) {
            if let [At::Field(_, name), rest @ ..] = steps.as_slice() {
                f(s, name, if rest.is_empty() { w } else { Write::Other });
            }
        }
    };
    let rhs = match s {
        St::Store {
            place,
            value,
            releases,
            holes,
            ..
        } => {
            // The store after a `take` puts back what was taken.
            told(
                place,
                match (releases, value) {
                    (true, _) if holes.is_empty() => Write::Replaced,
                    (true, _) => Write::Other,
                    _ => Write::Scalar,
                },
            );
            None
        }
        St::Let(_, r) | St::Do { rhs: r, .. } => Some(r),
        _ => None,
    };
    match rhs {
        Some(Rhs::Take(p)) => told(p, Write::Grown),
        Some(Rhs::Call { args, .. }) => {
            for (a, c) in args {
                if let (Arg::Place(p), Capability::Modify) = (a, c) {
                    told(p, Write::Grown);
                }
            }
        }
        _ => {}
    }
    for l in s.lists() {
        for s in l {
            writes(s, of, f);
        }
    }
}

/// Whether `s` checks the rule of `of` after a group, on some path.
fn checks(s: &St, of: Name) -> bool {
    let own = matches!(s, St::Do {
            rhs: Rhs::Call { kind: Callee::Named | Callee::Proven, args, .. },
            ..
        } if matches!(args.as_slice(), [(Arg::Val(Val::Name(n)), Capability::Read)] if *n == of));
    own || s.lists().any(|l| l.iter().any(|s| checks(s, of)))
}

fn leaf_bytes(l: layout::Leaf) -> Option<u32> {
    use layout::Leaf as L;
    Some(match l {
        L::I8 | L::I1 => 1,
        L::I16 => 2,
        L::I32 | L::F32 | L::Ptr(Width::W32) => 4,
        L::I64 | L::F64 | L::Ptr(Width::W64) => 8,
        L::V128 => return None,
    })
}

/// Whether no trap comes of `s`.
fn quiet(s: &St, names: &[vyrn_frontend::core::NameInfo]) -> bool {
    let flat = |t: &Type| Num::of(t).is_some() || *t == Type::Bool;
    match s {
        St::Check(c) => !c.runs(),
        St::Let(n, Rhs::Read(_) | Rhs::Val(_) | Rhs::Prim(..)) => flat(&names[n.index()].ty),
        St::Store {
            releases: false, ..
        } => true,
        St::Do {
            rhs: Rhs::Call {
                kind: Callee::Proven,
                ..
            },
            ..
        } => true,
        _ => false,
    }
}

impl<'a> Fn_<'a, '_> {
    /// Finds the groups of this body's `modify` parameters.
    pub(super) fn undo_groups(&mut self, core: &'a vyrn_frontend::core::Body, f: &Function) {
        if self.cx.undo.is_none() {
            return;
        }
        let ruled: Vec<(Name, Type)> = (core.params.iter().zip(&f.params))
            .filter(|(_, p)| p.capability == Capability::Modify)
            .map(|(n, _)| (*n, self.cx.sub(&core.names[n.index()].ty).into_owned()))
            .filter(|(_, ty)| {
                ftypes::decl_name(ty)
                    .and_then(|n| self.cx.types.get(n))
                    .is_some_and(|d| d.predicate.is_some())
            })
            .collect();
        for (n, ty) in ruled {
            match ftypes::record_fields(&ty, &self.cx.types) {
                Some(_) => self.undo_list(core, &core.stmts, n, &ty),
                None if self.cx.resolve(&ty).array_of().is_some() => {
                    self.undo_whole(core, &core.stmts, n)
                }
                None => {}
            }
        }
    }

    /// The groups of the record `n` in the list `ss` and the lists in it.
    fn undo_list(&mut self, core: &'a vyrn_frontend::core::Body, ss: &'a [St], n: Name, ty: &Type) {
        let mut i = 0;
        while i < ss.len() {
            let own = {
                let mut own = false;
                if ss[i].lists().next().is_none() {
                    writes(&ss[i], n, &mut |_, _, _| own = true);
                }
                own
            };
            if !own {
                for l in ss[i].lists() {
                    self.undo_list(core, l, n, ty);
                }
                i += 1;
                continue;
            }
            let Some(k) = (i..ss.len()).find(|&k| checks(&ss[k], n)) else {
                // A group of an enclosing list ends this one's.
                i += 1;
                continue;
            };
            let rows = &ss[i..=k];
            if !rows.iter().all(|s| quiet(s, &core.names)) {
                self.undo_group(rows, n, ty);
            }
            i = k + 1;
        }
    }

    fn undo_group(&mut self, rows: &'a [St], n: Name, ty: &Type) {
        let Some(decl) = ftypes::decl_name(ty).and_then(|d| self.cx.types.get(d)) else {
            return;
        };
        let (Some(rules), Some(fields)) = (&decl.predicate, self.cx.fields(ty)) else {
            return;
        };
        let rule = rules.clone().whole();
        let whole = vyrn_frontend::consteval::whole_reads(&rule);
        let binds = ftypes::predicate_binds(decl);
        let reads: Vec<&str> = (vyrn_frontend::ctor::rule_reads(decl, &rule).iter())
            .map(|i| binds[*i].0.as_str())
            .collect();
        let read = |x: &Field| reads.contains(&x.name.as_str());
        let Ok(layout) = self.cx.layout(ty, decl.line) else {
            return;
        };
        let (mut parts, mut keeps) = (Vec::new(), Vec::new());
        for (i, x) in fields.iter().enumerate().filter(|(_, x)| read(x)) {
            let mut seen: Vec<(Write, *const St)> = Vec::new();
            for s in rows {
                writes(s, n, &mut |s, name, w| {
                    if name == x.name {
                        seen.push((w, s));
                    }
                });
            }
            if seen.is_empty() {
                continue;
            }
            let (off, heap) = (layout.fields[i], self.owns_heap(&x.ty));
            let scalar = matches!(self.cx.repr(&x.ty, 0), Ok(Repr::Scalar(_)));
            let array = self.cx.resolve(&x.ty).array_of().is_some();
            let all = |ws: &[Write]| seen.iter().all(|(w, _)| ws.contains(w));
            parts.push(match scalar {
                true if !heap => match leaf_bytes(self.cx.leaf(&x.ty)) {
                    Some(n) => Part::Bytes(off, n),
                    None => Part::Lost,
                },
                true if seen.len() == 1 && all(&[Write::Replaced]) => {
                    keeps.push((seen[0].1, parts.len()));
                    Part::Word(off, x.ty.clone(), Cell::new(0))
                }
                // The store after a growth puts the array back.
                true if array
                    && seen.iter().any(|(w, _)| *w == Write::Grown)
                    && all(&[Write::Grown, Write::Scalar])
                    && !whole.contains(&x.name) =>
                {
                    Part::Len(off)
                }
                _ => Part::Lost,
            });
        }
        if parts.is_empty() {
            return;
        }
        if parts.len() > MOST {
            (parts, keeps) = (vec![Part::Lost], Vec::new());
        }
        let line = decl.line;
        let g = Rc::new(Group { of: n, parts, line });
        self.undo.opens.insert(&rows[0], g.clone());
        self.close_undo(rows, n, &g);
        for (s, k) in keeps {
            self.undo.keeps.insert(s, (g.clone(), k));
        }
    }

    /// Ends `g` after each check of `n` in `rows`.
    fn close_undo(&mut self, rows: &[St], n: Name, g: &Rc<Group>) {
        for s in rows.iter().filter(|s| checks(s, n)) {
            if s.lists().next().is_none() {
                self.undo.closes.insert(s, g.clone());
            }
            for l in s.lists() {
                self.close_undo(l, n, g);
            }
        }
    }

    /// The rebuilds of `n`, a `modify` parameter that is one array with a rule: from the row
    /// that takes it to the store that puts the checked value back.
    fn undo_whole(&mut self, core: &'a vyrn_frontend::core::Body, ss: &'a [St], n: Name) {
        for (i, s) in ss.iter().enumerate() {
            for l in s.lists() {
                self.undo_whole(core, l, n);
            }
            let St::Let(_, Rhs::Call { callee, args, .. }) = s else {
                continue;
            };
            let takes = matches!(args.first(), Some((Arg::Val(Val::Name(x)), Capability::Consume)) if *x == n);
            if !takes || !prelude::rebuilds(callee) {
                continue;
            }
            let back = (i + 1..ss.len())
                .find(|&k| matches!(&ss[k], St::Store { place: At::Name(x), .. } if *x == n));
            let Some(k) = back else { continue };
            let g = Rc::new(Group {
                of: n,
                parts: vec![Part::Len(0)],
                line: 0,
            });
            self.undo.opens.insert(s, g.clone());
            self.undo.moves.insert(s, n);
            self.undo.closes.insert(&ss[k], g);
        }
    }

    /// Notes the old values of the group that starts with `s`.
    pub(super) fn undo_open(&mut self, b: &mut Frame, s: &St) -> Result<(), String> {
        let (Some(u), Some(g)) = (
            self.cx.undo,
            self.undo.opens.get(&(s as *const St)).cloned(),
        ) else {
            return Ok(());
        };
        let Some(base) = self.undo_base(b, g.of) else {
            return internal("a `modify` parameter with no address", g.line);
        };
        let wide = self.cx.width.bytes();
        for (i, p) in g.parts.iter().enumerate() {
            let row = HEAD + ROW * i as u32;
            b.addr(u.note)
                .ins(&Instruction::LocalGet(base))
                .offset(p.off())
                .i64_of_addr();
            if p.op() != 0 {
                b.ins(&Instruction::I64Const(p.op() << OP))
                    .ins(&Instruction::I64Or);
            }
            b.ins(&Instruction::I64Store(at(row)));
            if matches!(p, Part::Lost) {
                continue;
            }
            b.addr(u.note).ins(&Instruction::LocalGet(base));
            match p {
                Part::Bytes(o, n) => {
                    b.ins(&match n {
                        1 => Instruction::I64Load8U(mem_arg(*o, 0)),
                        2 => Instruction::I64Load16U(mem_arg(*o, 1)),
                        4 => Instruction::I64Load32U(mem_arg(*o, 2)),
                        _ => Instruction::I64Load(at(*o)),
                    });
                }
                Part::Len(o) => {
                    b.load_addr(*o).ins(&Instruction::I64Load(at(arr_len())));
                }
                Part::Word(o, ..) => {
                    b.ins(&match wide {
                        4 => Instruction::I64Load32U(mem_arg(*o, 2)),
                        _ => Instruction::I64Load(at(*o)),
                    });
                }
                Part::Lost => {}
            }
            b.ins(&Instruction::I64Store(at(row + 8)));
        }
        b.addr(u.note)
            .ins(&Instruction::I32Const(g.parts.len() as i32))
            .ins(&Instruction::I32Store(word_at(0)));
        Ok(())
    }

    /// The local that holds the address of parameter `n`.
    fn undo_base(&self, b: &Frame, n: Name) -> Option<u32> {
        match self.core_place(n)?.0 {
            Place::Local(l) => Some(b.mirrored(l).unwrap_or(l)),
            _ => None,
        }
    }

    /// Whether the old block that `s` replaces is freed at the end of its group: then `local`
    /// holds it.
    pub(super) fn undo_keeps(&self, s: &St, local: u32) -> bool {
        match self.undo.keeps.get(&(s as *const St)) {
            Some((g, k)) => {
                if let Part::Word(_, _, kept) = &g.parts[*k] {
                    kept.set(local);
                }
                true
            }
            None => false,
        }
    }

    /// After row `s`: the place names the array a rebuild moved, and a group that ended here
    /// has nothing noted.
    pub(super) fn undo_after(&mut self, m: &mut Log, b: &mut Frame, s: &St) -> Result<(), String> {
        let Some(u) = self.cx.undo else {
            return Ok(());
        };
        let row = s as *const St;
        if let (Some(n), St::Let(t, _)) = (self.undo.moves.get(&row).copied(), s) {
            self.undo_moved(b, n, *t);
        }
        let Some(g) = self.undo.closes.get(&row).cloned() else {
            return Ok(());
        };
        b.addr(u.note)
            .ins(&Instruction::I32Const(0))
            .ins(&Instruction::I32Store(word_at(0)));
        for p in &g.parts {
            if let Part::Word(_, ty, kept) = p {
                let rel = self.replaced_rel(ty, g.line)?;
                self.free_snap(m, b, rel.map(|r| (Place::Local(kept.get()), r)), g.line)?;
            }
        }
        Ok(())
    }

    fn undo_moved(&mut self, b: &mut Frame, n: Name, t: Name) {
        let Some(at) = self.undo_base(b, n) else {
            return;
        };
        if self.core_w.held == Some(t) {
            let v = b.addr_local();
            b.ins(&Instruction::LocalTee(v))
                .ins(&Instruction::LocalGet(at))
                .ins(&Instruction::LocalGet(v))
                .store_addr(0);
        } else if let Some((Place::Local(l), _)) = self.core_w.at[t.index()] {
            b.ins(&Instruction::LocalGet(at))
                .ins(&Instruction::LocalGet(l))
                .store_addr(0);
        }
    }
}
