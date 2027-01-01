//! The C libraries a program calls: their C ([`vyrn_codegen::cglue`]) and the
//! project's own sources, compiled by clang as `vyrn.json`'s `c` key says. A
//! native build links the objects; `vyrn run` links them into a shared library
//! and loads it.
//!
//! Every object is compiled once under `~/.vyrn/cache/c/<key>/`. Its `.hash`
//! hashes each file clang read for it, so a changed header, the system's
//! included, compiles it again.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};

use vyrn_codegen::cglue::{self, Row};
use vyrn_frontend::foreign;
use vyrn_frontend::hash::sha256_hex;
use vyrn_frontend::manifest::{self, Library};

/// The C functions the module `bytes` calls; empty for a module that calls none.
pub fn rows(bytes: &[u8]) -> Result<Vec<Row>, String> {
    match crate::wasmrun::custom_section(bytes, cglue::SECTION) {
        None => Ok(Vec::new()),
        Some(text) => cglue::rows(&text)
            .ok_or_else(|| format!("the module's `{}` section is malformed", cglue::SECTION)),
    }
}

/// What a program's C links as: its objects, then the linker's arguments.
#[derive(Debug, Default)]
pub struct Built {
    pub objects: Vec<PathBuf>,
    pub link: Vec<String>,
}

/// Compiles the C of `rows`, which the program with the root file `root` calls.
pub fn build(rows: &[Row], root: &str) -> Result<Built, String> {
    let mut built = Built::default();
    if rows.is_empty() {
        return Ok(built);
    }
    let dir = match Path::new(root).parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let project = manifest::find(&dir)?.map_or_else(Vec::new, |m| m.libraries);
    let std = manifest::std_libraries()?;
    let clang = Clang::find()?;
    // std's library and the project's may have one name, so each is compiled for its own rows.
    let of = |r: &'_ Row| (r.library.clone(), of_std(r));
    let mut names: Vec<(String, bool)> = rows.iter().map(of).collect();
    names.sort_unstable();
    names.dedup();
    for key in names {
        let name = key.0.as_str();
        // A root file that is a module of std has no module in its rows. The loader lets std
        // alone name a library the project does not.
        let own = if key.1 { &[][..] } else { &project[..] };
        let lib = match own.iter().chain(&std).find(|l| l.name == name) {
            Some(l) => l.clone(),
            None if name == foreign::HOST => Library::default(),
            None => return Err(format!("vyrn.json names no C library `{name}`")),
        };
        let mut text = cglue::PRELUDE.to_string();
        for h in &lib.headers {
            text.push_str(&format!("#include {h:?}\n"));
        }
        if name == foreign::HOST {
            text.push_str(cglue::HOST);
        }
        for (k, r) in rows.iter().enumerate().filter(|(_, r)| of(r) == key) {
            let file = match r.module.is_empty() {
                true => root,
                false => &r.module,
            };
            text.push_str(&r.text(k, file));
        }
        let search = lib.flags();
        let what = format!("C library `{name}`");
        let mut args = search.clone();
        args.extend(cglue::FLAGS.iter().map(|f| f.to_string()));
        built
            .objects
            .push(clang.object(&what, Source::Text(&text), &args)?);
        for s in &lib.sources {
            built
                .objects
                .push(clang.object(&what, Source::File(s), &search)?);
        }
        for arg in lib.link_args() {
            if !built.link.contains(&arg) {
                built.link.push(arg);
            }
        }
    }
    Ok(built)
}

/// What clang compiles.
enum Source<'a> {
    Text(&'a str),
    File(&'a str),
}

struct Clang {
    exe: PathBuf,
    dir: PathBuf,
}

/// What each object is compiled with. It is position-independent, so one object
/// serves the binary and the shared library.
fn flags() -> Vec<&'static str> {
    let mut f = vec!["-O2", "-ffp-contract=off"];
    if !cfg!(windows) {
        f.extend(["-fPIC", "-pthread"]);
    }
    if cfg!(target_os = "macos") {
        f.push(concat!("-mmacosx-version-min=", env!("VYRN_MACOS_MIN")));
    }
    f
}

