//! The native route's cache under `~/.vyrn/cache/native/<key>/`.
//!
//! [`Native::open`] keys a directory on everything that every object depends
//! on: the full `clang --version`, the wasm2c version, simde's
//! `simde-common.h`, every flag, the header text, and every `wasm-rt*` file of
//! wabt's `include/` and runtime directories. A changed input is a new
//! directory, so a stale entry cannot be found. A directory no build opens for
//! seven days is removed (`manifest::marked_dir`).
//!
//! The directory holds a precompiled header of wasm-rt, libc and simde, wabt's
//! two runtime objects, the outbound-request client, and each program's own
//! objects. An object of a program is named by the hash of its whole C text,
//! so equal text compiles once. A `prog-<hash>.objs` list names the objects of
//! one wasm module, so a module built before runs neither wasm2c nor clang's
//! compiler; the link always runs, because its inputs include the system's
//! libraries. The programs' entries keep to [`PROGRAMS_CAP`], least recently
//! used first.
//!
//! An entry is written to a temporary name and renamed, so a concurrent build
//! reads a whole file or none. A `.sum` file beside each entry records its
//! SHA-256, and a mismatch or a missing entry rebuilds. The precompiled
//! header's `.sum` records its length and the size and mtime of every header
//! it includes, as clang's dependency file `pre.h.d` lists them, because clang
//! refuses a precompiled header once one of them has a new mtime. It is not
//! hashed, because that costs more than the build saves; a flipped bit in it is
//! caught only by clang, which rejects a malformed header. The same `.sum`
//! keys each program's objects, because they include those headers.

use super::{native_compile_flags, show_path, w2csplit, NativeTarget};
use std::path::{Path, PathBuf};
use std::process::Command;
use vyrn_frontend::hash::sha256_hex;

/// What every translation unit of a native build includes, precompiled.
const PCH_H: &str = "#include <assert.h>\n#include <math.h>\n#include <stdarg.h>\n\
#include <stddef.h>\n#include <string.h>\n#include <stdlib.h>\n#include \"wasm-rt.h\"\n\
#include <simde/wasm/simd128.h>\n";

/// What the programs' entries of one directory may hold together, in bytes.
/// `site/export.vyrn`, the largest program here, takes 2.6 MB.
const PROGRAMS_CAP: u64 = 256 << 20;

/// How long an entry is safe from [`prune`]: a peer that found it may
/// still link it.
const IN_USE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// The objects of one program, in link order.
pub struct Objects {
    pub paths: Vec<PathBuf>,
    pub uses: Uses,
}

/// What a program's link needs beside its objects.
pub struct Uses {
    /// The host operations the module starts ([`vyrn_codegen::toolchain::host_ops`]).
    pub ops: Vec<String>,
    /// The module throws ([`vyrn_codegen::toolchain::throws`]).
    pub throws: bool,
}

impl Uses {
    /// Whether the module starts the host operation `x`.
    pub fn op(&self, x: &str) -> bool {
        self.ops.iter().any(|o| o == x)
    }
}

/// One cache directory and the flags its entries were built with.
pub struct Native {
    clang: PathBuf,
    flags: Vec<String>,
    wasm2c: PathBuf,
    runtime: PathBuf,
    dir: PathBuf,
}

fn read(p: &Path) -> Result<Vec<u8>, ()> {
    std::fs::read(p).map_err(|e| eprintln!("error: cannot read {}: {e}", p.display()))
}

