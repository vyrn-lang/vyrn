//! What a `vyrn repl` session holds, and how an entry becomes a program.
//!
//! The declarations entered so far are compiled again with each entry. A variable is
//! module state whose value stays in memory ([`vyrn_codegen::session`]): the entry
//! `let x = f()` is checked as written, in `main`, which gives the type of `x`, and runs as
//! the store `x = f()`.

use super::Project;
use std::sync::Arc;
use vyrn_cli::debugger::value::{Place, Value, View};
use vyrn_cli::wasmrun::entries::{Ended, Entries};
use vyrn_cli::wasmrun::Run;
use vyrn_codegen::session::Link;
use vyrn_frontend::any;
use vyrn_frontend::ast::{
    Expr, Held, ImportSource, Intrinsic, Program, Spellings, Stmt, Type, TypeDecl,
};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::hash::{QuickMap, QuickSet};
use vyrn_frontend::held::{entered, root_key, Names, State, States};
use vyrn_frontend::lexer::{lex, Tok, Token};
use vyrn_frontend::loader::{in_std, type_heads, LoadOptions};
use vyrn_frontend::project::Expansions;
use vyrn_frontend::recognizer::pieces;
use vyrn_frontend::rules::Rule;
use vyrn_frontend::{parser, types};

/// The key the entries load under: an import is relative to the working directory.
const ROOT: &str = "repl";

/// The variable the value of an entry is kept in.
const IT: &str = "it";

/// What each program begins with, unless an entry declares the name.
const PRELUDE: &str = "import { print } from \"std/io\"";

/// The most text a value shows.
const SHOWN: usize = 4000;

/// What a program writes before the first line of an entry.
const MAIN: &str = "fn main() -> Int64 { ";

/// The first line of an entry, after the line [`Session::program`] writes itself.
const FIRST: usize = 2;

/// A declaration, which each later program holds as it was entered.
#[derive(Debug, Clone, PartialEq)]
struct Declared {
    /// What it binds: a name, or an impl's heads.
    names: Vec<String>,
    text: String,
    line: usize,
    /// Whether it declares a type or a protocol.
    shapes: bool,
}

impl Declared {
    fn is_main(&self) -> bool {
        self.names.iter().any(|n| n == "main")
    }
}

#[derive(Debug, Clone)]
struct Variable {
    name: String,
    mutable: bool,
    /// By key ([`Names::carried`]).
    ty: Type,
    at: u32,
}

/// A program of the session, checked.
type Checked = (Program, Arc<vyrn_lower::World>);

pub struct Session<'p> {
    p: &'p Project,
    entries: Entries,
    /// The name [`PRELUDE`] imports.
    prelude: String,
    declared: Vec<Declared>,
    variables: Vec<Variable>,
    /// The address of the module state of each imported module that ran, by key.
    state: QuickMap<String, u32>,
    entered: Vec<any::Entry>,
    /// Where the next entry's statics begin.
    end: u32,
    /// The line the next entry begins on.
    line: usize,
    /// The declarations of the last program: what shows a value.
    last: Known,
    /// The statements that ran, for [`Session::text`].
    ran: Vec<String>,
}

#[derive(Default)]
struct Known {
    names: Names,
    types: QuickMap<String, TypeDecl>,
    spellings: Spellings,
}

/// What an entry answers.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Nothing,
    /// The value of its last expression.
    Value(String),
    /// What it changed beside itself, or how it ended.
    Note(String),
    /// Why it did not run.
    Refused(String),
    /// It failed, and the program printed why.
    Failed,
    /// Ctrl-C ended it.
    Stopped,
}

/// One statement of an entry, as its text.
struct Statement<'t> {
    text: &'t str,
    tokens: &'t [Token],
    /// Whether the entry's value is this expression's.
    value: bool,
}

/// A `let` of one name: where it begins and where its value does, in the statement.
struct Let<'t> {
    name: &'t str,
    mutable: bool,
    /// Whether the type is written.
    typed: bool,
    value: usize,
}

