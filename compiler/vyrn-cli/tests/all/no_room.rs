//! A request for memory that fails ends the call it was made in, and a server runs on with what
//! the call left in the module's state. So whatever a container did before it asked, it must
//! still be whole: each program here runs with the first request refused, then the second, and so
//! on, and its state is read after each.
//!
//! A program of `tests/no-room` keeps its state in the module: `step(i)` changes it and `seen()`
//! gives it as text. After a refusal the state is the one before the step or the one after it.
//! Where a step makes several changes, `sound()` says what holds in between.
//!
//! The count is put into the built module, in front of its `malloc`, so neither the compiler nor
//! `std` knows of it.

use crate::common;
use std::path::Path;
use std::process::Command;
use wasm_encoder::reencode::{utils, Error, Reencode};
use wasm_encoder::{CodeSection, ExportKind, ExportSection, GlobalSection, Module};
use wasmtime::{Caller, Engine, Instance, InstancePre, Linker, Store, Val};

/// The export that holds how many requests are left, one of them the refused one. 0 refuses none.
const LEFT: &str = "left";

/// Copies a module and makes its `malloc` count [`LEFT`] down and trap at 0.
struct Refusing {
    /// The function index of `malloc`, and how many functions are imported.
    malloc: u32,
    imported: u32,
    globals: u32,
    /// The body the next one is of.
    body: u32,
}

impl Reencode for Refusing {
    type Error = std::convert::Infallible;

    fn parse_global_section(
        &mut self,
        globals: &mut GlobalSection,
        section: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        self.globals = section.count();
        utils::parse_global_section(self, globals, section)?;
        let ty = wasm_encoder::GlobalType {
            val_type: wasm_encoder::ValType::I64,
            mutable: true,
            shared: false,
        };
        globals.global(ty, &wasm_encoder::ConstExpr::i64_const(0));
        Ok(())
    }

    fn parse_export_section(
        &mut self,
        exports: &mut ExportSection,
        section: wasmparser::ExportSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        utils::parse_export_section(self, exports, section)?;
        exports.export(LEFT, ExportKind::Global, self.globals);
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), Error<Self::Error>> {
        use wasm_encoder::{BlockType, Instruction as I};
        let at = self.imported + self.body;
        self.body += 1;
        if at != self.malloc {
            return utils::parse_function_body(self, code, body);
        }
        let mut f = self.new_function_with_parsed_locals(&body)?;
        let left = self.globals;
        for i in [
            I::GlobalGet(left),
            I::I64Eqz,
            I::I32Eqz,
            I::If(BlockType::Empty),
            I::GlobalGet(left),
            I::I64Const(1),
            I::I64Sub,
            I::GlobalSet(left),
            I::GlobalGet(left),
            I::I64Eqz,
            I::If(BlockType::Empty),
            I::Unreachable,
            I::End,
            I::End,
        ] {
            f.instruction(&i);
        }
        let mut reader = body.get_operators_reader()?;
        while !reader.eof() {
            f.instruction(&self.parse_instruction(&mut reader)?);
        }
        code.function(&f);
        Ok(())
    }
}

/// `wasm` with the count in its `malloc`.
fn refusing(wasm: &[u8]) -> Vec<u8> {
    use wasmparser::{ExternalKind, Payload, TypeRef};
    let (mut malloc, mut imported) = (None, 0);
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.expect("a module") {
            Payload::ImportSection(s) => {
                let functions = |i: &wasmparser::Result<wasmparser::Import>| {
                    matches!(i.as_ref().expect("an import").ty, TypeRef::Func(_))
                };
                imported = s.into_iter().filter(functions).count() as u32;
            }
            Payload::ExportSection(s) => {
                for e in s {
                    let e = e.expect("an export");
                    if e.name == "__vyrn_malloc" && e.kind == ExternalKind::Func {
                        malloc = Some(e.index);
                    }
                }
            }
            _ => {}
        }
    }
    let mut to = Refusing {
        malloc: malloc.expect("the module exports its malloc"),
        imported,
        globals: 0,
        body: 0,
    };
    let mut out = Module::new();
    to.parse_core_module(&mut out, wasmparser::Parser::new(0), wasm)
        .expect("the module is copied");
    out.finish()
}

/// What the host keeps of a running program.
#[derive(Default)]
struct Host {
    printed: String,
    /// The waits it started, which all end at once, and how many there were.
    waits: std::collections::VecDeque<i64>,
    started: i64,
    /// The steps that ended, by the number the host gave each.
    ended: Vec<i64>,
}