impl Native {
    /// Returns the cache directory for this toolchain, creating it.
    pub fn open(
        clang: &Path,
        w2c: &vyrn_codegen::toolchain::Wasm2c,
        simde: &Path,
        target: NativeTarget,
    ) -> Result<Native, ()> {
        let mut c = Command::new(clang);
        // `show_path` drops the `\\?\` prefix of a canonicalized start, which
        // clang's include search does not take.
        c.arg(format!("-I{}", show_path(&w2c.include)))
            .arg(format!("-I{}", show_path(&w2c.runtime)))
            .arg(format!("-I{}", show_path(simde)));
        // wasm-rt's guard-page handler maps a stack overflow to a trap: a vectored
        // exception handler on Windows, a signal handler on an alternate stack on
        // Linux and macOS. On Windows wasm-rt also counts calls in every prologue
        // unless told not to (2.5x on `benching.vyrn`'s "push 1000"); the handler
        // still catches the overflow without the counter.
        //
        // `WIN32_LEAN_AND_MEAN` halves the `windows.h` that `wasm-rt.h` includes
        // (about 330 ms of clang's header time); the generated code is the same.
        if cfg!(windows) {
            c.arg("-DWASM_RT_NONCONFORMING_UNCHECKED_STACK_EXHAUSTION=1");
            c.arg("-DWIN32_LEAN_AND_MEAN");
        }
        native_compile_flags(&mut c, target);
        let flags: Vec<String> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        let version = vyrn_codegen::toolchain::version_text(clang)
            .ok_or_else(|| eprintln!("error: failed to run clang ({})", clang.display()))?;
        let mut key = Vec::new();
        let mut part = |b: &[u8]| {
            key.extend((b.len() as u64).to_le_bytes());
            key.extend(b);
        };
        part(b"vyrn native cache 2");
        part(&version);
        part(w2c.version.as_bytes());
        part(&read(&simde.join("simde").join("simde-common.h"))?);
        part(flags.join("\n").as_bytes());
        part(PCH_H.as_bytes());
        for dir in [&w2c.include, &w2c.runtime] {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .map_err(|e| eprintln!("error: cannot read {}: {e}", dir.display()))?
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| n.starts_with("wasm-rt"))
                .collect();
            names.sort();
            for n in names {
                part(n.as_bytes());
                part(&read(&dir.join(&n))?);
            }
        }
        let root = vyrn_frontend::manifest::native_cache_dir();
        let dir = vyrn_frontend::manifest::marked_dir(&root, &sha256_hex(&key));
        std::fs::create_dir_all(&dir)
            .map_err(|e| eprintln!("error: cannot create {}: {e}", dir.display()))?;
        Ok(Native {
            clang: clang.to_path_buf(),
            flags,
            wasm2c: w2c.exe.clone(),
            runtime: w2c.runtime.clone(),
            dir,
        })
    }

    /// A clang command that carries every compile flag of the key.
    pub fn cc(&self) -> Command {
        let mut c = Command::new(&self.clang);
        c.args(&self.flags);
        c
    }

    /// Returns the precompiled header, for `-include-pch`.
    pub fn pch(&self) -> Result<PathBuf, ()> {
        let h = self.dir.join("pre.h");
        let deps = self.dir.join("pre.h.d");
        if let Some(hit) = self.hit("pre.h.pch", &Sum::Headers(&deps)) {
            return Ok(hit);
        }
        place_header(&h)?;
        let fresh = self.dir.join(format!("pre.h.d.{}", tmp_suffix()));
        let built = self.build("pre.h.pch", &Sum::Headers(&fresh), None, |c| {
            c.arg("-c").arg("-x").arg("c-header").arg(&h);
            c.arg("-MD").arg("-MT").arg("pch").arg("-MF").arg(&fresh);
        });
        if std::fs::rename(&fresh, &deps).is_err() {
            let _ = std::fs::remove_file(&fresh);
        }
        built
    }

    /// Returns the object of wabt's `<stem>.c`. Its asserts name the file by
    /// `__FILE__`, so the map drops the tools' folder: a program holds no path
    /// of the home it was built under.
    pub fn runtime(&self, stem: &str) -> Result<PathBuf, ()> {
        let dir = show_path(&self.runtime);
        self.object(
            &format!("{stem}.o"),
            &format!("{dir}/{stem}.c"),
            &[&format!("-fmacro-prefix-map={dir}/=")],
        )
    }

    /// Returns the objects of `module`, the program's wasm: its own code and
    /// the WASI host written for it.
    /// `foreign` are the C functions it calls.
    pub fn program(
        &self,
        module: &[u8],
        foreign: &[vyrn_codegen::foreign::Row],
    ) -> Result<Objects, ()> {
        let pch = self.pch()?;
        // Headers that cannot be listed get a key no other build has.
        let deps = self.dir.join("pre.h.d");
        let headers = digest(&pch, &Sum::Headers(&deps)).unwrap_or_else(tmp_suffix);
        let headers = headers.as_bytes();
        let list = {
            let id = vyrn_frontend::gen::compiler_identity();
            named("prog", &[id.as_bytes(), headers, module]) + ".objs"
        };
        if let Some(hit) = self.listed(&list) {
            return Ok(hit);
        }
        let (texts, host, uses) = self.translated(module, foreign)?;
        let pch = show_path(&pch);
        let built = vyrn_frontend::par::in_parallel(
            &texts,
            String::len,
            || (),
            |(), text| {
                let stem = named("part", &[headers, text.as_bytes()]);
                self.compiled(&stem, text, &["-include-pch", &pch])
            },
        );
        let mut paths = built.into_iter().collect::<Result<Vec<_>, ()>>()?;
        paths.push(self.host(headers, &host)?);
        let mut text = format!("{} {}\n", uses.throws, uses.ops.join(" "));
        for p in &paths {
            text.push_str(&p.file_name().unwrap_or_default().to_string_lossy());
            text.push('\n');
        }
        // A list that does not land costs the next build its compile.
        let _ = vyrn_frontend::manifest::write_whole(&self.dir.join(list), text.as_bytes());
        prune(&self.dir, PROGRAMS_CAP, IN_USE);
        Ok(Objects { paths, uses })
    }

    /// The object of `text`, the host's C written for one program.
    fn host(&self, headers: &[u8], text: &str) -> Result<PathBuf, ()> {
        let stem = named("host", &[headers, text.as_bytes()]);
        self.compiled(&stem, text, &[])
    }

    /// The objects the list `name` holds, while every one of them is whole.
    fn listed(&self, name: &str) -> Option<Objects> {
        let path = self.dir.join(name);
        let text = std::fs::read_to_string(&path).ok()?;
        let mut lines = text.lines();
        let (throws, ops) = lines.next()?.split_once(' ')?;
        let uses = Uses {
            ops: ops.split_whitespace().map(str::to_string).collect(),
            throws: throws.parse().ok()?,
        };
        let paths = lines
            .map(|n| self.hit(n, &Sum::Hash))
            .collect::<Option<Vec<_>>>()?;
        touch(&path);
        (!paths.is_empty()).then_some(Objects { paths, uses })
    }

    /// Runs wasm2c on `module` and returns the program's C, one text per
    /// object, the host's C, and what the module's link needs.
    fn translated(
        &self,
        module: &[u8],
        foreign: &[vyrn_codegen::foreign::Row],
    ) -> Result<(Vec<String>, String, Uses), ()> {
        let tmp = std::env::temp_dir().join(format!("vyrn-w2c-{}", tmp_suffix()));
        std::fs::create_dir_all(&tmp)
            .map_err(|e| eprintln!("error: cannot create {}: {e}", tmp.display()))?;
        let c = self.wasm2c(module, &tmp);
        let _ = std::fs::remove_dir_all(&tmp);
        let c = c?;
        let host = vyrn_codegen::toolchain::wasi_host_c(&c.header, foreign);
        let uses = Uses {
            ops: vyrn_codegen::toolchain::host_ops(&c.header),
            throws: vyrn_codegen::toolchain::throws(&c.header),
        };
        Ok((c.texts(), host, uses))
    }

    fn wasm2c(&self, module: &[u8], tmp: &Path) -> Result<W2c, ()> {
        let wasm = tmp.join("prog.wasm");
        std::fs::write(&wasm, module)
            .map_err(|e| eprintln!("error: cannot write {}: {e}", wasm.display()))?;
        let split = module.len() >= w2csplit::SPLIT_FROM;
        // The module name fixes the C names the host calls (`w2c_prog`,
        // `wasm2c_prog_instantiate`, `w2c_prog_0x5Fstart`). With two outputs
        // wasm2c gives every function external linkage.
        let st = Command::new(&self.wasm2c)
            .args([
                "--enable-multi-memory",
                "--enable-exceptions",
                "--enable-memory64",
            ])
            .args(["-n", "prog"])
            .args(split.then_some("--num-outputs=2"))
            .arg(&wasm)
            .arg("-o")
            .arg(tmp.join("prog.c"))
            .status();
        match st {
            Ok(s) if s.success() => {}
            Ok(s) => {
                eprintln!("error: wasm2c exited with {s}");
                return Err(());
            }
            Err(e) => {
                eprintln!(
                    "error: failed to run wasm2c ({}): {e}",
                    self.wasm2c.display()
                );
                return Err(());
            }
        }
        let text = |name: &str| {
            let text = String::from_utf8(read(&tmp.join(name))?)
                .map_err(|e| eprintln!("error: wasm2c wrote {name}: {e}"))?;
            let text = vyrn_codegen::toolchain::free_reads(&text)
                .map_err(|e| eprintln!("error: {e} ({name})"))?;
            Ok(if cfg!(all(windows, target_arch = "x86_64")) {
                vyrn_codegen::toolchain::sysv_multi_returns(&text)
            } else {
                text
            })
        };
        Ok(W2c {
            header: text("prog.h")?,
            shared: split.then(|| text("prog-impl.h")).transpose()?,
            code: match split {
                false => text("prog.c")?,
                true => text("prog_0.c")? + &text("prog_1.c")?,
            },
        })
    }

    /// Returns the object of `text`, one of the host's own C sources, named by its hash.
    pub fn host_part(&self, name: &str, text: &str) -> Result<PathBuf, ()> {
        let stem = format!("{name}-{}", &sha256_hex(text.as_bytes())[..32]);
        self.compiled(&stem, text, &[])
    }

    /// Returns the object that names the folder `dir` the program is locked into, "" for none.
    pub fn locked(&self, dir: &str) -> Result<PathBuf, ()> {
        let bytes: String = dir.bytes().map(|b| format!("\\{b:03o}")).collect();
        let text = format!("const char vyrn_dir[] = \"{bytes}\";\n");
        self.host_part("dir", &text)
    }

    /// Returns what a module that speaks TLS links beside its host: the client
    /// ([`vyrn_codegen::toolchain::WASI_TLS_C`]), rustls-ffi's static library, and the
    /// roots' object. `extra` is a PEM certificate the roots end with: the test harness's
    /// (`VYRN_TEST_TLS_ROOT`), which names entries of its own.
    pub fn tls(&self, extra: Option<&str>) -> Result<Vec<PathBuf>, ()> {
        use std::fmt::Write;
        let key = env!("VYRN_TLS_KEY");
        let lib = format!("rustls-{key}.{}", if cfg!(windows) { "lib" } else { "a" });
        let lib = self.placed(&lib, TLS_LIB)?;
        let include = self.dir.join(format!("rustls-{key}"));
        std::fs::create_dir_all(&include)
            .map_err(|e| eprintln!("error: cannot create {}: {e}", include.display()))?;
        self.placed(&format!("rustls-{key}/rustls.h"), TLS_H.as_bytes())?;
        let include = format!("-I{}", show_path(&include));
        let part = |name: &str, text: &str| {
            let sum = &sha256_hex(format!("{key}{text}").as_bytes())[..32];
            self.compiled(&format!("{name}-{sum}"), text, &[&include])
        };
        let mut all = vec![part("tls", vyrn_codegen::toolchain::WASI_TLS_C)?];
        let pem = format!("{TLS_ROOTS}{}", extra.unwrap_or_default());
        let mut c = format!(
            "#include <stddef.h>\nconst size_t vyrn_roots_pem_len = {};\n\
             const unsigned char vyrn_roots_pem[] = {{",
            pem.len()
        );
        for b in pem.bytes() {
            let _ = write!(c, "{b},");
        }
        c.push_str("};\n");
        let stem = format!("roots-{}", &sha256_hex(pem.as_bytes())[..32]);
        all.push(self.compiled(&stem, &c, &[])?);
        all.push(lib);
        Ok(all)
    }

    /// Returns the object `<stem>.o` of the C source `text`. Clang reads the
    /// text from a pipe, so the object names no path. Under
    /// `VYRN_DEBUG_SYMBOLS` it reads `<stem>.c`, which stays for a debugger.
    fn compiled(&self, stem: &str, text: &str, extra: &[&str]) -> Result<PathBuf, ()> {
        let name = format!("{stem}.o");
        if let Some(hit) = self.hit(&name, &Sum::Hash) {
            return Ok(hit);
        }
        if std::env::var_os("VYRN_DEBUG_SYMBOLS").is_some() {
            let src = self.dir.join(format!("{stem}.c"));
            place_file(&src, text.as_bytes())?;
            return self.build(&name, &Sum::Hash, None, |c| {
                c.args(extra).arg("-c").arg(show_path(&src));
            });
        }
        self.build(&name, &Sum::Hash, Some(text), |c| {
            c.args(extra).args(["-x", "c", "-c", "-"]);
        })
    }

    /// The entry `name` holding `bytes`, written once; checked by its length, because
    /// hashing the library costs more than writing it again.
    fn placed(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, ()> {
        let path = self.dir.join(name);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64) {
            return Ok(path);
        }
        place_file(&path, bytes)?;
        Ok(path)
    }

    fn object(&self, name: &str, src: &str, extra: &[&str]) -> Result<PathBuf, ()> {
        if let Some(hit) = self.hit(name, &Sum::Hash) {
            return Ok(hit);
        }
        self.build(name, &Sum::Hash, None, |c| {
            c.arg("-c").arg(src).args(extra);
        })
    }

    /// Returns the entry `name` if it matches its `.sum`.
    fn hit(&self, name: &str, how: &Sum) -> Option<PathBuf> {
        let path = self.dir.join(name);
        let sum = std::fs::read_to_string(sum_of(&path)).ok()?;
        if digest(&path, how)? != sum {
            return None;
        }
        touch(&path);
        Some(path)
    }

    /// Compiles into a temporary beside the entry, then renames it into place.
    /// Clang's standard input is `input`, when there is one.
    /// If the rename fails (a peer holds the file open on Windows), the
    /// temporary is the result: valid, and unshared.
    fn build(
        &self,
        name: &str,
        how: &Sum,
        input: Option<&str>,
        fill: impl FnOnce(&mut Command),
    ) -> Result<PathBuf, ()> {
        let (dest, tmp) = (
            self.dir.join(name),
            self.dir.join(format!("{name}.{}", tmp_suffix())),
        );
        let mut c = self.cc();
        fill(&mut c);
        c.arg("-o").arg(&tmp);
        match fed(&mut c, input) {
            Ok(s) if s.success() => {}
            Ok(s) => {
                eprintln!("error: clang exited with {s}");
                return Err(());
            }
            Err(e) => {
                eprintln!("error: failed to run clang ({}): {e}", self.clang.display());
                return Err(());
            }
        }
        let sum = digest(&tmp, how).ok_or_else(|| {
            eprintln!("error: clang wrote no {}", tmp.display());
        })?;
        if std::fs::rename(&tmp, &dest).is_err() {
            return Ok(tmp);
        }
        // A `.sum` that does not land leaves the entry unverified: the next build
        // rebuilds it.
        let sum_tmp = self.dir.join(format!("{name}.sum.{}", tmp_suffix()));
        if std::fs::write(&sum_tmp, sum).is_ok()
            && std::fs::rename(&sum_tmp, sum_of(&dest)).is_err()
        {
            let _ = std::fs::remove_file(&sum_tmp);
        }
        Ok(dest)
    }
}

