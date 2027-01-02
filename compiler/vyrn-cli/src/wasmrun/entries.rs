//! The programs of one `vyrn repl` session, each a module in the memory the first one made
//! ([`vyrn_codegen::session`]).

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use vyrn_codegen::session::{owner, IMPORTS, WORD};
use wasmtime::{Memory, MemoryType};

/// The store the entries of a session run in.
pub struct Entries {
    store: Opened,
    /// Made with the first entry, whose module says how wide an address is.
    memory: Option<Memory>,
    run: Run,
}

/// How an entry ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// `main` returned, or the program left with this code.
    Exit(i32),
    /// It failed, and standard error says why.
    Failed,
    /// [`stop`] ended it.
    Stopped,
}

/// Whether [`stop`] was called since [`ready`].
static STOPPED: AtomicBool = AtomicBool::new(false);

/// How often a wait of the host's looks at [`stopped`]: a signal handler may not ring a bell
/// ([`crate::ops::Bell`]), which allocates.
pub(super) const LOOK: std::time::Duration = std::time::Duration::from_millis(50);

pub(super) fn stopped() -> bool {
    STOPPED.load(Ordering::Relaxed)
}

/// Lets entries run after a [`stop`].
pub fn ready() {
    STOPPED.store(false, Ordering::Relaxed);
}

/// Ends the entry that runs, or that waits, and each one until [`ready`]. It only stores two
/// numbers, so a signal handler may call it.
pub fn stop() {
    STOPPED.store(true, Ordering::Relaxed);
    engine(Gauge::Stop).increment_epoch();
}

impl Entries {
    pub fn new(run: Run) -> Result<Entries, String> {
        let reach = reach(&run)?;
        let policy = policy(&run, Gauge::Stop, reach.clone());
        let extra = Extra {
            checks: Arc::default(),
            waits: Waits::new(&run, reach),
            sampler: None,
            limiter: None,
            record: None,
            info: Arc::default(),
            crew: None,
            lanes: None,
            halts: None,
            outside: None,
            jumped: false,
            resident: true,
            debugged: false,
            stops: true,
            entries: Vec::new(),
        };
        let gen = vyrn_genwasm::GenState::default();
        let store = wasi::store(engine(Gauge::Stop), &policy, &run.argv, gen, extra)?;
        Ok(Entries {
            store: Opened::new(store),
            memory: None,
            run,
        })
    }

    /// The number the next entry is linked under ([`vyrn_codegen::session::Link::entry`]).
    pub fn next(&self) -> i64 {
        self.store.data().x.entries.len() as i64 + 1
    }

    pub fn memory(&self) -> &[u8] {
        self.memory.map_or(&[], |m| m.data(&self.store))
    }

