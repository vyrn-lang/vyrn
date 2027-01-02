//! `vyrn debug`: runs a program under a debugger an editor drives, over the Debug
//! Adapter Protocol on standard input and output.
//!
//! The program is the module a plain run compiles, on an engine that can stop it at
//! an instruction and read its locals. `vyrn_codegen::debug` says which instruction
//! begins each line and where each variable is.
//!
//! Two threads share the session. The program's thread runs the module, and where it
//! stops it answers what needs the stopped program: the stack, the variables, a step.
//! The other reads requests, answers the rest itself, and moves the engine's epoch,
//! which makes a running program look at what changed. So a breakpoint set while a
//! server waits for a request is answered at once, and holds from the next instruction.

mod expr;
mod protocol;
pub mod value;

use crate::wasmrun::{self, addressed, Host};
use protocol::{list, num, obj, text, Request, Wire};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use value::{nth, Parts, Value, View};
use vyrn_codegen::debug::{At, Func, Info};
use vyrn_frontend::ast::{Spellings, Type, TypeDecl};
use vyrn_frontend::hash::{QuickMap, QuickSet};
use vyrn_frontend::manifest::{dos_to_slash, real_path};
use vyrn_frontend::schema::Json;
use vyrn_frontend::trap::STACK_EXHAUSTED;
use vyrn_genwasm::wasi;
use wasmtime::{
    AsContextMut, DebugEvent, DebugHandler, FrameHandle, Module, ModulePC, StoreContextMut, Val,
};

/// What the editor asked to run.
pub struct Launch {
    /// The root file; `None` for the `main` of the project's `vyrn.json`.
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
}

/// A compiled program, with what [`serve`] reads beside it.
pub struct Loaded {
    pub bytes: Vec<u8>,
    pub info: Info,
    pub types: QuickMap<String, TypeDecl>,
    pub spellings: Spellings,
    /// The root file.
    pub root: String,
    /// The directory of `std`, whose functions a step passes over.
    pub std_root: Option<String>,
    /// Each function's file, `None` for the root, and first line.
    pub declared: Vec<(Option<String>, u32)>,
}

/// The one thread a program has.
const THREAD: f64 = 1.0;

/// The most parts of a value one answer lists, for an editor that asks for all.
const PARTS: u64 = 10_000;

/// A function of the module, by offsets in the module.
struct Body {
    func: Func,
    /// Where its code begins.
    base: u32,
    /// Where each line's code begins. A line whose statements made no code is absent.
    lines: Vec<(u32, u32)>,
    source: usize,
}

struct Source {
    /// The file on disk; `None` for a module a generator wrote.
    path: Option<String>,
    shown: String,
    /// Whether a step enters it: a file of the program's own.
    own: bool,
    /// The first line of each function declared in it, in order.
    declared: Vec<u32>,
}

struct Program {
    loaded: Loaded,
    bodies: BTreeMap<u32, Body>,
    sources: Vec<Source>,
    /// The program's own files ([`Source::own`]) as the compiler names them.
    own: QuickSet<Option<String>>,
    /// How many functions the module imports, which come before its own.
    imports: u32,
}