/// The prefixes of the entries that belong to programs, which
/// [`prune`] bounds.
const PROGRAM_ENTRIES: [&str; 4] = ["prog-", "part-", "host-", "x64-"];

/// Removes the programs' least recently used entries in `dir` above `cap`
/// bytes together, but none used within `in_use`. Every failure is ignored: a
/// later build prunes again.
fn prune(dir: &Path, cap: u64, in_use: std::time::Duration) {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut entries: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            PROGRAM_ENTRIES.iter().any(|p| name.starts_with(p)) && !name.ends_with(".sum")
        })
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    entries.sort();
    let mut held: u64 = entries.iter().map(|(_, len, _)| len).sum();
    for (used, len, path) in entries {
        if held <= cap || used.elapsed().unwrap_or_default() < in_use {
            break;
        }
        held -= len;
        let _ = std::fs::remove_file(sum_of(&path));
        let _ = std::fs::remove_file(&path);
    }
}

/// The C wasm2c wrote for one module.
struct W2c {
    header: String,
    /// The declarations two outputs share; `None` for one output.
    shared: Option<String>,
    code: String,
}

impl W2c {
    /// The program's C, one self-contained text per object: a text's hash is
    /// its object's key, so it includes nothing of wasm2c's by name.
    fn texts(&self) -> Vec<String> {
        const OWN: &str = "#include \"prog.h\"";
        match &self.shared {
            Some(shared) => w2csplit::parts(&shared.replacen(OWN, &self.header, 1), &self.code),
            None => vec![self.code.replacen(OWN, &self.header, 1)],
        }
    }
}

