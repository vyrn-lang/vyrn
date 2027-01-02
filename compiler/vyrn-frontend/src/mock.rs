//! `std/test`'s `mock` and `calls`: a `test` block that replaces a declared function.
//!
//! [`weave`] rewrites the linked program before it is checked. A mocked function gains
//! two rows at its start: one keeps a copy of the arguments, one calls the replacement
//! while there is one. Both live in module state, so every caller meets them, in std
//! too, and no other function changes. The rows are plain Vyrn, so the checker, the
//! ownership rules and each backend see nothing new.

use crate::ast::{
    Block, Expr, Function, GlobalDecl, Mark, Name, Param, Program, Spellings, Stmt, Type,
};
use crate::diagnostics::Diagnostic;
use crate::hash::QuickSet;
use crate::rules::{rule, Rule};
use crate::{lexer, parser};

/// `std/test`'s `mock(f, with)` as the link spells it.
pub const MOCK: &str = "test$mock";
/// `std/test`'s `calls(f)` as the link spells it.
pub const CALLS: &str = "test$calls";
/// The export that ends every mock and forgets every call.
pub const UNMOCK: &str = "vyrnUnmock";

/// The state and the functions of mocked function `k`.
fn with(k: usize) -> String {
    format!("vyrnMockWith{k}")
}
fn seen(k: usize) -> String {
    format!("vyrnMockSeen{k}")
}
fn set(k: usize) -> String {
    format!("vyrnMockSet{k}")
}
fn read(k: usize) -> String {
    format!("vyrnMockRead{k}")
}

/// What a mock replaces.
#[derive(Clone, PartialEq)]
enum Target {
    /// The function at this place of the program's, which has a body.
    At(usize),
    /// A function the host or a backend answers.
    Host(Box<Function>),
}

/// A function some test mocks or reads the calls of.
struct Mocked {
    of: Target,
    mocked: bool,
    read: bool,
}

