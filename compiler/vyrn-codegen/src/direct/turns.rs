//! `parallel i in run { .. }` on worker instances.
//!
//! Where the turns reach no allocator, threads run them in the program's memory
//! ([`lower_here`]). Otherwise a worker has its own memory, and a run of turns travels as a
//! job: an image of what the turns read, with only the run's own elements of each array they
//! write. `std/parallel/turns` sends the images and takes the answers in. One loop makes three
//! functions: the loop with its bounds as parameters ([`Fn_::lower_body`]'s `body`), the one
//! that shares its turns out ([`lower_turns`]), and the job a worker runs ([`lower_job`]). What
//! a frame outside may see is what the loop gives in order, because [`vyrn_lower::lanes`]
//! proves the runs' elements apart.

use super::*;
use vyrn_frontend::loader::TURNS_CALLS;
use vyrn_lower::lanes::{Outline, Path};

/// One loop whose turns may go to workers.
#[derive(Clone)]
pub(super) struct Turns {
    /// The function that shares the turns out: the loop's parameters, then per written array the
    /// elements a turn has and where turn 0's start, then the most threads.
    pub index: u32,
    out: Arc<Outline>,
    /// The loop's parameters under their concrete types.
    params: Vec<Param>,
    subst: QuickMap<String, Bound>,
    core_key: String,
    owner: String,
    line: usize,
    /// The translators that may write them as a kernel, each with the `most` that says so.
    devices: Vec<(i64, vyrn_lower::lanes::Translator)>,
    /// The arrays they write.
    writes: Vec<Path>,
    /// Those of them whose elements are totals, with the operator that joins two.
    totals: Vec<(Path, BinOp)>,
    /// The totals a thread needs its own copy of.
    apart: Vec<(Path, BinOp)>,
    /// Whether a worker can run them on copies, and a thread in the program's memory.
    copies: bool,
    place: bool,
}

/// A parameter of the loop, and how a job gets it.
#[derive(Clone)]
struct Given {
    ty: Type,
    from: From,
}

#[derive(Clone)]
enum From {
    /// The run's first turn, and the turn after its last.
    First,
    End,
    /// The image holds the value.
    Image,
    /// The value at these fields of the parameter given.
    Part(usize, Vec<String>),
}

/// What an image's walk does.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Send,
    Arrive,
}

/// The locals of one written array.
struct Own {
    /// The array's block.
    array: u32,
    from: u32,
    to: u32,
    len: u32,
    elem: Type,
    stride: u32,
}

impl Turns {
    fn lanes(&self) -> vyrn_frontend::core::Lanes {
        self.out.lanes
    }

    fn given(&self) -> Vec<Given> {
        let paths: Vec<&Path> = (self.out.body.params.iter())
            .map(|n| {
                &self
                    .out
                    .paths
                    .iter()
                    .find(|(p, _)| p == n)
                    .expect("a path per parameter")
                    .1
            })
            .collect();
        let bound = |n: &Name| *n == self.lanes().counter || *n == self.lanes().count;
        (self.out.body.params.iter().enumerate())
            .map(|(i, n)| {
                let holds = |j: usize| {
                    let (a, b) = (paths[j], paths[i]);
                    let first = a.1.len() < b.1.len() || j < i;
                    !bound(&self.out.body.params[j]) && a.0 == b.0 && b.1.starts_with(&a.1) && first
                };
                // The one with the shortest path, which no other holds.
                let root = (0..paths.len())
                    .filter(|&j| j != i && holds(j))
                    .min_by_key(|&j| (paths[j].1.len(), j));
                let from = match root {
                    _ if *n == self.lanes().counter => From::First,
                    _ if *n == self.lanes().count => From::End,
                    Some(j) => From::Part(j, paths[i].1[paths[j].1.len()..].to_vec()),
                    None => From::Image,
                };
                let ty = self.params[i].ty.clone();
                Given { ty, from }
            })
            .collect()
    }

    fn path(&self, i: usize) -> &Path {
        let n = self.out.body.params[i];
        &(self.out.paths.iter().find(|(p, _)| *p == n))
            .expect("a path per parameter")
            .1
    }

    /// An image: the job's number, its first turn, the turn after its last, per written array
    /// the run's elements and the length, then each parameter the image holds.
    fn image(&self, cx: &Cx<'_>, given: &[Given]) -> Result<Layout, String> {
        let words = 3 + 3 * self.out.parts.len();
        let mut parts = vec![cx.shape(&Type::Int); words];
        parts.extend(
            (given.iter())
                .filter(|g| matches!(g.from, From::Image))
                .map(|g| cx.shape(&g.ty)),
        );
        Shape::Struct(parts)
            .layout()
            .map_err(|e| format!("direct backend: layout of a run of turns: {e}"))
    }

    /// The function of the loop alone.
    fn run(&self, cx: &Cx<'_>, m: &mut Log, k: usize) -> Result<Sig, String> {
        let f = Function {
            name: format!("{LAMBDA} {}", self.owner).into(),
            params: self.params.clone(),
            ..f_shell(self.line)
        };
        let subst = self.subst.clone();
        cx.enqueue(
            m,
            Key::Turns(k),
            Arc::new(f),
            subst,
            QuickMap::default(),
            self.core_key.clone(),
        )
    }
}

