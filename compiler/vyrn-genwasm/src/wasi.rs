//! The `wasi_snapshot_preview1` host every embedded run uses: `vyrn run`, `serve`
//! and `test` in the driver, and a generation here. It answers the calls
//! `vyrn_codegen::WASI_IMPORTS` lists and nothing else. Hand-written rather than
//! `wasmtime-wasi`, which brings an async runtime.
//!
//! A [`Policy`] decides what the guest sees of this process. A program sees it
//! as `wasmtime run --dir . --env ..` shows it (`vyrn-cli/tests/all/fixtures.rs`
//! checks the two agree), and [`Reach`] says which files beside; a generator sees
//! nothing ([`Policy::generator`]).
//! Enter through [`instantiate`]; read the outcome with [`exit_code`].

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use vyrn_frontend::hash::QuickMap;
use wasmtime::{Caller, Instance, InstancePre, Linker, Memory, Module, Store};

use crate::GenState;

/// Takes what the guest writes to standard output and error, by descriptor.
pub type Console = std::sync::Arc<dyn Fn(i32, &[u8]) + Send + Sync>;

/// What the guest sees of this process, and how its run is bounded.
pub struct Policy {
    /// This process: its environment, its files as fd 3, stdin, the clocks and the
    /// random source. `None` shows none of it: the environment is empty, the random
    /// call fails, and the file, stdin and clock calls are not linked, so a guest
    /// that reaches one traps.
    pub ambient: Option<Reach>,
    /// Keeps standard output in [`Wasi::stdout`] instead of writing it through.
    pub capture_stdout: bool,
    /// Keeps standard error in [`Wasi::stderr`] instead of writing it through.
    pub capture_stderr: bool,
    /// The store's fuel. `Some` needs a module compiled by an engine with fuel
    /// on.
    pub fuel: Option<u64>,
    /// Variables the environment holds before this process's own.
    pub env: Vec<(String, String)>,
    /// Keeps each file the guest opens in [`Wasi::opened`].
    pub log_opens: bool,
    /// Takes both streams in place of this process's, whose own standard input and
    /// output then carry something else: the guest reads an empty standard input.
    pub console: Option<Console>,
}

impl Policy {
    /// What a generator sees: nothing of this process, both streams captured,
    /// and `fuel` as its step budget. A generator's output depends only on its
    /// module, its arguments and the reads its host serves, so one source gives
    /// one result on every machine.
    pub fn generator(fuel: u64) -> Policy {
        Policy {
            ambient: None,
            capture_stdout: true,
            capture_stderr: true,
            fuel: Some(fuel),
            env: Vec::new(),
            log_opens: false,
            console: None,
        }
    }
}

/// A store's data: the WASI state, the `vyrn_gen` state, and the embedder's own.
pub struct Guest<X> {
    pub wasi: Wasi,
    /// Empty for a module that imports no `vyrn_gen` call.
    pub gen: GenState,
    pub x: X,
}

/// The guest's process state.
pub struct Wasi {
    /// NUL-terminated, `argv[0]` first.
    argv: Vec<Vec<u8>>,
    /// NUL-terminated `KEY=VALUE` strings.
    environ: Vec<Vec<u8>>,
    /// Standard output if captured; `None` writes it through.
    pub stdout: Option<Vec<u8>>,
    /// Standard error if captured; `None` writes it through.
    pub stderr: Option<Vec<u8>>,
    /// Each file opened under [`Policy::log_opens`], and whether to write.
    pub opened: Option<Vec<(PathBuf, bool)>>,
    console: Option<Console>,
    files: QuickMap<i32, std::fs::File>,
    /// A directory opened for `fd_readdir`: its entries as `(name, filetype)`,
    /// read once at the open, `.` and `..` first as the `wasmtime` CLI reports
    /// them. The cookie is an index into it.
    dirs: QuickMap<i32, Vec<(Vec<u8>, u8)>>,
    /// The files `path_open` created with [`OFLAGS_EXCL`], which WASI gives no mode: each is a
    /// temp that only its owner reads. `path_rename` gives it the owner and the mode of the
    /// file it replaces, or the usual mode, through the open file: the name may be another
    /// file by then. The twin is `g_temps` in `wasi_host.c`.
    temps: Vec<(PathBuf, std::fs::File)>,
    next_fd: i32,
    started: std::time::Instant,
    /// Set by [`instantiate`] before `_start` runs.
    pub mem: Option<Memory>,
}

impl Wasi {
    /// Whether the guest left a file or a directory open.
    pub fn holds_files(&self) -> bool {
        !self.files.is_empty() || !self.dirs.is_empty()
    }

    /// When the guest's monotonic clock began.
    pub fn started(&self) -> std::time::Instant {
        self.started
    }

    /// Lets the monotonic clock count on from another guest's start.
    pub fn count_from(&mut self, started: std::time::Instant) {
        self.started = started;
    }

    fn new(policy: &Policy, argv: &[String]) -> Wasi {
        let environ = match policy.ambient {
            Some(_) => (policy.env.iter())
                .map(|(k, v)| (k.into(), v.into()))
                .chain(std::env::vars_os())
                .map(|(k, v): (std::ffi::OsString, std::ffi::OsString)| {
                    let mut e = k.into_encoded_bytes();
                    e.push(b'=');
                    e.extend(v.into_encoded_bytes());
                    e.push(0);
                    e
                })
                .collect(),
            None => Vec::new(),
        };
        Wasi {
            argv: argv
                .iter()
                .map(|a| [a.as_bytes(), b"\0"].concat())
                .collect(),
            environ,
            stdout: policy.capture_stdout.then(Vec::new),
            stderr: policy.capture_stderr.then(Vec::new),
            opened: policy.log_opens.then(Vec::new),
            console: policy.console.clone(),
            files: QuickMap::default(),
            dirs: QuickMap::default(),
            temps: Vec::new(),
            next_fd: PREOPEN_FD + 1,
            started: std::time::Instant::now(),
            mem: None,
        }
    }