/// `<kind>-<hash>`, where the hash covers each of `parts` with its length.
fn named(kind: &str, parts: &[&[u8]]) -> String {
    let mut key = Vec::new();
    for p in parts {
        key.extend((p.len() as u64).to_le_bytes());
        key.extend(*p);
    }
    format!("{kind}-{}", &sha256_hex(&key)[..32])
}

/// The path of the `.sum` file of the entry at `path`.
fn sum_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".sum");
    PathBuf::from(name)
}

/// Marks the entry at `path` as used now, for [`prune`]. A failure
/// only makes the entry look older.
fn touch(path: &Path) {
    let mut open = std::fs::File::options();
    #[cfg(not(windows))]
    open.append(true);
    // The right to change attributes alone (`FILE_WRITE_ATTRIBUTES`): a handle that may write
    // makes the linker of a build beside this one fail to open the object.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::access_mode(&mut open, 0x100);
    if let Ok(f) = open.open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Runs `c` with `input` as its standard input, or with its own.
fn fed(c: &mut Command, input: Option<&str>) -> std::io::Result<std::process::ExitStatus> {
    use std::io::Write;
    let Some(input) = input else {
        return c.status();
    };
    let mut child = c.stdin(std::process::Stdio::piped()).spawn()?;
    // A clang that fails early closes the pipe; its exit status reports that.
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(input.as_bytes());
    }
    child.wait()
}