impl<'p> Fn_<'_, 'p> {
    /// Readies the arrays a device may hold for the turns of `inner`, unless a device runs them.
    pub(super) fn take_turns_home(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        lanes: vyrn_frontend::core::Lanes,
        inner: &[vyrn_frontend::core::St],
        line: usize,
    ) -> Result<(), String> {
        let arrays = vyrn_lower::lanes::asked(self.body(), inner);
        if arrays.is_empty() || self.device_hosts()?.is_empty() {
            return Ok(());
        }
        self.core_val(m, b, &Val::Name(lanes.jobs), &Type::Int, line)?;
        b.ins(&Instruction::I64Const(0))
            .ins(&Instruction::I64GeS)
            .ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        for (array, written) in arrays {
            let ty = self.core_read(m, b, &place_of(&array), line)?;
            let xs = b.addr_local();
            b.ins(&Instruction::LocalSet(xs));
            if let Some(elem) = self.cx.resolve(&ty).into_array() {
                self.take_home(b, xs, &elem, written, line)?;
            }
        }
        self.depth -= 1;
        b.ins(&Instruction::End);
        Ok(())
    }

    /// Calls the function that shares the turns of the loop `lanes` out, under the test that
    /// more than one thread may run them, and leaves its `else` open: the loop in order.
    /// `false`, with nothing written, where the turns can only run here.
    pub(super) fn turns_out(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        lanes: vyrn_frontend::core::Lanes,
        line: usize,
    ) -> Result<bool, String> {
        if self.cx.turns_run.is_none() || self.cx.debug || self.cx.oracle.is_some() {
            return Ok(false);
        }
        let body = self.body();
        let devices = self.cx.devices().runs(&self.cx.world, body, lanes);
        let device = !devices.is_empty();
        // The turns run here where a thread cannot run them; a device's have to be a kernel.
        let here = |why: &str| match device {
            true => Err(format!(
                "{}a device cannot run the `parallel` loop of line {line}: {why}",
                said_file(body)
            )),
            false => Ok(false),
        };
        if device && !lanes.awaited {
            return Err(format!(
                "{}a device may run the `parallel` loop of line {line}, so the program waits for \
                 it: write `await parallel`",
                said_file(body)
            ));
        }
        let Some(mut out) = vyrn_lower::lanes::outline(body, lanes) else {
            return here("it reads module state, or an element borrowed before it");
        };
        out.body
            .params
            .retain(|n| !self.core_unit(&body.names[n.index()].ty));
        let mut params = Vec::new();
        for n in &out.body.params {
            let info = &body.names[n.index()];
            let ty = self.cx.sub(&info.ty).into_owned();
            if self.core_place(*n).is_none() || !self.crosses(&ty, &mut Vec::new()) {
                return here(&format!(
                    "`{}` is a function, a task or a stream",
                    info.source
                ));
            }
            let agg = matches!(self.cx.repr(&ty, line)?, Repr::Agg(_));
            params.push(Param {
                capability: match agg {
                    true => Capability::Modify,
                    false => Capability::Read,
                },
                ..Param::synth(info.source.clone(), ty)
            });
        }
        let parts = std::mem::take(&mut out.parts);
        let writes = (parts.iter().filter(|p| p.written))
            .map(|p| p.array.clone())
            .collect();
        // Where it goes on if a worker cannot have a copy of what it writes, or a thread not
        // even the program's own.
        let (mut copies, mut place) = (true, self.cx.turns_host(0).is_some());
        let totals: Vec<(Path, BinOp)> = (parts.iter())
            .filter_map(|p| Some((p.array.clone(), p.total?)))
            .collect();
        let apart: Vec<(Path, BinOp)> = (parts.iter().filter(|p| !p.open))
            .filter_map(|p| Some((p.array.clone(), p.total?)))
            .collect();
        for p in parts {
            let whole = (out.body.params.iter()).any(|n| {
                (out.paths.iter())
                    .any(|(q, at)| q == n && at.0 == p.array.0 && p.array.1.starts_with(&at.1))
            });
            let ty = self.core_place_ty(&place_of(&p.array));
            let elem = ty.and_then(|t| self.cx.represented(&t).array_of().cloned());
            let known = |v: &Val| match v {
                Val::Name(n) => self.core_place(*n).is_some(),
                Val::Lit(_) => true,
            };
            let there = p.spans.iter().all(|s| {
                s.from.iter().all(|(_, v)| known(v))
                    && s.by.as_ref().is_none_or(|(n, _)| known(&Val::Name(*n)))
            });
            let moves = elem.is_some_and(|e| {
                self.crosses(&e, &mut Vec::new()) && !(p.written && self.ends(&e))
            });
            let claimed = p.open && p.total.is_none();
            match (whole && there && moves && !claimed, p.written) {
                (true, _) => out.parts.push(p),
                (false, true) => {
                    copies = false;
                    let ty = self.core_place_ty(&place_of(&p.array));
                    let small = ty.is_none_or(|t| {
                        matches!(
                            &*self.cx.resolved(&t),
                            Type::App(Head::Intrinsic(Intrinsic::BoundedArray), _)
                        )
                    });
                    // A thread's copy of a record that holds its totals has none of the
                    // elements that other threads write in it.
                    let own = p.total.is_some() && !p.open;
                    let beside = !own && apart.iter().any(|(t, _)| t.0 == p.array.0);
                    place &= !small && !beside && there;
                }
                // Read whole.
                (false, false) => {}
            }
        }
        if !copies {
            if !device && (!place || self.cx.profile) {
                return Ok(false);
            }
            out.parts.clear();
        }
        b.ins(&Instruction::LocalGet(match self.core_place(lanes.jobs) {
            Some((Place::Local(l), _)) => l,
            _ => return here("how many lanes run it is no number"),
        }))
        .ins(&Instruction::I64Const(1))
        .ins(&match device {
            true => Instruction::I64Ne,
            false => Instruction::I64GtS,
        })
        .ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        for (n, p) in out.body.params.iter().zip(&params) {
            // A value in locals gets an address for the call.
            if let (Some((Place::Words(_), _)), Some(l)) = (
                self.core_place(*n),
                self.cx.flat(&p.ty).map(|f| f.layout.clone()),
            ) {
                let a = b.addr_local();
                let at = b.alloc(l.size, l.align);
                b.slot(at).ins(&Instruction::LocalSet(a));
                self.core_words_into(b, *n, a, line)?;
                b.ins(&Instruction::LocalGet(a));
                continue;
            }
            self.core_val(m, b, &Val::Name(*n), &p.ty, line)?;
        }
        for p in out.parts.iter().flat_map(|p| &p.spans) {
            b.ins(&Instruction::I64Const(p.times));
            if let Some(by) = &p.by {
                self.core_read(m, b, &place_of(by), line)?;
                b.ins(&Instruction::I64Mul);
            }
            b.ins(&Instruction::I64Const(0));
            for (k, v) in &p.from {
                b.ins(&Instruction::I64Const(*k));
                self.core_val(m, b, v, &Type::Int, line)?;
                b.ins(&Instruction::I64Mul).ins(&Instruction::I64Add);
            }
        }
        self.core_val(m, b, &Val::Name(lanes.jobs), &Type::Int, line)?;
        let mut takes = Vec::new();
        for p in &params {
            takes.extend(self.cx.repr(&p.ty, line)?.val(self.cx.width));
        }
        takes.extend(vec![
            ValType::I64;
            2 * out
                .parts
                .iter()
                .map(|p| p.spans.len())
                .sum::<usize>()
                + 1
        ]);
        let index = m.func(Owner::Turns(takes));
        self.cx.reg.borrow_mut().turns.loops.push(Turns {
            index,
            out: Arc::new(out),
            params,
            subst: self.cx.subst.clone(),
            core_key: self.core_key.clone(),
            owner: self.owner.clone(),
            line,
            devices,
            writes,
            totals,
            apart,
            copies,
            place,
        });
        b.ins(&Instruction::Call(index)).ins(&Instruction::Else);
        Ok(true)
    }

    /// Whether a copy of a `ty` means in another instance what it means here: it holds no
    /// function, task or stream.
    fn crosses(&self, ty: &Type, seen: &mut Vec<Type>) -> bool {
        self.parts_all(ty, seen, &|t| {
            !matches!(t, Type::Fn(..) | Type::Lazy(_))
                && t.task_of().is_none()
                && t.stream_of().is_none()
        })
    }

    /// Whether the release of a `ty` runs a declared body.
    fn ends(&self, ty: &Type) -> bool {
        !self.parts_all(ty, &mut Vec::new(), &|t| !runs_release(self.cx, t))
    }

    /// Whether `ok` holds of `ty` and of each type in it.
    fn parts_all(&self, ty: &Type, seen: &mut Vec<Type>, ok: &dyn Fn(&Type) -> bool) -> bool {
        let ty = self.cx.sub(ty).into_owned();
        if seen.contains(&ty) {
            return true;
        }
        seen.push(ty.clone());
        let t = self.cx.resolve(&ty);
        if !ok(&ty) || !ok(&t) {
            return false;
        }
        if let Type::App(_, args) = &t {
            if !(args.iter().filter_map(|a| a.ty())).all(|a| self.parts_all(a, seen, ok)) {
                return false;
            }
        }
        let fields = self.cx.fields(&t);
        let fields = fields
            .iter()
            .flat_map(|f| f.iter())
            .all(|f| self.parts_all(&f.ty, seen, ok));
        let sums = self.cx.sum_vs(&t).unwrap_or_default();
        fields && (sums.iter().flat_map(|v| &v.payload)).all(|p| self.parts_all(p, seen, ok))
    }

    /// Walks the `ty` value at `a` of an image, the part of what `at` names: a written array
    /// gets the run's own elements alone, and every other block is copied, or found where it
    /// lies.
    #[allow(clippy::too_many_arguments)]
    fn image_walk(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        way: Way,
        (t, own): (&Turns, &[Own]),
        a: u32,
        ty: &Type,
        at: &Path,
        by: u32,
    ) -> Result<(), String> {
        let parts = &t.out.parts;
        if let Some(k) = parts.iter().position(|p| p.array == *at) {
            let o = &own[k];
            let (piece, buf) = (b.addr_local(), b.addr_local());
            if way == Way::Send {
                self.bytes(
                    b,
                    |b| {
                        count(b, o);
                    },
                    o.stride,
                );
                b.ins(&Instruction::LocalSet(piece));
                elements(b, o, |b| arr_data(b, o.array));
                b.ins(&Instruction::LocalSet(buf));
                move_elements(b, piece, buf, o);
                self.each_of(m, b, ShapeWalk::Copy, piece, o, t.line)?;
                b.ins(&Instruction::LocalGet(a))
                    .ins(&Instruction::LocalGet(piece))
                    .store_addr(0);
                return Ok(());
            }
            b.ins(&Instruction::LocalGet(a))
                .load_addr(0)
                .ins(&Instruction::LocalGet(by))
                .addr_add()
                .ins(&Instruction::LocalSet(piece));
            // The whole array, of which the turns reach only their own elements.
            b.ins(&Instruction::LocalGet(o.len))
                .ins(&Instruction::I64Const(i64::from(o.stride)))
                .ins(&Instruction::I64Mul)
                .ins(&Instruction::I64Const(i64::from(arr_data_at())))
                .ins(&Instruction::I64Add)
                .ins(&Instruction::Call(self.cx.turns(BLOCK)?))
                .ins(&Instruction::LocalTee(o.array))
                .ins(&Instruction::LocalGet(o.len))
                .ins(&Instruction::I64Store(super::at(arr_len())))
                .ins(&Instruction::LocalGet(o.array))
                .ins(&Instruction::LocalGet(o.len))
                .ins(&Instruction::I64Store(super::at(arr_cap())));
            elements(b, o, |b| arr_data(b, o.array));
            b.ins(&Instruction::LocalSet(buf));
            move_elements(b, buf, piece, o);
            self.each_of(m, b, ShapeWalk::Move, buf, o, t.line)?;
            b.ins(&Instruction::LocalGet(a))
                .ins(&Instruction::LocalGet(o.array))
                .store_addr(0);
            return Ok(());
        }
        let inside = |p: &Path| p.0 == at.0 && p.1.starts_with(&at.1);
        if !parts.iter().any(|p| inside(&p.array)) {
            self.dup = match way {
                Way::Send => Dup::Fresh,
                Way::Arrive => Dup::Moved,
            };
            let walked = self.copy_at(m, b, a, ty, t.line);
            self.dup = Dup::Fresh;
            return walked;
        }
        let Some(fields) = self.cx.fields(ty) else {
            return internal("a written array in no record", t.line);
        };
        for f in fields.iter() {
            let (off, fty) = self.field_of(ty, &f.name, t.line)?;
            let p = b.addr_local();
            b.ins(&Instruction::LocalGet(a))
                .offset(off)
                .ins(&Instruction::LocalSet(p));
            let mut at = at.clone();
            at.1.push(f.name.to_string());
            self.image_walk(m, b, way, (t, own), p, &fty, &at, by)?;
        }
        Ok(())
    }

    /// Pushes a fresh block for `n` elements of `stride` bytes; one of no element has room too.
    fn bytes(&self, b: &mut Frame, n: impl FnOnce(&mut Frame), stride: u32) {
        n(b);
        b.i64_of_addr()
            .ins(&Instruction::I64Const(i64::from(stride)))
            .ins(&Instruction::I64Mul)
            .ins(&Instruction::I64Const(8))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::Call(self.cx.sigs[BLOCK].index));
    }

    /// [`Fn_::each`] over the run's own elements of `o`, which lie at `buf`.
    fn each_of(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        walk: ShapeWalk,
        buf: u32,
        o: &Own,
        line: usize,
    ) -> Result<(), String> {
        let n = b.addr_local();
        count(b, o);
        b.ins(&Instruction::LocalSet(n));
        self.dup = match walk {
            ShapeWalk::Move => Dup::Moved,
            _ => Dup::Fresh,
        };
        let walked = self.each(m, b, walk, buf, n, o.stride, &o.elem, line);
        self.dup = Dup::Fresh;
        walked
    }

    /// The written arrays of `t`, each with fresh locals.
    fn own(&self, b: &mut Frame, t: &Turns) -> Result<Vec<Own>, String> {
        (t.out.parts.iter())
            .map(|p| {
                let mut ty = t.out.body.names[p.array.0.index()].ty.clone();
                for f in &p.array.1 {
                    ty = self.field_of(&ty, f, t.line)?.1;
                }
                let Some(elem) = self.cx.represented(&ty).array_of().cloned() else {
                    return internal("turns that write no array", t.line);
                };
                Ok(Own {
                    array: b.addr_local(),
                    from: b.local(ValType::I64),
                    to: b.local(ValType::I64),
                    len: b.local(ValType::I64),
                    stride: self.stride(&elem, t.line)?,
                    elem,
                })
            })
            .collect()
    }

    /// Pushes the address of, or for a word the word at, the fields `path` of the value of type
    /// `ty` in local `v`. The last may be the length of an array or a text.
    fn project(
        &mut self,
        b: &mut Frame,
        v: u32,
        ty: &Type,
        path: &[String],
        line: usize,
    ) -> Result<(), String> {
        b.ins(&Instruction::LocalGet(v));
        let (mut ty, mut off) = (ty.clone(), 0);
        for (k, f) in path.iter().enumerate() {
            if length_ty(f, &self.cx.resolve(&ty)).is_some() {
                match self.cx.repr(&ty, line)? {
                    Repr::Scalar(_) if k == 0 => {}
                    Repr::Scalar(_) => _ = b.ins(&self.cx.load(&ty, off)),
                    _ => self.core_step(b, Some(off)),
                }
                self.length_of(b, &ty, f, line)?;
                return Ok(());
            }
            let (at, fty) = self.field_of(&ty, f, line)?;
            (ty, off) = (fty, off + at);
        }
        match self.cx.repr(&ty, line)? {
            _ if path.is_empty() => {}
            Repr::Scalar(_) => {
                b.ins(&self.cx.load(&ty, off));
            }
            _ => self.core_step(b, Some(off)),
        }
        Ok(())
    }
}