    /// The temp at `path`, which is no temp after this.
    fn take_temp(&mut self, path: &Path) -> Option<std::fs::File> {
        let i = self.temps.iter().position(|(t, _)| t == path)?;
        Some(self.temps.swap_remove(i).1)
    }

    /// Appends to standard error, or writes it through.
    pub fn write_err(&mut self, bytes: &[u8]) {
        if let Some(console) = &self.console {
            return console(2, bytes);
        }
        match &mut self.stderr {
            Some(buf) => buf.extend_from_slice(bytes),
            None => {
                let mut e = std::io::stderr().lock();
                let _ = e.write_all(bytes);
                let _ = e.flush();
            }
        }
    }
}

/// `proc_exit`'s argument, carried out of the guest as an error so the call
/// stack unwinds the way a trap's does.
#[derive(Debug)]
pub struct Exit(pub i32);

impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exit {}", self.0)
    }
}

impl std::error::Error for Exit {}

/// The exit code of a call into the guest: 0 for a return, `proc_exit`'s
/// argument for an exit. `Err` is a trap the guest did not spell.
pub fn exit_code(call: wasmtime::Result<()>) -> wasmtime::Result<i32> {
    match call {
        Ok(()) => Ok(0),
        Err(e) => match e.downcast_ref::<Exit>() {
            Some(Exit(code)) => Ok(*code),
            None => Err(e),
        },
    }
}

/// Links the WASI calls `policy` serves and the `vyrn_gen` imports, then
/// `extra`'s, traps every other import, and instantiates `module` on a store
/// under `policy` with `argv`, after `ready` saw the store. The store's memory is
/// set; `_start` has not run.
pub fn instantiate<X: 'static>(
    module: &Module,
    policy: &Policy,
    argv: &[String],
    gen: GenState,
    x: X,
    extra: impl FnOnce(&mut Linker<Guest<X>>) -> wasmtime::Result<()>,
    ready: impl FnOnce(&mut Store<Guest<X>>),
) -> Result<(Store<Guest<X>>, Instance), String> {
    start(&linked(module, policy, extra)?, policy, argv, gen, x, ready)
}

/// `module` linked under `policy` and `extra`, ready for [`start`] in any
/// number of stores. Only `policy.ambient` decides the links.
pub fn linked<X: 'static>(
    module: &Module,
    policy: &Policy,
    extra: impl FnOnce(&mut Linker<Guest<X>>) -> wasmtime::Result<()>,
) -> Result<InstancePre<Guest<X>>, String> {
    let mut linker = Linker::new(module.engine());
    match wide(module) {
        true => {
            (link::<X, i64>(&mut linker, policy)).and_then(|()| crate::link::<X, i64>(&mut linker))
        }
        false => {
            (link::<X, i32>(&mut linker, policy)).and_then(|()| crate::link::<X, i32>(&mut linker))
        }
    }
    .map_err(|e| e.to_string())?;
    extra(&mut linker).map_err(|e| e.to_string())?;
    linker
        .define_unknown_imports_as_traps(module)
        .map_err(|e| e.to_string())?;
    linker
        .instantiate_pre(module)
        .map_err(|e| format!("instantiate: {e}"))
}

/// A fresh store for `pre`'s module under `policy`, and its instance. `ready` sees
/// the store first: where the engine cannot map the module's data in place, as on
/// Windows, compiled code copies it here, under the engine's fuel and epoch.
pub fn start<X: 'static>(
    pre: &InstancePre<Guest<X>>,
    policy: &Policy,
    argv: &[String],
    gen: GenState,
    x: X,
    ready: impl FnOnce(&mut Store<Guest<X>>),
) -> Result<(Store<Guest<X>>, Instance), String> {
    let mut store = store(pre.module().engine(), policy, argv, gen, x)?;
    ready(&mut store);
    let inst = join(pre, &mut store)?;
    Ok((store, inst))
}

/// A store with no instance under `policy`, for [`join`].
pub fn store<X: 'static>(
    engine: &wasmtime::Engine,
    policy: &Policy,
    argv: &[String],
    gen: GenState,
    x: X,
) -> Result<Store<Guest<X>>, String> {
    let guest = Guest {
        wasi: Wasi::new(policy, argv),
        gen,
        x,
    };
    let mut store = Store::new(engine, guest);
    if let Some(fuel) = policy.fuel {
        store.set_fuel(fuel).map_err(|e| e.to_string())?;
    }
    Ok(store)
}

/// An instance of `pre`'s module in `store`, whose memory the host's calls read from then on.
pub fn join<X: 'static>(
    pre: &InstancePre<Guest<X>>,
    store: &mut Store<Guest<X>>,
) -> Result<Instance, String> {
    let inst = pre
        .instantiate(&mut *store)
        .map_err(|e| format!("instantiate: {e}"))?;
    store.data_mut().wasi.mem = match inst.get_export(&mut *store, "memory") {
        Some(wasmtime::Extern::Memory(m)) => Some(m),
        _ => return Err("the module exports no memory".into()),
    };
    Ok(inst)
}