    /// Runs the entry `bytes`, and what it left waiting. `Err` is a failure of this host.
    pub fn run(&mut self, bytes: &[u8]) -> Result<Ended, String> {
        let module = compile(bytes, Gauge::Stop)?;
        let foreign = module.foreign()?;
        let policy = policy(&self.run, Gauge::Stop, reach(&self.run)?);
        let store = &mut self.store;
        let asked = (module.module.imports()).find_map(|i| i.ty().memory().cloned());
        let asked = asked.ok_or("the module imports no memory")?;
        let failed = |e: wasmtime::Error| format!("memory: {e}");
        let memory = match self.memory {
            Some(memory) => memory,
            None => {
                let ty = match asked.is_64() {
                    true => MemoryType::new64(0, None),
                    false => MemoryType::new(0, None),
                }
                .map_err(failed)?;
                Memory::new(&mut *store, ty).map_err(failed)?
            }
        };
        self.memory = Some(memory);
        // The module's statics end past the memory it imports.
        let asks = asked.minimum();
        let short = asks.saturating_sub(memory.size(&*store));
        memory.grow(&mut *store, short).map_err(failed)?;
        store.set_epoch_deadline(1);
        // A stop before that moved no deadline of this entry.
        if stopped() {
            return Ok(Ended::Stopped);
        }
        let pre = wasi::linked(&module.module, &policy, |linker| {
            linker.define(&*store, IMPORTS, "memory", memory)?;
            match asked.is_64() {
                true => linker.func_wrap(IMPORTS, "call", relay::<i64>)?,
                false => linker.func_wrap(IMPORTS, "call", relay::<i32>)?,
            };
            link_program(linker, &module, foreign.as_ref())
        })?;
        let inst = match wasi::join(&pre, store) {
            Ok(inst) => inst,
            // Compiled code copies the module's data here, and a stop ends that too.
            Err(_) if stopped() => return Ok(Ended::Stopped),
            Err(e) => return Err(e),
        };
        store.data_mut().x.entries.push(inst);
        let start = (inst.get_func(&mut *store, "_start")).ok_or("the module exports no _start")?;
        let top = stack_top(store, &inst);
        store.data_mut().x.waits.begin();
        let ran = enter(&mut *store, start, &[], &mut []).and_then(|()| settle_waits(store, &inst));
        let ran = ran.map_err(|e| settle(e, store, &inst, top));
        let failed = ran.is_err();
        let ended = match wasi::exit_code(ran) {
            // A failure the program printed leaves with 1, as `exit(1)` does.
            Ok(code) => Ended::Exit(code),
            Err(e) if matches!(e.downcast_ref(), Some(wasmtime::Trap::Interrupt)) => Ended::Stopped,
            Err(e) => {
                let msg = trap::line(&host_trap(&e));
                store.data_mut().wasi.write_err(msg.as_bytes());
                Ended::Failed
            }
        };
        if failed && ended != Ended::Exit(0) {
            // What the entry still waited for is not the next one's.
            store.data_mut().x.waits = Waits::new(&self.run, reach(&self.run)?);
        }
        Ok(ended)
    }
}

/// `vyrn_session.call`: calls the export `name` of the entry whose function value has the
/// number `tag`, on the caller's stack.
fn relay<A: Address>(
    mut c: Caller<'_, Host>,
    name: A,
    len: i32,
    tag: i64,
    at: A,
) -> wasmtime::Result<()> {
    let bad = |what: &str| wasmtime::Error::msg(format!("a function value {what}"));
    let mem = (c.data().wasi.mem).ok_or_else(|| bad("with no memory"))?;
    let (name, at) = (name.at(), at.at());
    let name = (mem.data(&c).get(name..name + len as usize)).ok_or_else(|| bad("with no name"))?;
    let name = String::from_utf8_lossy(name).into_owned();
    let inst = usize::try_from(owner(tag) - 1)
        .ok()
        .and_then(|i| c.data().x.entries.get(i).copied())
        .ok_or_else(|| bad("of no entry"))?;
    let f = (inst.get_func(&mut c, &name))
        .ok_or_else(|| bad("of a type the entry that made it links by another name"))?;
    let sp = vyrn_codegen::wasm::SP_EXPORT;
    if let (Some(from), Some(to)) = (
        c.get_export(sp).and_then(|e| e.into_global()),
        inst.get_global(&mut c, sp),
    ) {
        let top = from.get(&mut c);
        to.set(&mut c, top)?;
    }
    let ty = f.ty(&c);
    let slot = |i: usize| at + i * WORD as usize;
    let mut args = Vec::new();
    for (i, t) in ty.params().enumerate() {
        let mut word = [0u8; 16];
        mem.read(&c, slot(i), &mut word)?;
        let word = u128::from_le_bytes(word);
        args.push(match t {
            wasmtime::ValType::I32 => Val::I32(word as i32),
            wasmtime::ValType::I64 => Val::I64(word as i64),
            wasmtime::ValType::F32 => Val::F32(word as u32),
            wasmtime::ValType::F64 => Val::F64(word as u64),
            _ => Val::V128(word.into()),
        });
    }
    let mut out = vec![Val::I32(0); ty.results().len()];
    f.call(&mut c, &args, &mut out)?;
    for (i, v) in out.iter().enumerate() {
        let word = match v {
            Val::I32(n) => u128::from(*n as u32),
            Val::I64(n) => u128::from(*n as u64),
            Val::F32(n) => u128::from(*n),
            Val::F64(n) => u128::from(*n),
            Val::V128(n) => n.as_u128(),
            _ => 0,
        };
        mem.write(&mut c, slot(i), &word.to_le_bytes())?;
    }
    Ok(())
}
