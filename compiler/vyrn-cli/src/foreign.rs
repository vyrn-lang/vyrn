//! The libraries of other languages a program calls. A module of `std/foreign` says how each is
//! built ([`with_built`]) and this file runs its steps. A native build links the objects;
//! `vyrn run` links them into a shared library and loads it.
//!
//! Every object is built once under `~/.vyrn/cache/foreign/<key>/`. Its `.hash`
//! hashes each file the tool read for it, so a changed header, the system's
//! included, builds it again.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use vyrn_codegen::foreign::{self as section, Built, Row, Step};
use vyrn_frontend::ast::{Expr, Program};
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

/// What the libraries of a module are built for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// `vyrn run`, which loads them.
    Load,
    /// A program behind a host of `vyrn`'s, which has what `vyrn` holds itself.
    Link,
    /// A program that clang builds, with every library.
    Clang,
    /// A WebAssembly module, which holds the libraries it can ([`joined`]).
    Module,
}

/// The module `bytes` of the program with the root file `root`, with a section that says how each
/// library it calls is built. `program` is what it was compiled from. `own` are the libraries of
/// its project, in the folder `project`, and `ask` runs the module that builds one.
pub fn with_built(
    mut bytes: Vec<u8>,
    program: &Program,
    (root, project, own): (&str, &str, &[Library]),
    use_: Use,
    ask: impl Fn(&Library, &Expr) -> Result<String, String>,
) -> Result<Vec<u8>, String> {
    let rows = rows(&bytes)?;
    let wanted = |r: &&Row| match use_ {
        Use::Clang => true,
        // A library in the module brings what `vyrn` holds.
        Use::Module => r.library != vyrn_frontend::foreign::HOST,
        _ => !is_built_in(r),
    };
    let host = match use_ {
        Use::Module => WASM,
        _ => std::env::consts::OS,
    };
    if !rows.iter().any(|r| wanted(&r)) || !built(&bytes)?.is_empty() {
        return Ok(bytes);
    }
    let std = manifest::std_libraries()?;
    // std's library and the project's may have one name, so each is built for its own rows.
    let of = |r: &'_ Row| (r.library.clone(), of_std(&r.module));
    let mut names: Vec<(String, bool)> = rows.iter().filter(wanted).map(of).collect();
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
            .ok_or_else(|| format!("vyrn.von names no library `{name}`"))?;
        let calls: Vec<(usize, &Row)> = (rows.iter().enumerate())
            .filter(|(_, r)| wanted(r) && of(r) == key)
            .collect();
        let refused = |why| format!("library `{name}`: {why}");
        let records = section::records(&lib.name, program, |module| of_std(module) == key.1);
        let lit = &section::library_expr(
            lib,
            &calls,
            &records,
            (root, project),
            (host, use_ == Use::Load),
        );
        let answer = ask(lib, lit).map_err(refused)?;
        payload.push_str(&section::built_part(name, &answer).map_err(refused)?);
    }
    vyrn_codegen::wasm::add_section(&mut bytes, section::BUILT, payload.as_bytes());
    Ok(bytes)
}

/// What `ForeignLibrary.host` is for a WebAssembly module.
const WASM: &str = "wasm";