/// One breakpoint an editor set.
#[derive(Clone)]
struct Break {
    /// Where it stops the program.
    at: BTreeSet<u32>,
    condition: Option<String>,
    /// Text to print there in place of a stop, each `{..}` in it an expression.
    log: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum StepKind {
    Entry,
    Pause,
    In,
    Over,
    Out,
}

/// A step under way: where the program stops next.
#[derive(Clone)]
struct Step {
    kind: StepKind,
    /// The function it began in, and the calls on the stack then.
    func: u32,
    depth: usize,
    /// The nearest caller of the program's own: the calls on the stack in it.
    back: Option<usize>,
    /// Whether the function may wait. It then runs on in another call, and returns to its
    /// callers when it waits too, so the step stops at any line of theirs and its own.
    waits: bool,
    at: BTreeSet<u32>,
}

impl Step {
    /// A stop at whichever of `at` comes first.
    fn anywhere(kind: StepKind, at: BTreeSet<u32>) -> Step {
        Step {
            kind,
            func: u32::MAX,
            depth: 0,
            back: None,
            waits: false,
            at,
        }
    }
}

#[derive(Default)]
struct State {
    /// Whether the program is stopped and its thread answers requests.
    stopped: bool,
    pause: bool,
    /// The breakpoints by file.
    breaks: QuickMap<String, Vec<Break>>,
    /// Whether a trap stops the program before it ends.
    traps: bool,
    step: Option<Step>,
    /// The offsets the module stops at.
    set: BTreeSet<u32>,
    /// Whether the program stopped on a trap of the engine's. The host then has the module
    /// spell a stack overflow, which is no second trap.
    trapped: bool,
    /// What the program last wrote to standard error, from the start of its line.
    said: String,
}

struct Shared {
    wire: Wire,
    program: OnceLock<Program>,
    state: Mutex<State>,
    asks: Mutex<Receiver<Request>>,
    /// The bytes of a character a write cut, by stream.
    cut: Mutex<[Vec<u8>; 2]>,
}

/// A debugging session, which [`wasmrun::Run::debugger`] runs a module under.
#[derive(Clone)]
pub struct Session(Arc<Shared>);

/// What a `variablesReference` names while the program is stopped.
enum Held {
    Locals(usize),
    State,
    /// A value, and the expression that names it.
    Value(Value, Option<String>),
}

/// The stopped program: its stack, innermost call first.
struct Stop {
    frames: Vec<Frame>,
    held: Vec<Held>,
}

struct Frame {
    handle: FrameHandle,
    func: u32,
    /// The instruction it is at. A caller's is inside its call.
    pc: u32,
}

/// Answers an editor on standard input and output until it leaves. `load` compiles the
/// program it launches. Returns the exit code.
pub fn serve(load: impl FnOnce(&Launch) -> Result<Loaded, String>) -> i32 {
    let (tell, asks) = channel();
    let session = Session(Arc::new(Shared {
        wire: Wire::default(),
        program: OnceLock::new(),
        state: Mutex::default(),
        asks: Mutex::new(asks),
        cut: Mutex::default(),
    }));
    let reader = session.clone();
    std::thread::spawn(move || {
        while let Some(request) = protocol::read(&mut std::io::stdin().lock()) {
            reader.answer(request, &tell);
        }
        // The editor is gone, and the program with it.
        std::process::exit(0);
    });
    session.run(load);
    // The program ended; the editor says when the session does.
    while let Some(r) = session.next() {
        session.0.wire.refuse(&r, "the program ended");
    }
    0
}

impl Session {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next(&self) -> Option<Request> {
        let asks = self.0.asks.lock().unwrap_or_else(|e| e.into_inner());
        asks.recv().ok()
    }

    fn program(&self) -> &Program {
        self.0.program.get().expect("the program is loaded")
    }

    /// The reader's part: answers `r`, or hands it to the program's thread.
    fn answer(&self, r: Request, tell: &Sender<Request>) {
        let wire = &self.0.wire;
        match r.command.as_str() {
            "initialize" => wire.reply(&r, capabilities()),
            "threads" => {
                let main = obj([("id", num(THREAD)), ("name", text("main"))]);
                wire.reply(&r, obj([("threads", list([main]))]));
            }
            "setBreakpoints" => match self.0.program.get() {
                Some(p) => {
                    let set = self.set_breaks(p, &r);
                    // Before the answer: what the editor does next may reach the line.
                    wasmrun::interrupt();
                    wire.reply(&r, obj([("breakpoints", list(set))]));
                }
                None => wire.refuse(&r, "no program is launched"),
            },
            "setExceptionBreakpoints" => {
                let filters = r.items("filters");
                self.state().traps = filters.iter().any(|f| f.as_str() == Some("trap"));
                wire.reply(&r, Json::Null);
            }
            "pause" => {
                self.state().pause = true;
                wire.reply(&r, Json::Null);
                wasmrun::interrupt();
            }
            "disconnect" | "terminate" => {
                wire.reply(&r, Json::Null);
                std::process::exit(0);
            }
            "launch" | "configurationDone" => _ = tell.send(r),
            _ if self.state().stopped => _ = tell.send(r),
            _ => wire.refuse(&r, "the program is running"),
        }
    }