const RUN_OF: &str = TURNS_CALLS[0];
const OPEN: &str = TURNS_CALLS[1];
const BLOCK: &str = TURNS_CALLS[2];
const SEND: &str = TURNS_CALLS[3];
const LAND: &str = TURNS_CALLS[4];
const ANSWER: &str = TURNS_CALLS[5];
const CLOSE: &str = TURNS_CALLS[6];
const UNRUN: &str = TURNS_CALLS[7];
/// The spans whose words, with those before them, hold a text (`std/parallel/turns`, `textEnd`).
const WHY_SPANS: u32 = 10;

impl Cx<'_> {
    /// The host's function that runs turns in the program's own memory, or the one a trap of
    /// such a turn calls first ([`PAR_HOST`]).
    pub(super) fn turns_host(&self, k: usize) -> Option<u32> {
        self.host.get(PAR_HOST[4 + k]).copied()
    }

    /// The index of `std/parallel/turns`' function `name`.
    fn turns(&self, name: &str) -> Result<u32, String> {
        match self.sigs.get(name) {
            Some(sig) => Ok(sig.index),
            None => internal(&format!("turns at once and no `{name}`"), 0),
        }
    }
}

fn place_of((n, fields): &Path) -> vyrn_frontend::core::Place {
    use vyrn_frontend::core::Place as At;
    (fields.iter()).fold(At::Name(*n), |p, f| At::Field(Box::new(p), f.clone()))
}

/// Pushes how many elements of `o` are the run's.
fn count(b: &mut Frame, o: &Own) {
    b.ins(&Instruction::LocalGet(o.to))
        .ins(&Instruction::LocalGet(o.from))
        .ins(&Instruction::I64Sub)
        .addr_of_i64();
}

/// Pushes where the run's own elements of `o` start in the elements at `data`.
fn elements(b: &mut Frame, o: &Own, data: impl FnOnce(&mut Frame)) {
    data(b);
    b.ins(&Instruction::LocalGet(o.from))
        .addr_of_i64()
        .addr(o.stride)
        .addr_mul()
        .addr_add();
}

/// Copies the bytes of the run's own elements of `o` from `src` to `dst`.
fn move_elements(b: &mut Frame, dst: u32, src: u32, o: &Own) {
    b.ins(&Instruction::LocalGet(dst))
        .ins(&Instruction::LocalGet(src));
    count(b, o);
    b.addr(o.stride).addr_mul().ins(&MEMORY_COPY);
}

/// Sets `x` to itself held between `lo` and local `hi`.
fn clamp(b: &mut Frame, x: u32, lo: impl Fn(&mut Frame), hi: u32) {
    for (bound, past) in [
        (&lo as &dyn Fn(&mut Frame), Instruction::I64LtS),
        (
            &|b: &mut Frame| {
                b.ins(&Instruction::LocalGet(hi));
            },
            Instruction::I64GtS,
        ),
    ] {
        bound(b);
        b.ins(&Instruction::LocalGet(x));
        b.ins(&Instruction::LocalGet(x));
        bound(b);
        b.ins(&past)
            .ins(&Instruction::Select)
            .ins(&Instruction::LocalSet(x));
    }
}

/// The body of loop `k` for [`lower_body`].
pub(super) fn loop_body(cx: &Cx<'_>, k: usize) -> Arc<Outline> {
    cx.reg.borrow().turns.loops[k].out.clone()
}

/// What `hostTurns` answers for a loop whose turns go to worker instances, as copies.
const COPIES: i32 = 2;