impl<'p> Session<'p> {
    pub fn new(p: &'p Project) -> Result<Session<'p>, String> {
        let run = Run {
            argv: vec![ROOT.to_string()],
            ..Run::default()
        };
        Ok(Session {
            p,
            entries: Entries::new(run)?,
            prelude: declared(PRELUDE, 1, None).remove(0).names.remove(0),
            declared: Vec::new(),
            variables: Vec::new(),
            state: QuickMap::default(),
            entered: Vec::new(),
            end: vyrn_codegen::session::BASE,
            line: FIRST,
            last: Known::default(),
            ran: Vec::new(),
        })
    }

    /// The number the prompt shows: the line of the next entry.
    pub fn line(&self) -> usize {
        self.line + 1 - FIRST
    }

    /// The names an entry can use.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let declared = self.declared.iter().flat_map(|d| &d.names);
        let variables = self.variables.iter().map(|v| v.name.as_str());
        std::iter::once(self.prelude.as_str())
            .chain(declared.map(String::as_str).chain(variables))
            .filter(|n| !n.contains(' '))
    }

    /// Each variable with its type.
    pub fn variables(&self) -> Vec<String> {
        let show = |v: &Variable| {
            let ty = self.last.names.taken(&v.ty);
            let ty = self.last.spellings.speech(None).ty(&ty).to_string();
            format!(
                "let {}{}: {ty}",
                if v.mutable { "mut " } else { "" },
                v.name
            )
        };
        self.variables.iter().map(show).collect()
    }

    /// The session as a program: the declarations, then the statements that ran.
    pub fn text(&self) -> String {
        let mut out = String::new();
        if self
            .declared
            .iter()
            .all(|d| !d.names.contains(&self.prelude))
        {
            out = format!("{}\n", PRELUDE);
        }
        for d in &self.declared {
            out += &format!("\n{}\n", d.text);
        }
        out += "\nfn main() -> Int64 {\n";
        for s in &self.ran {
            out += &format!("    {s}\n");
        }
        out += "    return 0\n}\n";
        vyrn_frontend::fmt::fmt(&out, &Default::default()).unwrap_or(out)
    }

    /// Runs `text`: its declarations and statements in order. `Err` is a failure of this
    /// program and ends the session.
    pub fn enter(&mut self, text: &str) -> Result<Vec<Answer>, String> {
        self.run(text, None)
    }

    /// [`Session::enter`] for the text of a file, whose imports are relative to `dir`.
    pub fn load(&mut self, text: &str, dir: &str) -> Result<Vec<Answer>, String> {
        self.run(text, Some(dir))
    }

    fn run(&mut self, text: &str, dir: Option<&str>) -> Result<Vec<Answer>, String> {
        let first = self.line;
        self.line += text.lines().count().max(1);
        let refused = |s: &Self, mut d: Diagnostic| {
            d.line += first - 1;
            Ok(vec![Answer::Refused(s.say(&[d], &[]))])
        };
        let tokens = match lex(text) {
            Ok(t) => t,
            Err(d) => return refused(self, d),
        };
        let items = match pieces(&tokens) {
            Ok(p) => p,
            Err(d) => return refused(self, d),
        };
        let mut out = Vec::new();
        // Neighbours of one kind go together: a declaration may use the next one, and a
        // task lives in one entry.
        for group in items.chunk_by(|a, b| a.1 == b.1) {
            let tokens = |r: &std::ops::Range<usize>| &tokens[r.clone()];
            let answer = match group[0].1 {
                true => {
                    let new = (group.iter()).flat_map(|(r, _)| {
                        declared(slice(text, tokens(r)), first + tokens(r)[0].line - 1, dir)
                    });
                    // A file's `main` is the file's own run.
                    let mut new: Vec<Declared> = new.collect();
                    new.retain(|d| dir.is_none() || !d.is_main());
                    self.declare(new)
                }
                false => {
                    let line = first + tokens(&group[0].0)[0].line - 1;
                    let statements = (group.iter())
                        .map(|(r, _)| Statement {
                            text: slice(text, tokens(r)),
                            tokens: tokens(r),
                            value: false,
                        })
                        .collect();
                    let from = tokens(&group[0].0);
                    let to = tokens(&group[group.len() - 1].0);
                    let whole = span(text, &from[0], &to[to.len() - 1]);
                    self.execute(whole, statements, line)?
                }
            };
            let stop = matches!(
                answer,
                Answer::Failed | Answer::Refused(_) | Answer::Stopped
            );
            if answer != Answer::Nothing {
                out.push(answer);
            }
            if stop {
                break;
            }
        }
        Ok(out)
    }