    /// The program's thread: launches the program and runs it to its end.
    fn run(&self, load: impl FnOnce(&Launch) -> Result<Loaded, String>) {
        let wire = &self.0.wire;
        let Some(r) = self.next() else { return };
        let launch = Launch {
            program: r.text("program"),
            args: (r.items("args").iter())
                .filter_map(|a| a.as_str().map(str::to_string))
                .collect(),
            cwd: r.text("cwd"),
        };
        let program = load(&launch).and_then(|loaded| {
            let bytes = loaded.bytes.clone();
            Ok((Program::new(loaded)?, bytes))
        });
        let (program, bytes) = match program {
            Ok(p) => p,
            Err(e) => {
                wire.output("stderr", &e);
                wire.refuse(
                    &r,
                    e.lines().next().unwrap_or("the program does not compile"),
                );
                return wire.event("terminated", Json::Null);
            }
        };
        let mut argv = vec![program.loaded.root.clone()];
        argv.extend(launch.args);
        if r.args.get("stopOnEntry") == Some(&Json::Bool(true)) {
            let lines = program.lines(|s| s.own);
            self.state().step = Some(Step::anywhere(StepKind::Entry, lines));
        }
        let _ = self.0.program.set(program);
        wire.reply(&r, Json::Null);
        wire.event("initialized", Json::Null);
        let Some(ready) = self.next() else { return };
        wire.reply(&ready, Json::Null);
        let run = wasmrun::Run {
            argv,
            debugger: Some(self.clone()),
            ..Default::default()
        };
        let code = match wasmrun::run(&bytes, run) {
            Ok(out) => out.code & 0xff,
            Err(e) => {
                wire.output("stderr", &format!("error: {e}\n"));
                1
            }
        };
        wire.event("exited", obj([("exitCode", num(f64::from(code)))]));
        wire.event("terminated", Json::Null);
    }

    /// Takes the breakpoints of one file, and answers where each is.
    fn set_breaks(&self, p: &Program, r: &Request) -> Vec<Json> {
        let source = r.args.get("source").and_then(|s| s.get("path"));
        let path = source.and_then(Json::as_str).unwrap_or_default();
        let path = real_path(path).unwrap_or_else(|| dos_to_slash(path));
        let mut breaks = Vec::new();
        let asked = r.items("breakpoints");
        let answers = asked.iter().map(|b| {
            let line = number(b.get("line")).unwrap_or(0) as u32;
            let given = |key: &str| {
                let s = b.get(key).and_then(Json::as_str)?;
                (!s.trim().is_empty()).then(|| s.to_string())
            };
            let Some((line, at)) = p.line_at(&path, line) else {
                let why = "no code of the program begins here: nothing calls this function, or the line is outside one";
                return obj([("verified", Json::Bool(false)), ("message", text(why))]);
            };
            breaks.push(Break {
                at,
                condition: given("condition"),
                log: given("logMessage"),
            });
            obj([("verified", Json::Bool(true)), ("line", num(line.into()))])
        });
        let answers = answers.collect();
        self.state().breaks.insert(path, breaks);
        answers
    }

    /// What the program writes to `stream`, which is 1 or 2.
    pub fn wrote(&self, stream: i32, bytes: &[u8]) {
        let which = usize::from(stream == 2);
        let mut cut = self.0.cut.lock().unwrap_or_else(|e| e.into_inner());
        let held = &mut cut[which];
        held.extend_from_slice(bytes);
        let end = match std::str::from_utf8(held) {
            Ok(_) => held.len(),
            // A character the next write ends; anything else is no text.
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => held.len(),
        };
        let said = String::from_utf8_lossy(&held[..end]).into_owned();
        held.drain(..end);
        drop(cut);
        if which == 1 {
            let mut state = self.state();
            if state.said.ends_with('\n') {
                state.said.clear();
            }
            state.said.push_str(&said);
        }
        self.0.wire.output(["stdout", "stderr"][which], &said);
    }

    /// Where the module stops follows what the session asks for.
    fn sync(&self, store: &mut StoreContextMut<'_, Host>) {
        let mut state = self.state();
        let mut want: BTreeSet<u32> = (state.breaks.values().flatten())
            .flat_map(|b| b.at.iter().copied())
            .collect();
        want.extend(state.step.iter().flat_map(|s| s.at.iter().copied()));
        if want == state.set {
            return;
        }
        let module = module_of(store);
        if let (Some(module), Some(mut edit)) = (module, store.as_context_mut().edit_breakpoints())
        {
            // An edit fails only for a module of another engine.
            for &at in want.difference(&state.set) {
                let _ = edit.add_breakpoint(&module, ModulePC::new(at));
            }
            for &at in state.set.difference(&want) {
                let _ = edit.remove_breakpoint(&module, ModulePC::new(at));
            }
        }
        state.set = want;
    }