/// The function that shares out the turns of loop `k`. It sends each run to a worker, then in
/// order takes each answer in, or runs the run here where no worker gave one.
pub(super) fn lower_turns(m: &mut Log, cx: &Cx<'_>, t: &Turns, k: usize) -> Result<Frame, String> {
    let line = t.line;
    let given = t.given();
    let mut takes = Vec::new();
    for g in &given {
        takes.extend(cx.repr(&g.ty, line)?.val(cx.width));
    }
    let parts = t.out.parts.len();
    let spans: usize = t.out.parts.iter().map(|p| p.spans.len()).sum();
    let first_part = takes.len() as u32;
    takes.extend(vec![ValType::I64; 2 * spans + 1]);
    let most = first_part + 2 * spans as u32;
    let mut b = Frame::new(cx.width, &takes, &[], &[], 0);
    let mut f = top_level(cx);
    let run = t.run(cx, m, k)?;
    let image = t.image(cx, &given)?;
    let own = f.own(&mut b, t)?;
    let end = (given.iter())
        .position(|g| matches!(g.from, From::End))
        .expect("a count") as u32;
    if !t.devices.is_empty() {
        f.on_device(m, &mut b, t, &given, (end, most), run.index)?;
    }
    let shared = cx.turns_host(0).filter(|_| !cx.profile && t.place);
    if let Some(host) = shared {
        let said = b.local(ValType::I32);
        b.ins(&Instruction::I32Const(COPIES))
            .ins(&Instruction::LocalSet(said));
        let words = WORD * (given.len() as u32 + 1);
        let block = b.alloc(
            words + 4 * cx.width.bytes() * u32::from(!t.apart.is_empty()),
            WORD,
        );
        let room = b.local(ValType::I32);
        b.room_of(run.index).ins(&Instruction::LocalSet(room));
        let (bytes, slots) = (b.addr_local(), b.addr_local());
        if !t.apart.is_empty() {
            f.slots(
                &mut b,
                t,
                &given,
                (end, most),
                (room, bytes, slots),
                block + words,
            )?;
        }
        b.ins(&Instruction::LocalGet(room))
            .ins(&Instruction::If(BlockType::Empty));
        // What the program printed comes before what a trap says, and the threads leave the
        // buffer alone.
        b.ins(&Instruction::LocalGet(room))
            .ins(&Instruction::I32Const(1))
            .ins(&Instruction::I32And)
            .ins(&Instruction::If(BlockType::Empty));
        flush(&mut b, cx.rt.write_all);
        b.ins(&Instruction::End)
            .slot(block)
            .ins(&Instruction::I64Const(k as i64))
            .ins(&Instruction::I64Store(at(0)));
        for (i, v) in (0..).zip(&takes[..first_part as usize]) {
            b.slot(block + WORD * (i + 1))
                .ins(&Instruction::LocalGet(i))
                .ins(&word_store(*v));
        }
        b.slot(block)
            .ins(&Instruction::LocalGet(end))
            .ins(&Instruction::LocalGet(most))
            .ins(&Instruction::LocalGet(room))
            .ins(&Instruction::LocalGet(bytes))
            .u32_of_addr()
            .ins(&Instruction::Call(host))
            .ins(&Instruction::LocalSet(said))
            .ins(&Instruction::End);
        if !t.apart.is_empty() {
            f.gather(&mut b, t, &given, (most, bytes, slots))?;
        }
        b.ins(&Instruction::LocalGet(said));
        // Turns whose elements no worker can have run here instead.
        match t.copies {
            true => b.ins(&Instruction::I32Eqz),
            false => b.ins(&Instruction::I32Const(1)).ins(&Instruction::I32Ne),
        };
        b.ins(&Instruction::If(BlockType::Empty));
        for i in 0..first_part {
            b.ins(&Instruction::LocalGet(i));
        }
        b.ins(&Instruction::Call(run.index))
            .ins(&Instruction::End)
            .ins(&Instruction::LocalGet(said))
            .ins(&Instruction::I32Const(COPIES))
            .ins(&Instruction::I32Eq)
            .ins(&Instruction::If(BlockType::Empty));
        f.depth += 1;
    } else if !t.copies {
        for i in 0..first_part {
            b.ins(&Instruction::LocalGet(i));
        }
        b.ins(&Instruction::Call(run.index));
    }
    if !t.copies {
        for _ in 0..u32::from(shared.is_some()) + u32::from(!t.devices.is_empty()) {
            b.ins(&Instruction::End);
        }
        return Ok(b);
    }
    for (p, o) in t.out.parts.iter().zip(&own) {
        let holds = |i: &usize| {
            let at = t.path(*i);
            at.0 == p.array.0 && p.array.1.starts_with(&at.1)
        };
        let i = (0..given.len())
            .find(holds)
            .expect("a parameter that holds each written array");
        let rest = &p.array.1[t.path(i).1.len()..];
        f.project(&mut b, i as u32, &given[i].ty, rest, line)?;
        b.ins(&Instruction::LocalSet(o.array));
        arr_length(&mut b, o.array);
        b.ins(&Instruction::LocalSet(o.len));
    }
    let (size, lo, hi) = (
        b.local(ValType::I64),
        b.local(ValType::I64),
        b.local(ValType::I64),
    );
    let (ids, id) = (b.addr_local(), b.addr_local());
    let (saved, root) = (b.addr_local(), b.addr_local());
    b.ins(&Instruction::LocalGet(end))
        .ins(&Instruction::LocalGet(most))
        .ins(&Instruction::Call(cx.turns(RUN_OF)?))
        .ins(&Instruction::LocalSet(size));
    // A turn's elements start at a sum that must not wrap.
    for q in 0..spans as u32 {
        b.ins(&Instruction::I64Const(0))
            .ins(&Instruction::LocalGet(size))
            .ins(&Instruction::LocalGet(first_part + 2 * q + 1))
            .ins(&Instruction::I64Const(1 << 61))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::I64Const(1 << 62))
            .ins(&Instruction::I64GtU)
            .ins(&Instruction::Select)
            .ins(&Instruction::LocalSet(size));
    }
    let call = |b: &mut Frame, from: Option<(u32, u32)>| {
        for (i, g) in given.iter().enumerate() {
            b.ins(&Instruction::LocalGet(match (&g.from, from) {
                (From::First, Some((lo, _))) => lo,
                (From::End, Some((_, hi))) => hi,
                _ => i as u32,
            }));
        }
        b.ins(&Instruction::Call(run.index));
    };
    b.ins(&Instruction::LocalGet(size))
        .ins(&Instruction::I64Eqz)
        .ins(&Instruction::If(BlockType::Empty));
    call(&mut b, None);
    b.ins(&Instruction::Else);
    // The frame's stack pop follows the body, so no `return`: the rest is the `else`.
    f.depth += 1;
    b.ins(&Instruction::LocalGet(end))
        .ins(&Instruction::LocalGet(size))
        .ins(&Instruction::I64DivS)
        .ins(&Instruction::I64Const(4))
        .ins(&Instruction::I64Mul)
        .ins(&Instruction::I64Const(8))
        .ins(&Instruction::I64Add)
        .ins(&Instruction::Call(cx.turns(BLOCK)?))
        .ins(&Instruction::LocalSet(ids));
    let (low, high) = (b.local(ValType::I64), b.local(ValType::I64));
    let mine = |b: &mut Frame| {
        let mut q = first_part;
        for (p, o) in t.out.parts.iter().zip(&own) {
            let zero = |b: &mut Frame| {
                b.ins(&Instruction::I64Const(0));
            };
            for k in 0..p.spans.len() {
                for (turn, to) in [(lo, low), (hi, high)] {
                    b.ins(&Instruction::LocalGet(q))
                        .ins(&Instruction::LocalGet(turn))
                        .ins(&Instruction::I64Mul)
                        .ins(&Instruction::LocalGet(q + 1))
                        .ins(&Instruction::I64Add)
                        .ins(&Instruction::LocalSet(to));
                    clamp(b, to, zero, o.len);
                }
                // From the least start to the greatest end.
                for (x, to, less) in [
                    (low, o.from, Instruction::I64LtS),
                    (high, o.to, Instruction::I64GtS),
                ] {
                    b.ins(&Instruction::LocalGet(x));
                    if k > 0 {
                        b.ins(&Instruction::LocalGet(to))
                            .ins(&Instruction::LocalGet(x))
                            .ins(&Instruction::LocalGet(to))
                            .ins(&less)
                            .ins(&Instruction::Select);
                    }
                    b.ins(&Instruction::LocalSet(to));
                }
                q += 2;
            }
            // Any turn may update a total.
            if p.spans.is_empty() {
                b.ins(&Instruction::I64Const(0))
                    .ins(&Instruction::LocalSet(o.from))
                    .ins(&Instruction::LocalGet(o.len))
                    .ins(&Instruction::LocalSet(o.to));
            }
            let from = |b: &mut Frame| {
                b.ins(&Instruction::LocalGet(o.from));
            };
            clamp(b, o.to, from, o.len);
        }
    };
    f.runs(&mut b, (size, end), (lo, hi), (ids, id), |f, b| {
        mine(b);
        b.ins(&Instruction::Call(cx.turns(OPEN)?))
            .ins(&Instruction::LocalSet(saved))
            .ins(&Instruction::I64Const(i64::from(image.size)))
            .ins(&Instruction::Call(cx.turns(BLOCK)?))
            .ins(&Instruction::LocalTee(root))
            .ins(&Instruction::I64Const(k as i64))
            .ins(&Instruction::I64Store(at(0)));
        let words = [lo, hi]
            .into_iter()
            .chain(own.iter().flat_map(|o| [o.from, o.to, o.len]));
        for (w, off) in words.zip(&image.fields[1..]) {
            b.ins(&Instruction::LocalGet(root))
                .ins(&Instruction::LocalGet(w))
                .ins(&Instruction::I64Store(at(*off)));
        }
        let held = (given.iter().enumerate()).filter(|(_, g)| matches!(g.from, From::Image));
        for ((i, g), off) in held.zip(&image.fields[3 + 3 * parts..]) {
            let a = b.addr_local();
            b.ins(&Instruction::LocalGet(root))
                .offset(*off)
                .ins(&Instruction::LocalTee(a))
                .ins(&Instruction::LocalGet(i as u32));
            match cx.repr(&g.ty, line)? {
                Repr::Agg(l) => {
                    b.copy_of(&l);
                }
                _ => {
                    b.ins(&cx.store(&g.ty, 0));
                }
            }
            f.image_walk(m, b, Way::Send, (t, &own), a, &g.ty, t.path(i), root)?;
        }
        b.ins(&Instruction::LocalGet(id))
            .ins(&Instruction::LocalGet(saved))
            .ins(&Instruction::LocalGet(root))
            .ins(&Instruction::Call(cx.turns(SEND)?))
            .ins(&Instruction::I32Store(word()));
        Ok(())
    })?;
    let written = || (t.out.parts.iter().zip(&own)).filter(|(p, _)| p.written);
    f.runs(&mut b, (size, end), (lo, hi), (ids, id), |f, b| {
        let by = b.addr_local();
        b.ins(&Instruction::LocalGet(id))
            .ins(&Instruction::I32Load(word()))
            .ins(&Instruction::Call(cx.turns(LAND)?))
            .ins(&Instruction::LocalTee(root))
            .addr_is_set()
            .ins(&Instruction::If(BlockType::Empty));
        f.depth += 1;
        mine(b);
        b.ins(&Instruction::LocalGet(root))
            .addr(8)
            .addr_sub()
            .load_addr(0)
            .ins(&Instruction::LocalSet(by));
        f.moved_by(b, by);
        // The blocks that arrived lie past the heap, where only copies of them are the
        // program's: an audited build counts nothing while the heap is set aside.
        let heap = cx.audit && written().any(|(_, o)| f.owns_heap(&o.elem));
        if heap {
            b.ins(&Instruction::Call(cx.turns(OPEN)?))
                .ins(&Instruction::LocalSet(saved));
        }
        let mut arrived = Vec::new();
        for (q, (_, o)) in written().enumerate() {
            let src = b.addr_local();
            b.ins(&Instruction::LocalGet(root))
                .load_addr(cx.width.bytes() * q as u32)
                .ins(&Instruction::LocalGet(by))
                .addr_add()
                .ins(&Instruction::LocalSet(src));
            f.each_of(m, b, ShapeWalk::Move, src, o, line)?;
            arrived.push(src);
        }
        if heap {
            b.ins(&Instruction::LocalGet(saved))
                .ins(&Instruction::Call(cx.turns(CLOSE)?));
        }
        for (src, (p, o)) in arrived.into_iter().zip(written()) {
            let dst = b.addr_local();
            elements(b, o, |b| arr_data(b, o.array));
            b.ins(&Instruction::LocalSet(dst));
            if let Some(op) = p.total {
                f.join(b, op, (dst, src, o.len), &o.elem, o.stride);
                continue;
            }
            f.each_of(m, b, ShapeWalk::Rel, dst, o, line)?;
            move_elements(b, dst, src, o);
            f.each_of(m, b, ShapeWalk::Copy, dst, o, line)?;
        }
        b.ins(&Instruction::Else);
        call(b, Some((lo, hi)));
        b.ins(&Instruction::End);
        f.depth -= 1;
        Ok(())
    })?;
    b.ins(&Instruction::LocalGet(ids))
        .ins(&Instruction::Call(cx.rt.free));
    f.depth -= 1;
    b.ins(&Instruction::End);
    if shared.is_some() {
        f.depth -= 1;
        b.ins(&Instruction::End);
    }
    if !t.devices.is_empty() {
        f.depth -= 1;
        b.ins(&Instruction::End);
    }
    Ok(b)
}

