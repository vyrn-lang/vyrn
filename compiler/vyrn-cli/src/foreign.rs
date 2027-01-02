//! The libraries of other languages a program calls. A module of `std/foreign` says how each is
//! built ([`with_built`]) and this file runs its steps. A native build links the objects;
//! `vyrn run` links them into a shared library and loads it.
//!
//! Every object is built once under `~/.vyrn/cache/foreign/<key>/`. Its `.hash`
//! hashes each file the tool read for it, so a changed header, the system's
//! included, builds it again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use vyrn_codegen::foreign::{self as section, Built, Row, Step};
use vyrn_frontend::ast::Expr;
use vyrn_frontend::foreign::spoken;
use vyrn_frontend::hash::sha256_hex;
use vyrn_frontend::manifest::{self, Library};

/// What `read` makes of the custom section `name` of `bytes`; empty for a module without it.
fn read<T>(bytes: &[u8], name: &str, read: fn(&str) -> Option<Vec<T>>) -> Result<Vec<T>, String> {
    match crate::wasmrun::custom_section(bytes, name) {
        None => Ok(Vec::new()),
        Some(text) => {
            read(&text).ok_or_else(|| format!("the module's `{name}` section is malformed"))
        }
    }
}

/// The functions of other languages that the module `bytes` calls.
pub fn rows(bytes: &[u8]) -> Result<Vec<Row>, String> {
    read(bytes, section::SECTION, section::rows)
}

/// How the libraries of the module `bytes` are built, if [`with_built`] says so in it.
pub fn built(bytes: &[u8]) -> Result<Vec<Built>, String> {
    read(bytes, section::BUILT, section::built)
}

/// The module `bytes` of the program with the root file `root`, with a section that says how each
/// library it calls is built. `own` are the libraries of its project, and `ask` runs the module
/// that builds one. Without `all`, a module that calls only what `vyrn` holds stays as it is.
pub fn with_built(
    mut bytes: Vec<u8>,
    (root, own): (&str, &[Library]),
    all: bool,
    ask: impl Fn(&Library, &Expr) -> Result<String, String>,
) -> Result<Vec<u8>, String> {
    let rows = rows(&bytes)?;
    if rows.iter().all(|r| !all && is_built_in(r)) || !built(&bytes)?.is_empty() {
        return Ok(bytes);
    }
    let std = manifest::std_libraries()?;
    // std's library and the project's may have one name, so each is built for its own rows.
    let of = |r: &'_ Row| (r.library.clone(), of_std(r));
    let mut names: Vec<(String, bool)> = rows.iter().map(of).collect();
    names.sort_unstable();
    names.dedup();
    let mut payload = String::new();
    for key in names {
        let name = key.0.as_str();
        // A root file that is a module of std has no module in its rows. The loader lets std
        // alone name a library the project does not.
        let own = if key.1 { &[][..] } else { own };
        let lib = (own.iter().chain(&std))
            .find(|l| l.name == name)
            .ok_or_else(|| format!("vyrn.json names no library `{name}`"))?;
        let calls: Vec<(usize, &Row)> = (rows.iter().enumerate())
            .filter(|(_, r)| of(r) == key)
            .collect();
        let refused = |why| format!("library `{name}`: {why}");
        let answer = ask(lib, &section::library_expr(lib, &calls, root)).map_err(refused)?;
        payload.push_str(&section::built_part(name, &answer).map_err(refused)?);
    }
    vyrn_codegen::wasm::add_section(&mut bytes, section::BUILT, payload.as_bytes());
    Ok(bytes)
}

/// What a program's libraries link as: their objects, then the linker's arguments.
#[derive(Debug, Default)]
pub struct Objects {
    pub paths: Vec<PathBuf>,
    pub link: Vec<String>,
}

/// Builds `libraries`.
pub fn build(libraries: &[Built]) -> Result<Objects, String> {
    let mut out = Objects::default();
    for lib in libraries {
        for step in &lib.steps {
            let tool = Tool::find(&step.tool)?;
            out.paths.push(tool.object(&lib.library, step)?);
        }
        for arg in &lib.link {
            if !out.link.contains(arg) {
                out.link.push(arg.clone());
            }
        }
    }
    Ok(out)
}