    fn on(&self, store: &mut StoreContextMut<'_, Host>, event: DebugEvent<'_>) {
        match event {
            DebugEvent::EpochYield => {
                {
                    // The program stops at the next line of any function, where its
                    // variables can be read.
                    let mut state = self.state();
                    if std::mem::take(&mut state.pause) {
                        let lines = self.program().lines(|_| true);
                        state.step = Some(Step::anywhere(StepKind::Pause, lines));
                    }
                }
                self.sync(store);
            }
            DebugEvent::Breakpoint => self.reached(store),
            DebugEvent::Trap(trap) => {
                self.state().trapped = true;
                if self.state().traps {
                    let why = wasmrun::host_trap(&trap.into());
                    self.stop(store, "exception", Some(why));
                }
            }
            // A trap the program spells writes its sentence and exits. `_start` exits too,
            // after `main`, with no call of the program's left.
            DebugEvent::HostcallError(e) if e.is::<wasi::Exit>() => {
                let mut state = self.state();
                let again = std::mem::take(&mut state.trapped);
                let said = state.said.strip_prefix("error: ").map(str::trim_end);
                let said = said.filter(|s| !(again && *s == STACK_EXHAUSTED));
                let why = said.filter(|_| state.traps).map(str::to_string);
                drop(state);
                if why.is_some() && !self.frames(store).is_empty() {
                    self.stop(store, "exception", why);
                }
            }
            _ => {}
        }
    }

    /// The program is at an instruction a breakpoint or a step named.
    fn reached(&self, store: &mut StoreContextMut<'_, Host>) {
        let frames = self.frames(store);
        let Some(top) = frames.first() else { return };
        let (func, pc, depth) = (top.func, top.pc, frames.len());
        if let Some(l) = self.program().bodies[&func].func.resuming {
            // The call passes lines the function ran before it waited.
            if (top.handle.local(&mut *store, l).ok()).and_then(addressed) > Some(0) {
                return;
            }
        }
        // The engine stops at the first instruction from the offset it was given.
        let near = |at: &BTreeSet<u32>| at.range(..=pc).next_back().copied();
        let state = self.state();
        let here = near(&state.set);
        let step = state.step.as_ref().filter(|s| near(&s.at) == here);
        let step = step.filter(|s| match s.kind {
            StepKind::Entry | StepKind::Pause | StepKind::In => true,
            _ if s.waits => true,
            // The function's own next line, or a caller the function returned to.
            StepKind::Over if depth == s.depth => func == s.func,
            StepKind::Over | StepKind::Out => s.back.is_some_and(|b| depth <= b),
        });
        let step = step.map(|s| s.kind);
        let breaks: Vec<Break> = (state.breaks.values().flatten())
            .filter(|b| here.is_some_and(|h| b.at.contains(&h)))
            .cloned()
            .collect();
        drop(state);
        let mut hit = false;
        for b in breaks {
            hit |= self.holds(store, &frames, &b);
        }
        match (hit, step) {
            (true, _) => self.stop(store, "breakpoint", None),
            (_, Some(StepKind::Entry)) => self.stop(store, "entry", None),
            (_, Some(StepKind::Pause)) => self.stop(store, "pause", None),
            (_, Some(_)) => self.stop(store, "step", None),
            _ => {}
        }
    }

    /// Whether `b` stops the program here. A logpoint prints and does not.
    fn holds(&self, store: &mut StoreContextMut<'_, Host>, frames: &[Frame], b: &Break) -> bool {
        let wire = &self.0.wire;
        if let Some(c) = &b.condition {
            match self.evaluate(store, frames.first(), c) {
                Ok(v) if v.truth() == Some(false) => return false,
                Ok(v) if v.truth() == Some(true) => {}
                Ok(_) => wire.output("console", &format!("the condition `{c}` is no Bool\n")),
                Err(e) => wire.output("console", &format!("the condition `{c}`: {e}\n")),
            }
        }
        let Some(log) = &b.log else { return true };
        let mut out = String::new();
        let mut rest = log.as_str();
        while let Some((before, after)) = rest.split_once('{') {
            let (hole, after) = after.split_once('}').unwrap_or((after, ""));
            out.push_str(before);
            match self.evaluate(store, frames.first(), hole) {
                Ok(v) => out.push_str(&v.shown(&self.view(store))),
                Err(e) => out.push_str(&format!("<{e}>")),
            }
            rest = after;
        }
        wire.output("console", &format!("{out}{rest}\n"));
        false
    }

    /// The calls on the stack the program's source has, innermost first.
    fn frames(&self, store: &mut StoreContextMut<'_, Host>) -> Vec<Frame> {
        let p = self.program();
        let mut out = Vec::new();
        let exits: Vec<FrameHandle> = store.debug_exit_frames().collect();
        for (i, exit) in exits.into_iter().enumerate() {
            let mut at = Some(exit);
            let mut called = i > 0;
            while let Some(handle) = at {
                if let Ok(Some((index, pc))) = handle.wasm_function_index_and_pc(&mut *store) {
                    let func = p.imports + index.as_u32();
                    if p.bodies.contains_key(&func) {
                        // The engine gives a caller the instruction after its call, which
                        // may be the next line's.
                        out.push(Frame {
                            handle: handle.clone(),
                            func,
                            pc: pc.raw() - u32::from(called),
                        });
                    }
                }
                called = true;
                at = handle.parent(&mut *store).ok().flatten();
            }
        }
        out
    }