/// `file: ` of the function of `b`, or nothing for one of the program's file.
fn said_file(b: &vyrn_frontend::core::Body) -> String {
    let std = vyrn_frontend::manifest::std_root();
    let shown = |file: &str| vyrn_frontend::loader::shown_key(file, std.as_deref());
    (b.file.as_deref()).map_or_else(String::new, |f| format!("{}: ", shown(f)))
}

impl Fn_<'_, '_> {
    /// Runs the turns of `t` on a device's lanes where local `most` is below 0: -1 less the
    /// translator's number and, in the high half, the device's. Leaves the
    /// `else` open. The lanes may still run there: `turns$landed` waits for them. Where the device
    /// cannot start them, no array has changed, and the loop runs here in order, to the trap of a
    /// lane that fails.
    #[allow(clippy::too_many_arguments)]
    fn on_device(
        &mut self,
        m: &mut Log,
        b: &mut Frame,
        t: &Turns,
        given: &[Given],
        (end, most): (u32, u32),
        run: u32,
    ) -> Result<(), String> {
        use crate::fncode::Given as To;
        let cx = self.cx;
        let mut body = t.out.body.clone();
        for (n, p) in body.params.clone().iter().zip(&t.params) {
            body.names[n.index()].ty = p.ty.clone();
        }
        let to: Vec<To> = (given.iter().enumerate())
            .map(|(i, g)| match g.from {
                From::First => To::First,
                From::End => To::End,
                _ => To::At(t.path(i).clone()),
            })
            .collect();
        let (code, captures) = crate::fncode::turns(
            cx.program, &cx.world, &cx.erased, &body, &to, &t.writes, &t.totals, t.line,
        )?;
        let kernels: Vec<(i64, Arc<_>)> = (t.devices.iter())
            .map(|(jobs, (with, given))| {
                let given = crate::fncode::given(given.as_ref(), &cx.types)?;
                Ok((*jobs, Arc::new((with.clone(), code.under(given)))))
            })
            .collect::<Result<_, String>>()?;
        let Some((first, _)) = kernels.first() else {
            return internal("a device's turns of no translator", t.line);
        };
        let hosts: Vec<&str> = (kernels.iter())
            .map(|(jobs, _)| cx.devices().host(*jobs))
            .collect();
        let host = self.host_index(cx.devices().host(*first))?;
        // One table goes to one host.
        if hosts.iter().any(|h| *h != hosts[0]) {
            return Err(format!(
                "a `parallel` loop on line {} may run on the devices of two hosts, `{}` and `{}`",
                t.line,
                hosts[0],
                hosts.iter().find(|h| **h != hosts[0]).unwrap_or(&hosts[0])
            ));
        }
        let which = b.local(ValType::I64);
        let code = |m: &mut Log, b: &mut Frame| {
            b.ins(&Instruction::I64Const(-1))
                .ins(&Instruction::LocalGet(most))
                .ins(&Instruction::I64Sub)
                .ins(&Instruction::I64Const(0xffff_ffff))
                .ins(&Instruction::I64And)
                .ins(&Instruction::LocalSet(which));
            let made: [fn(_) -> Const; 2] = [Const::Translated, Const::TranslatedSize];
            for part in made {
                for (i, (jobs, of)) in kernels.iter().enumerate() {
                    b.hole(m.hole(part(of.clone())).0);
                    if i > 0 {
                        b.ins(&Instruction::LocalGet(which))
                            .ins(&Instruction::I64Const(-1 - *jobs))
                            .ins(&Instruction::I64Ne)
                            .ins(&Instruction::Select);
                    }
                }
            }
        };
        let types: Vec<Type> = captures.iter().map(|c| c.ty.clone()).collect();
        let changes = captures.iter().any(|c| c.written);
        b.ins(&Instruction::LocalGet(most))
            .ins(&Instruction::I64Const(0))
            .ins(&Instruction::I64LtS)
            .ins(&Instruction::If(BlockType::Empty));
        self.depth += 1;
        // Turns that write nothing only trap.
        if !changes {
            b.ins(&Instruction::I32Const(0));
        } else {
            b.ins(&Instruction::LocalGet(end))
                .ins(&Instruction::I64Const(0))
                .ins(&Instruction::I64LeS)
                .ins(&Instruction::If(BlockType::Result(ValType::I32)))
                .ins(&Instruction::I32Const(1))
                .ins(&Instruction::Else);
            self.depth += 1;
            self.kernel(
                m,
                b,
                host,
                &code,
                &types,
                None,
                end,
                t.line,
                &mut |f, _, b, i| {
                    let c = &captures[i];
                    f.project(b, c.param as u32, &given[c.param].ty, &c.path, t.line)
                },
                &|i, bytes| match captures[i].written {
                    true => span_role(captures[i].total, bytes),
                    false => 0,
                },
                &|b| {
                    b.ins(&Instruction::I64Const(-1))
                        .ins(&Instruction::LocalGet(most))
                        .ins(&Instruction::I64Sub)
                        .ins(&Instruction::I64Const(32))
                        .ins(&Instruction::I64ShrU);
                },
                &|b| _ = b.ins(&Instruction::I64Const(HOW_LENT)),
            )?;
            self.depth -= 1;
            b.ins(&Instruction::End);
        }
        b.ins(&Instruction::I32Eqz)
            .ins(&Instruction::If(BlockType::Empty));
        for c in captures.iter().filter(|c| c.written) {
            self.project(b, c.param as u32, &given[c.param].ty, &c.path, t.line)?;
            let xs = b.addr_local();
            b.ins(&Instruction::LocalSet(xs));
            if let Some(elem) = cx.resolve(&c.ty).into_array() {
                self.take_home(b, xs, &elem, true, t.line)?;
            }
        }
        for i in 0..given.len() as u32 {
            b.ins(&Instruction::LocalGet(i));
        }
        b.ins(&Instruction::Call(run));
        if changes {
            // The host writes why into a table with room for the text.
            let (block, words) = self.work(b, Asked::Why, WHY_SPANS);
            for k in 2..WORK_HEAD {
                b.slot(words + 8 * k)
                    .ins(&Instruction::I64Const(0))
                    .ins(&Instruction::I64Store(at(0)));
            }
            if cx.device_code {
                b.slot(block)
                    .ins(&Instruction::Call(host))
                    .ins(&Instruction::Drop);
            }
            b.slot(block).ins(&Instruction::Call(cx.turns(UNRUN)?));
        }
        b.ins(&Instruction::End).ins(&Instruction::Else);
        Ok(())
    }