/// The module `bytes` with each library in it that its section says how to build. One with no step
/// has its functions in JavaScript, and `None` says that all are such.
pub fn joined(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    use vyrn_codegen::join;
    let rows = rows(bytes)?;
    let libraries = built(bytes)?;
    let mut out: Option<Vec<u8>> = None;
    for lib in &libraries {
        let calls: Vec<(String, String)> = (rows.iter().enumerate())
            .filter(|(_, r)| r.library == lib.library)
            .map(|(k, r)| (r.import.clone(), section::symbol(k)))
            .collect();
        for step in &lib.steps {
            let program = out.as_deref().unwrap_or(bytes);
            let place = join::place(program)?;
            let mut step = step.clone();
            for a in &mut step.args {
                *a = (a.replace(DATA, &place.data.to_string()))
                    .replace(TABLE, &place.table.to_string());
            }
            let path = Tool::find(&step.tool)?.object(&lib.library, &step)?;
            let module =
                std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let library = join::Library {
                name: &lib.library,
                module: &module,
                calls: &calls,
            };
            let whole = join::joined(program, &library)
                .map_err(|why| format!("library `{}`: {why}", lib.library))?;
            out = Some(whole);
        }
    }
    Ok(out)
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

/// What stands for a path in the arguments of a step, as `std/foreign` says.
const OUTPUT: &str = "<<out>>";
const INPUT: &str = "<<in>>";
const USED: &str = "<<used>>";
const SHARED: &str = "<<shared>>";
const DATA: &str = "<<data>>";
const TABLE: &str = "<<table>>";

/// Whether a step may not use the network, which `vyrn` says once.
pub static OFFLINE: AtomicBool = AtomicBool::new(false);

/// The program a step runs, and where what it writes stays.
struct Tool {
    exe: PathBuf,
    dir: PathBuf,
}

impl Tool {
    fn find(name: &str) -> Result<Tool, String> {
        let (exe, version) = match name {
            // clang is the one `vyrn build` runs.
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
        Tool::at(exe, &version)
    }

    /// What links a program's libraries: clang, or the machine's own compiler of C, which every
    /// Rust has too.
    fn linker() -> Result<Tool, String> {
        if let Some((exe, version, _)) = vyrn_codegen::toolchain::clang_from() {
            return Tool::at(exe, &version);
        }
        for name in ["cc", "gcc"] {
            if let Ok(out) = Command::new(name).arg("--version").output() {
                return Tool::at(name.into(), &String::from_utf8_lossy(&out.stdout));
            }
        }
        Err(
            "could not find `clang` or `cc`, which links a program with a library of another \
             language. Install LLVM and put clang on PATH, or set the CLANG environment variable \
             to its full path."
                .to_string(),
        )
    }

    fn at(exe: PathBuf, version: &str) -> Result<Tool, String> {
        let root = manifest::cache_dir().join("foreign");
        let dir = manifest::marked_dir(&root, &sha256_hex(version.as_bytes()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(Tool { exe, dir })
    }

    /// A run of the tool for the library `of`. Each object fits the macOS that `vyrn` itself
    /// runs on, and clang, rustc and cargo all read which one from here. It starts in `dir`, if
    /// that is one, and what it says of `files` is said of the lines they were written for.
    fn run(
        &self,
        args: &[String],
        of: &str,
        dir: Option<&Path>,
        files: &[(String, String)],
    ) -> Result<(), String> {
        let mut c = Command::new(&self.exe);
        c.args(args);
        if cfg!(target_os = "macos") {
            c.env("MACOSX_DEPLOYMENT_TARGET", env!("VYRN_MACOS_MIN"));
        }
        let tool = self.exe.file_stem().unwrap_or_default().to_string_lossy();
        if let Some(dir) = dir {
            c.current_dir(dir);
        }
        let out = (c.output()).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("{of}: `{tool}` builds it and is not installed, or not on PATH")
            }
            _ => format!("{of}: failed to run {tool}: {e}"),
        })?;
        let said = placed(&String::from_utf8_lossy(&out.stderr), files);
        match out.status.success() {
            true => {
                eprint!("{said}");
                Ok(())
            }
            false => {
                // Microsoft's linker says why on its standard output.
                let more = String::from_utf8_lossy(&out.stdout);
                let said = format!("{more}{said}");
                Err(format!("{of}: {tool} refused it\n{}", said.trim_end()))
            }
        }
    }

    /// What `step`, one of the library `of`'s, writes.
    fn object(&self, of: &str, step: &Step) -> Result<PathBuf, String> {
        let pairs = |of: &[(String, String)]| {
            let words = of.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]);
            words.collect::<Vec<_>>().join("\0")
        };
        let key = [step.args.join("\0"), pairs(&step.files), pairs(&step.kept)].join("\0\0");
        let stem = sha256_hex(key.as_bytes());
        let [object, deps, sum] = ["o", "d", "hash"].map(|x| self.dir.join(format!("{stem}.{x}")));
        let input = self.dir.join(&stem);
        let read_sum = || read_sum(&input, &deps, &object, &step.kept);
        if std::fs::read_to_string(&sum).is_ok_and(|s| Some(s) == read_sum()) {
            return Ok(object);
        }
        let fresh = manifest::stage_beside(&object);
        let cannot = |p: &Path, e| format!("cannot write {}: {e}", p.display());
        for (name, text) in &step.files {
            let path = input.join(name);
            let dir = path.parent().unwrap_or(&input);
            (std::fs::create_dir_all(dir))
                .and_then(|()| manifest::write_whole(&path, text.as_bytes()))
                .map_err(|e| cannot(&path, e))?;
        }
        for (name, kept) in &step.kept {
            if let Ok(bytes) = std::fs::read(kept) {
                let path = input.join(name);
                manifest::write_whole(&path, &bytes).map_err(|e| cannot(&path, e))?;
            }
        }
        let paths = [
            (OUTPUT, &fresh),
            (INPUT, &input),
            (USED, &deps),
            (SHARED, &self.dir.join("shared")),
        ]
        .map(|(word, path)| (word, path.to_string_lossy().into_owned()));
        let offline = (step.offline.iter()).filter(|_| OFFLINE.load(Ordering::Relaxed));
        let args: Vec<String> = (step.args.iter().chain(offline))
            .map(|a| {
                (paths.iter()).fold(a.clone(), |a, (word, path)| match a.contains(word) {
                    true => a.replace(word, path),
                    false => a,
                })
            })
            .collect();
        let dir = (!step.files.is_empty()).then_some(input.as_path());
        let ran = self.run(&args, &format!("library `{of}`"), dir, &step.files);
        ran.map_err(|why| {
            let advice = step.advice.iter().find(|(says, _)| why.contains(says));
            advice.map_or(why.clone(), |(_, answer)| format!("{why}\nhelp: {answer}"))
        })?;
        for (name, kept) in &step.kept {
            let (path, kept) = (input.join(name), Path::new(kept));
            let bytes =
                std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if std::fs::read(kept).ok().as_ref() != Some(&bytes) {
                manifest::write_whole(kept, &bytes).map_err(|e| cannot(kept, e))?;
            }
        }
        std::fs::rename(&fresh, &object).map_err(|e| cannot(&object, e))?;
        if let Some(s) = read_sum() {
            // A sum that does not land costs the next build its step.
            let _ = manifest::write_whole(&sum, s.as_bytes());
        }
        Ok(object)
    }

    /// The file that `first` and `objects` link as, in which the functions `names` have their
    /// names: a library to load if `shared`, and otherwise an executable.
    fn linked(
        &self,
        first: &[PathBuf],
        objects: &Objects,
        names: &[String],
        shared: bool,
    ) -> Result<PathBuf, String> {
        let mut key = objects.link.join("\n");
        // The name of one of `first` tells its content.
        for o in first {
            key.push_str(&o.to_string_lossy());
        }
        for o in &objects.paths {
            let bytes =
                std::fs::read(o).map_err(|e| format!("cannot read {}: {e}", o.display()))?;
            key.push_str(&sha256_hex(&bytes));
        }
        // A function of the library is its own, also if it has the name of one that `vyrn`
        // links, such as libc's `times`.
        let flags: &[&str] = match shared {
            // Objects in a static library alone do not tell the linker which machine they are for.
            true if cfg!(all(windows, target_arch = "aarch64")) => {
                &["-shared", "-Wl,/MACHINE:ARM64"]
            }
            true if cfg!(windows) => &["-shared"],
            true if cfg!(target_os = "macos") => &["-shared", "-pthread"],
            true => &["-shared", "-pthread", "-Wl,-Bsymbolic"],
            false if cfg!(windows) => &["-Wl,/Brepro", "-Wl,/NOIMPLIB"],
            false if cfg!(target_os = "macos") => &["-pthread"],
            // The program behind it finds each function by its name.
            false => &["-pie", "-pthread", "-Wl,--strip-debug"],
        };
        // A static library gives only what is asked of it.
        let asked = |f: &String| match () {
            _ if cfg!(windows) => format!("-Wl,/EXPORT:{f}"),
            _ if cfg!(target_os = "macos") => format!("-Wl,-u,_{f}"),
            _ => format!("-Wl,-u,{f}"),
        };
        let mut args: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
        args.extend(names.iter().map(asked));
        key.push_str(&args.concat());
        let ext = match shared {
            false => "host",
            true if cfg!(windows) => "dll",
            true if cfg!(target_os = "macos") => "dylib",
            true => "so",
        };
        let path = (self.dir).join(format!("{}.{ext}", sha256_hex(key.as_bytes())));
        if path.exists() {
            return Ok(path);
        }
        let fresh = manifest::stage_beside(&path);
        let text = |p: &PathBuf| p.to_string_lossy().into_owned();
        args.extend(first.iter().chain(&objects.paths).map(text));
        args.extend(objects.link.iter().cloned());
        args.extend(["-o".into(), text(&fresh)]);
        self.run(&args, "the program's libraries", None, &[])?;
        match std::fs::rename(&fresh, &path) {
            Ok(()) => Ok(path),
            // A peer placed it and holds it open.
            Err(_) if path.exists() => Ok(path),
            Err(e) => Err(format!("cannot write {}: {e}", path.display())),
        }
    }
}