    fn view<'a>(&'a self, store: &'a StoreContextMut<'_, Host>) -> View<'a> {
        let loaded = &self.program().loaded;
        View {
            memory: (store.data().wasi.mem).map_or(&[], |m| m.data(store)),
            most: value::LINE,
            types: &loaded.types,
            spellings: &loaded.spellings,
        }
    }

    /// Stops the program and answers requests until one runs it on.
    fn stop(&self, store: &mut StoreContextMut<'_, Host>, reason: &str, why: Option<String>) {
        let wire = &self.0.wire;
        let mut frames = self.frames(store);
        // A failure is raised inside std; the program's own line is the one to look at.
        let p = self.program();
        let own = |f: &Frame| p.sources[p.bodies[&f.func].source].own;
        if let Some(first) = frames.iter().position(own).filter(|_| why.is_some()) {
            frames.drain(..first);
        }
        let mut stop = Stop {
            frames,
            held: Vec::new(),
        };
        {
            let mut state = self.state();
            (state.stopped, state.step, state.pause) = (true, None, false);
        }
        self.sync(store);
        let mut body = vec![
            ("reason", text(reason)),
            ("threadId", num(THREAD)),
            ("allThreadsStopped", Json::Bool(true)),
        ];
        if let Some(why) = why {
            body.push(("description", text("Stopped on a trap")));
            body.push(("text", text(&why)));
        }
        wire.event("stopped", obj(body));
        while let Some(r) = self.next() {
            let kind = match r.command.as_str() {
                "continue" => None,
                "next" => Some(StepKind::Over),
                "stepIn" => Some(StepKind::In),
                "stepOut" => Some(StepKind::Out),
                _ => {
                    match self.inspect(store, &mut stop, &r) {
                        Ok(body) => wire.reply(&r, body),
                        Err(e) => wire.refuse(&r, &e),
                    }
                    continue;
                }
            };
            {
                let mut state = self.state();
                state.stopped = false;
                state.step = kind.map(|k| self.program().step(k, &stop.frames));
            }
            self.sync(store);
            wire.reply(&r, obj([("allThreadsContinued", Json::Bool(true))]));
            return;
        }
    }

    /// Answers a request that reads the stopped program.
    fn inspect(
        &self,
        store: &mut StoreContextMut<'_, Host>,
        stop: &mut Stop,
        r: &Request,
    ) -> Result<Json, String> {
        let p = self.program();
        match r.command.as_str() {
            "stackTrace" => {
                let from = r.number("startFrame").unwrap_or(0) as usize;
                let most = r.number("levels").filter(|n| *n > 0).unwrap_or(i64::MAX) as usize;
                let shown = stop.frames.iter().enumerate().skip(from).take(most);
                let frames: Vec<Json> = shown.map(|(i, f)| p.frame(i, f)).collect();
                let total = num(stop.frames.len() as f64);
                Ok(obj([("stackFrames", list(frames)), ("totalFrames", total)]))
            }
            "scopes" => {
                let frame = frame_of(r)?.unwrap_or(0);
                let scope = |name: &str, held: &mut Vec<Held>, h: Held| {
                    held.push(h);
                    obj([
                        ("name", text(name)),
                        ("variablesReference", num(held.len() as f64)),
                        ("expensive", Json::Bool(false)),
                    ])
                };
                let mut scopes = vec![scope("Locals", &mut stop.held, Held::Locals(frame))];
                if !self.own_state().is_empty() {
                    scopes.push(scope("Module state", &mut stop.held, Held::State));
                }
                Ok(obj([("scopes", list(scopes))]))
            }
            "variables" => self.variables(store, stop, r),
            "evaluate" => {
                let frame = frame_of(r)?.unwrap_or(0);
                let written = r.text("expression").unwrap_or_default();
                let got = self.evaluate(store, stop.frames.get(frame), &written)?;
                let view = self.view(store);
                Ok(match got {
                    expr::Got::Value(v) => {
                        let mut out = describe(&view, &mut stop.held, v.clone(), Some(written));
                        out.push(("result", text(&view.text(&v))));
                        obj(out)
                    }
                    got => obj([
                        ("result", text(&got.shown(&view))),
                        ("variablesReference", num(0.0)),
                    ]),
                })
            }
            other => Err(format!("`{other}` is no request this debugger answers")),
        }
    }

    fn variables(
        &self,
        store: &mut StoreContextMut<'_, Host>,
        stop: &mut Stop,
        r: &Request,
    ) -> Result<Json, String> {
        let at = r.number("variablesReference").unwrap_or(0) as usize;
        let held = at.checked_sub(1).and_then(|i| stop.held.get(i));
        // Each part's name, value and the expression that names it.
        let mut parts: Vec<(String, Value, Option<String>)> = Vec::new();
        let named = |(name, v): (String, Value)| (name.clone(), v, Some(name));
        match held.ok_or("no such value: the program ran on")? {
            Held::Locals(i) => {
                let frame = stop.frames.get(*i).ok_or("no such call")?;
                parts.extend(self.locals(store, frame).into_iter().map(named));
            }
            Held::State => parts.extend(self.own_state().into_iter().map(named)),
            Held::Value(v, path) => {
                let from = r.number("start").unwrap_or(0).max(0) as u64;
                let most = r.number("count").filter(|n| *n > 0).map(|n| n as u64);
                let range = |len: u64| from.min(len)..len.min(from + most.unwrap_or(PARTS));
                let view = self.view(store);
                let under = |s: String| path.as_ref().map(|p| format!("{p}{s}"));
                match view.open(v) {
                    Parts::None => {}
                    Parts::Named(fields) => parts.extend(fields.into_iter().map(|(name, v)| {
                        let path = under(format!(".{name}"));
                        (name, v, path)
                    })),
                    Parts::Row { len, first, stride } => parts.extend(range(len).map(|i| {
                        let path = under(format!("[{i}]"));
                        (i.to_string(), nth(&first, stride, i), path)
                    })),
                    Parts::Entries { at, key, value } => {
                        parts.extend(range(at.len() as u64).map(|i| {
                            let i = at[i as usize];
                            let k = view.text(&nth(&key.0, key.1, i));
                            let path = under(format!("[{k}]"));
                            (k, nth(&value.0, value.1, i), path)
                        }))
                    }
                }
            }
        }
        let view = self.view(store);
        let shown = parts.into_iter().map(|(name, v, path)| {
            let mut out = vec![("name", text(&name)), ("value", text(&view.text(&v)))];
            out.extend(path.as_deref().map(|p| ("evaluateName", text(p))));
            out.extend(describe(&view, &mut stop.held, v, path));
            obj(out)
        });
        let shown: Vec<Json> = shown.collect();
        Ok(obj([("variables", list(shown))]))
    }

    /// The variables call `f` can read, the innermost of each name.
    fn locals(&self, store: &mut StoreContextMut<'_, Host>, f: &Frame) -> Vec<(String, Value)> {
        let body = &self.program().bodies[&f.func];
        let at = (f.pc - body.base) as usize;
        let mut out: Vec<(String, Value)> = Vec::new();
        for v in &body.func.vars {
            if !(v.from <= at && at < v.to) {
                continue;
            }
            let Some(value) = self.placed(store, f, &v.ty, v.at) else {
                continue;
            };
            out.retain(|(name, _)| *name != v.name);
            out.push((v.name.clone(), value));
        }
        out
    }

    fn placed(
        &self,
        store: &mut StoreContextMut<'_, Host>,
        f: &Frame,
        ty: &Type,
        at: At,
    ) -> Option<Value> {
        let mut local = |l: u32| f.handle.local(&mut *store, l).ok();
        let address = |at: u64| Value {
            ty: ty.clone(),
            at: value::Place::Memory(at),
        };
        match at {
            At::Static(at) => Some(address(at.into())),
            At::Slot { base, offset } => {
                let base = addressed(local(base)?)? as u64;
                Some(address(base.checked_add(offset.into())?))
            }
            At::Local(l) => {
                let v = local(l)?;
                let view = self.view(store);
                match view.is_leaf(ty) {
                    true => view.taken(ty, &mut std::iter::once(bits(&v)?)),
                    false => Some(address(addressed(v)? as u64)),
                }
            }
            At::Words(first) => {
                let mut words = Vec::new();
                let count = f.handle.num_locals(&mut *store).ok()?;
                // As many as the type's layout has, which `taken` counts.
                for l in (first..count).take(64) {
                    words.push(bits(&f.handle.local(&mut *store, l).ok()?)?);
                }
                self.view(store).taken(ty, &mut words.into_iter())
            }
        }
    }

    /// The module state of the program's own files.
    fn own_state(&self) -> Vec<(String, Value)> {
        let own = &self.program().own;
        self.module_state(|file| own.contains(file))
    }

    /// The module state of each file `of` answers for.
    fn module_state(&self, of: impl Fn(&Option<String>) -> bool) -> Vec<(String, Value)> {
        let state = self.program().loaded.info.state.iter();
        state
            .filter(|s| of(&s.file))
            .filter_map(|s| match s.at {
                At::Static(at) => Some((
                    s.name.clone(),
                    Value {
                        ty: s.ty.clone(),
                        at: value::Place::Memory(at.into()),
                    },
                )),
                _ => None,
            })
            .collect()
    }

    /// The value of the Vyrn expression `written` in call `f`.
    fn evaluate(
        &self,
        store: &mut StoreContextMut<'_, Host>,
        f: Option<&Frame>,
        written: &str,
    ) -> Result<expr::Got, String> {
        let mut names = Vec::new();
        if let Some(f) = f {
            // A local hides the state of its module.
            let file = &self.program().bodies[&f.func].func.file;
            names = self.module_state(|f| f == file);
            names.extend(self.locals(store, f));
        }
        expr::evaluate(written, &names, &self.view(store))
    }
}