impl Clang {
    fn find() -> Result<Clang, String> {
        let Some((exe, version, _)) = vyrn_codegen::toolchain::clang_from() else {
            return Err(
                "could not find `clang`, which a program that calls C needs. Install LLVM and \
                 put clang on PATH, or set the CLANG environment variable to its full path."
                    .to_string(),
            );
        };
        let root = manifest::cache_dir().join("c");
        let dir = manifest::marked_dir(&root, &sha256_hex(version.as_bytes()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(Clang { exe, dir })
    }

    /// The object of `source`, one of `of`'s.
    fn object(&self, of: &str, source: Source, args: &[String]) -> Result<PathBuf, String> {
        let (kind, name) = match source {
            Source::Text(t) => ("glue", t),
            Source::File(p) => ("file", p),
        };
        let key = [kind, &args.join("\n"), &flags().join("\n"), name].join("\0");
        let stem = sha256_hex(key.as_bytes());
        let [object, deps, sum] = ["o", "d", "hash"].map(|x| self.dir.join(format!("{stem}.{x}")));
        if std::fs::read_to_string(&sum).is_ok_and(|s| Some(s) == read_sum(&deps, &object)) {
            return Ok(object);
        }
        let mut c = Command::new(&self.exe);
        c.args(flags()).args(args);
        let fresh = manifest::stage_beside(&object);
        let input = self.dir.join(format!("{stem}.c"));
        c.arg("-c").arg("-o").arg(&fresh);
        c.args(["-MD", "-MT", "o", "-MF"]).arg(&deps);
        match source {
            Source::Text(t) => {
                manifest::write_whole(&input, t.as_bytes())
                    .map_err(|e| format!("cannot write {}: {e}", input.display()))?;
                c.arg(&input);
            }
            Source::File(p) => {
                c.arg(p);
            }
        }
        run(c, of)?;
        std::fs::rename(&fresh, &object)
            .map_err(|e| format!("cannot write {}: {e}", object.display()))?;
        if let Some(s) = read_sum(&deps, &object) {
            // A sum that does not land costs the next build its compile.
            let _ = manifest::write_whole(&sum, s.as_bytes());
        }
        Ok(object)
    }

    /// The shared library of `built`.
    fn shared(&self, built: &Built) -> Result<PathBuf, String> {
        let mut key = built.link.join("\n");
        for o in &built.objects {
            let bytes =
                std::fs::read(o).map_err(|e| format!("cannot read {}: {e}", o.display()))?;
            key.push_str(&sha256_hex(&bytes));
        }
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
        let mut c = Command::new(&self.exe);
        c.args(flags()).arg("-shared").args(&built.objects);
        c.args(&built.link).arg("-o").arg(&fresh);
        run(c, "the program's C libraries")?;
        match std::fs::rename(&fresh, &path) {
            Ok(()) => Ok(path),
            // A peer placed it and holds it open.
            Err(_) if path.exists() => Ok(path),
            Err(e) => Err(format!("cannot write {}: {e}", path.display())),
        }
    }
}

/// Runs clang; what it says is the error.
fn run(mut c: Command, of: &str) -> Result<(), String> {
    let out = (c.output()).map_err(|e| format!("failed to run clang: {e}"))?;
    let said = String::from_utf8_lossy(&out.stderr);
    match out.status.success() {
        true => {
            eprint!("{said}");
            Ok(())
        }
        false => Err(format!("{of}: clang refused it\n{}", said.trim_end())),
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

/// A function of [`cglue`]'s shape.
type Call = unsafe extern "C" fn(*mut u8, *mut u64) -> *const std::ffi::c_char;

/// A program's C libraries, loaded for the process's life.
pub struct Loaded {
    calls: Vec<Call>,
}

extern "C" {
    fn vyrn_gpu_work(work: *const i32, words: i32) -> i32;
}

/// The C functions `vyrn` holds, by library and name, which `build.rs` compiled from the file a
/// native build compiles. A program that calls no other runs with no C compiler.
const BUILT_IN: &[(&str, &str, Call)] = &[("gpu", "vyrn_gpu_work", work)];

/// `vyrn_gpu_work` in [`cglue`]'s shape.
unsafe extern "C" fn work(memory: *mut u8, slots: *mut u64) -> *const std::ffi::c_char {
    // SAFETY: the emitter passed the address and the length of an array of `memory`.
    unsafe {
        let at = memory.add(*slots as u32 as usize).cast_const().cast();
        *slots = vyrn_gpu_work(at, *slots.add(1) as i32) as u32 as u64;
    }
    std::ptr::null()
}

/// Calls the function of a C library that `request` holds the address of, with the two arguments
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
    let name = foreign::spoken(&r.import);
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

/// The instances of a program run on several threads, and nothing says that its
/// libraries may.
static ONE: Mutex<()> = Mutex::new(());

fn one() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Loaded {
    /// Compiles and loads the C of `rows`, as [`build`] reads them.
    pub fn open(rows: &[Row], root: &str) -> Result<Loaded, String> {
        let held: Vec<Option<Call>> = rows.iter().map(built_in).collect();
        if let Some(calls) = held.iter().copied().collect() {
            return Ok(Loaded { calls });
        }
        let path = Clang::find()?.shared(&build(rows, root)?)?;
        let _one = one();
        let lib = system::open(&path)?;
        let calls = (held.into_iter().enumerate())
            .map(|(k, held)| {
                if let Some(call) = held {
                    return Ok(call);
                }
                let name = cglue::symbol(k);
                let at = system::symbol(lib, &name)
                    .ok_or_else(|| format!("{} holds no {name}", path.display()))?;
                // SAFETY: `cglue::Row::text` wrote the function under this name.
                Ok(unsafe { std::mem::transmute::<*mut std::ffi::c_void, Call>(at) })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Loaded { calls })
    }

    /// Calls function `k` on the module's `memory`: `slots` holds its arguments,
    /// then its result first. `Err` says why the call cannot be made.
    pub fn call(&self, k: usize, memory: &mut [u8], slots: &mut [u64]) -> Result<(), String> {
        let _one = one();
        // SAFETY: the emitter passed each address with the length its block
        // has, and the function reads as many slots as the import has values.
        // What the library does past that is what its declaration trusts.
        let said = unsafe { self.calls[k](memory.as_mut_ptr(), slots.as_mut_ptr()) };
        match said.is_null() {
            true => Ok(()),
            // SAFETY: a literal of `cglue.h`.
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