/// rustls-ffi's static library, its header and the roots of `webpki-root-certs` as PEM, as
/// `build.rs` made them for this machine; `vyrn` carries them because a user's machine has no
/// cargo.
const TLS_LIB: &[u8] = include_bytes!(env!("VYRN_TLS_LIB"));
const TLS_H: &str = include_str!(env!("VYRN_TLS_H"));
const TLS_ROOTS: &str = include_str!(env!("VYRN_TLS_ROOTS"));

/// The objects of the host as `build.rs` made them: whether a host has each one (`all`, or `full`
/// for one with TLS and the GPU, and `plain` for any other), its name and its bytes.
const PARTS: &[(&str, &str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/host-parts.rs"));

/// The program of `module` as a finished executable, with no C compiled, or why it is none:
/// `build.rs` made the host with this compiler. `foreign` are the C functions it calls. If they
/// are of `libraries` that no host holds, a linker joins a host's objects with them. The next
/// build of the program takes that host as it is. The program is locked into the folder `dir`,
/// unless that is empty.
pub fn ready(
    module: &[u8],
    foreign: &[vyrn_codegen::foreign::Row],
    libraries: &[vyrn_codegen::foreign::Built],
    dir: &str,
) -> Result<Vec<u8>, Unready> {
    const HOSTS: [&[u8]; 2] = [
        include_bytes!(env!("VYRN_READY_HOST")),
        include_bytes!(env!("VYRN_READY_FULL")),
    ];
    // The host holds the Mozilla roots alone. A name in the module follows its length.
    let has = |name: &[u8]| module.windows(name.len()).any(|w| w == name);
    let sends = has(b"\x09vyrn_wait\x03tls");
    if std::env::var_os("VYRN_TEST_TLS_ROOT").is_some() && sends {
        return Err(Unready::Clang("a TLS root of its own".into()));
    }
    let library = |import: &str| vyrn_cli::foreign::linked_symbol(foreign, import);
    let linked = match vyrn_cli::foreign::to_link(foreign) {
        None => None,
        Some(of) => {
            let full = sends || foreign.iter().any(|r| r.library == "gpu");
            let set = if full { "full" } else { "plain" };
            let mut parts: Vec<(String, &[u8])> = (PARTS.iter())
                .filter(|(of, ..)| *of == "all" || *of == set)
                .map(|(_, name, bytes)| (format!("{name}-{}.o", sha256_hex(bytes)), *bytes))
                .collect();
            if !parts.iter().any(|(name, _)| name.starts_with("host-")) {
                return Err(Unready::Clang(format!("the library `{of}`")));
            }
            let mut system: Vec<String> = Vec::new();
            if full {
                let ext = if cfg!(windows) { "lib" } else { "a" };
                parts.push((format!("rustls-{}.{ext}", env!("VYRN_TLS_KEY")), TLS_LIB));
                system.extend(crate::TLS_SYSTEM_LIBS.iter().map(|l| l.to_string()));
            }
            if cfg!(windows) {
                system.extend(["-lbcrypt".into(), "-lws2_32".into()]);
            }
            let calls = vyrn_x64::program::calls(module, library).map_err(Unready::Clang)?;
            Some(
                vyrn_cli::foreign::host(&parts, system, libraries, calls)
                    .map_err(Unready::Library)?,
            )
        }
    };
    let hosts: Vec<&[u8]> = match &linked {
        Some(host) => vec![host],
        None => HOSTS.to_vec(),
    };
    let threads = vyrn_frontend::par::threads();
    let stack = vyrn_frontend::trap::RUN_STACK_BYTES as u64;
    let missing = vyrn_frontend::trap::extern_unavailable;
    vyrn_x64::program::finish(&hosts, module, threads, stack, library, missing, dir)
        .map_err(Unready::Clang)
}

/// Why [`ready`] gives no program.
pub enum Unready {
    /// What clang has to build it for.
    Clang(String),
    /// What is wrong with one of its libraries.
    Library(String),
}

/// Writes `bytes` to `path` whole, through a temporary and a rename, so a concurrent build
/// reads all of it or none.
fn place_file(path: &Path, bytes: &[u8]) -> Result<(), ()> {
    let tmp = path.with_extension(format!("tmp.{}", tmp_suffix()));
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| eprintln!("error: cannot write {}: {e}", path.display()))
}

/// A temporary's suffix that no other writer, in this process or another,
/// holds at the same time: the process id and a per-process count.
fn tmp_suffix() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("tmp{}.{n}", std::process::id())
}