/// The call a request's `frameId` names, which counts from 1.
fn frame_of(r: &Request) -> Result<Option<usize>, String> {
    let frame = |id: i64| usize::try_from(id - 1).map_err(|_| "no such call".to_string());
    r.number("frameId").map(frame).transpose()
}

impl DebugHandler for Session {
    type Data = Host;

    async fn handle(&self, mut store: StoreContextMut<'_, Host>, event: DebugEvent<'_>) {
        self.on(&mut store, event);
    }
}

fn module_of(store: &mut StoreContextMut<'_, Host>) -> Option<Module> {
    store
        .as_context_mut()
        .debug_all_modules()
        .into_iter()
        .next()
}

fn bits(v: &Val) -> Option<u128> {
    Some(match v {
        Val::I32(n) => u128::from(*n as u32),
        Val::I64(n) => u128::from(*n as u64),
        Val::F32(n) => u128::from(*n),
        Val::F64(n) => u128::from(*n),
        Val::V128(n) => n.as_u128(),
        _ => return None,
    })
}

/// The fields every answer that shows a value has: its type, and what opens it.
fn describe(
    view: &View,
    held: &mut Vec<Held>,
    v: Value,
    path: Option<String>,
) -> Vec<(&'static str, Json)> {
    let mut out = vec![("type", text(&view.type_name(&v.ty)))];
    let (opens, count) = match view.open(&v) {
        Parts::None => (false, None),
        Parts::Named(fields) => (!fields.is_empty(), None),
        Parts::Row { len, .. } => (len > 0, Some(len)),
        Parts::Entries { at, .. } => (!at.is_empty(), Some(at.len() as u64)),
    };
    let mut reference = 0;
    if opens {
        held.push(Held::Value(v, path));
        reference = held.len();
    }
    out.push(("variablesReference", num(reference as f64)));
    out.extend(count.map(|n| ("indexedVariables", num(n as f64))));
    out
}