// WASI preview1 errno values, by name.
const SUCCESS: i32 = 0;
const ACCES: i32 = 2;
const BADF: i32 = 8;
const EXIST: i32 = 20;
const IO: i32 = 29;
const ISDIR: i32 = 31;
const NOENT: i32 = 44;
const NOTDIR: i32 = 54;
const XDEV: i32 = 75;
const NOTCAPABLE: i32 = 76;

// `path_open` bits, from the witx.
const OFLAGS_CREAT: i32 = 1;
const OFLAGS_DIRECTORY: i32 = 2;
const OFLAGS_EXCL: i32 = 4;
const OFLAGS_TRUNC: i32 = 8;
const RIGHT_FD_READ: i64 = 1 << 1;
const RIGHT_FD_WRITE: i64 = 1 << 6;
const FDFLAGS_APPEND: i32 = 1;
const LOOKUP_SYMLINK_FOLLOW: i32 = 1;

/// The preopened directory, as fd 3, named `.`.
const PREOPEN_FD: i32 = 3;

// `filetype` values, from the witx.
const FILETYPE_UNKNOWN: u8 = 0;
const FILETYPE_DIRECTORY: u8 = 3;
const FILETYPE_REGULAR_FILE: u8 = 4;
const FILETYPE_SYMBOLIC_LINK: u8 = 7;

fn filetype(t: std::fs::FileType) -> u8 {
    if t.is_dir() {
        FILETYPE_DIRECTORY
    } else if t.is_file() {
        FILETYPE_REGULAR_FILE
    } else if t.is_symlink() {
        FILETYPE_SYMBOLIC_LINK
    } else {
        FILETYPE_UNKNOWN
    }
}

fn guest<'a, X>(caller: &'a mut Caller<'_, Guest<X>>) -> (&'a mut [u8], &'a mut Wasi) {
    let mem = caller.data().wasi.mem.expect("memory is set before _start");
    let (data, g) = mem.data_and_store_mut(caller);
    (data, &mut g.wasi)
}

/// An address as the guest's memory types it: an `i32`, or an `i64` in a module whose addresses
/// have 64 bits. What WASI calls a `size_t` has its width too.
pub trait Address: wasmtime::WasmTy + Into<wasmtime::Val> + Copy + 'static {
    /// The bytes of one.
    const BYTES: usize;
    fn of(n: usize) -> Self;
    fn at(self) -> usize;

    /// Writes the size `n` at `at`; `None` when it does not fit.
    fn put(data: &mut [u8], at: usize, n: usize) -> Option<()> {
        let word = (n as u64).to_le_bytes();
        (data.get_mut(at..at.checked_add(Self::BYTES)?)?).copy_from_slice(&word[..Self::BYTES]);
        Some(())
    }

    /// The size at `at`.
    fn get(data: &[u8], at: usize) -> Option<usize> {
        let mut word = [0; 8];
        word[..Self::BYTES].copy_from_slice(data.get(at..at.checked_add(Self::BYTES)?)?);
        usize::try_from(u64::from_le_bytes(word)).ok()
    }
}

impl Address for i32 {
    const BYTES: usize = 4;
    fn of(n: usize) -> i32 {
        n as u32 as i32
    }
    fn at(self) -> usize {
        self as u32 as usize
    }
}

impl Address for i64 {
    const BYTES: usize = 8;
    fn of(n: usize) -> i64 {
        n as i64
    }
    fn at(self) -> usize {
        self as usize
    }
}

/// Whether the addresses of `module` have 64 bits: its memory says so.
pub fn wide(module: &Module) -> bool {
    (module.imports().map(|i| i.ty()))
        .chain(module.exports().map(|e| e.ty()))
        .any(|ty| ty.memory().is_some_and(|m| m.is_64()))
}

/// The `len` bytes at `at`.
fn span(data: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    data.get(at..at.checked_add(len)?)
}

/// [`span`], to write into.
fn span_mut(data: &mut [u8], at: usize, len: usize) -> Option<&mut [u8]> {
    data.get_mut(at..at.checked_add(len)?)
}

/// Writes `v` little-endian at `at`; `None` when it does not fit.
pub fn wr32(data: &mut [u8], at: usize, v: u32) -> Option<()> {
    span_mut(data, at, 4)?.copy_from_slice(&v.to_le_bytes());
    Some(())
}

/// [`wr32`] of a `u64`.
pub fn wr64(data: &mut [u8], at: usize, v: u64) -> Option<()> {
    span_mut(data, at, 8)?.copy_from_slice(&v.to_le_bytes());
    Some(())
}

/// The buffers of the `n` transfers at `iovs`: an address and a size each.
fn iovs<A: Address>(data: &[u8], iovs: A, n: i32) -> Option<Vec<(usize, usize)>> {
    (0..n as usize)
        .map(|i| {
            let head = iovs.at() + i * 2 * A::BYTES;
            Some((A::get(data, head)?, A::get(data, head + A::BYTES)?))
        })
        .collect()
}

fn errno(e: &std::io::Error) -> i32 {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => NOENT,
        PermissionDenied => ACCES,
        AlreadyExists => EXIST,
        IsADirectory => ISDIR,
        NotADirectory => NOTDIR,
        CrossesDevices => XDEV,
        _ => IO,
    }
}