    /// Repeats `each` over the runs of `size` turns up to local `end`, with the run's bounds in
    /// `lo` and `hi`, and in `id` the address of its word in the block `ids`.
    fn runs(
        &mut self,
        b: &mut Frame,
        (size, end): (u32, u32),
        (lo, hi): (u32, u32),
        (ids, id): (u32, u32),
        each: impl FnOnce(&mut Self, &mut Frame) -> Result<(), String>,
    ) -> Result<(), String> {
        b.ins(&Instruction::I64Const(0))
            .ins(&Instruction::LocalSet(lo))
            .ins(&Instruction::LocalGet(ids))
            .ins(&Instruction::LocalSet(id))
            .ins(&Instruction::Loop(BlockType::Empty));
        self.depth += 1;
        b.ins(&Instruction::LocalGet(lo))
            .ins(&Instruction::LocalGet(size))
            .ins(&Instruction::I64Add)
            .ins(&Instruction::LocalSet(hi));
        let floor = |b: &mut Frame| {
            b.ins(&Instruction::LocalGet(lo));
        };
        clamp(b, hi, floor, end);
        each(self, b)?;
        b.ins(&Instruction::LocalGet(id))
            .offset(4)
            .ins(&Instruction::LocalSet(id))
            .ins(&Instruction::LocalGet(hi))
            .ins(&Instruction::LocalTee(lo))
            .ins(&Instruction::LocalGet(end))
            .ins(&Instruction::I64LtS)
            .ins(&Instruction::BrIf(0))
            .ins(&Instruction::End);
        self.depth -= 1;
        Ok(())
    }

    /// Says how far the blocks a [`Dup::Moved`] walk meets travelled.
    fn moved_by(&self, b: &mut Frame, by: u32) {
        b.addr(STATICS_LIMIT + moved_by(self.cx.width))
            .ins(&Instruction::LocalGet(by))
            .store_addr(0);
    }
}

/// `(at, by) -> image`: the job of loop `k` on a worker, whose image's first block is at `at`,
/// `by` bytes past where it was made. The answer's image holds the run's own elements of each
/// written array.
pub(super) fn lower_job(m: &mut Log, cx: &Cx<'_>, t: &Turns, k: usize) -> Result<Frame, String> {
    let line = t.line;
    let given = t.given();
    let parts = t.out.parts.len();
    let mut b = Frame::new(cx.width, &[cx.width.val(); 2], &[cx.width.val()], &[], 0);
    let mut f = top_level(cx);
    let run = t.run(cx, m, k)?;
    let image = t.image(cx, &given)?;
    let own = f.own(&mut b, t)?;
    let (root, by) = (0, 1);
    f.moved_by(&mut b, by);
    let (lo, hi) = (b.local(ValType::I64), b.local(ValType::I64));
    let words = [lo, hi]
        .into_iter()
        .chain(own.iter().flat_map(|o| [o.from, o.to, o.len]));
    for (w, off) in words.zip(&image.fields[1..]) {
        b.ins(&Instruction::LocalGet(root))
            .ins(&Instruction::I64Load(at(*off)))
            .ins(&Instruction::LocalSet(w));
    }
    let mut vals = vec![0; given.len()];
    let held = (given.iter().enumerate()).filter(|(_, g)| matches!(g.from, From::Image));
    for ((i, g), off) in held.zip(&image.fields[3 + 3 * parts..]) {
        let a = b.addr_local();
        b.ins(&Instruction::LocalGet(root))
            .offset(*off)
            .ins(&Instruction::LocalSet(a));
        f.image_walk(m, &mut b, Way::Arrive, (t, &own), a, &g.ty, t.path(i), by)?;
        vals[i] = match cx.repr(&g.ty, line)? {
            Repr::Scalar(v) => {
                let l = b.local(v);
                b.ins(&Instruction::LocalGet(a))
                    .ins(&cx.load(&g.ty, 0))
                    .ins(&Instruction::LocalSet(l));
                l
            }
            _ => a,
        };
    }
    for g in &given {
        match &g.from {
            From::First => b.ins(&Instruction::LocalGet(lo)),
            From::End => b.ins(&Instruction::LocalGet(hi)),
            From::Image => {
                let i = (given.iter())
                    .position(|x| std::ptr::eq(x, g))
                    .expect("itself");
                b.ins(&Instruction::LocalGet(vals[i]))
            }
            From::Part(j, rest) => {
                f.project(&mut b, vals[*j], &given[*j].ty, rest, line)?;
                continue;
            }
        };
    }
    let out = b.addr_local();
    // The run's own totals start from nothing, and the program adds what it made of them.
    for (p, o) in t.out.parts.iter().zip(&own) {
        let Some(op) = p.total else { continue };
        elements(&mut b, o, |b| arr_data(b, o.array));
        b.ins(&Instruction::I32Const(nothing(op)));
        count(&mut b, o);
        b.addr(o.stride).addr_mul().ins(&Instruction::MemoryFill(0));
    }
    b.ins(&Instruction::Call(run.index))
        .ins(&Instruction::Call(cx.turns(OPEN)?))
        .ins(&Instruction::Drop)
        .ins(&Instruction::I64Const(
            i64::from(cx.width.bytes()) * parts as i64 + 8,
        ))
        .ins(&Instruction::Call(cx.turns(BLOCK)?))
        .ins(&Instruction::LocalSet(out));
    let written = (t.out.parts.iter().zip(&own)).filter(|(p, _)| p.written);
    for (q, (_, o)) in written.enumerate() {
        let (piece, src) = (b.addr_local(), b.addr_local());
        f.bytes(&mut b, |b| count(b, o), o.stride);
        b.ins(&Instruction::LocalSet(piece));
        elements(&mut b, o, |b| arr_data(b, o.array));
        b.ins(&Instruction::LocalSet(src));
        move_elements(&mut b, piece, src, o);
        f.each_of(m, &mut b, ShapeWalk::Copy, piece, o, line)?;
        b.ins(&Instruction::LocalGet(out))
            .ins(&Instruction::LocalGet(piece))
            .store_addr(cx.width.bytes() * q as u32);
    }
    b.ins(&Instruction::LocalGet(out))
        .ins(&Instruction::Call(cx.turns(ANSWER)?));
    Ok(b)
}

/// What [`TURNS_EXPORT`] takes.
pub(super) fn here(width: Width) -> [ValType; 3] {
    [width.val(), ValType::I64, ValType::I64]
}

/// The bytes of each word of a loop's block, which hold any value of the machine.
const WORD: u32 = 16;

/// Stores a value of type `v` in a word of a loop's block, and loads it.
fn word_store(v: ValType) -> Instruction<'static> {
    match v {
        ValType::I32 => Instruction::I32Store(word()),
        ValType::F32 => Instruction::F32Store(word()),
        ValType::F64 => Instruction::F64Store(at(0)),
        ValType::V128 => Instruction::V128Store(mem_arg(0, 4)),
        _ => Instruction::I64Store(at(0)),
    }
}

fn word_load(v: ValType) -> Instruction<'static> {
    match v {
        ValType::I32 => Instruction::I32Load(word()),
        ValType::F32 => Instruction::F32Load(word()),
        ValType::F64 => Instruction::F64Load(at(0)),
        ValType::V128 => Instruction::V128Load(mem_arg(0, 4)),
        _ => Instruction::I64Load(at(0)),
    }
}