/// Writes [`PCH_H`] to `h` unless `h` already holds it.
///
/// Clang records `h`'s mtime in the precompiled header and refuses it once
/// `h` is newer, so a concurrent build must never rewrite a correct `h`: the
/// peer that built from it would fail. A missing `h` is linked into place from
/// a whole temporary, and the link fails rather than replaces where a peer
/// placed it first.
fn place_header(h: &Path) -> Result<(), ()> {
    let stale = match std::fs::read(h) {
        Ok(b) if b == PCH_H.as_bytes() => return Ok(()),
        Ok(_) => true,
        Err(_) => false,
    };
    let tmp = h.with_file_name(format!("pre.h.{}", tmp_suffix()));
    std::fs::write(&tmp, PCH_H)
        .map_err(|e| eprintln!("error: cannot write {}: {e}", tmp.display()))?;
    let placed = if stale {
        std::fs::rename(&tmp, h)
    } else {
        match std::fs::hard_link(&tmp, h) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => std::fs::rename(&tmp, h),
            _ => Ok(()),
        }
    };
    let _ = std::fs::remove_file(&tmp);
    placed.map_err(|e| eprintln!("error: cannot write {}: {e}", h.display()))
}

/// What an entry's `.sum` records.
enum Sum<'a> {
    /// The entry's SHA-256.
    Hash,
    /// The entry's length, then the size and mtime of each header the
    /// dependency file at the path lists.
    Headers(&'a Path),
}