fn number(v: Option<&Json>) -> Option<i64> {
    match v {
        Some(Json::Num(n)) => Some(*n as i64),
        _ => None,
    }
}

fn capabilities() -> Json {
    let on = |name| (name, Json::Bool(true));
    let traps = obj([
        ("filter", text("trap")),
        ("label", text("Failures")),
        (
            "description",
            text("Stop where the program ends with an error"),
        ),
        on("default"),
    ]);
    obj([
        on("supportsConfigurationDoneRequest"),
        on("supportsConditionalBreakpoints"),
        on("supportsLogPoints"),
        on("supportsEvaluateForHovers"),
        on("supportsTerminateRequest"),
        ("exceptionBreakpointFilters", list([traps])),
    ])
}

impl Program {
    fn new(loaded: Loaded) -> Result<Program, String> {
        let (imports, bases) = wasmrun::bodies(&loaded.bytes);
        let under = loaded.std_root.as_deref().and_then(real_path);
        let mut sources: Vec<Source> = Vec::new();
        let mut index: QuickMap<Option<String>, usize> = QuickMap::default();
        let mut source = |file: &Option<String>| {
            *index.entry(file.clone()).or_insert_with(|| {
                let key = file.as_deref().unwrap_or(&loaded.root);
                let path = real_path(key);
                let std = |p: &String| under.as_ref().is_some_and(|s| p.starts_with(&**s));
                let mut declared: Vec<u32> = (loaded.declared.iter())
                    .filter(|(f, _)| f == file)
                    .map(|(_, line)| *line)
                    .collect();
                declared.sort_unstable();
                sources.push(Source {
                    own: path.as_ref().is_some_and(|p| !std(p)),
                    shown: vyrn_frontend::loader::shown_key(key, loaded.std_root.as_deref()),
                    path,
                    declared,
                });
                sources.len() - 1
            })
        };
        let mut bodies = BTreeMap::new();
        for func in &loaded.info.funcs {
            let own = (func.index.checked_sub(imports)).and_then(|i| bases.get(i as usize));
            let base = *own.ok_or("the module has no code for a function it names")?;
            // A line's code ends where the next one's begins.
            let marks = &func.lines;
            let made = |i: &usize| marks.get(i + 1).is_none_or(|next| next.0 > marks[*i].0);
            let mut lines: Vec<(u32, u32)> = Vec::new();
            for i in (0..marks.len()).filter(made) {
                if lines.last().is_none_or(|l| l.1 != marks[i].1) {
                    lines.push((base + marks[i].0 as u32, marks[i].1));
                }
            }
            let body = Body {
                func: func.clone(),
                base,
                lines,
                source: source(&func.file),
            };
            bodies.insert(func.index, body);
        }
        for s in &loaded.info.state {
            source(&s.file);
        }
        let own = (index.into_iter()).filter(|(_, i)| sources[*i].own);
        Ok(Program {
            own: own.map(|(file, _)| file).collect(),
            bodies,
            sources,
            imports,
            loaded,
        })
    }

