//! `test` and `bench` bodies as functions a host calls, one export per body.
//! `vyrn test`, `vyrn bench --check` and the playground compile the program
//! [`lift`] answers and call [`door`] for each body, in order, in one instance.

use crate::ast::{Block, Body, Expr, Function, Id, NamedBlock, Program, Stmt, Type};

/// The export that runs body `k` of a lifted program.
pub fn door(k: usize) -> String {
    format!("__vyrn_body_{k}")
}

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

/// `program` with each of `bodies` exported under its [`door`] and a `main` that
/// does nothing, because `_start` initializes module state and needs one.
///
/// It is a test host, so the checker accepts `assert`, `assertEq` and `blackBox`
/// in the bodies.
pub fn lift(program: &Program, bodies: &[NamedBlock]) -> Program {
    let mut prog = program.clone();
    prog.functions
        .retain(|f| !(f.name == "main" && f.module.is_none()));
    prog.tests.clear();
    prog.benches.clear();
    prog.functions.extend(
        bodies
            .iter()
            .enumerate()
            .map(|(k, b)| synth_fn(door(k), b.body.clone(), Type::Unit, b.line, true)),
    );
    let main = Block {
        id: Id::NEW,
        stmts: vec![Stmt::ret(Expr::int(0), 0)],
    };
    prog.functions
        .push(synth_fn("main".to_string(), main, Type::Int, 0, false));
    prog.number();
    prog.host.test = true;
    prog
}