    /// Adds `new` to the declarations. One of a name replaces what had the name.
    fn declare(&mut self, new: Vec<Declared>) -> Answer {
        if new.iter().any(Declared::is_main) {
            return Answer::Refused(
                "error: each entry runs as `main`: give the function another name".into(),
            );
        }
        let bound: QuickSet<&String> = new.iter().flat_map(|d| &d.names).collect();
        let replaced = |d: &Declared| d.names.iter().any(|n| bound.contains(n));
        let mut gone = QuickSet::default();
        for old in self.declared.iter().filter(|d| d.shapes && replaced(d)) {
            if new.iter().all(|d| d.text != old.text) {
                gone.extend(old.names.iter().map(|n| root_key(n)));
            }
        }
        let mut next: Vec<Declared> = (self.declared.iter())
            .filter(|d| !replaced(d))
            .cloned()
            .collect();
        next.extend(new.iter().cloned());
        let shape = Shape::of(&self.last, &self.entered);
        let stale = |ty: &Type| shape.reaches(ty, &gone);
        let (forgotten, variables): (Vec<Variable>, Vec<Variable>) = (self.variables.iter())
            .cloned()
            .partition(|v| bound.contains(&v.name) || stale(&v.ty));
        let mut entered = self.entered.clone();
        let mixed: QuickSet<String> = (entered.iter())
            .filter(|(p, ty)| gone.contains(p) || stale(ty))
            .map(|(p, _)| p.clone())
            .collect();
        entered.retain(|(p, _)| !mixed.contains(p));
        let old = (
            std::mem::replace(&mut self.declared, next),
            std::mem::replace(&mut self.variables, variables),
            std::mem::replace(&mut self.entered, entered),
        );
        let source = self.program(&[], None);
        match self.check(&source, self.states(&[])) {
            Ok(checked) => {
                self.know(&checked);
                let forgotten: Vec<String> = (forgotten.iter())
                    .map(|v| format!("`{}`", v.name))
                    .collect();
                match forgotten.is_empty() {
                    true => Answer::Nothing,
                    false => Answer::Note(format!("forgets {}", forgotten.join(", "))),
                }
            }
            Err(diags) => {
                let said = self.say(&diags, &[]);
                (self.declared, self.variables, self.entered) = old;
                Answer::Refused(said)
            }
        }
    }

    /// Runs `statements`, which `whole` writes from `line` on.
    fn execute(
        &mut self,
        whole: &str,
        mut statements: Vec<Statement>,
        line: usize,
    ) -> Result<Answer, String> {
        let last = statements.last_mut().expect("a group has a statement");
        // A `let` of a pattern reads as the expression that takes the value apart.
        last.value = last.tokens[0].tok != Tok::Let
            && matches!(parsed(last.text).as_deref(), Some([Stmt::Expr(..)]));
        let value = last.value;
        // A variable alone is shown where it lies: nothing moves and nothing runs.
        if let ([one], true) = (&statements[..], value) {
            if let Some(v) = self.variables.iter().find(|v| v.name == one.text) {
                return Ok(Answer::Value(self.show(v)));
            }
        }
        // First as written, with the value bound.
        let head = whole.len() - statements[statements.len() - 1].text.len();
        let bound = format!("{}let {IT} = {}", &whole[..head], &whole[head..]);
        let states = self.states(&[]);
        let mut value = value;
        let text = if value { bound.as_str() } else { whole };
        let mut checked = self.check(&self.program(&[], Some((text, line))), states.clone());
        if let (true, Err(diags)) = (value, &checked) {
            let it = format!("`{IT}`");
            let unit = |d: &Diagnostic| {
                matches!(d.rule, Some(Rule::BindUnit { .. })) && d.message.contains(&it)
            };
            if diags.iter().any(unit) {
                value = false;
                checked = self.check(&self.program(&[], Some((whole, line))), states);
            }
        }
        let (program, world) = match checked {
            Ok(c) => c,
            Err(diags) => {
                let mut added = vec![Added::main(line)];
                if value {
                    let first = &statements[0].tokens[0];
                    let last = &statements[statements.len() - 1].tokens[0];
                    let begins = if last.line == first.line {
                        first.col
                    } else {
                        1
                    };
                    added.push(Added {
                        line: line + last.line - first.line,
                        col: last.col + 1 - begins,
                        len: format!("let {IT} = ").len(),
                    });
                }
                return Ok(Answer::Refused(self.say(&diags, &added)));
            }
        };
        if let Some(l) = statements.last_mut() {
            l.value = value;
        }
        let new = match self.bindings(&statements, &program, &world) {
            Ok(new) => new,
            Err(why) => return Ok(Answer::Refused(format!("error: {why}"))),
        };
        let checked = match new.is_empty() {
            true => Ok((program, world)),
            // Then as stores. A value read out of a variable is copied where the variable
            // would lose it.
            false => (self.stores(&statements, &new, line, false))
                .or_else(|_| self.stores(&statements, &new, line, true)),
        };
        let checked = match checked {
            Ok(c) => c,
            // The stores are not what was entered, so no column is right.
            Err(mut diags) => {
                diags.iter_mut().for_each(|d| d.col = 0);
                return Ok(Answer::Refused(self.say(&diags, &[])));
            }
        };
        self.finish(checked, new, whole, value)
    }