    /// Where every line of the files `of` answers for begins.
    fn lines(&self, of: impl Fn(&Source) -> bool) -> BTreeSet<u32> {
        (self.bodies.values())
            .filter(|b| of(&self.sources[b.source]))
            .flat_map(|b| b.lines.iter().map(|l| l.0))
            .collect()
    }

    /// The first line of file `path` with code from `line` on, and where its code begins.
    /// `None` where another function begins before it.
    fn line_at(&self, path: &str, line: u32) -> Option<(u32, BTreeSet<u32>)> {
        let here = |b: &&Body| self.sources[b.source].path.as_deref() == Some(path);
        let marks = || self.bodies.values().filter(here).flat_map(|b| &b.lines);
        let found = marks().map(|m| m.1).filter(|l| *l >= line).min()?;
        let source = (self.sources.iter()).find(|s| s.path.as_deref() == Some(path))?;
        let after = source.declared.partition_point(|l| *l <= line);
        if (source.declared.get(after)).is_some_and(|next| *next <= found) {
            return None;
        }
        Some((
            found,
            marks().filter(|m| m.1 == found).map(|m| m.0).collect(),
        ))
    }

    /// Where a step of `kind` stops, from the stack `frames`.
    fn step(&self, kind: StepKind, frames: &[Frame]) -> Step {
        let own = |f: &&Frame| self.sources[self.bodies[&f.func].source].own;
        let top = frames.first();
        let caller = frames.iter().enumerate().skip(1).find(|(_, f)| own(f));
        let mut at = BTreeSet::new();
        if kind == StepKind::In {
            at.extend(self.lines(|s| s.own));
        }
        if kind != StepKind::Out {
            let lines = top.map(|f| &self.bodies[&f.func].lines);
            at.extend(lines.into_iter().flatten().map(|l| l.0));
        }
        let waits = top.is_some_and(|f| self.bodies[&f.func].func.resuming.is_some());
        match waits {
            true => {
                let callers = frames.iter().skip(1).filter(own);
                at.extend(callers.flat_map(|f| self.bodies[&f.func].lines.iter().map(|l| l.0)));
            }
            // The caller runs on from the instruction after its call.
            false => at.extend(caller.map(|(_, f)| f.pc + 1)),
        }
        Step {
            kind,
            func: top.map_or(u32::MAX, |f| f.func),
            depth: frames.len(),
            back: caller.map(|(i, _)| frames.len() - i),
            waits,
            at,
        }
    }

    fn frame(&self, i: usize, f: &Frame) -> Json {
        let body = &self.bodies[&f.func];
        let source = &self.sources[body.source];
        let after = body.lines.partition_point(|l| l.0 <= f.pc);
        let line = body.lines.get(after.saturating_sub(1)).map_or(0, |l| l.1);
        let name = source.shown.rsplit('/').next().unwrap_or(&source.shown);
        let mut file = vec![("name", text(name))];
        file.extend(source.path.as_deref().map(|p| ("path", text(p))));
        let mut out = vec![
            ("id", num((i + 1) as f64)),
            ("name", text(&body.func.name)),
            ("line", num(line.into())),
            ("column", num(1.0)),
        ];
        if !source.own {
            file.push(("presentationHint", text("deemphasize")));
            out.push(("presentationHint", text("subtle")));
        }
        out.push(("source", obj(file)));
        obj(out)
    }
}