/// The few calls of the system that a program of this file makes.
fn host(linker: &mut Linker<Host>) -> wasmtime::Result<()> {
    const WASI: &str = "wasi_snapshot_preview1";
    fn memory(c: &mut Caller<'_, Host>) -> wasmtime::Memory {
        let m = c.get_export("memory").and_then(|e| e.into_memory());
        m.expect("the module exports its memory")
    }
    let random = |mut c: Caller<'_, Host>, at: i32, n: i32| {
        let at = at as usize;
        memory(&mut c).data_mut(&mut c)[at..at + n as usize].fill(7);
        0
    };
    linker.func_wrap(WASI, "random_get", random)?;
    let write = |mut c: Caller<'_, Host>, _fd: i32, parts: i32, n: i32, wrote: i32| {
        let mem = memory(&mut c);
        let word = |c: &Caller<'_, Host>, at: usize| {
            u32::from_le_bytes(mem.data(c)[at..at + 4].try_into().expect("four bytes")) as usize
        };
        let mut all = Vec::new();
        for i in 0..n as usize {
            let part = parts as usize + 8 * i;
            let (at, len) = (word(&c, part), word(&c, part + 4));
            all.extend_from_slice(&mem.data(&c)[at..at + len]);
        }
        let wrote = wrote as usize;
        mem.data_mut(&mut c)[wrote..wrote + 4].copy_from_slice(&(all.len() as u32).to_le_bytes());
        c.data_mut().printed += &String::from_utf8_lossy(&all);
        0
    };
    linker.func_wrap(WASI, "fd_write", write)?;
    let exit =
        |code: i32| -> wasmtime::Result<()> { Err(wasmtime::Error::msg(format!("exit {code}"))) };
    linker.func_wrap(WASI, "proc_exit", exit)?;
    use vyrn_codegen::direct::WAIT_IMPORTS;
    let sleep = |mut c: Caller<'_, Host>, _ms: i64| {
        let host = c.data_mut();
        host.started += 1;
        host.waits.push_back(host.started);
        host.started
    };
    linker.func_wrap(WAIT_IMPORTS, "sleep", sleep)?;
    let cancel = |mut c: Caller<'_, Host>, id: i64| c.data_mut().waits.retain(|w| *w != id);
    linker.func_wrap(WAIT_IMPORTS, "cancel", cancel)?;
    let done = |mut c: Caller<'_, Host>, task: i64, _status: i32, _result: i64| {
        c.data_mut().ended.push(task);
    };
    linker.func_wrap(WAIT_IMPORTS, "done", done)?;
    Ok(())
}

/// One running copy of a row's program.
struct Running {
    store: Store<Host>,
    inst: Instance,
}

impl Running {
    fn of(pre: &InstancePre<Host>) -> Running {
        let mut store = Store::new(pre.module().engine(), Host::default());
        store.set_fuel(20_000_000).expect("fuel is counted");
        let inst = pre.instantiate(&mut store).expect("an instance");
        let mut r = Running { store, inst };
        let ended = r.call("_start", &[]);
        assert!(
            ended.as_ref().is_err_and(|e| e.contains("exit 0")),
            "{ended:?}"
        );
        r
    }

    /// Calls an export as the server calls a handler: after a trap the stack is as it was.
    fn call(&mut self, name: &str, args: &[Val]) -> Result<Option<Val>, String> {
        let f = (self.inst.get_func(&mut self.store, name)).expect("the program exports it");
        let sp = (self.inst).get_global(&mut self.store, vyrn_codegen::wasm::SP_EXPORT);
        let sp = sp.expect("the module exports its stack");
        let top = sp.get(&mut self.store);
        self.store.set_fuel(20_000_000).expect("fuel is counted");
        let mut out = vec![Val::I32(0); f.ty(&self.store).results().len()];
        match f.call(&mut self.store, args, &mut out) {
            Ok(()) => Ok(out.pop()),
            Err(e) => {
                sp.set(&mut self.store, top).expect("the stack is set");
                let said = std::mem::take(&mut self.store.data_mut().printed);
                Err(format!("{said}{e:?}"))
            }
        }
    }