/// Weaves the mocks of `program`'s tests into it, and names what they add in
/// `spellings`, so a sentence about one says `mock` or `calls`.
///
/// # Errors
///
/// A first argument that names no function a mock can stand for, and a `mock` or
/// `calls` outside a `test` block.
pub(crate) fn weave(
    program: &mut Program,
    spellings: &mut Spellings,
) -> Result<(), Vec<Diagnostic>> {
    // A program that does not load `std/test` spells neither.
    if ![MOCK, CALLS]
        .iter()
        .any(|n| spellings.decls.contains_key(*n))
    {
        return Ok(());
    }
    let mut errors = Vec::new();
    let verb = |b: &Block| {
        let mut names = Vec::new();
        crate::ast::spelled(b, &mut names);
        [MOCK, CALLS].into_iter().find(|n| names.contains(n))
    };
    for f in &program.functions {
        if let Some(n) = f.body.written().and_then(verb) {
            let (verb, name) = (spellings.written(n), spellings.written(&f.name));
            let rule = rule!(MockOutsideTest, verb, name);
            errors.push(refuse(f.line, &f.module, rule));
        }
    }
    let mut found: Vec<Mocked> = Vec::new();
    let mut tests = std::mem::take(&mut program.tests);
    for t in &mut tests {
        if verb(&t.body).is_none() {
            continue;
        }
        crate::project::walk_block(&mut t.body, &mut |e| {
            let Expr::Call {
                name, args, line, ..
            } = e
            else {
                return;
            };
            let mocks = name == MOCK;
            if !(mocks || name == CALLS) || args.is_empty() {
                return;
            }
            let of = match target(program, spellings, spellings.written(name), &args[0]) {
                Ok(of) => of,
                Err(rule) => return errors.push(refuse(*line, &None, rule)),
            };
            let k = found.iter().position(|m| m.of == of).unwrap_or_else(|| {
                found.push(Mocked {
                    of,
                    mocked: false,
                    read: false,
                });
                found.len() - 1
            });
            // The place stays, so a refusal counts the arguments as they are written.
            args[0] = Expr::int(0);
            *name = if mocks { set(k) } else { read(k) };
            found[k].mocked |= mocks;
            found[k].read |= !mocks;
        });
    }
    program.tests = tests;
    for m in &mut found {
        if let Target::Host(f) = &m.of {
            m.of = Target::At(stand_in(program, f.clone()));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    if found.is_empty() {
        return Ok(());
    }
    let mut unmock = String::new();
    for (k, m) in found.iter().enumerate() {
        add(program, k, m);
        for (own, of) in [(set(k), MOCK), (read(k), CALLS)] {
            let of = spellings.decls.get(of).cloned();
            spellings.decls.extend(of.map(|of| (own, of)));
        }
        if m.mocked {
            unmock += &format!("{} = None\n", with(k));
        }
        if m.read {
            unmock += &format!("{} = []\n", seen(k));
        }
    }
    let mut end = Function::synth(UNMOCK, Vec::new(), Type::Unit, stmts(&unmock, 0));
    end.is_export_extern = true;
    program.functions.push(end);
    Ok(())
}

fn refuse(line: usize, module: &Option<Name>, rule: Rule) -> Diagnostic {
    let mut d = Diagnostic::refusal(line, 0, "load", rule);
    d.file = module.as_ref().map(|m| m.to_string());
    d
}

/// The function `e` names, or why `verb` cannot stand for it.
fn target(program: &Program, sp: &Spellings, verb: &str, e: &Expr) -> Result<Target, Rule> {
    let name = match e {
        Expr::Var { name, .. } => Some(name.to_string()),
        Expr::Field { expr, field, .. } => match &**expr {
            Expr::Var { name, .. } => Some(format!("{name}.{field}")),
            _ => None,
        },
        _ => None,
    };
    let Some(name) = name else {
        return Err(rule!(MockNoFunction, verb));
    };
    let at = program.functions.iter().position(|f| f.name == name);
    let mut hosts = program.intrinsics.iter().flatten();
    let (f, of) = match at {
        Some(at) => (&program.functions[at], Target::At(at)),
        None => match hosts.find(|f| f.name == name) {
            Some(f) => (f, Target::Host(Box::new(f.clone()))),
            None => return Err(rule!(MockNoFunction, verb)),
        },
    };
    let name = sp.written(&f.name);
    let takes_fn = |p: &Param| matches!(p.ty, Type::Fn(..));
    if !f.type_params.is_empty() || f.params.iter().any(takes_fn) {
        return Err(rule!(MockManyBodies, verb, name));
    }
    // The replacement's type is a function type of these parameters.
    let holds_fn = |p: &&Param| crate::types::contains_fn(&p.ty, &program.type_decls);
    if let Some(p) = f.params.iter().find(holds_fn) {
        return Err(rule!(MockTakesFn, verb, name, param = p.name.to_string()));
    }
    if f.is_gen {
        return Err(rule!(MockGen, verb, name));
    }
    Ok(match f.is_extern {
        true => Target::Host(Box::new(f.clone())),
        false => of,
    })
}

/// Puts a function with a body in front of `f`, which has none, sends every call of `f`
/// there, and returns its place.
fn stand_in(program: &mut Program, f: Box<Function>) -> usize {
    let name = format!("vyrnMockHost{}", program.functions.len());
    let mut send = |e: &mut Expr| {
        if let Expr::Call { name: n, .. } | Expr::Var { name: n, .. } = e {
            if *n == *f.name {
                *n = name.as_str().into();
            }
        }
    };
    let bodies = (program.functions.iter_mut()).filter_map(|f| f.body.written_mut());
    let tests = program.tests.iter_mut().map(|t| &mut t.body);
    for b in bodies.chain(tests) {
        crate::project::walk_block(b, &mut send);
    }
    let names: Vec<&str> = f.params.iter().map(|p| &*p.name).collect();
    let args = names.iter().map(|n| Expr::var(*n, f.line)).collect();
    let call = Expr::call(&*f.name, args, f.line);
    let body = match f.ret == Type::Unit {
        true => Stmt::expr(call),
        false => Stmt::ret(call, f.line),
    };
    let own = Function {
        line: f.line,
        ..Function::synth(name.as_str(), f.params.clone(), f.ret.clone(), vec![body])
    };
    program.functions.push(own);
    program.functions.len() - 1
}

/// The statements of `text`, all on line `line`.
fn stmts(text: &str, line: usize) -> Vec<Stmt> {
    let mut tokens = Vec::new();
    lexer::lex_at(&format!("{{\n{text}}}"), (1, 1), false, &mut tokens).expect("woven code lexes");
    tokens.push(lexer::Token {
        tok: lexer::Tok::Eof,
        ..tokens[0].clone()
    });
    for t in &mut tokens {
        (t.line, t.end.0) = (line, line);
    }
    let block = parser::body(tokens, &QuickSet::default(), &[]).expect("woven code parses");
    block.stmts
}

/// Adds the state of mocked function `k` and the functions a test calls, and puts the
/// two rows at the start of its body.
fn add(program: &mut Program, k: usize, m: &Mocked) {
    let Target::At(at) = m.of else {
        unreachable!("a stand-in has a body");
    };
    let f = &mut program.functions[at];
    let names: Vec<String> = f.params.iter().map(|p| p.name.to_string()).collect();
    let types: Vec<Type> = f.params.iter().map(|p| p.ty.clone()).collect();
    // A function of no parameters is called with nothing to keep, so a `true` stands for it.
    let kept: Vec<String> = match names.is_empty() {
        true => vec!["true".to_string()],
        false => names.iter().map(|n| format!("{n}.copy()")).collect(),
    };
    // A load that emits nothing may hold a std function without its body, which nothing
    // then runs.
    if let Some(own) = f.body.written_mut() {
        // The calls of a function that waits wait for its mock too.
        let mut waits = "";
        crate::ast::each_expr(own, &mut |e| {
            if let Expr::Call {
                mark: Mark::Await, ..
            } = e
            {
                waits = "await ";
            }
            true
        });
        let mut rows = String::new();
        if m.read {
            rows += &format!("{}.push(({}))\n", seen(k), kept.join(", "));
        }
        if m.mocked {
            let call = format!("{waits}vyrnWith({})", names.join(", "));
            let does = match f.ret == Type::Unit {
                true => format!("{call}\nreturn"),
                false => format!("return {call}"),
            };
            rows += &format!("if let Some(vyrnWith) = {} {{\n{does}\n}}\n", with(k));
        }
        let mut body = stmts(&rows, f.line);
        body.append(&mut own.stmts);
        own.stmts = body;
    }
    let of = || Param::synth("vyrnOf", Type::Int);
    let row = match types.len() {
        0 => Type::Bool,
        1 => types[0].clone(),
        _ => Type::tuple(types.clone()),
    };
    let sig = Type::Fn(types, Box::new(f.ret.clone()));
    let mut global = |name: String, ty: Type, init: &str| {
        let Some(Stmt::Expr(init, _)) = stmts(init, 0).pop() else {
            unreachable!("an initializer is an expression")
        };
        program.globals.push(GlobalDecl {
            name,
            mutable: true,
            ty: Some(ty),
            init,
            doc: None,
            module: None,
            line: 0,
            setting: false,
            held: None,
        });
    };
    if m.mocked {
        global(with(k), Type::option(sig.clone()), "None\n");
        let by = vec![of(), Param::synth("vyrnBy", sig)];
        let text = format!("{} = Some(vyrnBy.copy())\n", with(k));
        let set = Function::synth(set(k), by, Type::Unit, stmts(&text, 0));
        program.functions.push(set);
    }
    if m.read {
        let all = Type::array(row);
        global(seen(k), all.clone(), "[]\n");
        let text = format!("return {}.copy()\n", seen(k));
        let read = Function::synth(read(k), vec![of()], all, stmts(&text, 0));
        program.functions.push(read);
    }
}