/// The files a program reaches: every one of this process, or those of one folder.
/// The native host's twin is `reach` in `wasi_host.c`.
#[derive(Clone, Default)]
pub struct Reach {
    /// The directory where a relative path starts.
    pub start: PathBuf,
    /// The folder the program is locked into, as [`Reach::locked`] resolves it.
    lock: Option<PathBuf>,
}

impl Reach {
    /// Every file, from the directory `start`.
    pub fn all(start: PathBuf) -> Reach {
        Reach { start, lock: None }
    }

    /// The files of the folder `lock` alone, from the directory `start`.
    pub fn locked(start: PathBuf, lock: &Path) -> std::io::Result<Reach> {
        let lock = std::fs::canonicalize(start.join(lock))?;
        if !lock.is_dir() {
            return Err(std::io::ErrorKind::NotADirectory.into());
        }
        let lock = Some(lock);
        Ok(Reach { start, lock })
    }

    pub fn is_locked(&self) -> bool {
        self.lock.is_some()
    }

    /// The path the program calls `name`. In a locked program it has no link in it, so the
    /// call that uses it stays in the folder; `follow` says whether that call would follow a
    /// link at the end. The error is the errno that refuses it.
    pub fn path(&self, name: &str, follow: bool) -> Result<PathBuf, i32> {
        let path = self.start.join(name);
        let Some(lock) = &self.lock else {
            return Ok(path);
        };
        let (mut at, last) = match (follow, path.file_name(), path.parent()) {
            (false, Some(last), Some(dir)) => (real(dir)?, Some(last)),
            _ => (real(&path)?, None),
        };
        if !at.starts_with(lock) {
            return Err(NOTCAPABLE);
        }
        at.extend(last);
        // A separator at the end asks for a directory.
        if name.ends_with(std::path::is_separator) {
            at.push("");
        }
        Ok(at)
    }
}

/// `path` with every link and `..` in it resolved. What does not exist stands after the part
/// that does, as it was written. A link to nothing is refused: a call that creates a file would
/// create the one it names.
fn real(path: &Path) -> Result<PathBuf, i32> {
    use std::path::Component;
    let mut there = path;
    let mut rest = Vec::new();
    let mut real = loop {
        // The parent of a relative path of one part is the empty path.
        let look = match there.as_os_str().is_empty() {
            true => Path::new("."),
            false => there,
        };
        match std::fs::canonicalize(look) {
            Ok(real) => break real,
            Err(e) if matches!(errno(&e), NOENT | NOTDIR) => {
                if std::fs::symlink_metadata(look).is_ok_and(|m| m.is_symlink()) {
                    return Err(NOTCAPABLE);
                }
                let (Some(last), Some(dir)) = (there.components().next_back(), there.parent())
                else {
                    return Err(NOTCAPABLE);
                };
                rest.push(last);
                there = dir;
            }
            Err(e) => return Err(errno(&e)),
        }
    };
    for part in rest.iter().rev() {
        match part {
            Component::Normal(name) => real.push(name),
            // No system goes back out of a directory that is not there, but Windows
            // takes the two parts out of the path.
            _ => return Err(NOENT),
        }
    }
    Ok(real)
}

/// Fills `buf` from the OS random source (`getentropy`, or `BCryptGenRandom`
/// on Windows), as the `wasmtime` CLI does. Seeds `randomSeed()` when no
/// `VYRN_FIXED_SEED` is set.
fn os_random(buf: &mut [u8]) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut std::ffi::c_void,
                buffer: *mut u8,
                len: u32,
                flags: u32,
            ) -> i32;
        }
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
        // SAFETY: a null algorithm handle with the system-preferred flag is the
        // documented way to ask for the default generator; `buf` is a valid
        // writable slice of the stated length.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        status == 0
    }
    #[cfg(not(windows))]
    {
        extern "C" {
            fn getentropy(buffer: *mut u8, length: usize) -> i32;
        }
        // No file is opened, so a program that has no descriptor left gets bytes too.
        (buf.chunks_mut(256)).all(|b| unsafe { getentropy(b.as_mut_ptr(), b.len()) == 0 })
    }
}