/// `(block, lo, hi)`: the turns `lo` up to `hi` of loop `k`, whose parameters are in `block`.
pub(super) fn lower_here(m: &mut Log, cx: &Cx<'_>, t: &Turns, k: usize) -> Result<Frame, String> {
    let mut b = Frame::new(cx.width, &here(cx.width), &[], &[], 0);
    let mut f = top_level(cx);
    let run = t.run(cx, m, k)?;
    let given = t.given();
    let mut vals = Vec::new();
    for (i, g) in (1..).zip(&given) {
        vals.push(match g.from {
            From::First => 1,
            From::End => 2,
            _ => {
                let v = cx
                    .repr(&g.ty, t.line)?
                    .val(cx.width)
                    .unwrap_or(cx.width.val());
                let l = b.local(v);
                b.ins(&Instruction::LocalGet(0))
                    .offset(WORD * i)
                    .ins(&word_load(v))
                    .ins(&Instruction::LocalSet(l));
                l
            }
        });
    }
    if t.place && !t.apart.is_empty() {
        f.apart(&mut b, t, &given, &vals)?;
    }
    for l in vals {
        b.ins(&Instruction::LocalGet(l));
    }
    b.ins(&Instruction::Call(run.index));
    Ok(b)
}

/// The word after a loop's parameters in its block, if threads share totals: the slots of the
/// threads, the bytes of one, the program's stack pointer, and what each thread takes below it.
const SLOTS: [u32; 4] = [0, 1, 2, 3];

/// The bytes between two slots, so that no two threads write one cache line.
const LINE: u32 = 128;

/// The most bytes the threads' own totals take together.
const APART: i64 = 1 << 26;

/// The byte that each byte of a total holds before any update.
fn nothing(op: BinOp) -> i32 {
    match op {
        BinOp::BitAnd => 0xff,
        _ => 0,
    }
}

/// What [`Fn_::slot`] writes for one thread's slot.
enum Slot<'a> {
    /// Adds its size to a local.
    Size,
    /// Copies the program's records to it, before any thread updates a total in one.
    Copy,
    /// Fills its totals.
    Fill,
    /// Sets the locals to the thread's own values.
    Bind(&'a [u32]),
    /// Joins its totals to the program's.
    Join,
}

/// A thread's own copy of the totals that `t` updates: a word that says it was filled, then
/// for each parameter that holds a total the record it is, and each array.
impl Fn_<'_, '_> {
    /// Walks a slot from local `at` on, which it moves past it. `vals` are the program's values
    /// of the parameters.
    fn slot(
        &mut self,
        b: &mut Frame,
        t: &Turns,
        given: &[Given],
        vals: &[u32],
        at: u32,
        act: &Slot<'_>,
    ) -> Result<(), String> {
        let line = t.line;
        let past = |b: &mut Frame, bytes: &dyn Fn(&mut Frame)| {
            b.ins(&Instruction::LocalGet(at));
            bytes(b);
            b.addr_add().ins(&Instruction::LocalSet(at));
        };
        for (i, g) in given.iter().enumerate() {
            let here = t.path(i);
            let held: Vec<&(Path, BinOp)> = (t.apart.iter())
                .filter(|(p, _)| p.0 == here.0 && p.1.starts_with(&here.1))
                .collect();
            if held.is_empty() || !matches!(g.from, From::Image) {
                continue;
            }
            // The thread's own value: a copy of the record, or the array.
            let own = b.addr_local();
            b.ins(&Instruction::LocalGet(at))
                .ins(&Instruction::LocalSet(own));
            if let Repr::Agg(l) = self.cx.repr(&g.ty, line)? {
                if let Slot::Copy = act {
                    b.ins(&Instruction::LocalGet(own))
                        .ins(&Instruction::LocalGet(vals[i]));
                    b.copy_of(&l);
                }
                let size = crate::wasm::round_up(l.size, WORD);
                past(b, &|b| _ = b.addr(size));
            }
            if let Slot::Bind(locals) = act {
                b.ins(&Instruction::LocalGet(own))
                    .ins(&Instruction::LocalSet(locals[i]));
            }
            for (path, op) in held {
                let rest = &path.1[here.1.len()..];
                let (mut ty, mut off) = (g.ty.clone(), 0);
                for f in rest {
                    let (to, fty) = self.field_of(&ty, f, line)?;
                    (ty, off) = (fty, off + to);
                }
                self.project(b, vals[i], &g.ty, rest, line)?;
                let w = self.walk(b, &ty, line)?;
                // Where the elements are in the slot.
                let to = b.addr_local();
                if self.cx.resolve(&ty).array_of().is_some() {
                    b.ins(&Instruction::LocalGet(at))
                        .offset(w.skip)
                        .ins(&Instruction::LocalSet(to));
                    if let Slot::Fill = act {
                        b.ins(&Instruction::LocalGet(at))
                            .ins(&Instruction::LocalGet(w.data));
                        b.copy(w.skip);
                        if !rest.is_empty() {
                            b.ins(&Instruction::LocalGet(own))
                                .ins(&Instruction::LocalGet(at))
                                .store_addr(off);
                        }
                    }
                    past(b, &|b| {
                        b.ins(&Instruction::LocalGet(w.len))
                            .addr_of_i64()
                            .addr(w.stride)
                            .addr_mul()
                            .offset(w.skip + WORD - 1)
                            .addr_down_to(WORD);
                    });
                } else {
                    b.ins(&Instruction::LocalGet(own))
                        .offset(off)
                        .ins(&Instruction::LocalSet(to));
                }
                match act {
                    Slot::Fill => {
                        b.ins(&Instruction::LocalGet(to))
                            .ins(&Instruction::I32Const(nothing(*op)))
                            .ins(&Instruction::LocalGet(w.len))
                            .addr_of_i64()
                            .addr(w.stride)
                            .addr_mul()
                            .ins(&Instruction::MemoryFill(0));
                    }
                    Slot::Join => {
                        let dst = b.addr_local();
                        b.ins(&Instruction::LocalGet(w.data))
                            .offset(w.skip)
                            .ins(&Instruction::LocalSet(dst));
                        self.join(b, *op, (dst, to, w.len), &w.elem, w.stride);
                    }
                    Slot::Size | Slot::Copy | Slot::Bind(_) => {}
                }
            }
        }
        Ok(())
    }