/// The words of a step that stand for files, as `std/foreign` says.
const OUTPUT: &str = "$out";
const INPUT: &str = "$in";
const USED: &str = "$used";

/// The program a step runs, and where what it writes stays.
struct Tool {
    exe: PathBuf,
    dir: PathBuf,
}

impl Tool {
    fn find(name: &str) -> Result<Tool, String> {
        // clang is the one `vyrn build` runs.
        let (exe, version) = match name {
            "clang" => match vyrn_codegen::toolchain::clang_from() {
                Some((exe, version, _)) => (exe, version),
                None => {
                    return Err(
                        "could not find `clang`, which a program that calls C needs. Install \
                         LLVM and put clang on PATH, or set the CLANG environment variable to its \
                         full path."
                            .to_string(),
                    )
                }
            },
            name => (PathBuf::from(name), name.to_string()),
        };
        let root = manifest::cache_dir().join("foreign");
        let dir = manifest::marked_dir(&root, &sha256_hex(version.as_bytes()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(Tool { exe, dir })
    }

    /// A run of the tool for the library `of`. Each object fits the macOS that `vyrn` itself
    /// runs on, and clang, rustc and cargo all read which one from here.
    fn run(&self, args: &[String], of: &str) -> Result<(), String> {
        let mut c = Command::new(&self.exe);
        c.args(args);
        if cfg!(target_os = "macos") {
            c.env("MACOSX_DEPLOYMENT_TARGET", env!("VYRN_MACOS_MIN"));
        }
        let tool = self.exe.file_stem().unwrap_or_default().to_string_lossy();
        let out = (c.output()).map_err(|e| format!("{of}: failed to run {tool}: {e}"))?;
        let said = String::from_utf8_lossy(&out.stderr);
        match out.status.success() {
            true => {
                eprint!("{said}");
                Ok(())
            }
            false => Err(format!("{of}: {tool} refused it\n{}", said.trim_end())),
        }
    }

    /// What `step`, one of the library `of`'s, writes.
    fn object(&self, of: &str, step: &Step) -> Result<PathBuf, String> {
        let key = [&step.args.join("\n"), step.kind.as_str(), &step.text].join("\0");
        let stem = sha256_hex(key.as_bytes());
        let [object, deps, sum] = ["o", "d", "hash"].map(|x| self.dir.join(format!("{stem}.{x}")));
        if std::fs::read_to_string(&sum).is_ok_and(|s| Some(s) == read_sum(&deps, &object)) {
            return Ok(object);
        }
        let fresh = manifest::stage_beside(&object);
        let input = self.dir.join(format!("{stem}.{}", step.kind));
        if step.args.iter().any(|a| a == INPUT) {
            manifest::write_whole(&input, step.text.as_bytes())
                .map_err(|e| format!("cannot write {}: {e}", input.display()))?;
        }
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let args: Vec<String> = (step.args.iter())
            .map(|a| match a.as_str() {
                OUTPUT => path(&fresh),
                INPUT => path(&input),
                USED => path(&deps),
                _ => a.clone(),
            })
            .collect();
        self.run(&args, &format!("library `{of}`"))?;
        std::fs::rename(&fresh, &object)
            .map_err(|e| format!("cannot write {}: {e}", object.display()))?;
        if let Some(s) = read_sum(&deps, &object) {
            // A sum that does not land costs the next build its step.
            let _ = manifest::write_whole(&sum, s.as_bytes());
        }
        Ok(object)
    }

    /// The shared library of `objects`, which this tool, clang, links.
    fn shared(&self, objects: &Objects) -> Result<PathBuf, String> {
        let mut key = objects.link.join("\n");
        for o in &objects.paths {
            let bytes =
                std::fs::read(o).map_err(|e| format!("cannot read {}: {e}", o.display()))?;
            key.push_str(&sha256_hex(&bytes));
        }
        // A function of the library is its own, also if it has the name of one that `vyrn`
        // links, such as libc's `times`.
        let flags: &[&str] = match () {
            _ if cfg!(windows) => &["-shared"],
            _ if cfg!(target_os = "macos") => &["-shared", "-pthread"],
            _ => &["-shared", "-pthread", "-Wl,-Bsymbolic"],
        };
        key.push_str(&flags.concat());
        let ext = match () {
            _ if cfg!(windows) => "dll",
            _ if cfg!(target_os = "macos") => "dylib",
            _ => "so",
        };
        let path = (self.dir).join(format!("{}.{ext}", sha256_hex(key.as_bytes())));
        if path.exists() {
            return Ok(path);
        }
        let fresh = manifest::stage_beside(&path);
        let text = |p: &PathBuf| p.to_string_lossy().into_owned();
        let mut args: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
        args.extend(objects.paths.iter().map(text));
        args.extend(objects.link.iter().cloned());
        args.extend(["-o".into(), text(&fresh)]);
        self.run(&args, "the program's libraries")?;
        match std::fs::rename(&fresh, &path) {
            Ok(()) => Ok(path),
            // A peer placed it and holds it open.
            Err(_) if path.exists() => Ok(path),
            Err(e) => Err(format!("cannot write {}: {e}", path.display())),
        }
    }
}

/// The hash of the object and of every file the dependency file `deps` lists.
fn read_sum(deps: &Path, object: &Path) -> Option<String> {
    let mut sum = sha256_hex(&std::fs::read(object).ok()?);
    let text = std::fs::read_to_string(deps).ok()?;
    let (_, files) = text.split_once("o:")?;
    // One path per word, a space in it escaped, a line's end after `\`.
    let files = files.replace("\\\r\n", " ").replace("\\\n", " ");
    for f in files.replace("\\ ", "\0").split_whitespace() {
        let f = f.replace('\0', " ").replace("$$", "$");
        sum.push('\n');
        sum.push_str(&sha256_hex(&std::fs::read(f).ok()?));
    }
    Some(sum)
}

/// A function of the shape `vyrn_codegen::foreign` says.
type Call = unsafe extern "C" fn(*mut u8, *mut u64) -> *const std::ffi::c_char;

/// A program's libraries, loaded for the process's life.
pub struct Loaded {
    calls: Vec<Call>,
    /// What keeps two threads out of the library of each.
    locks: Vec<&'static Mutex<()>>,
}

extern "C" {
    fn vyrn_gpu_work(work: *const i64, words: i32) -> i32;
}

/// The functions `vyrn` holds, by library and name, which `build.rs` compiled from the file a
/// native build compiles. A program that calls no other runs with no other tool.
const BUILT_IN: &[(&str, &str, Call)] = &[("gpu", "vyrn_gpu_work", work)];

/// `vyrn_gpu_work` in that shape.
unsafe extern "C" fn work(memory: *mut u8, slots: *mut u64) -> *const std::ffi::c_char {
    // SAFETY: the emitter passed the address and the length of an array of `memory`.
    unsafe {
        let at = memory.add(*slots as usize).cast_const().cast();
        *slots = vyrn_gpu_work(at, *slots.add(1) as i32) as u32 as u64;
    }
    std::ptr::null()
}

/// Calls the function of a library that `request` holds the address of, with the two arguments
/// after it, and returns once it did, as `wasi_foreign.c` does for a native program.
pub fn wait(request: &[u8]) {
    let word = |k: usize| {
        request
            .get(8 * k..8 * k + 8)
            .map(|b| b.try_into().expect("8 bytes"))
    };
    let (Some(f), Some(of), Some(number)) = (word(0), word(1), word(2)) else {
        return;
    };
    let address = |b| u64::from_ne_bytes(b) as usize as *const std::ffi::c_void;
    // SAFETY: std alone calls `hostForeign`, with what a library of it answered: a function of
    // this shape, which any thread may call, and its arguments.
    unsafe {
        let f: unsafe extern "C" fn(*const std::ffi::c_void, u64) = std::mem::transmute(address(f));
        f(address(of), u64::from_ne_bytes(number));
    }
}

/// The function of [`BUILT_IN`] that `r` calls, if any.
fn built_in(r: &Row) -> Option<Call> {
    let name = spoken(&r.import);
    (BUILT_IN.iter())
        .find(|(library, f, _)| r.library == *library && name == *f && of_std(r))
        .map(|(.., call)| *call)
}

/// Whether `vyrn` and the host of a quick build hold the function that `r` calls.
pub fn is_built_in(r: &Row) -> bool {
    built_in(r).is_some()
}

/// Whether a module of std declares `r`.
fn of_std(r: &Row) -> bool {
    manifest::std_root().is_some_and(|root| {
        (r.module.strip_prefix(root.as_str())).is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The instances of a program run on several threads, and nothing says that a
/// library may: one at a time is in the library `name`.
fn lock_of(name: &str) -> &'static Mutex<()> {
    static LOCKS: Mutex<BTreeMap<String, &'static Mutex<()>>> = Mutex::new(BTreeMap::new());
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    (locks.entry(name.to_string())).or_insert_with(|| Box::leak(Box::default()))
}

impl Loaded {
    /// Builds and loads `libraries`, which hold the functions of `rows`.
    pub fn open(rows: &[Row], libraries: &[Built]) -> Result<Loaded, String> {
        let locks = rows.iter().map(|r| lock_of(&r.library)).collect();
        let held: Vec<Option<Call>> = rows.iter().map(built_in).collect();
        if let Some(calls) = held.iter().copied().collect() {
            return Ok(Loaded { calls, locks });
        }
        let path = Tool::find("clang")?.shared(&build(libraries)?)?;
        let lib = system::open(&path)?;
        let calls = (held.into_iter().enumerate())
            .map(|(k, held)| {
                if let Some(call) = held {
                    return Ok(call);
                }
                let name = section::symbol(k);
                let at = system::symbol(lib, &name)
                    .ok_or_else(|| format!("{} holds no {name}", path.display()))?;
                // SAFETY: the module that builds the library wrote the function under this name.
                Ok(unsafe { std::mem::transmute::<*mut std::ffi::c_void, Call>(at) })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Loaded { calls, locks })
    }

    /// Calls function `k` on the module's `memory`: `slots` holds its arguments,
    /// then its result first. `Err` says why the call cannot be made.
    pub fn call(&self, k: usize, memory: &mut [u8], slots: &mut [u64]) -> Result<(), String> {
        let _one = self.locks[k].lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: the emitter passed each address with the length its block
        // has, and the function reads as many slots as the import has values.
        // What the library does past that is what its declaration trusts.
        let said = unsafe { self.calls[k](memory.as_mut_ptr(), slots.as_mut_ptr()) };
        match said.is_null() {
            true => Ok(()),
            // SAFETY: a text that stays, as `std/foreign` asks.
            false => Err(unsafe { std::ffi::CStr::from_ptr(said) }
                .to_string_lossy()
                .into_owned()),
        }
    }
}

/// The system's loader.
#[cfg(unix)]
mod system {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    extern "C" {
        fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }
    /// The same value on Linux and macOS.
    const RTLD_NOW: c_int = 2;

    pub fn open(path: &std::path::Path) -> Result<*mut c_void, String> {
        let c = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: `c` is a path of this process's own cache, and `dlerror`
        // answers a string or NULL.
        unsafe {
            let lib = dlopen(c.as_ptr(), RTLD_NOW);
            if !lib.is_null() {
                return Ok(lib);
            }
            let why = dlerror();
            Err(match why.is_null() {
                true => format!("cannot load {}", path.display()),
                false => CStr::from_ptr(why).to_string_lossy().into_owned(),
            })
        }
    }

    pub fn symbol(lib: *mut c_void, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        // SAFETY: `lib` is open for the process's life.
        let at = unsafe { dlsym(lib, c.as_ptr()) };
        (!at.is_null()).then_some(at)
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::{c_char, c_void, CString};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(path: *const u16) -> *mut c_void;
        fn GetProcAddress(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    pub fn open(path: &std::path::Path) -> Result<*mut c_void, String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide` ends in a NUL.
        let lib = unsafe { LoadLibraryW(wide.as_ptr()) };
        match lib.is_null() {
            false => Ok(lib),
            true => Err(format!(
                "cannot load {}: {}",
                path.display(),
                std::io::Error::last_os_error()
            )),
        }
    }

    pub fn symbol(lib: *mut c_void, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        // SAFETY: `lib` is open for the process's life.
        let at = unsafe { GetProcAddress(lib, c.as_ptr()) };
        (!at.is_null()).then_some(at)
    }
}