    /// Runs step `i`, and where the program waits, each task that it started. A trap ends the
    /// task it came in and the others run on, as in a server.
    fn step(&mut self, i: i64) -> Result<(), String> {
        let Some(wake) = self.inst.get_func(&mut self.store, "__vyrn_wake") else {
            return self.call("step", &[Val::I64(i)]).map(|_| ());
        };
        let waits = (self.inst.get_func(&mut self.store, "step")).unwrap();
        let waits = waits.ty(&self.store).params().len() == 2;
        let number = self.store.data().started + 1;
        self.store.data_mut().started = number;
        let args = [Val::I64(number), Val::I64(i)];
        let mut ran = self.call("step", &args[usize::from(!waits)..]);
        let mut wrong = None;
        let takes: Vec<_> = wake.ty(&self.store).params().collect();
        loop {
            let trapped = ran.is_err();
            if let Err(e) = ran {
                wrong.get_or_insert(e);
                self.call(vyrn_codegen::direct::TRAPPED_EXPORT, &[])?;
            }
            // After a trap the tasks that are ready run in a wake of no operation.
            let id = match trapped {
                true => 0,
                false => match self.store.data_mut().waits.pop_front() {
                    Some(id) => id,
                    None => break,
                },
            };
            let args = takes.iter().enumerate().map(|(k, t)| match (k, t) {
                (0, _) => Val::I64(id),
                (_, wasmtime::ValType::I64) => Val::I64(0),
                _ => Val::I32(0),
            });
            ran = self.call("__vyrn_wake", &args.collect::<Vec<_>>());
        }
        match wrong {
            Some(e) => Err(e),
            None if waits && !self.store.data().ended.contains(&number) => {
                Err("it waits for ever".to_string())
            }
            None => Ok(()),
        }
    }

    /// The state as text, after new blocks took each place a freed one left.
    fn seen(&mut self) -> Result<String, String> {
        self.call("fill", &[])?;
        let at = self.call("seen", &[])?.and_then(|v| v.i32());
        let at = at.expect("a String") as usize;
        let mem = self.inst.get_memory(&mut self.store, "memory").unwrap();
        let data = mem.data(&self.store);
        let len = u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize;
        Ok(String::from_utf8_lossy(&data[at + 16..at + 16 + len]).into_owned())
    }

    fn refuse(&mut self, n: i64) {
        let left = self.inst.get_global(&mut self.store, LEFT).unwrap();
        left.set(&mut self.store, Val::I64(n)).unwrap();
    }

    /// Whether the request was made since.
    fn refused(&mut self) -> bool {
        let left = self.inst.get_global(&mut self.store, LEFT).unwrap();
        left.get(&mut self.store).i64() == Some(0)
    }
}

/// Blocks of each size a freed one could have, so that a stale address reads these.
const FILL: &str = r#"
let mut blocks: Array<Array<UInt8>> = []

export extern fn fill() {
    for size in [1, 9, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 1025] {
        for _ in 0..3 {
            let mut b: Array<UInt8> = []
            b.reserve(size)
            for _ in 0..size { b.push(119) }
            blocks.push(b)
        }
    }
}

fn main() -> Int64 { return 0 }
"#;

/// How many steps a program is taken through.
const STEPS: i64 = 12;

/// The functions that led to the refused request, the nearest first, out of the trap's text.
fn asker(trap: &str) -> String {
    let names = trap
        .lines()
        .filter_map(|l| l.split_once("<unknown>!"))
        .map(|(_, n)| n);
    let near: Vec<&str> = names.skip(1).take(4).collect();
    near.join(" < ")
}