/// Closes `f`, which its drop does without a word. A disk of the network may say only here
/// that it is full.
#[cfg(unix)]
fn close(f: std::fs::File) -> std::io::Result<()> {
    extern "C" {
        fn close(fd: i32) -> i32;
    }
    // SAFETY: `f` gives its descriptor away, so nothing else closes it.
    match unsafe { close(std::os::fd::IntoRawFd::into_raw_fd(f)) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The library of Rust has no close that answers, and Windows writes before it.
#[cfg(not(unix))]
fn close(f: std::fs::File) -> std::io::Result<()> {
    drop(f);
    Ok(())
}

/// Gives `temp` what it has to have at `to`.
#[cfg(unix)]
fn temp_mode(temp: &std::fs::File, to: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{fchown, MetadataExt, PermissionsExt};
    extern "C" {
        #[cfg(target_os = "macos")]
        fn umask(mask: u16) -> u16;
        #[cfg(not(target_os = "macos"))]
        fn umask(mask: u32) -> u32;
    }
    let mode = match std::fs::metadata(to) {
        Ok(there) => {
            let (owner, group) = (there.uid(), Some(there.gid()));
            let given = fchown(temp, Some(owner), group).or_else(|_| fchown(temp, None, group));
            // Only root gives a file away. Without the group of the old file, what that group
            // may do is not for the group this one has.
            let mask = if given.is_ok() { 0o777 } else { 0o707 };
            there.permissions().mode() & mask
        }
        // The mask can only be read by a write. 077 in between takes rights from a file
        // another thread creates, and gives none.
        Err(_) => unsafe {
            let mask = umask(0o077);
            umask(mask);
            0o666 & !u32::from(mask)
        },
    };
    temp.set_permissions(std::fs::Permissions::from_mode(mode))
}

/// A new file on Windows has the rights of its directory, and a temp too.
#[cfg(not(unix))]
fn temp_mode(_temp: &std::fs::File, _to: &Path) -> std::io::Result<()> {
    Ok(())
}

/// The path of `len` bytes at `path`, under the preopen `fd` that shows `reach`,
/// or the errno that refuses it ([`Reach::path`]). An empty path names nothing, as POSIX has it
/// and the native host's calls answer; joined to the start it would name the start.
fn at_path(
    data: &[u8],
    reach: &Reach,
    fd: i32,
    path: impl Address,
    len: i32,
    follow: bool,
) -> Result<PathBuf, i32> {
    if fd != PREOPEN_FD {
        return Err(BADF);
    }
    let raw = span(data, path.at(), len as usize).ok_or(BADF)?;
    let name = std::str::from_utf8(raw).map_err(|_| NOENT)?;
    if name.is_empty() {
        return Err(NOENT);
    }
    reach.path(name, follow)
}

/// Links the calls `policy` serves: every `WASI_IMPORTS` call with an ambient
/// process, and only the ones that read nothing of this process without one.
fn link<X: 'static, A: Address>(
    linker: &mut Linker<Guest<X>>,
    policy: &Policy,
) -> wasmtime::Result<()> {
    let wasi = "wasi_snapshot_preview1";

    linker.func_wrap(
        wasi,
        "fd_write",
        |mut caller: Caller<'_, Guest<X>>, fd: i32, iov: A, n: i32, nwritten: A| -> i32 {
            let (data, host) = guest(&mut caller);
            let Some(chunks) = iovs(data, iov, n) else {
                return BADF;
            };
            let mut bytes = Vec::new();
            for (at, len) in chunks {
                let Some(c) = span(data, at, len) else {
                    return BADF;
                };
                bytes.extend_from_slice(c);
            }
            let ok = match (fd, &host.console) {
                (1 | 2, Some(console)) => {
                    console(fd, &bytes);
                    true
                }
                (1, _) => match &mut host.stdout {
                    Some(buf) => {
                        buf.extend_from_slice(&bytes);
                        true
                    }
                    None => {
                        let mut o = std::io::stdout().lock();
                        o.write_all(&bytes).and_then(|()| o.flush()).is_ok()
                    }
                },
                (2, _) => {
                    host.write_err(&bytes);
                    true
                }
                _ => match host.files.get_mut(&fd) {
                    Some(f) => f.write_all(&bytes).is_ok(),
                    None => return BADF,
                },
            };
            if !ok {
                return IO;
            }
            match A::put(data, nwritten.at(), bytes.len()) {
                Some(()) => SUCCESS,
                None => BADF,
            }
        },
    )?;

    linker.func_wrap(
        wasi,
        "fd_close",
        |mut caller: Caller<'_, Guest<X>>, fd: i32| -> i32 {
            if fd <= PREOPEN_FD {
                return SUCCESS;
            }
            let host = &mut caller.data_mut().wasi;
            match (host.files.remove(&fd), host.dirs.remove(&fd)) {
                (None, None) => BADF,
                (Some(f), _) => close(f).map_or_else(|e| errno(&e), |()| SUCCESS),
                _ => SUCCESS,
            }
        },
    )?;

    linker.func_wrap(wasi, "proc_exit", |code: i32| -> wasmtime::Result<()> {
        Err(wasmtime::Error::new(Exit(code)))
    })?;

    linker.func_wrap(
        wasi,
        "args_sizes_get",
        |mut caller: Caller<'_, Guest<X>>, count: A, size: A| -> i32 {
            let (data, host) = guest(&mut caller);
            sizes(data, &host.argv, count, size)
        },
    )?;
    linker.func_wrap(
        wasi,
        "args_get",
        |mut caller: Caller<'_, Guest<X>>, ptrs: A, buf: A| -> i32 {
            let (data, host) = guest(&mut caller);
            fill(data, &host.argv, ptrs, buf)
        },
    )?;
    linker.func_wrap(
        wasi,
        "environ_sizes_get",
        |mut caller: Caller<'_, Guest<X>>, count: A, size: A| -> i32 {
            let (data, host) = guest(&mut caller);
            sizes(data, &host.environ, count, size)
        },
    )?;
    linker.func_wrap(
        wasi,
        "environ_get",
        |mut caller: Caller<'_, Guest<X>>, ptrs: A, buf: A| -> i32 {
            let (data, host) = guest(&mut caller);
            fill(data, &host.environ, ptrs, buf)
        },
    )?;

    let Some(reach) = policy.ambient.clone() else {
        // `std/runtime` then hashes a map's keys from fixed words.
        linker.func_wrap(wasi, "random_get", |_: A, _: i32| -> i32 { IO })?;
        return Ok(());
    };

    linker.func_wrap(
        wasi,
        "fd_read",
        |mut caller: Caller<'_, Guest<X>>, fd: i32, iov: A, n: i32, nread: A| -> i32 {
            let (data, host) = guest(&mut caller);
            let Some(chunks) = iovs(data, iov, n) else {
                return BADF;
            };
            // One read into the first buffer with room, as a read syscall does;
            // the guest loops.
            let Some(&(at, len)) = chunks.iter().find(|(_, len)| *len > 0) else {
                return match A::put(data, nread.at(), 0) {
                    Some(()) => SUCCESS,
                    None => BADF,
                };
            };
            let Some(buf) = span_mut(data, at, len) else {
                return BADF;
            };
            let got = if fd == 0 && host.console.is_some() {
                Ok(0)
            } else if fd == 0 {
                std::io::stdin().lock().read(buf)
            } else {
                match host.files.get_mut(&fd) {
                    Some(f) => f.read(buf),
                    None => return BADF,
                }
            };
            match got {
                Ok(k) => match A::put(data, nread.at(), k) {
                    Some(()) => SUCCESS,
                    None => BADF,
                },
                Err(e) => errno(&e),
            }
        },
    )?;

    linker.func_wrap(
        wasi,
        "fd_readdir",
        |mut caller: Caller<'_, Guest<X>>,
         fd: i32,
         buf: A,
         buf_len: i32,
         cookie: i64,
         bufused: A|
         -> i32 {
            let (data, host) = guest(&mut caller);
            let Some(listed) = host.dirs.get(&fd) else {
                return BADF;
            };
            // Entries from the cookie on, each a `dirent` header (`d_next: u64,
            // d_ino: u64, d_namlen: u32, d_type: u8`, three bytes of padding)
            // then the name. The last is cut at the buffer's end, so the guest
            // asks again from that entry's predecessor.
            let mut bytes = Vec::new();
            for (i, (name, kind)) in listed.iter().enumerate().skip(cookie.max(0) as usize) {
                bytes.extend_from_slice(&(i as u64 + 1).to_le_bytes());
                bytes.extend_from_slice(&0u64.to_le_bytes());
                bytes.extend_from_slice(&(name.len() as u32).to_le_bytes());
                bytes.push(*kind);
                bytes.extend_from_slice(&[0, 0, 0]);
                bytes.extend_from_slice(name);
                if bytes.len() >= buf_len as usize {
                    break;
                }
            }
            bytes.truncate(buf_len as usize);
            let Some(slot) = span_mut(data, buf.at(), bytes.len()) else {
                return BADF;
            };
            slot.copy_from_slice(&bytes);
            match A::put(data, bufused.at(), bytes.len()) {
                Some(()) => SUCCESS,
                None => BADF,
            }
        },
    )?;

    linker.func_wrap(
        wasi,
        "fd_sync",
        |caller: Caller<'_, Guest<X>>, fd: i32| -> i32 {
            let host = &caller.data().wasi;
            match host.files.get(&fd) {
                Some(f) => match f.sync_all() {
                    Ok(()) => SUCCESS,
                    Err(e) => errno(&e),
                },
                None if host.dirs.contains_key(&fd) => SUCCESS,
                None => BADF,
            }
        },
    )?;

    let opens = reach.clone();
    linker.func_wrap(
        wasi,
        "path_open",
        move |mut caller: Caller<'_, Guest<X>>,
              dirfd: i32,
              _dirflags: i32,
              path: A,
              path_len: i32,
              oflags: i32,
              rights: i64,
              like: i64,
              fdflags: i32,
              out: A|
              -> i32 {
            let (data, host) = guest(&mut caller);
            let full = match at_path(data, &opens, dirfd, path, path_len, true) {
                Ok(p) => p,
                Err(e) => return e,
            };
            if oflags & OFLAGS_DIRECTORY != 0 {
                let entries = match std::fs::read_dir(&full) {
                    Ok(it) => it,
                    Err(e) => return errno(&e),
                };
                let mut listed = vec![
                    (b".".to_vec(), FILETYPE_DIRECTORY),
                    (b"..".to_vec(), FILETYPE_DIRECTORY),
                ];
                for e in entries {
                    let e = match e {
                        Ok(e) => e,
                        Err(e) => return errno(&e),
                    };
                    let kind = e.file_type().map_or(FILETYPE_UNKNOWN, filetype);
                    listed.push((
                        e.file_name().to_string_lossy().into_owned().into_bytes(),
                        kind,
                    ));
                }
                let fd = host.next_fd;
                host.next_fd += 1;
                host.dirs.insert(fd, listed);
                return match wr32(data, out.at(), fd as u32) {
                    Some(()) => SUCCESS,
                    None => BADF,
                };
            }
            // A directory opens to be flushed alone. Windows has no flush of one.
            let flushed = rights & (RIGHT_FD_READ | RIGHT_FD_WRITE) == 0;
            if cfg!(windows) && flushed && full.is_dir() {
                let fd = host.next_fd;
                host.next_fd += 1;
                host.dirs.insert(fd, Vec::new());
                return match wr32(data, out.at(), fd as u32) {
                    Some(()) => SUCCESS,
                    None => BADF,
                };
            }
            let mut opts = std::fs::OpenOptions::new();
            opts.read(flushed || rights & RIGHT_FD_READ != 0)
                .write(rights & RIGHT_FD_WRITE != 0)
                .append(fdflags & FDFLAGS_APPEND != 0)
                .create(oflags & OFLAGS_CREAT != 0)
                .create_new(oflags & OFLAGS_EXCL != 0)
                .truncate(oflags & OFLAGS_TRUNC != 0);
            let temp = oflags & OFLAGS_EXCL != 0;
            #[cfg(unix)]
            {
                use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                // `openLike` in std/runtime: the new file gets the mode of an open one.
                let like = (host.files.get(&(like as i32))).and_then(|f| f.metadata().ok());
                let usual = like.map_or(0o666, |m| m.permissions().mode() & 0o777);
                opts.mode(if temp { 0o600 } else { usual });
            }
            #[cfg(not(unix))]
            let _ = like;
            match opts.open(&full) {
                Ok(f) => {
                    if temp {
                        match f.try_clone() {
                            Ok(own) => host.temps.push((full.clone(), own)),
                            Err(e) => return errno(&e),
                        }
                    }
                    // A directory opens as a file on some hosts; the `wasmtime`
                    // CLI refuses it with EISDIR.
                    if !flushed && f.metadata().map(|m| m.is_dir()).unwrap_or(false) {
                        return ISDIR;
                    }
                    if let Some(opened) = &mut host.opened {
                        opened.push((full, rights & RIGHT_FD_WRITE != 0));
                    }
                    let fd = host.next_fd;
                    host.next_fd += 1;
                    host.files.insert(fd, f);
                    match wr32(data, out.at(), fd as u32) {
                        Some(()) => SUCCESS,
                        None => BADF,
                    }
                }
                Err(e) => errno(&e),
            }
        },
    )?;

    let renames = reach.clone();
    linker.func_wrap(
        wasi,
        "path_rename",
        move |mut caller: Caller<'_, Guest<X>>,
              old_fd: i32,
              old: A,
              old_len: i32,
              new_fd: i32,
              new: A,
              new_len: i32|
              -> i32 {
            let (data, host) = guest(&mut caller);
            let from = at_path(data, &renames, old_fd, old, old_len, false);
            let to = at_path(data, &renames, new_fd, new, new_len, false);
            match (from, to) {
                (Ok(from), Ok(to)) => {
                    let ready = match host.take_temp(&from) {
                        Some(temp) => temp_mode(&temp, &to),
                        None => Ok(()),
                    };
                    match ready.and_then(|()| std::fs::rename(from, to)) {
                        Ok(()) => SUCCESS,
                        Err(e) => errno(&e),
                    }
                }
                (Err(e), _) | (_, Err(e)) => e,
            }
        },
    )?;

    // The calls about one path. Each answers what `std::fs` does with the path
    // it names.
    type PathCall = fn(&Path) -> std::io::Result<()>;
    let calls: [(&str, PathCall); 3] = [
        ("path_create_directory", |p| std::fs::create_dir(p)),
        ("path_remove_directory", |p| std::fs::remove_dir(p)),
        ("path_unlink_file", |p| std::fs::remove_file(p)),
    ];
    for (name, call) in calls {
        let reach = reach.clone();
        linker.func_wrap(
            wasi,
            name,
            move |mut caller: Caller<'_, Guest<X>>, fd: i32, path: A, len: i32| -> i32 {
                let (data, host) = guest(&mut caller);
                let at = at_path(data, &reach, fd, path, len, false);
                let done = at.map(|p| {
                    drop(host.take_temp(&p));
                    call(&p)
                });
                match done {
                    Ok(Ok(())) => SUCCESS,
                    Ok(Err(e)) => errno(&e),
                    Err(e) => e,
                }
            },
        )?;
    }

    let stats = reach.clone();
    linker.func_wrap(
        wasi,
        "path_filestat_get",
        move |mut caller: Caller<'_, Guest<X>>,
              fd: i32,
              flags: i32,
              path: A,
              len: i32,
              out: A|
              -> i32 {
            let (data, _) = guest(&mut caller);
            let follow = flags & LOOKUP_SYMLINK_FOLLOW != 0;
            let full = match at_path(data, &stats, fd, path, len, follow) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let meta = match follow {
                true => std::fs::metadata(full),
                false => std::fs::symlink_metadata(full),
            };
            let m = match meta {
                Ok(m) => m,
                Err(e) => return errno(&e),
            };
            let nanos = |t: std::io::Result<std::time::SystemTime>| {
                t.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as u64)
            };
            // filestat { dev: u64, ino: u64, filetype: u8, nlink: u64, size: u64,
            // atim: u64, mtim: u64, ctim: u64 }. The device, the inode and the
            // change time are 0: `std::fs` names them on no common platform.
            let words = [
                0,
                0,
                u64::from(filetype(m.file_type())),
                1,
                m.len(),
                nanos(m.accessed()),
                nanos(m.modified()),
                0,
            ];
            for (i, w) in words.into_iter().enumerate() {
                if wr64(data, out.at() + i * 8, w).is_none() {
                    return BADF;
                }
            }
            SUCCESS
        },
    )?;

    linker.func_wrap(
        wasi,
        "fd_prestat_get",
        |mut caller: Caller<'_, Guest<X>>, fd: i32, buf: A| -> i32 {
            if fd != PREOPEN_FD {
                return BADF;
            }
            let (data, _) = guest(&mut caller);
            // prestat { tag: u8 = dir, pr_name_len: size_t }; the name is `.`.
            match (
                A::put(data, buf.at(), 0),
                A::put(data, buf.at() + A::BYTES, 1),
            ) {
                (Some(()), Some(())) => SUCCESS,
                _ => BADF,
            }
        },
    )?;

    linker.func_wrap(
        wasi,
        "clock_time_get",
        |mut caller: Caller<'_, Guest<X>>, id: i32, _precision: i64, out: A| -> i32 {
            let (data, host) = guest(&mut caller);
            let nanos = match id {
                // realtime
                0 => std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0),
                // monotonic, process_cputime, thread_cputime: one steady clock
                _ => host.started.elapsed().as_nanos() as u64,
            };
            match wr64(data, out.at(), nanos) {
                Some(()) => SUCCESS,
                None => BADF,
            }
        },
    )?;

    linker.func_wrap(
        wasi,
        "random_get",
        |mut caller: Caller<'_, Guest<X>>, buf: A, len: i32| -> i32 {
            let (data, _) = guest(&mut caller);
            let Some(slot) = span_mut(data, buf.at(), len as usize) else {
                return BADF;
            };
            if os_random(slot) {
                SUCCESS
            } else {
                IO
            }
        },
    )?;
    Ok(())
}