/// The name of the function that a native program calls for row `k` of `rows`; `None` if its host
/// holds the function.
pub fn linked_symbol(rows: &[Row], import: &str) -> Option<String> {
    let k = rows.iter().position(|r| r.import == import)?;
    (!is_built_in(&rows[k])).then(|| section::symbol(k))
}

/// The host of a program with the `libraries` in it. Its own objects are
/// `parts`, each a name that tells its content and the bytes, and `system` is what they link.
/// `calls` are the functions in it that the program calls.
pub fn host(
    parts: &[(String, &[u8])],
    system: Vec<String>,
    libraries: &[Built],
    calls: Vec<String>,
) -> Result<Vec<u8>, String> {
    let linker = Tool::linker()?;
    let mut first = Vec::new();
    for (name, bytes) in parts {
        let path = linker.dir.join(name);
        if std::fs::metadata(&path).map_or(true, |m| m.len() != bytes.len() as u64) {
            (manifest::write_whole(&path, bytes))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        first.push(path);
    }
    let mut all = build(libraries)?;
    all.link.extend(system);
    let path = linker.linked(&first, &all, &calls, false)?;
    std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// What starts a line of a written file that says which line of the program the lines after it
/// were written for, as `std/foreign` does.
const WRITTEN_FOR: &str = "//@ ";

/// `said`, a tool's words, with each place in one of `files` given as the place it was written for.
fn placed(said: &str, files: &[(String, String)]) -> String {
    let mut out = said.to_string();
    for (name, text) in files.iter().filter(|(_, text)| text.contains(WRITTEN_FOR)) {
        // As a tool of this system writes the path.
        let name = name.replace('/', std::path::MAIN_SEPARATOR_STR);
        let marks: Vec<Option<&str>> = (text.lines())
            .scan(None, |at, l| {
                *at = l.trim_start().strip_prefix(WRITTEN_FOR).or(*at);
                Some(*at)
            })
            .collect();
        let mut from = 0;
        while let Some(k) = out[from..].find(&format!("{name}:")).map(|k| from + k) {
            let (start, rest) = (k, &out[k + name.len() + 1..]);
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let line: usize = rest[..digits].parse().unwrap_or(0);
            let column = match rest[digits..].strip_prefix(':') {
                Some(c) => c.len() - c.trim_start_matches(|c: char| c.is_ascii_digit()).len() + 1,
                None => 0,
            };
            let end = k + name.len() + 1 + digits + if column > 1 { column } else { 0 };
            match line.checked_sub(1).and_then(|l| *marks.get(l)?) {
                // The path may stand before the name.
                Some(mark) => {
                    let start = out[..start].rfind(char::is_whitespace).map_or(0, |i| i + 1);
                    out.replace_range(start..end, mark);
                    from = start + mark.len();
                }
                None => from = end,
            }
        }
    }
    out
}

/// The hash of the object, of every file the dependency file `deps` lists for it and of those the
/// project keeps. A relative path starts at `dir`.
fn read_sum(dir: &Path, deps: &Path, object: &Path, kept: &[(String, String)]) -> Option<String> {
    let mut sum = sha256_hex(&std::fs::read(object).ok()?);
    let text = std::fs::read_to_string(deps).ok()?;
    // One path per word, a space in it escaped, and a line goes on after `\`.
    let text = text.replace("\\\r\n", " ").replace("\\\n", " ");
    let (_, files) = text.lines().next()?.split_once(": ")?;
    let listed = files.replace("\\ ", "\0");
    let listed = (listed.split_whitespace()).map(|f| f.replace('\0', " ").replace("$$", "$"));
    for f in listed.chain(kept.iter().map(|(_, path)| path.clone())) {
        sum.push('\n');
        sum.push_str(&sha256_hex(&std::fs::read(dir.join(f)).ok()?));
    }
    Some(sum)
}

/// A function of the shape `vyrn_codegen::foreign` says.
type Call = unsafe extern "C" fn(*mut u8, *mut u64) -> *const std::ffi::c_char;

/// Calls the function `number` of those the program lends, of the address and the arguments in the
/// slots. Its result is then in slot 0, and it returns 0 unless the program has ended.
pub type Back = unsafe extern "C" fn(number: u64, slots: *mut u64) -> std::ffi::c_int;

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
const BUILT_IN: &[(&str, &str, Call)] = &[
    ("gpu", "vyrn_gpu_work", work),
    ("vyrn", "vyrn_take", take),
    ("vyrn", "vyrn_give", give),
    ("vyrn", "vyrn_fail", fail),
    ("vyrn", "vyrn_adopt", adopt),
    ("vyrn", "vyrn_disown", disown),
];

/// `vyrn_take` of `std/c/kept.h` in that shape.
unsafe extern "C" fn take(memory: *mut u8, slots: *mut u64) -> *const std::ffi::c_char {
    // SAFETY: a library said where its text or array stands and what gives it back, and the
    // emitter passed the address and the length of an array of `memory`.
    unsafe {
        let [at, count, release, number, to, n] = *slots.cast::<[u64; 6]>();
        let at = at as usize as *mut u8;
        if n != 0 {
            std::ptr::copy_nonoverlapping(at, memory.add(to as usize), n as usize);
        }
        if release != 0 {
            let release = release as usize as *const ();
            let release: unsafe extern "C" fn(*mut u8, u64, u64) = std::mem::transmute(release);
            release(at, count, number);
        }
    }
    std::ptr::null()
}

/// `vyrn_adopt` in that shape: wasmtime's code reads the program's memory alone.
unsafe extern "C" fn adopt(_: *mut u8, slots: *mut u64) -> *const std::ffi::c_char {
    // SAFETY: slot 0 takes the result.
    unsafe { *slots = 0 };
    std::ptr::null()
}

/// `vyrn_disown` in that shape, which no block needs here.
unsafe extern "C" fn disown(_: *mut u8, _: *mut u64) -> *const std::ffi::c_char {
    std::ptr::null()
}

/// `vyrn_fail` in that shape.
unsafe extern "C" fn fail(_: *mut u8, slots: *mut u64) -> *const std::ffi::c_char {
    // SAFETY: the address of a text that stays, which a library said.
    unsafe { *slots as usize as *const std::ffi::c_char }
}

/// What `vyrn_give` of `std/c/kept.h` answers, before the bytes.
#[repr(C)]
struct Given {
    give: unsafe extern "C" fn(*mut Given),
    length: u64,
}

/// `vyrn_give` in that shape.
unsafe extern "C" fn give(memory: *mut u8, slots: *mut u64) -> *const std::ffi::c_char {
    fn place(length: u64) -> std::alloc::Layout {
        std::alloc::Layout::from_size_align(size_of::<Given>() + length as usize, 8)
            .expect("a text has a size")
    }
    unsafe extern "C" fn free(at: *mut Given) {
        // SAFETY: the library gives back what `give` made.
        unsafe { std::alloc::dealloc(at.cast(), place((*at).length)) }
    }
    // SAFETY: the emitter passed the address and the length of an array of `memory`.
    unsafe {
        let [from, length] = *slots.cast::<[u64; 2]>();
        let at: *mut Given = std::alloc::alloc(place(length)).cast();
        if !at.is_null() {
            at.write(Given { give: free, length });
            let bytes = memory.add(from as usize);
            std::ptr::copy_nonoverlapping(bytes, at.add(1).cast(), length as usize);
        }
        *slots = at as usize as u64;
    }
    std::ptr::null()
}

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
        .find(|(library, f, _)| r.library == *library && name == *f && of_std(&r.module))
        .map(|(.., call)| *call)
}

/// Whether `vyrn` and the host of a quick build hold the function that `r` calls.
fn is_built_in(r: &Row) -> bool {
    built_in(r).is_some()
}

/// The library that a linker has to add to a program which calls `rows`, if any. One of the
/// project is named before one that std calls for it.
pub fn to_link(rows: &[Row]) -> Option<&str> {
    let row = (rows.iter().filter(|r| !is_built_in(r))).min_by_key(|r| of_std(&r.module))?;
    Some(&row.library)
}

/// Whether `module` is one of std.
fn of_std(module: &str) -> bool {
    manifest::std_root().is_some_and(|root| {
        (module.strip_prefix(root.as_str())).is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The instances of a program run on several threads, and nothing says that a
/// library may: one at a time is in the library `name`.
fn lock_of(name: &str) -> &'static Mutex<()> {
    static LOCKS: Mutex<BTreeMap<String, &'static Mutex<()>>> = Mutex::new(BTreeMap::new());
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    (locks.entry(name.to_string())).or_insert_with(|| Box::leak(Box::default()))
}

thread_local! {
    /// The locks of the libraries this thread is in. A function that the program lends may call
    /// one of them again.
    static INSIDE: RefCell<Vec<&'static Mutex<()>>> = const { RefCell::new(Vec::new()) };
}

impl Loaded {
    /// Builds and loads `libraries`, which hold the functions of `rows`.
    pub fn open(rows: &[Row], libraries: &[Built]) -> Result<Loaded, String> {
        let locks = rows.iter().map(|r| lock_of(&r.library)).collect();
        let held: Vec<Option<Call>> = rows.iter().map(built_in).collect();
        if let Some(calls) = held.iter().copied().collect() {
            return Ok(Loaded { calls, locks });
        }
        let names = (held.iter().enumerate()).filter(|(_, h)| h.is_none());
        let names: Vec<String> = names.map(|(k, _)| section::symbol(k)).collect();
        let path = Tool::linker()?.linked(&[], &build(libraries)?, &names, true)?;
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

    /// Calls function `k` on the program's memory at `memory`: `slots` holds its arguments,
    /// then its result first. `back` calls a function that the program lends, as `Callback` of
    /// `std/foreign` says. `Err` says why the call cannot be made.
    pub fn call(
        &self,
        k: usize,
        memory: *mut u8,
        slots: &[u64],
        back: Back,
    ) -> Result<u64, String> {
        let lock = self.locks[k];
        let inside = INSIDE.with_borrow(|i| i.iter().any(|l| std::ptr::eq(*l, lock)));
        let _one = (!inside).then(|| lock.lock().unwrap_or_else(PoisonError::into_inner));
        INSIDE.with_borrow_mut(|i| i.push(lock));
        // One slot at least, for the result.
        let mut slots: Vec<u64> = [&[back as usize as u64], slots, &[0]].concat();
        // SAFETY: the emitter passed each address with the length its block
        // has, and the function reads as many slots as the import has values.
        // What the library does past that is what its declaration trusts.
        let said = unsafe { self.calls[k](memory, slots.as_mut_ptr().add(1)) };
        INSIDE.with_borrow_mut(|i| i.pop());
        match said.is_null() {
            true => Ok(slots[1]),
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