    /// The variables `statements` make, whose types the checked `program` gives.
    fn bindings(
        &self,
        statements: &[Statement],
        program: &Program,
        world: &vyrn_lower::World,
    ) -> Result<Vec<Binding>, String> {
        let main = (program.functions.iter())
            .find(|f| f.name == "main" && f.module.is_none())
            .and_then(|f| f.body.written())
            .ok_or("the entry has no `main`")?;
        let mut lets = main.stmts.iter().filter_map(|s| match s {
            Stmt::Let {
                name, ty, value, ..
            } => {
                let had = world.ownership.record.node_types.get(&value.id());
                Some((name, ty.clone().or_else(|| had.cloned())))
            }
            _ => None,
        });
        let names = Names::of(program);
        let types = world.ownership.proto.types();
        let mut out: Vec<Binding> = Vec::new();
        for (i, s) in statements.iter().enumerate() {
            let (name, mutable, literal) = match written_let(s)? {
                Some(l) => (
                    l.name,
                    l.mutable,
                    if l.typed { "" } else { &s.text[l.value..] },
                ),
                None if s.value => (IT, false, s.text),
                None => continue,
            };
            let ty = (lets.find(|(n, _)| *n == name).and_then(|(_, ty)| ty))
                .ok_or_else(|| format!("the type of `{name}` is not known"))?;
            let ty = match parsed(literal).as_deref() {
                Some([Stmt::Expr(e, _)]) => grows(e, ty),
                _ => ty,
            };
            if holds_fn(&ty, types) {
                if let Some(p) = any::inside(&ty, types) {
                    return Err(format!(
                        "`{name}` holds a function over `any {p}`, which a later entry may give \
                         a type the function has no code for: keep the value it is made from"
                    ));
                }
            }
            let ty = names.carried(&ty);
            let old = self.variables.iter().find(|v| v.name == name);
            let same = old.is_some_and(|v| v.ty == ty);
            if let Some(b) = out.iter_mut().find(|b| b.name == name) {
                if b.ty != ty {
                    return Err(format!("`{name}` gets two types: enter each `let` alone"));
                }
                b.mutable = mutable;
                continue;
            }
            let later = statements[i + 1..].iter().any(|s| s.spells(name));
            if old.is_some() && !same && later {
                return Err(format!(
                    "`{name}` gets another type and is read after it: enter the `let` alone"
                ));
            }
            // A variable of another type is a new one, and the value may read the old.
            let mut place = name.to_string();
            while !same && (old.is_some() || place != name) && {
                place.push('_');
                statements.iter().any(|s| s.spells(&place)) || self.names().any(|n| n == place)
            } {}
            out.push(Binding {
                name: name.to_string(),
                place,
                mutable,
                ty,
                fresh: !same,
            });
        }
        Ok(out)
    }

    /// Checks `statements` with each `let` of `new` as a store.
    fn stores(
        &self,
        statements: &[Statement],
        new: &[Binding],
        line: usize,
        copied: bool,
    ) -> Result<Checked, Vec<Diagnostic>> {
        let mut out = String::new();
        let mut at = statements[0].tokens[0].line;
        for s in statements {
            let from = s.tokens[0].line;
            out += &"\n".repeat(from.saturating_sub(at));
            at = s.tokens[s.tokens.len() - 1].end.0;
            let bound = written_let(s).ok().flatten();
            let (name, value) = match &bound {
                Some(l) => (l.name, &s.text[l.value..]),
                None if s.value => (IT, s.text),
                None => {
                    out += s.text;
                    out.push(' ');
                    continue;
                }
            };
            let b = (new.iter().find(|b| b.name == name)).expect("every `let` has its binding");
            let place = |e: &Expr| match e {
                Expr::Var { .. } | Expr::Field { .. } => true,
                Expr::Call { name, .. } => name.as_str() == "@at",
                _ => false,
            };
            let read = matches!(parsed(value).as_deref(), Some([Stmt::Expr(e, _)]) if place(e));
            out += &match copied && read {
                true => format!("{} = ({value}).copy() ", b.place),
                false => format!("{} = {value} ", b.place),
            };
        }
        let states = self.states(new);
        self.check(&self.program(new, Some((&out, line))), states)
    }