/// Answers `args_sizes_get` and `environ_sizes_get`: the string count, and
/// their bytes with terminators.
fn sizes<A: Address>(data: &mut [u8], strings: &[Vec<u8>], count: A, size: A) -> i32 {
    let bytes: usize = strings.iter().map(Vec::len).sum();
    match (
        A::put(data, count.at(), strings.len()),
        A::put(data, size.at(), bytes),
    ) {
        (Some(()), Some(())) => SUCCESS,
        _ => BADF,
    }
}

/// Answers `args_get` and `environ_get`: the strings end to end at `buf`, and
/// a pointer to each at `ptrs`.
fn fill<A: Address>(data: &mut [u8], strings: &[Vec<u8>], ptrs: A, buf: A) -> i32 {
    let mut at = buf.at();
    for (i, s) in strings.iter().enumerate() {
        let Some(slot) = span_mut(data, at, s.len()) else {
            return BADF;
        };
        slot.copy_from_slice(s);
        if A::put(data, ptrs.at() + i * A::BYTES, at).is_none() {
            return BADF;
        }
        at += s.len();
    }
    SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use vyrn_codegen::wasm::ValType;
    use vyrn_frontend::loader::RtWord;

    /// The calls `policy` links for a module whose addresses are `A`, with their signatures.
    fn linked<A: Address>(policy: &Policy) -> BTreeMap<String, (Vec<ValType>, Vec<ValType>)> {
        let engine = wasmtime::Engine::default();
        let mut linker = Linker::new(&engine);
        link::<(), A>(&mut linker, policy).expect("link");
        let guest = Guest {
            wasi: Wasi::new(policy, &[]),
            gen: GenState::default(),
            x: (),
        };
        let mut store = Store::new(&engine, guest);
        let enc = |t: wasmtime::ValType| match t {
            wasmtime::ValType::I32 => ValType::I32,
            wasmtime::ValType::I64 => ValType::I64,
            t => panic!("no WASI call takes {t}"),
        };
        let defs: Vec<_> = linker
            .iter(&mut store)
            .map(|(_, name, e)| (name.to_string(), e))
            .collect();
        defs.into_iter()
            .map(|(name, e)| {
                let ty = e.ty(&store).unwrap_func().clone();
                let sig = (
                    ty.params().map(enc).collect(),
                    ty.results().map(enc).collect(),
                );
                (name, sig)
            })
            .collect()
    }

    fn declared(
        only: Option<&[&str]>,
        address: ValType,
    ) -> BTreeMap<String, (Vec<ValType>, Vec<ValType>)> {
        let types = |words: &[RtWord]| -> Vec<ValType> {
            (words.iter())
                .map(|w| match w {
                    RtWord::I32 => ValType::I32,
                    RtWord::I64 => ValType::I64,
                    RtWord::Addr => address,
                })
                .collect()
        };
        vyrn_codegen::WASI_IMPORTS
            .iter()
            .filter(|(n, _, _)| only.is_none_or(|o| o.contains(n)))
            .map(|(n, p, r)| (n.to_string(), (types(p), types(r))))
            .collect()
    }

    /// With an ambient root the host defines each `WASI_IMPORTS` call once, with
    /// its signature, and no other. A module importing anything else traps at
    /// the call.
    #[test]
    fn a_program_gets_exactly_the_declared_wasi_calls() {
        let program = Policy {
            ambient: Some(Reach::default()),
            capture_stdout: false,
            capture_stderr: false,
            fuel: None,
            env: Vec::new(),
            log_opens: false,
            console: None,
        };
        assert_eq!(linked::<i32>(&program), declared(None, ValType::I32));
        assert_eq!(linked::<i64>(&program), declared(None, ValType::I64));
    }

    /// A generator's calls read nothing of this process. A call added to the
    /// run host lands outside this list and fails here before it can reach a
    /// generator.
    #[test]
    fn a_generator_gets_no_call_that_reads_the_process() {
        let gen = &[
            "fd_write",
            "fd_close",
            "proc_exit",
            "random_get",
            "args_sizes_get",
            "args_get",
            "environ_sizes_get",
            "environ_get",
        ];
        let policy = Policy::generator(7);
        assert_eq!(linked::<i32>(&policy), declared(Some(gen), ValType::I32));
        assert_eq!(linked::<i64>(&policy), declared(Some(gen), ValType::I64));
    }

    #[test]
    fn a_generator_sees_no_environment_and_writes_nothing_through() {
        assert!(
            std::env::vars_os().next().is_some(),
            "the test process has an environment"
        );
        let policy = Policy::generator(7);
        let wasi = Wasi::new(&policy, &["gen".to_string()]);
        assert!(wasi.environ.is_empty());
        assert_eq!(wasi.argv, vec![b"gen\0".to_vec()]);
        assert_eq!(
            (wasi.stdout, wasi.stderr),
            (Some(Vec::new()), Some(Vec::new()))
        );
        assert!(policy.ambient.is_none() && policy.fuel == Some(7));
    }
}