    /// Makes room for the threads' slots, and writes at `word` of the frame where they are. Where
    /// they take too much, sets `room` to 0: no thread then runs the turns.
    fn slots(
        &mut self,
        b: &mut Frame,
        t: &Turns,
        given: &[Given],
        (end, most): (u32, u32),
        (room, bytes, slots): (u32, u32, u32),
        word: u32,
    ) -> Result<(), String> {
        let vals: Vec<u32> = (0..given.len() as u32).collect();
        // More threads than turns take none.
        clamp(b, most, |b| _ = b.ins(&Instruction::I64Const(0)), end);
        b.addr(WORD + LINE).ins(&Instruction::LocalSet(bytes));
        self.slot(b, t, given, &vals, bytes, &Slot::Size)?;
        b.ins(&Instruction::LocalGet(bytes))
            .i64_of_addr()
            .ins(&Instruction::LocalGet(most))
            .ins(&Instruction::I64Mul)
            .ins(&Instruction::I64Const(APART))
            .ins(&Instruction::I64GtU)
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::I32Const(0))
            .ins(&Instruction::LocalSet(room))
            .ins(&Instruction::End)
            .ins(&Instruction::LocalGet(room))
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::LocalGet(bytes))
            .i64_of_addr()
            .ins(&Instruction::LocalGet(most))
            .ins(&Instruction::I64Mul)
            .ins(&Instruction::Call(self.cx.turns(BLOCK)?))
            .ins(&Instruction::LocalSet(slots));
        self.each_slot(b, (most, bytes, slots), |f, b, at| {
            b.ins(&Instruction::LocalGet(at))
                .ins(&Instruction::I32Const(0))
                .ins(&Instruction::I32Store(word_at(0)));
            let in_ = b.addr_local();
            b.ins(&Instruction::LocalGet(at))
                .offset(WORD)
                .ins(&Instruction::LocalSet(in_));
            f.slot(b, t, given, &vals, in_, &Slot::Copy)
        })?;
        let sp = b.addr_local();
        let below = b.addr_local();
        b.ins(&Instruction::GlobalGet(crate::wasm::SP))
            .ins(&Instruction::LocalSet(sp))
            .ins(&Instruction::LocalGet(room))
            .ins(&Instruction::I32Const(-2))
            .ins(&Instruction::I32And)
            .addr_of_u32()
            .ins(&Instruction::LocalSet(below));
        for (l, off) in [slots, bytes, sp, below].into_iter().zip(SLOTS) {
            b.slot(word)
                .ins(&Instruction::LocalGet(l))
                .store_addr(off * self.cx.width.bytes());
        }
        b.ins(&Instruction::End);
        Ok(())
    }

    /// Repeats `each` over the slots, with one's address in the local it gets.
    fn each_slot(
        &mut self,
        b: &mut Frame,
        (most, bytes, slots): (u32, u32, u32),
        each: impl FnOnce(&mut Self, &mut Frame, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        let (at, left) = (b.addr_local(), b.local(ValType::I64));
        b.ins(&Instruction::LocalGet(slots))
            .ins(&Instruction::LocalSet(at))
            .ins(&Instruction::LocalGet(most))
            .ins(&Instruction::LocalSet(left))
            .ins(&Instruction::Block(BlockType::Empty))
            .ins(&Instruction::Loop(BlockType::Empty))
            .ins(&Instruction::LocalGet(left))
            .ins(&Instruction::I64Eqz)
            .ins(&Instruction::BrIf(1));
        each(self, b, at)?;
        b.ins(&Instruction::LocalGet(at))
            .ins(&Instruction::LocalGet(bytes))
            .addr_add()
            .ins(&Instruction::LocalSet(at))
            .ins(&Instruction::LocalGet(left))
            .ins(&Instruction::I64Const(1))
            .ins(&Instruction::I64Sub)
            .ins(&Instruction::LocalSet(left))
            .ins(&Instruction::Br(0))
            .ins(&Instruction::End)
            .ins(&Instruction::End);
        Ok(())
    }

    /// Joins the totals of each slot a thread filled to the program's, and frees the slots.
    fn gather(
        &mut self,
        b: &mut Frame,
        t: &Turns,
        given: &[Given],
        of: (u32, u32, u32),
    ) -> Result<(), String> {
        let vals: Vec<u32> = (0..given.len() as u32).collect();
        b.ins(&Instruction::LocalGet(of.2))
            .addr_is_set()
            .ins(&Instruction::If(BlockType::Empty));
        self.each_slot(b, of, |f, b, at| {
            b.ins(&Instruction::LocalGet(at))
                .ins(&Instruction::I32Load(word_at(0)))
                .ins(&Instruction::If(BlockType::Empty));
            let in_ = b.addr_local();
            b.ins(&Instruction::LocalGet(at))
                .offset(WORD)
                .ins(&Instruction::LocalSet(in_));
            f.slot(b, t, given, &vals, in_, &Slot::Join)?;
            b.ins(&Instruction::End);
            Ok(())
        })?;
        b.ins(&Instruction::LocalGet(of.2))
            .ins(&Instruction::Call(self.cx.rt.free))
            .ins(&Instruction::End);
        Ok(())
    }

    /// Gives a thread other than the program's own totals: sets the locals `vals`, which hold
    /// the parameters of the block in local 0, to the values of its slot. Which thread this is,
    /// its stack pointer says.
    fn apart(
        &mut self,
        b: &mut Frame,
        t: &Turns,
        given: &[Given],
        vals: &[u32],
    ) -> Result<(), String> {
        let word = WORD * (given.len() as u32 + 1);
        let bytes = self.cx.width.bytes();
        let (k, at) = (b.addr_local(), b.addr_local());
        let load = |b: &mut Frame, i: usize| {
            b.ins(&Instruction::LocalGet(0))
                .load_addr(word + SLOTS[i] * bytes);
        };
        load(b, 2);
        b.ins(&Instruction::GlobalGet(crate::wasm::SP)).addr_sub();
        load(b, 3);
        b.addr_div()
            .ins(&Instruction::LocalTee(k))
            .addr_is_set()
            .ins(&Instruction::If(BlockType::Empty));
        load(b, 0);
        load(b, 1);
        b.ins(&Instruction::LocalGet(k))
            .addr(1)
            .addr_sub()
            .addr_mul()
            .addr_add()
            .ins(&Instruction::LocalTee(at))
            .ins(&Instruction::I32Load(word_at(0)))
            .ins(&Instruction::I32Eqz)
            .ins(&Instruction::If(BlockType::Empty))
            .ins(&Instruction::LocalGet(at))
            .ins(&Instruction::I32Const(1))
            .ins(&Instruction::I32Store(word_at(0)));
        let in_ = b.addr_local();
        let enter = |b: &mut Frame| {
            b.ins(&Instruction::LocalGet(at))
                .offset(WORD)
                .ins(&Instruction::LocalSet(in_));
        };
        enter(b);
        self.slot(b, t, given, vals, in_, &Slot::Fill)?;
        b.ins(&Instruction::End);
        enter(b);
        self.slot(b, t, given, vals, in_, &Slot::Bind(vals))?;
        for (i, g) in given.iter().enumerate() {
            let From::Part(j, rest) = &g.from else {
                continue;
            };
            let here = t.path(i);
            let meets = |(p, _): &(Path, BinOp)| {
                p.0 == here.0 && p.1.iter().zip(&here.1).all(|(a, b)| a == b)
            };
            if t.apart.iter().any(meets) {
                self.project(b, vals[*j], &given[*j].ty, rest, t.line)?;
                b.ins(&Instruction::LocalSet(vals[i]));
            }
        }
        b.ins(&Instruction::End);
        Ok(())
    }

    /// `dst[i] = dst[i] op src[i]` for the `n` elements of type `elem` at the two addresses.
    fn join(
        &mut self,
        b: &mut Frame,
        op: BinOp,
        (dst, src, n): (u32, u32, u32),
        elem: &Type,
        stride: u32,
    ) {
        let (to, from) = (b.addr_local(), b.addr_local());
        let end = b.addr_local();
        let (load, store) = (self.cx.load(elem, 0), self.cx.store(elem, 0));
        let wide = stride == 8;
        b.ins(&Instruction::LocalGet(dst))
            .ins(&Instruction::LocalSet(to))
            .ins(&Instruction::LocalGet(src))
            .ins(&Instruction::LocalTee(from))
            .ins(&Instruction::LocalGet(n))
            .addr_of_i64()
            .addr(stride)
            .addr_mul()
            .addr_add()
            .ins(&Instruction::LocalSet(end))
            .ins(&Instruction::Block(BlockType::Empty))
            .ins(&Instruction::Loop(BlockType::Empty))
            .ins(&Instruction::LocalGet(from))
            .ins(&Instruction::LocalGet(end))
            .addr_ge()
            .ins(&Instruction::BrIf(1))
            .ins(&Instruction::LocalGet(to))
            .ins(&Instruction::LocalGet(to))
            .ins(&load)
            .ins(&Instruction::LocalGet(from))
            .ins(&load)
            .ins(&match (op, wide) {
                (BinOp::BitAnd, true) => Instruction::I64And,
                (BinOp::BitAnd, false) => Instruction::I32And,
                (BinOp::BitOr, true) => Instruction::I64Or,
                (BinOp::BitOr, false) => Instruction::I32Or,
                (BinOp::BitXor, true) => Instruction::I64Xor,
                (BinOp::BitXor, false) => Instruction::I32Xor,
                (_, true) => Instruction::I64Add,
                (_, false) => Instruction::I32Add,
            })
            .ins(&store);
        for l in [to, from] {
            b.ins(&Instruction::LocalGet(l))
                .offset(stride)
                .ins(&Instruction::LocalSet(l));
        }
        b.ins(&Instruction::Br(0))
            .ins(&Instruction::End)
            .ins(&Instruction::End);
    }
}

/// [`TURNS_EXPORT`] over the functions [`lower_here`] writes.
pub(super) fn lower_all(width: Width, loops: &[u32]) -> Frame {
    let mut b = Frame::new(width, &here(width), &[], &[], 0);
    for (k, of) in loops.iter().enumerate() {
        b.ins(&Instruction::LocalGet(0))
            .ins(&Instruction::I64Load(at(0)))
            .ins(&Instruction::I64Const(k as i64))
            .ins(&Instruction::I64Eq)
            .ins(&Instruction::If(BlockType::Empty));
        for i in 0..3 {
            b.ins(&Instruction::LocalGet(i));
        }
        b.ins(&Instruction::Call(*of)).ins(&Instruction::End);
    }
    b
}

/// `(at, by) -> image`: runs the job whose number the image starts with.
pub(super) fn lower_jobs(width: Width, jobs: &[u32]) -> Frame {
    let mut b = Frame::new(width, &[width.val(); 2], &[width.val()], &[], 0);
    for (k, job) in jobs.iter().enumerate() {
        b.ins(&Instruction::LocalGet(0))
            .ins(&Instruction::I64Load(at(0)))
            .ins(&Instruction::I64Const(k as i64))
            .ins(&Instruction::I64Eq)
            .ins(&Instruction::If(BlockType::Result(width.val())))
            .ins(&Instruction::LocalGet(0))
            .ins(&Instruction::LocalGet(1))
            .ins(&Instruction::Call(*job))
            .ins(&Instruction::Else);
    }
    b.ins(&Instruction::Unreachable);
    for _ in jobs {
        b.ins(&Instruction::End);
    }
    b
}