    /// Compiles and runs the checked entry, and keeps what it leaves.
    fn finish(
        &mut self,
        (program, world): Checked,
        new: Vec<Binding>,
        whole: &str,
        value: bool,
    ) -> Result<Answer, String> {
        let names = Names::of(&program);
        let mut held = QuickMap::default();
        for g in program
            .globals
            .iter()
            .filter(|g| g.held == Some(Held::Kept))
        {
            let key = names.key(&g.name);
            let at = (self.variables.iter())
                .find(|v| root_key(&v.name) == key)
                .map(|v| v.at)
                .or_else(|| self.state.get(key).copied());
            held.insert(g.name.clone(), at.ok_or("held state has no address")?);
        }
        let link = Link {
            entry: self.entries.next(),
            base: self.end.next_multiple_of(16),
            held,
        };
        let (bytes, left) = match self.p.translating(ROOT, &program, |t| {
            vyrn_codegen::direct::compile_entry(&program, world.clone(), &link, t)
        }) {
            Ok(c) => c,
            Err(e) => return Ok(Answer::Refused(format!("error: {e}"))),
        };
        let bytes = self
            .p
            .with_libraries(ROOT, &program, bytes, vyrn_cli::foreign::Use::Load)?;
        let ended = self.entries.run(&bytes)?;
        self.end = left.end;
        self.know(&(program, world));
        let at: QuickMap<String, u32> = (left.state.iter())
            .map(|(name, at, _)| (names.key(name).to_string(), *at))
            .collect();
        for (key, at) in &at {
            if !key.starts_with('\0') {
                self.state.insert(key.clone(), *at);
            }
        }
        if ended != Ended::Exit(0) {
            // The run queue may hold tasks of an entry that is over, so the library's own
            // state begins again.
            let opts = &self.p.opts;
            self.state.retain(|key, _| {
                let module = key.split('\0').next().unwrap_or_default();
                !in_std(module, opts)
            });
            return Ok(match ended {
                Ended::Stopped => Answer::Stopped,
                Ended::Exit(code) if code != 1 => Answer::Note(format!("exit code {code}")),
                _ => Answer::Failed,
            });
        }
        for b in new {
            let old = self
                .variables
                .iter()
                .find(|v| v.name == b.name)
                .map(|v| v.at);
            let at = match b.fresh {
                true => at.get(&root_key(&b.place)).copied(),
                false => old,
            };
            self.variables.retain(|v| v.name != b.name);
            self.variables.push(Variable {
                name: b.name,
                mutable: b.mutable,
                ty: b.ty,
                at: at.ok_or("a variable has no address")?,
            });
        }
        if !value {
            self.ran.push(whole.to_string());
            return Ok(Answer::Nothing);
        }
        let it = self.variables.iter().find(|v| v.name == IT);
        Ok(it.map_or(Answer::Nothing, |v| Answer::Value(self.show(v))))
    }

    fn show(&self, v: &Variable) -> String {
        let view = View {
            memory: self.entries.memory(),
            most: SHOWN,
            types: &self.last.types,
            spellings: &self.last.spellings,
        };
        view.text(&Value {
            ty: self.last.names.taken(&v.ty),
            at: Place::Memory(v.at.into()),
        })
    }

    /// The type of the expression `text`, or why it has none.
    pub fn type_of(&self, text: &str) -> String {
        let bound = format!("let {IT} = {text}");
        let states = self.states(&[]);
        let line = self.line;
        let source = self.program(&[], Some((&bound, line)));
        let (program, world) = match self.check(&source, states) {
            Ok(c) => c,
            Err(mut diags) => {
                diags.iter_mut().for_each(|d| d.col = 0);
                return self.say(&diags, &[]);
            }
        };
        let main = program
            .functions
            .iter()
            .find(|f| f.name == "main" && f.module.is_none());
        let first = main.and_then(|f| f.body.written()?.stmts.first());
        let ty = match first {
            Some(Stmt::Let { value, .. }) => world.ownership.record.node_types.get(&value.id()),
            _ => None,
        };
        match ty {
            Some(ty) => program.spellings.speech(None).ty(ty).to_string(),
            None => "error: the type is not known".to_string(),
        }
    }