/// Runs the program `at` with each request of each of its steps refused. Returns how many were,
/// or what was not whole.
fn check(dir: &Path, engine: &Engine, source: &Path) -> Result<u64, String> {
    let name = source.file_stem().unwrap().to_string_lossy();
    let file = dir.join(format!("{name}.vyrn"));
    let wasm = file.with_extension("wasm");
    std::fs::write(&file, std::fs::read_to_string(source).unwrap() + FILL).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .args(["build", "--target", "wasm", "-o"])
        .args([&wasm, &file])
        .env("VYRN_WASM_NAMES", "1")
        .output()
        .expect("vyrn build");
    if !built.status.success() {
        return Err(format!("{name}: {}", common::norm(&built.stderr)));
    }
    let bytes = refusing(&std::fs::read(&wasm).unwrap());
    let module = wasmtime::Module::new(engine, bytes).expect("the module compiles");
    // A step of several changes may leave some of them: the program then says what holds.
    let sound = module.get_export("sound").is_some();
    let mut linker = Linker::new(engine);
    host(&mut linker).unwrap();
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let pre = linker.instantiate_pre(&module).unwrap();

    let mut wrong = Vec::new();
    let mut refused = 0;
    for at in 0..STEPS {
        let begun = || {
            let mut r = Running::of(&pre);
            for i in 0..at {
                r.step(i).map_err(|e| format!("{name}, step {i}: {e}"))?;
            }
            Ok::<_, String>(r)
        };
        let mut whole = begun()?;
        let before = whole.seen().expect("the state before");
        (whole.step(at)).map_err(|e| format!("{name}, step {at}: {e}"))?;
        let after = whole.seen().expect("the state after");
        for n in 1.. {
            let mut r = begun()?;
            r.refuse(n);
            let ended = r.step(at);
            if !r.refused() {
                break;
            }
            let asked = asker(&ended.err().unwrap_or_default());
            refused += 1;
            let mut say = |what: String| {
                wrong.push(format!("{name}, step {at}, request {n} of {asked}: {what}"));
            };
            let found = match r.seen() {
                Ok(found) => found,
                Err(e) => {
                    say(format!("the state cannot be read: {e}"));
                    continue;
                }
            };
            let holds = match sound {
                true => matches!(r.call("sound", &[]), Ok(Some(Val::I32(1)))),
                false => found == before || found == after,
            };
            if !holds {
                say(format!("{before}\n    became {found}\n    and not {after}"));
            }
            // The state is used on, so what the step broke out of sight comes to light.
            for i in at..=STEPS {
                if let Err(e) = r.step(i) {
                    say(format!("step {i} after it: {e}"));
                    break;
                }
            }
            if let Err(e) = r.seen() {
                say(format!("the state cannot be read later: {e}"));
            }
        }
    }
    match wrong.len() {
        0 if refused == 0 => Err(format!("{name}: no step asks for memory")),
        0 => Ok(refused),
        n => {
            wrong.truncate(4);
            Err(format!("{name}, {n} times:\n{}", wrong.join("\n")))
        }
    }
}

/// The programs whose state is not whole yet, and why. Who fixes one takes its row out.
const KNOWN: &[(&str, &str)] = &[
    (
        "array-append",
        "`copyFrom` frees its block before it has the new one",
    ),
    ("array-insert", "`insertAt` loses the last element"),
    (
        "bells",
        "a bell has a place and no row, so each later ring stops",
    ),
    ("binary-writer", "a write leaves half a number behind"),
    ("columns", "a row stands in some columns only"),
    ("graph", "a place has a number and no list of links"),
    (
        "map-numbers",
        "a map that grows says its new size too early",
    ),
    (
        "map-records",
        "a map that grows says its new size too early",
    ),
    (
        "map-strings",
        "a map that grows says its new size too early",
    ),
    ("metrics", "a map that grows says its new size too early"),
    (
        "permits",
        "a permit is taken, or handed over, before its holder is safe",
    ),
    ("ruled-record", "a record's rule no longer holds"),
    ("set", "a map that grows says its new size too early"),
    ("slots", "`insert` leaves a value that no handle has"),
];

/// Each program of `tests/no-room`.
#[test]
fn the_state_is_whole_after_a_refused_request() {
    let dir = common::scratch("no-room");
    let only = std::env::var("VYRN_NO_ROOM").unwrap_or_default();
    let mut programs: Vec<_> = (std::fs::read_dir("tests/no-room").unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().contains(&only))
        .collect();
    programs.sort();
    // A broken map can be searched for ever.
    let engine = Engine::new(wasmtime::Config::new().consume_fuel(true)).expect("an engine");
    let left = std::sync::Mutex::new(programs);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get().min(4)) {
            scope.spawn(|| loop {
                let Some(program) = left.lock().unwrap().pop() else {
                    break;
                };
                let name = program.file_stem().unwrap().to_string_lossy().into_owned();
                let known = KNOWN.iter().any(|(k, _)| *k == name);
                match check(&dir, &engine, &program) {
                    Ok(_) if known => (wrong.lock().unwrap())
                        .push(format!("{name} is whole now: take its row out of `KNOWN`")),
                    Ok(n) => println!("{name}: {n} requests"),
                    Err(e) if known && only.is_empty() => println!("known: {e}"),
                    Err(e) => wrong.lock().unwrap().push(e),
                }
            });
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
