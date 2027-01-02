//! `test` and `bench` bodies as functions a host calls, one export per body.
//! `vyrn test`, `vyrn bench --check` and the playground load a program with
//! [`crate::loader::LoadOptions::doors`], which [`lift`]s the bodies once the program
//! type-checks, and call [`door`] for each, in order, in one instance.

use crate::ast::{Block, Body, Expr, Function, Id, NamedBlock, Program, SourceBody, Stmt, Type};
use crate::checker::Recorded;
use crate::hash::QuickMap;
use crate::loader::{CASE_CALLS, PLAN_BEGIN, PLAN_TEXT, RUNTIME_PREFIX};

/// The export that runs body `k` of a lifted program.
pub fn door(k: usize) -> String {
    format!("{DOOR}{k}")
}

/// Whether `name` is a [`door`] or a [`plan_door`].
pub fn is_door(name: &str) -> bool {
    name.starts_with(DOOR) || name.starts_with(PLAN_DOOR)
}

const DOOR: &str = "__vyrn_body_";
const PLAN_DOOR: &str = "__vyrn_plan_";

/// The export that states the plan of body `k`, a marked test, as the JSON of
/// `std/test`'s `planText`.
pub fn plan_door(k: usize) -> String {
    format!("{PLAN_DOOR}{k}")
}

/// The export that writes what the bodies printed and standard output still holds.
/// A body that ends returns to its host, not through the program's exit, which
/// would write it.
pub const FLUSH_DOOR: &str = "__vyrn_flush";

/// A function a host synthesizes: no parameters, no type parameters, no doc, in
/// the root module, at column 0. `door` makes it an export, which the host calls
/// and which makes the body a sweep root.
pub fn synth_fn(name: String, body: Block, ret: Type, line: usize, door: bool) -> Function {
    Function {
        body: Body::Written(body),
        line,
        is_export_extern: door,
        ..Function::synth(name, Vec::new(), ret, Vec::new())
    }
}

/// Which blocks of the root a host runs, each through an export of its own.
#[derive(Debug, Clone)]
pub struct Doors {
    /// The `bench` blocks, or else the `test` blocks.
    pub bench: bool,
    /// What a block's name holds. A marked block opens whatever its name, because only its
    /// plan says what it is.
    pub named: Option<String>,
}

impl Doors {
    /// The blocks the host runs, in source order: number `k` has the [`door`] `k`.
    pub fn of<'p>(&self, program: &'p Program) -> Vec<&'p NamedBlock> {
        let all = match self.bench {
            true => &program.benches,
            false => &program.tests,
        };
        all.iter().filter(|b| self.opens(b)).collect()
    }

    fn opens(&self, b: &NamedBlock) -> bool {
        b.marked || (self.named.as_ref()).is_none_or(|n| b.name.contains(n.as_str()))
    }
}

/// Moves the body of each block `doors` opens into an export under its [`door`], and adds the
/// plan of each marked one under its [`plan_door`], [`FLUSH_DOOR`], and a `main` that does
/// nothing where the root has none, because `_start` initializes module state and needs one. The
/// block stays, empty, so every block keeps its number.
///
/// `program` type-checks, and `record` is its record. A moved body keeps its nodes, so `record`
/// answers for it. Returns the place of the first function that is no moved body, which
/// `record` does not cover; `None`, with `program` as it was, where `doors` opens no block.
///
/// The program is a test host from here on, so the checker accepts `assert`, `assertEq` and
/// `blackBox` in the bodies.
pub fn lift(program: &mut Program, record: &mut Recorded, doors: &Doors) -> Option<usize> {
    let blocks = match doors.bench {
        true => &mut program.benches,
        false => &mut program.tests,
    };
    let mut moved = QuickMap::default();
    let mut plans = Vec::new();
    for (i, b) in (0..).zip(blocks.iter_mut()).filter(|(_, b)| doors.opens(b)) {
        let k = moved.len();
        let at = program.functions.len() as u32;
        let body = std::mem::replace(&mut b.body, block(Vec::new()));
        (program.functions).push(synth_fn(door(k), body, Type::Unit, b.line, true));
        moved.insert(i, at);
        if b.marked {
            plans.push((k, b.line));
        }
    }
    if moved.is_empty() {
        return None;
    }
    let to = |body: &mut SourceBody| {
        let i = match body {
            SourceBody::Bench(i) if doors.bench => i,
            SourceBody::Test(i) if !doors.bench => i,
            _ => return,
        };
        if let Some(&at) = moved.get(i) {
            *body = SourceBody::Fn(at);
        }
    };
    record.reads.iter_mut().for_each(|r| to(&mut r.0));
    record.entries.iter_mut().for_each(|r| to(&mut r.0));
    let at = program.functions.len();
    for (k, line) in plans {
        let call = |name: &str| Expr::call(name, Vec::new(), line);
        let asks = block(vec![
            Stmt::expr(call(PLAN_BEGIN)),
            Stmt::expr(call(&door(k))),
            Stmt::ret(call(PLAN_TEXT), line),
        ]);
        (program.functions).push(synth_fn(plan_door(k), asks, Type::string(), line, true));
    }
    // A write of nothing to fd 2 writes the buffer first.
    let write = Expr::call(
        format!("{RUNTIME_PREFIX}writeAll"),
        vec![Expr::int(2), Expr::int(0), Expr::int(0)],
        0,
    );
    let flush = block(vec![Stmt::expr(write)]);
    (program.functions).push(synth_fn(FLUSH_DOOR.to_string(), flush, Type::Unit, 0, true));
    for f in &mut program.functions {
        f.is_export_extern |= CASE_CALLS.contains(&f.name.as_str());
    }
    if !program.functions.iter().any(is_main) {
        program.functions.push(idle_main());
    }
    program.number_appended(at);
    program.host.test = true;
    Some(at)
}

/// Puts a `main` that does nothing in the place of the root's own, which the blocks of a
/// [`lift`]ed program do not run, and returns the root's. The program is then numbered again,
/// and every record of it is stale.
pub fn leave_main(program: &mut Program) -> Option<Function> {
    let at = (program.functions.iter()).position(|f| is_main(f) && f.line != 0)?;
    let own = program.functions.remove(at);
    program.functions.push(idle_main());
    program.number();
    Some(own)
}

fn is_main(f: &Function) -> bool {
    f.name == "main" && f.module.is_none()
}

fn idle_main() -> Function {
    let body = block(vec![Stmt::ret(Expr::int(0), 0)]);
    synth_fn("main".to_string(), body, Type::Int, 0, false)
}

fn block(stmts: Vec<Stmt>) -> Block {
    Block { id: Id::NEW, stmts }
}