    /// The state the next program holds, with `new`.
    fn states(&self, new: &[Binding]) -> States {
        let kept = |ty| State {
            held: Held::Kept,
            ty,
        };
        let mut state: QuickMap<String, State> = (self.state.keys())
            .map(|key| (key.clone(), kept(None)))
            .collect();
        for v in &self.variables {
            state.insert(root_key(&v.name), kept(Some(v.ty.clone())));
        }
        for b in new.iter().filter(|b| b.fresh) {
            let fresh = State {
                held: Held::Fresh,
                ty: Some(b.ty.clone()),
            };
            state.insert(root_key(&b.place), fresh);
        }
        States {
            state,
            entered: self.entered.clone(),
        }
    }

    /// The program that holds the session and runs `entry`, a text and its line. Its first
    /// line is this function's own, and every other one is as it was entered.
    fn program(&self, new: &[Binding], entry: Option<(&str, usize)>) -> String {
        let mut out = String::new();
        if self.names().filter(|n| *n == self.prelude).count() == 1 {
            out += PRELUDE;
        }
        for v in &self.variables {
            let stored = new.iter().any(|b| b.place == v.name);
            let word = if v.mutable || stored {
                "let mut"
            } else {
                "let"
            };
            out += &format!(" {word} {} = 0", v.name);
        }
        for b in new.iter().filter(|b| b.fresh) {
            out += &format!(" let mut {} = 0", b.place);
        }
        let to = |out: &mut String, line: usize| {
            let at = 1 + out.matches('\n').count();
            *out += &"\n".repeat(line.saturating_sub(at));
        };
        for d in &self.declared {
            to(&mut out, d.line);
            out += &format!(" {}", d.text);
        }
        match entry {
            Some((text, line)) => {
                to(&mut out, line);
                out += &format!("{MAIN}{text}\n return 0 }}\n");
            }
            None => out += &format!("\n{MAIN}return 0 }}\n"),
        }
        out
    }

    fn check(&self, source: &str, states: States) -> Result<Checked, Vec<Diagnostic>> {
        let opts = LoadOptions {
            expansions: Expansions::shared(),
            held: Arc::new(states),
            ..self.p.opts.clone()
        };
        let engine = vyrn_genwasm::engine();
        let engine = Some(&*engine);
        let (loaded, _) =
            vyrn_lower::load_admitting(source, ROOT, &opts, &self.p.resolver, engine, &|_| false);
        let _ = self.p.save_lock();
        loaded
    }

    /// Keeps what the program of an entry declares.
    fn know(&mut self, (program, world): &Checked) {
        let names = Names::of(program);
        let now = entered(program, &names);
        // A protocol no variable of this program names keeps its cases.
        for e in now {
            if !self.entered.contains(&e) {
                self.entered.push(e);
            }
        }
        self.last = Known {
            names,
            types: world.ownership.proto.types().clone(),
            spellings: (*program.spellings).clone(),
        };
    }

    /// The text of `diags`, whose columns stand where the entry had them before each of
    /// `added` was written into it.
    fn say(&self, diags: &[Diagnostic], added: &[Added]) -> String {
        let mut out: Vec<String> = Vec::new();
        for d in diags {
            let mut said = String::from("error: ");
            if d.file.is_some() {
                let file = d.shown_file(ROOT, self.p.opts.std_root.as_deref());
                said += &format!("{file}:{}:{}: ", d.line, d.col);
            } else if d.line >= FIRST {
                said += &format!("{}:", d.line + 1 - FIRST);
                let mut col = d.col;
                for a in added.iter().filter(|a| a.line == d.line) {
                    if col >= a.col {
                        col = col.saturating_sub(a.len);
                    }
                }
                if col > 0 {
                    said += &format!("{col}:");
                }
                said.push(' ');
            }
            said += &d.message;
            if let Some(note) = &d.note {
                said += &format!("\n  note: {note}");
            }
            if !out.contains(&said) {
                out.push(said);
            }
        }
        out.join("\n")
    }
}