/// The `.sum` of the entry at `p`, or `None` where a file it reads is missing.
fn digest(p: &Path, how: &Sum) -> Option<String> {
    use std::fmt::Write;
    let deps = match how {
        Sum::Hash => return Some(sha256_hex(&std::fs::read(p).ok()?)),
        Sum::Headers(deps) => std::fs::read_to_string(deps).ok()?,
    };
    let mut sum = std::fs::metadata(p).ok()?.len().to_string();
    for h in headers(&deps) {
        let m = std::fs::metadata(&h).ok()?;
        let at = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let _ = write!(sum, "\n{h} {} {}", m.len(), at.as_nanos());
    }
    Some(sum)
}

/// The prerequisites of a make rule `pch: ..` as clang's `-MD` writes it: a
/// backslash before a space escapes it, and one before a line break joins
/// the lines.
fn headers(deps: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = deps.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(' ')) => word.push(chars.next().unwrap_or(' ')),
            ('\\', Some('\r' | '\n')) => {}
            (c, _) if c.is_whitespace() => {
                out.extend((!word.is_empty()).then(|| std::mem::take(&mut word)));
            }
            (c, _) => word.push(c),
        }
    }
    out.extend((!word.is_empty()).then_some(word));
    out.retain(|w| w != "pch:");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vyrn-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("pre.h")
    }

    #[test]
    fn a_correct_header_keeps_its_mtime() {
        let h = scratch("pch-keep");
        place_header(&h).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let f = std::fs::File::options().write(true).open(&h).unwrap();
        f.set_modified(old).unwrap();
        drop(f);
        place_header(&h).unwrap();
        assert_eq!(std::fs::metadata(&h).unwrap().modified().unwrap(), old);
    }

    #[test]
    fn a_dependency_file_lists_each_header() {
        let deps = "pch: C:/a\\ b/pre.h \\\r\n  C:\\x\\wasm-rt.h \\\n /s/simd128.h\n";
        let want = ["C:/a b/pre.h", "C:\\x\\wasm-rt.h", "/s/simd128.h"];
        assert_eq!(headers(deps), want);
    }

    #[test]
    fn pruning_removes_the_least_recently_used_program_entries() {
        let pre = scratch("prune");
        let dir = pre.parent().unwrap();
        let hour = std::time::Duration::from_secs(60 * 60);
        let entries = [
            ("wasm-rt-impl.o", 9),
            ("part-old.o", 8),
            ("host-mid.o", 7),
            ("part-new.o", 6),
            ("part-now.o", 0),
        ];
        for (name, hours) in entries {
            let path = dir.join(name);
            std::fs::write(sum_of(&path), "").unwrap();
            let f = std::fs::File::create(&path).unwrap();
            f.set_len(10).unwrap();
            f.set_modified(std::time::SystemTime::now() - hour * hours)
                .unwrap();
        }
        let left = |cap| {
            prune(dir, cap, hour);
            entries.map(|(name, _)| {
                let path = dir.join(name);
                assert_eq!(path.exists(), sum_of(&path).exists(), "{name}");
                path.exists()
            })
        };
        assert_eq!(left(40), [true; 5]);
        assert_eq!(left(20), [true, false, false, true, true]);
        assert_eq!(left(0), [true, false, false, false, true]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A linker shares what it reads with readers only. A build beside it still marks the
    /// object as used, so its handle is one that the linker's open does not meet.
    #[test]
    #[cfg(windows)]
    fn an_object_a_linker_reads_is_marked_as_used() {
        use std::os::windows::fs::OpenOptionsExt;
        let object = scratch("touch");
        std::fs::write(&object, "").unwrap();
        let used = || std::fs::metadata(&object).unwrap().modified().unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let f = std::fs::File::options().write(true).open(&object).unwrap();
        f.set_modified(old).unwrap();
        drop(f);
        assert_eq!(used(), old);
        let linker = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&object)
            .unwrap();
        touch(&object);
        assert_ne!(used(), old);
        drop(linker);
        std::fs::remove_dir_all(object.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_stale_header_is_replaced() {
        let h = scratch("pch-stale");
        std::fs::write(&h, "stale").unwrap();
        place_header(&h).unwrap();
        assert_eq!(std::fs::read(&h).unwrap(), PCH_H.as_bytes());
    }
}