/// A text of `len` characters a program holds at `line` and `col`, and its entry did not.
struct Added {
    line: usize,
    col: usize,
    len: usize,
}

impl Added {
    /// What [`Session::program`] writes before an entry at `line`.
    fn main(line: usize) -> Added {
        Added {
            line,
            col: 1,
            len: MAIN.len(),
        }
    }
}

/// A variable an entry makes or stores again.
struct Binding {
    name: String,
    /// The name of its module state in this program.
    place: String,
    mutable: bool,
    /// By key.
    ty: Type,
    /// Whether no variable of the name and type exists.
    fresh: bool,
}

impl Statement<'_> {
    fn spells(&self, name: &str) -> bool {
        let is = |t: &Token| matches!(&t.tok, Tok::Ident(n) if n.as_str() == name);
        let hole = |t: &Token| match &t.tok {
            Tok::TemplateStr { exprs, .. } => exprs.iter().any(|h| h.src.contains(name)),
            _ => false,
        };
        self.tokens.iter().any(|t| is(t) || hole(t))
    }
}

/// The byte of `text` at `line` and `col`, both from 1.
fn offset(text: &str, line: usize, col: usize) -> usize {
    let start: usize = (text.split_inclusive('\n').take(line - 1))
        .map(str::len)
        .sum();
    let chars = text[start..].char_indices();
    chars
        .map(|(i, _)| start + i)
        .nth(col - 1)
        .unwrap_or(text.len())
}

/// The text from `from` to the end of `to`.
fn span<'t>(text: &'t str, from: &Token, to: &Token) -> &'t str {
    &text[offset(text, from.line, from.col)..offset(text, to.end.0, to.end.1)]
}

fn slice<'t>(text: &'t str, tokens: &[Token]) -> &'t str {
    span(text, &tokens[0], &tokens[tokens.len() - 1])
}

/// The statements of `text`.
fn parsed(text: &str) -> Option<Vec<Stmt>> {
    let tokens = lex(&format!("{{ {text}\n}}")).ok()?;
    Some(parser::body(tokens, &QuickSet::default(), &[]).ok()?.stmts)
}

/// The `let` `s` is; `None` for another statement.
fn written_let<'t>(s: &Statement<'t>) -> Result<Option<Let<'t>>, String> {
    let toks = s.tokens;
    if toks[0].tok != Tok::Let {
        return Ok(None);
    }
    let mutable = toks[1].tok == Tok::Mut;
    let at = 1 + usize::from(mutable);
    let name = match (&toks[at].tok, toks.get(at + 1).map(|t| &t.tok)) {
        (Tok::Ident(n), Some(Tok::Colon | Tok::Eq)) => n.as_str(),
        _ => {
            return Err(
                "a `let` with a pattern makes no variable here: bind the whole value, \
                        then each part"
                    .to_string(),
            )
        }
    };
    // The `=` past the type, whose last `>` may hold it.
    let mut open = 0i32;
    for t in &toks[at + 1..] {
        let after = match t.tok {
            Tok::Lt => {
                open += 1;
                None
            }
            Tok::Gt => {
                open -= 1;
                None
            }
            Tok::Shr => {
                open -= 2;
                None
            }
            Tok::Eq => Some(t.end),
            Tok::GtEq | Tok::ShrEq if open > 0 => Some(t.end),
            _ => None,
        };
        if let Some((line, col)) = after {
            let (l0, c0) = (toks[0].line, toks[0].col);
            let col = if line == l0 { col + 1 - c0 } else { col };
            return Ok(Some(Let {
                name,
                mutable,
                typed: toks[at + 1].tok == Tok::Colon,
                value: offset(s.text, line + 1 - l0, col),
            }));
        }
    }
    Err(format!("the `let` of `{name}` has no value"))
}

/// The declarations `text` writes at `line`, an import as one for each name. A relative path
/// starts at `dir`.
fn declared(text: &str, line: usize, dir: Option<&str>) -> Vec<Declared> {
    let one = |names: Vec<String>, text: String, shapes| Declared {
        names,
        text,
        line,
        shapes,
    };
    let Some(p) = lex(text).ok().and_then(|t| parser::parse(t).ok()) else {
        return vec![one(Vec::new(), text.to_string(), false)];
    };
    if let [i] = &p.imports[..] {
        let from = match &i.source {
            ImportSource::Path(path) => match dir.filter(|_| path.starts_with('.')) {
                Some(dir) if dir != "." => {
                    format!("{dir}/{}", path.strip_prefix("./").unwrap_or(path))
                }
                _ => path.clone(),
            },
            ImportSource::Generator { .. } => String::new(),
        };
        let locals = || {
            i.names
                .iter()
                .map(|n| n.local().to_string())
                .collect::<Vec<_>>()
        };
        if let Some(ns) = &i.namespace {
            return vec![one(
                vec![ns.clone()],
                format!("import * as {ns} from \"{from}\""),
                false,
            )];
        }
        let types = text
            .trim_start_matches("import")
            .trim_start()
            .starts_with("type");
        if from.is_empty() || types {
            return vec![one(locals(), text.to_string(), false)];
        }
        let each = i.names.iter().map(|n| {
            let alias = n
                .alias
                .as_ref()
                .map_or(String::new(), |a| format!(" as {a}"));
            let text = format!("import {{ {}{alias} }} from \"{from}\"", n.original);
            one(vec![n.local().to_string()], text, false)
        });
        return each.collect();
    }
    let mut names: Vec<String> = Vec::new();
    names.extend(
        (p.functions.iter())
            .filter(|f| !f.is_short())
            .map(|f| f.name.to_string()),
    );
    let types = p.type_decls.iter().filter(|t| t.line != 0).map(|t| &t.name);
    let shapes: Vec<String> = types
        .chain(p.protocols.iter().map(|p| &p.name))
        .cloned()
        .collect();
    names.extend(p.contracts.iter().map(|c| c.name.clone()));
    names.extend((p.impls.iter()).map(|i| format!("impl {} for {}", i.protocol, i.ty)));
    let shaped = !shapes.is_empty();
    names.extend(shapes);
    vec![one(names, text.to_string(), shaped)]
}

/// Which declarations each one's values are made of, by key.
struct Shape(QuickMap<String, Vec<String>>);

impl Shape {
    fn of(last: &Known, entered: &[any::Entry]) -> Shape {
        let mut out: QuickMap<String, Vec<String>> = QuickMap::default();
        for d in last.types.values() {
            let key = last.names.key(&d.name).to_string();
            out.entry(key)
                .or_default()
                .extend(heads(&last.names.carried(&d.base)));
        }
        for (p, ty) in entered {
            out.entry(p.clone()).or_default().extend(heads(ty));
        }
        Shape(out)
    }

    /// Whether a value of `ty` may hold one of a declaration in `of`.
    fn reaches(&self, ty: &Type, of: &QuickSet<String>) -> bool {
        let (mut work, mut seen) = (heads(ty), QuickSet::default());
        while let Some(key) = work.pop() {
            if of.contains(&key) {
                return true;
            }
            if let Some(more) = self.0.get(&key) {
                work.extend(more.iter().filter(|k| !seen.contains(*k)).cloned());
            }
            seen.insert(key);
        }
        false
    }
}

fn heads(ty: &Type) -> Vec<String> {
    let mut out = Vec::new();
    type_heads(ty, &mut |n| out.push(n.to_string()));
    out
}

/// The type of a variable that `e`, of type `ty`, is the value of: an array literal makes
/// one that grows, because module state of a fixed length is refused where an `Array<T>` is
/// needed.
fn grows(e: &Expr, ty: Type) -> Type {
    match (e, ty.as_intrinsic()) {
        (Expr::ArrayLit { elems, .. }, Some((Intrinsic::ArrayN, elem, _))) if !elems.is_empty() => {
            Type::array(
                match elems.iter().all(|e| matches!(e, Expr::ArrayLit { .. })) {
                    true => grows(&elems[0], elem.clone()),
                    false => elem.clone(),
                },
            )
        }
        _ => ty,
    }
}

/// Whether a value of `ty` may hold a function.
fn holds_fn(ty: &Type, types: &QuickMap<String, TypeDecl>) -> bool {
    let (mut work, mut seen) = (vec![ty.clone()], QuickSet::default());
    while let Some(t) = work.pop() {
        let mut found = false;
        types::walk_type(&t, &mut |t| found |= matches!(t, Type::Fn(..)));
        if found {
            return true;
        }
        for n in heads(&t) {
            if let (true, Some(d)) = (seen.insert(n.clone()), types.get(&n)) {
                work.push(d.base.clone());
            }
        }
    }
    false
}
