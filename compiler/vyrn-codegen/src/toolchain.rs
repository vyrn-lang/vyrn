//! Finds the tools that turn the emitted wasm into a binary: wasm2c, clang,
//! simde and wasmtime, and `wasm-opt`, which rewrites the module on request.
//! The native route feeds the module to wasm2c and compiles its C with clang
//! beside [`WASI_HOST_C`]. This lives here, not in
//! the driver, because the wasm generation engine is an excluded
//! crate and this crate is the nearest one both depend on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use vyrn_frontend::prelude::{host_op_import, HOST_OPS};

/// Step 1 of every tool's order: a variable naming a path, honoured only when
/// the path exists.
fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var(var)
        .map(PathBuf::from)
        .ok()
        .filter(|p| p.exists())
}

/// Step 2 of every tool's order: the unpacked `~/.vyrn/tools/<sha>/` a pin
/// resolves to, or `Ok(None)` when the `vyrn.json` governing `start` pins no
/// such tool. A pin that cannot be resolved is `Err`, never a fall-through.
fn pinned_tool_dir(start: &Path, tool: &str) -> Result<Option<PathBuf>, String> {
    let Some(m) = vyrn_frontend::manifest::find(start)? else {
        return Ok(None);
    };
    let Some((_, version)) = m.toolchain.iter().find(|(n, _)| n == tool) else {
        return Ok(None);
    };
    let lock = vyrn_frontend::manifest::Lock::in_project(&m.dir)?;
    vyrn_frontend::toolpin::pinned_tool(Some(&m.dir), &lock, tool, version).map(Some)
}

/// Returns the wasmtime executable to run a module with, and why that one:
///
///   1. `$VYRN_WASMTIME`.
///   2. The pin: `toolchain.wasmtime` in `vyrn.json`, resolved through
///      `vyrn.lock`. An unresolvable pin is `Err`, never a fall-through: a pin's
///      absence must be loud.
///   3. The `tools/` walk, only when the project declares no pin.
///
/// `Ok(None)` means nothing pinned and nothing found, which callers treat as a
/// skip: wasmtime only checks output, it never builds.
pub fn wasmtime_from(start: &Path) -> Result<Option<(PathBuf, &'static str)>, String> {
    if let Some(p) = env_path("VYRN_WASMTIME") {
        return Ok(Some((p, "override: environment")));
    }
    if let Some(dir) = pinned_tool_dir(start, "wasmtime")? {
        let exe = vyrn_frontend::toolpin::tool_binary(&dir, "wasmtime")
            .ok_or_else(|| unpacked_without("wasmtime", &dir, "a wasmtime binary"))?;
        return Ok(Some((exe, "pinned")));
    }
    Ok(discovered_wasmtime_from(start).map(|p| (p, "discovered: tools/")))
}

/// The refusal for a pinned archive that unpacked without the file the tool
/// needs.
fn unpacked_without(tool: &str, dir: &Path, what: &str) -> String {
    format!(
        "the pinned {tool} archive unpacked to {} with no {what} in it",
        dir.display()
    )
}

/// Returns [`wasmtime_from`]'s path alone.
///
/// # Panics
///
/// If a pin cannot be resolved: a run that skips the checks silently proves
/// nothing, the reason [`require_tools`] panics.
pub fn find_wasmtime_from(start: &Path) -> Option<PathBuf> {
    match wasmtime_from(start) {
        Ok(found) => found.map(|(p, _)| p),
        Err(e) => panic!("{e}"),
    }
}

/// Step 3 of the order: the first `tools/*/wasmtime` found by [`discovered_tool_from`].
fn discovered_wasmtime_from(start: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "wasmtime.exe"
    } else {
        "wasmtime"
    };
    discovered_tool_from(start, Path::new(exe))
}

/// The first `tools/*/<rel>` that exists walking up from `start`, else walking
/// up from the running compiler. Each `tools/` is read sorted, so the pick is
/// deterministic when several versions sit side by side.
///
/// The source's ancestors come first, so a project's own `tools/` decides. The
/// compiler's ancestors let a program anywhere find the wabt unpacked beside
/// `vyrn`; wabt, unlike clang, is not on `PATH`.
fn discovered_tool_from(start: &Path, rel: &Path) -> Option<PathBuf> {
    tools_walk(start, rel).or_else(|| {
        let exe = std::env::current_exe().ok()?;
        tools_walk(exe.parent()?, rel)
    })
}

fn tools_walk(start: &Path, rel: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        let tools = dir.join("tools");
        if !tools.is_dir() {
            continue;
        }
        // An unlistable `tools/` is skipped, not fatal.
        let Ok(entries) = std::fs::read_dir(&tools) else {
            continue;
        };
        let mut hits: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join(rel))
            .filter(|p| p.exists())
            .collect();
        hits.sort();
        if let Some(hit) = hits.into_iter().next() {
            return Some(hit);
        }
    }
    None
}

/// Returns `bin/<name>` of a release that lays its executables out under
/// `bin/`, and why that one: `$<var>`, else the `<pin>` pin, else the `tools/`
/// walk. Errors as [`wasmtime_from`].
fn bin_tool_from(
    start: &Path,
    var: &str,
    pin: &str,
    name: &str,
) -> Result<Option<(PathBuf, &'static str)>, String> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let rel = Path::new("bin").join(exe);
    if let Some(p) = env_path(var) {
        return Ok(Some((p, "override: environment")));
    }
    if let Some(dir) = pinned_tool_dir(start, pin)? {
        return match vyrn_frontend::toolpin::tool_root(&dir, "bin") {
            Some(root) => Ok(Some((root.join(&rel), "pinned"))),
            None => Err(unpacked_without(pin, &dir, "`bin` directory")),
        };
    }
    Ok(discovered_tool_from(start, &rel).map(|p| (p, "discovered: tools/")))
}

/// Finds Binaryen's `wasm-opt`: `$VYRN_WASM_OPT`, else the `binaryen` pin,
/// else the `tools/` walk. Errors as [`wasmtime_from`].
pub fn wasm_opt_from(start: &Path) -> Result<Option<(PathBuf, &'static str)>, String> {
    bin_tool_from(start, "VYRN_WASM_OPT", "binaryen", "wasm-opt")
}

/// The features `wasm-opt` validates the module against: the ones the emitter
/// uses. Binaryen's default set is the MVP, which refuses every module.
pub const WASM_OPT_FEATURES: [&str; 8] = [
    "--enable-memory64",
    "--enable-bulk-memory",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-nontrapping-float-to-int",
    "--enable-simd",
    "--enable-multivalue",
    "--enable-exception-handling",
];

/// `wasm2c` from a wabt release, with the wasm-rt headers and runtime sources
/// that release lays out around it.
pub struct Wasm2c {
    pub exe: PathBuf,
    /// The first line `wasm2c --version` prints.
    pub version: String,
    /// `include/`, where `wasm-rt.h` is.
    pub include: PathBuf,
    /// `share/wabt/wasm2c/`: `wasm-rt-impl.h`, `wasm-rt-impl.c` and
    /// `wasm-rt-mem-impl.c`, compiled into every binary the route links.
    pub runtime: PathBuf,
    pub why: &'static str,
}

/// Finds wasm2c: `$VYRN_WASM2C`, else the `wabt` pin, else the `tools/` walk.
/// `Ok(None)` means none was found; callers skip, as the native route skips
/// without clang.
///
/// # Errors
///
/// If a pin cannot be resolved, or the executable has no wabt release layout
/// (`include/wasm-rt.h`, `share/wabt/wasm2c/wasm-rt-impl.c`) around it: the
/// route cannot link without the runtime.
pub fn wasm2c_from(start: &Path) -> Result<Option<Wasm2c>, String> {
    let Some((exe, why)) = bin_tool_from(start, "VYRN_WASM2C", "wabt", "wasm2c")? else {
        return Ok(None);
    };
    let root = exe
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let include = root.join("include");
    let runtime = root.join("share").join("wabt").join("wasm2c");
    if !include.join("wasm-rt.h").exists() || !runtime.join("wasm-rt-impl.c").exists() {
        return Err(format!(
            "the wasm2c at {} has no wabt release layout around it (include/wasm-rt.h and \
              share/wabt/wasm2c/wasm-rt-impl.c beside bin/); the route links that runtime",
            exe.display()
        ));
    }
    let version = version(&exe);
    Ok(Some(Wasm2c {
        exe,
        version,
        include,
        runtime,
        why,
    }))
}

/// Finds simde, the header library wasm2c's SIMD output includes: the
/// directory that holds `simde/`, so `-I<dir>` resolves
/// `<simde/wasm/simd128.h>`. Order: `$VYRN_SIMDE`, the pin, the `tools/` walk.
/// A header library reports no version, so none is probed.
///
/// # Panics
///
/// If a pin cannot be resolved, for the reason [`find_wasmtime_from`] panics.
pub fn simde_from(start: &Path) -> Option<(PathBuf, &'static str)> {
    let marker = Path::new("simde").join("wasm").join("simd128.h");
    if let Some(p) = env_path("VYRN_SIMDE").filter(|p| p.join(&marker).exists()) {
        return Some((p, "override: environment"));
    }
    match pinned_tool_dir(start, "simde") {
        Ok(Some(dir)) => {
            if let Some(root) = vyrn_frontend::toolpin::tool_root(&dir, "simde") {
                return Some((root, "pinned"));
            }
        }
        Ok(None) => {}
        Err(e) => panic!("{e}"),
    }
    let hit = discovered_tool_from(start, &marker)?;
    // Back from `simde/wasm/simd128.h` to the directory that holds `simde/`.
    let dir = hit.ancestors().nth(3)?.to_path_buf();
    Some((dir, "discovered: tools/"))
}

/// The WASI host the wasm2c route links: the imports [`crate::WASI_IMPORTS`] lists, each
/// doing what the embedded engine does in `vyrn-genwasm/src/wasi.rs`.
const WASI_HOST_C: &str = include_str!("wasi_host.c");

/// The event loop and the threads of a module's host operations, which a module that starts
/// one links beside the host. `wasi_ops.h` opens this and each operation's own source.
pub const WASI_OPS_C: &str = concat!(include_str!("wasi_ops.h"), include_str!("wasi_ops.c"));
/// The line of [`WASI_HOST_C`] that the header wasm2c wrote replaces.
const HEADER_MARKER: &str = "/* @VYRN_W2C_HEADER@ */";

/// The TLS client, which a module that imports `vyrn_wait.tls` links
/// beside the host: the operations of `vyrn-cli/src/tls.rs`.
pub const WASI_TLS_C: &str = concat!(include_str!("wasi_ops.h"), include_str!("wasi_tls.c"));

/// Whether the module whose wasm2c header is `w2c_header` throws: it holds a region with an
/// `else`, and its program links wabt's `wasm-rt-exceptions-impl.c`.
pub fn throws(w2c_header: &str) -> bool {
    w2c_header.contains("wasm-rt-exceptions.h")
}

/// The sockets, which a module that imports `vyrn_wait.socket` links beside the host:
/// the operations of `vyrn-cli/src/sockets.rs`.
pub const WASI_SOCKET_C: &str = concat!(include_str!("wasi_ops.h"), include_str!("wasi_socket.c"));

/// Child processes and stop signals, which a module that imports `vyrn_wait.process` links
/// beside the host. `vyrn run` links `process.c` too (`vyrn-cli/build.rs`).
pub const WASI_PROCESS_C: &str = concat!(
    include_str!("wasi_ops.h"),
    include_str!("process.h"),
    include_str!("process.c"),
    include_str!("wasi_process.c")
);

/// The waits for the work of a foreign library, which a module that imports `vyrn_wait.foreign` links
/// beside the host.
pub const WASI_FOREIGN_C: &str =
    concat!(include_str!("wasi_ops.h"), include_str!("wasi_foreign.c"));

/// The operations of [`HOST_OPS`] the module whose wasm2c header is `w2c_header` imports, by
/// the field of `vyrn_wait`. Its host defines `VYRN_OPS`, which lists them, and links
/// [`WASI_OPS_C`] and each one's own source.
pub fn host_ops(w2c_header: &str) -> Vec<String> {
    let mut ops: Vec<String> = HOST_OPS.iter().map(|n| host_op_import(n)).collect();
    ops.retain(|x| w2c_header.contains(&format!("w2c_vyrn__wait_{x}(")));
    ops
}

/// Whether the module whose wasm2c header is `w2c_header` asks its host for threads: it imports
/// a function of `vyrn_par`, so its host defines `VYRN_PAR`.
fn threads(w2c_header: &str) -> bool {
    w2c_header.contains("w2c_vyrn__par_host")
}

/// The marker [`wasi_host_c`] fills with the `vyrn` namespace's stubs.
const EXTERN_STUBS_MARKER: &str = "/*@VYRN_EXTERN_STUBS@*/";

/// The marker [`wasi_host_c`] fills with the calls of the module's C functions.
const FOREIGN_CALLS_MARKER: &str = "/*@VYRN_FOREIGN_CALLS@*/";

/// Returns [`WASI_HOST_C`] with a stub for each `vyrn` import in
/// `w2c_header`, the header wasm2c wrote.
///
/// Each stub prints `trap::extern_unavailable`'s sentence and exits 1, as every
/// engine does for a reached `extern`. wasm2c writes prototypes, so a stub must
/// match its arity; the signatures come from the header, not from a second
/// copy of `direct::extern_abi_sig`.
///
/// `VYRN_INSTANTIATE(inst)` passes `&g_<namespace>` for each namespace the
/// header's instantiate takes, in its order. A program with no reachable
/// `extern` has no `vyrn` import (`Module::sweep`). `VYRN_WAKE` is defined when
/// the module exports `__vyrn_wake`, a program that waits.
///
/// `foreign` are the module's C functions ([`crate::foreign`]), in order: each of
/// their imports calls its function on the instance's memory, and a call that
/// cannot be made ends the program as a trap does.
pub fn wasi_host_c(w2c_header: &str, foreign: &[crate::foreign::Row]) -> String {
    let mut stubs = String::new();
    let mut instantiate = String::from("(inst)");
    let mut wakes = false;
    let mut calls = String::new();
    let mut libraries: Vec<&String> = foreign.iter().map(|r| &r.library).collect();
    libraries.sort_unstable();
    libraries.dedup();
    for line in w2c_header.lines() {
        let line = line.trim();
        if !line.ends_with(");") {
            continue;
        }
        let Some(open) = line.find('(') else { continue };
        let Some((ret, sym)) = line[..open].rsplit_once(' ') else {
            continue;
        };
        let inner = line[open + 1..line.len() - 2].trim();
        if sym == "wasm2c_prog_instantiate" {
            for p in inner.split(',').skip(1) {
                let ns = p.trim().trim_start_matches("struct w2c_");
                instantiate.push_str(&format!(", &g_{}", ns.trim_end_matches('*')));
            }
            continue;
        }
        wakes |= sym == "w2c_prog_0x5F_vyrn_wake";
        if let Some(mangled) = sym.strip_prefix("w2c_vyrn__foreign_") {
            let name = demangle_w2c(mangled);
            if let Some(k) = foreign.iter().position(|r| r.import == name) {
                let library = libraries.iter().position(|l| **l == foreign[k].library);
                calls.push_str(&foreign_call(ret, sym, inner, k, library.unwrap_or(0)));
            }
            continue;
        }
        // The `vyrn` namespace's own: `vyrn_wait`'s are `w2c_vyrn__wait_`.
        let Some(mangled) = sym.strip_prefix("w2c_vyrn_") else {
            continue;
        };
        if !inner.starts_with("struct w2c_vyrn*") {
            continue;
        }
        let name = demangle_w2c(mangled);
        let params: Vec<String> = if inner.is_empty() || inner == "void" {
            Vec::new()
        } else {
            inner
                .split(',')
                .enumerate()
                .map(|(i, t)| format!("{} a{i}", t.trim()))
                .collect()
        };
        stubs.push_str(&format!(
            "{ret} {sym}({}) {{\n",
            if params.is_empty() {
                "void".to_string()
            } else {
                params.join(", ")
            }
        ));
        for i in 0..params.len() {
            stubs.push_str(&format!("    (void)a{i};\n"));
        }
        stubs.push_str(&format!(
            "    stop({:?});\n",
            vyrn_frontend::trap::extern_unavailable(&name)
        ));
        if ret != "void" {
            stubs.push_str("    return 0;\n");
        }
        stubs.push_str("}\n");
    }
    let mut block =
        format!("#define VYRN_INSTANTIATE(inst) wasm2c_prog_instantiate({instantiate})\n");
    if wakes {
        block.push_str("#define VYRN_WAKE 1\n");
    }
    let ops = host_ops(w2c_header);
    if !ops.is_empty() {
        let each: String = ops.iter().map(|x| format!(" OP({x})")).collect();
        block.push_str(&format!("#define VYRN_OPS(OP){each}\n"));
    }
    if ops.iter().any(|x| x == "socket") {
        block.push_str("#define VYRN_SOCKET 1\n");
    }
    if threads(w2c_header) {
        let stack = vyrn_frontend::trap::RUN_STACK_BYTES;
        block.push_str(&format!("#define VYRN_PAR 1\n#define VYRN_STACK {stack}\n"));
        if w2c_header.contains("vyrn_turns(") {
            block.push_str("#define VYRN_TURNS 1\n");
        }
    }
    if !stubs.is_empty() || !calls.is_empty() {
        // `stop` ends the program because of `why`, as a check that fails does.
        block.push_str("#define VYRN_STOPS 1\nstatic void stop(const char* why);\n");
    }
    if !stubs.is_empty() {
        block.push_str("struct w2c_vyrn {\n    int unused;\n};\nstatic struct w2c_vyrn g_vyrn;\n");
        block.push_str(&stubs);
    }
    if !calls.is_empty() {
        block.push_str(&format!("#define VYRN_FOREIGN {}\n", libraries.len()));
        block.push_str(
            "struct w2c_vyrn__foreign {\n    int unused;\n};\nstatic struct w2c_vyrn__foreign g_vyrn__foreign;\n",
        );
    }
    // The stack pointer is an address.
    let guest = match w2c_header.contains("u64* w2c_prog_0x5F_stack_pointer(") {
        true => "u64",
        false => "u32",
    };
    WASI_HOST_C
        .replace(FOREIGN_CALLS_MARKER, &calls)
        .replace(EXTERN_STUBS_MARKER, &block)
        .replacen(
            HEADER_MARKER,
            &format!("{w2c_header}\ntypedef {guest} guest;\n"),
            1,
        )
}

/// The import `sym` of the foreign function at `k` of the module's rows, on the memory of the
/// instance that calls it. One thread at a time is in the library, whose number is `library`.
fn foreign_call(ret: &str, sym: &str, params: &str, k: usize, library: usize) -> String {
    use std::fmt::Write;
    let f = crate::foreign::symbol(k);
    let mut c = format!("const char* {f}(unsigned char*, uint64_t*);\n{ret} {sym}(");
    let types: Vec<&str> = params.split(',').map(str::trim).collect();
    for (i, t) in types.iter().enumerate() {
        let _ = write!(c, "{}{t} a{i}", if i == 0 { "" } else { ", " });
    }
    let _ = write!(c, ") {{\n    (void)a0;\n    uint64_t s[{}];\n", types.len());
    for (i, t) in types.iter().enumerate().skip(1) {
        let _ = match *t {
            "f32" | "f64" => writeln!(c, "    memcpy(&s[{}], &a{i}, sizeof a{i});", i - 1),
            _ => writeln!(c, "    s[{}] = a{i};", i - 1),
        };
    }
    let _ = writeln!(
        c,
        "    const char* e = {f}(enter_c({library}), s);\n    leave_c({library});\n    if (e) stop(e);"
    );
    let _ = match ret {
        "void" => Ok(()),
        _ => writeln!(
            c,
            "    {ret} r;\n    memcpy(&r, s, sizeof r);\n    return r;"
        ),
    };
    c + "}\n"
}

/// Returns `w2c_c`, the C wasm2c wrote, with every function that returns
/// several values declared `sysv_abi`, so its two words come back in RAX:RDX.
///
/// The Windows x64 convention returns a 16-byte struct through a hidden
/// pointer, and clang fills it with one 16-byte load of the two words. When
/// the words were just stored one at a time, the store buffer cannot forward
/// that load (1.25x on membench's "stream open and close"). The module takes
/// no function's address (`Module::sweep`), so the declarations and the
/// definitions are every place the convention appears. wasm2c starts each of
/// them at column 0 with `struct wasm_multi_`, after `static ` on a
/// declaration.
pub fn sysv_multi_returns(w2c_c: &str) -> String {
    let mut out = String::with_capacity(w2c_c.len());
    for line in w2c_c.split_inclusive('\n') {
        let sig = line.strip_prefix("static ").unwrap_or(line);
        if sig.starts_with("struct wasm_multi_") && sig.contains('(') {
            out.push_str(&line[..line.len() - sig.len()]);
            out.push_str("__attribute__((sysv_abi)) ");
            out.push_str(sig);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Returns `w2c_c`, the C wasm2c wrote, with every load free but the stack probes'.
///
/// wasm2c passes the result of each load to an empty `asm`, so that a load past the memory
/// traps even where its result is unused. Clang then joins no two loads and moves none out
/// of a loop: a read of `xs[i]` loaded the array's address again for each element. The
/// module checks its indexes itself, and only the probe of a frame
/// (`wasm::Frame::probe`, the one `i64.load8_u`) has to trap by its address.
///
/// # Errors
///
/// If `w2c_c` defines the forced reads but not the probe's load exactly once: freeing the
/// others would free the probe too, and a stack overflow would pass unseen.
pub fn free_reads(w2c_c: &str) -> Result<String, String> {
    const FORCED: &str = "#define FORCE_READ_";
    const PROBE: &str = "DEFINE_LOAD(i64_load8_u, u8, u64, u64, FORCE_READ_INT)";
    if !w2c_c.lines().any(|l| l.starts_with(FORCED)) {
        return Ok(w2c_c.to_string());
    }
    let probes = w2c_c.lines().filter(|l| l.trim_end() == PROBE).count();
    if probes != 1 {
        return Err(format!(
            "wasm2c's C has the line `{PROBE}` {probes} times instead of once, so the check for \
             a stack overflow cannot be kept"
        ));
    }
    let mut out = String::with_capacity(w2c_c.len() + 64);
    for line in w2c_c.split_inclusive('\n') {
        if line.trim_end() == PROBE {
            out.push_str("#define PROBE_READ(var) __asm__(\"\" ::\"r\"(var));\n");
            out.push_str(&PROBE.replace("FORCE_READ_INT", "PROBE_READ"));
            out.push('\n');
        } else if let Some((head, _)) = line
            .split_once(" __asm__(")
            .filter(|(head, _)| head.starts_with(FORCED))
        {
            out.push_str(head);
            out.push('\n');
        } else {
            out.push_str(line);
        }
    }
    Ok(out)
}

/// Turns a wasm2c C symbol back into the imported name. wasm2c writes any byte
/// outside `[A-Za-z0-9_]` as `0x` and two hex digits (`_start` is `0x5Fstart`),
/// and a Vyrn identifier may hold any `is_alphabetic` char.
fn demangle_w2c(sym: &str) -> String {
    let b = sym.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'0' && i + 3 < b.len() && b[i + 1] == b'x' {
            if let Ok(v) = u8::from_str_radix(&sym[i + 2..i + 4], 16) {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Returns `found` unchanged, so a missing tool is a skip, unless
/// `VYRN_REQUIRE_TOOLS` is set. CI sets it, because there a tool is fetched on
/// purpose and its absence is a broken cache or path, not a choice.
///
/// # Panics
///
/// If `found` is `None` and `VYRN_REQUIRE_TOOLS` is set; the message names
/// `what` and the variable `var` that points at it.
pub fn require_tools(what: &str, var: &str, found: Option<PathBuf>) -> Option<PathBuf> {
    if found.is_none() && std::env::var_os("VYRN_REQUIRE_TOOLS").is_some() {
        panic!(
            "VYRN_REQUIRE_TOOLS is set and `{what}` was not found \u{2014} this run would have \
             silently skipped the checks that need it. Point `{var}` at the binary, or \
             unset VYRN_REQUIRE_TOOLS to allow the skip."
        );
    }
    found
}

/// The Windows last resort, a macro so the path and the reason that names it
/// are one string.
macro_rules! windows_clang {
    () => {
        r"C:\Program Files\LLVM\bin\clang.exe"
    };
}

/// Returns a clang: `$CLANG`, then `PATH`, then the default Windows install.
pub fn find_clang() -> Option<PathBuf> {
    clang_from().map(|(p, _, _)| p)
}

/// Returns the clang a build runs, the version it reports, and why that one.
///
/// clang is recorded, never pinned: it links against the host's
/// libc and linker, so no portable archive builds everywhere. Memoized for the
/// process, because `--version` is a spawn on a hot path.
pub fn clang_from() -> Option<(PathBuf, String, &'static str)> {
    static FOUND: OnceLock<Option<(PathBuf, String, &'static str)>> = OnceLock::new();
    FOUND.get_or_init(discover_clang).clone()
}

/// What `exe --version` prints, or `None` if it does not run or fails. Each
/// executable is asked once per process, since a spawn costs 10 ms and more; a
/// second caller waits for the first one's answer.
pub fn version_text(exe: &Path) -> Option<Arc<Vec<u8>>> {
    type Answer = Arc<OnceLock<Option<Arc<Vec<u8>>>>>;
    static ASKED: Mutex<BTreeMap<PathBuf, Answer>> = Mutex::new(BTreeMap::new());
    let answer = {
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        asked.entry(exe.to_path_buf()).or_default().clone()
    };
    let ask = || {
        let out = Command::new(exe).arg("--version").output().ok()?;
        out.status.success().then(|| Arc::new(out.stdout))
    };
    answer.get_or_init(ask).clone()
}

/// The first line of [`version_text`], trimmed and not normalized, or
/// [`UNKNOWN_VERSION`].
fn version(exe: &Path) -> String {
    version_text(exe)
        .and_then(|t| first_line(&t))
        .unwrap_or_else(|| UNKNOWN_VERSION.to_string())
}

/// The version of a tool that reports none.
pub const UNKNOWN_VERSION: &str = "unknown";

fn first_line(out: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(out);
    let line = text.lines().next()?.trim().to_string();
    (!line.is_empty()).then_some(line)
}

fn discover_clang() -> Option<(PathBuf, String, &'static str)> {
    if let Ok(c) = std::env::var("CLANG") {
        let p = PathBuf::from(c);
        if p.exists() {
            let v = version(&p);
            return Some((p, v, "override: environment"));
        }
    }
    // If `clang --version` runs from PATH, use the bare name.
    let named = PathBuf::from("clang");
    if version_text(&named).is_some() {
        let v = version(&named);
        return Some((named, v, "discovered: PATH"));
    }
    if cfg!(windows) {
        let default = PathBuf::from(windows_clang!());
        if default.exists() {
            let v = version(&default);
            return Some((default, v, concat!("discovered: ", windows_clang!())));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No `extern` import: one namespace to instantiate and no stub. One: the
    /// struct, and a stub at the header's arity, where a `String` argument crosses
    /// as two values. The host's wait is no `extern`, and its wake turns on the
    /// event loop.
    #[test]
    fn the_host_takes_its_extern_stubs_from_the_header() {
        let none = wasi_host_c(
            "void wasm2c_prog_instantiate(w2c_prog*, struct w2c_wasi__snapshot__preview1*);\n",
            &[],
        );
        assert!(none.contains("wasm2c_prog_instantiate((inst), &g_wasi__snapshot__preview1)"));
        assert!(!none.contains("struct w2c_vyrn {"));
        assert!(!none.contains("#define VYRN_WAKE"));
        assert!(!none.contains(EXTERN_STUBS_MARKER));

        let some = wasi_host_c(
            "struct w2c_vyrn;\n\
             void wasm2c_prog_instantiate(w2c_prog*, struct w2c_vyrn*, struct w2c_vyrn__wait*);\n\
             void w2c_vyrn_jsLog(struct w2c_vyrn*, u32, u64);\n\
             f64 w2c_vyrn_jsNow(struct w2c_vyrn*);\n\
             u64 w2c_vyrn__wait_sleep(struct w2c_vyrn__wait*, u64);\n\
             u32 w2c_prog_0x5F_vyrn_wake(w2c_prog*, u64, u32, u64);\n",
            &[],
        );
        assert!(some.contains("wasm2c_prog_instantiate((inst), &g_vyrn, &g_vyrn__wait)"));
        assert!(some.contains("#define VYRN_WAKE 1"));
        assert!(!some.contains("_wait_sleep` is not available"));
        assert!(some.contains("struct w2c_vyrn {"));
        assert!(some.contains("void w2c_vyrn_jsLog(struct w2c_vyrn* a0, u32 a1, u64 a2) {"));
        assert!(some.contains("f64 w2c_vyrn_jsNow(struct w2c_vyrn* a0) {"));
        // Only the non-void stub returns.
<<<<<<< HEAD
        assert!(some.contains("    stop(\"extern `jsNow` is not available on this target\");"));
        assert!(some.contains("\");\n    return 0;\n}"), "f64 returns");
        assert!(some.contains("\");\n}"), "void does not");
=======
        assert!(some.contains("stop(\"extern `jsNow` is not available on this target\");"));
        assert!(
            some.contains(" target\");\n    return 0;\n}"),
            "f64 returns"
        );
        assert!(some.contains(" target\");\n}"), "void does not");
>>>>>>> pages-find-their-libraries
        // A forward declaration is not a prototype and must not become a stub.
        assert!(!some.contains("struct w2c_vyrn; {"));
    }

    #[test]
    fn only_the_probe_forces_its_load() {
        let c = "#define FORCE_READ_INT(var) __asm__(\"\" ::\"r\"(var));\n\
                 #define FORCE_READ_FLOAT(var) __asm__(\"\" ::\"r\"(var));\n\
                 DEFINE_LOAD(i64_load, u64, u64, u64, FORCE_READ_INT)\n\
                 DEFINE_LOAD(i64_load8_u, u8, u64, u64, FORCE_READ_INT)\n";
        assert_eq!(
            free_reads(c).unwrap(),
            "#define FORCE_READ_INT(var)\n\
             #define FORCE_READ_FLOAT(var)\n\
             DEFINE_LOAD(i64_load, u64, u64, u64, FORCE_READ_INT)\n\
             #define PROBE_READ(var) __asm__(\"\" ::\"r\"(var));\n\
             DEFINE_LOAD(i64_load8_u, u8, u64, u64, PROBE_READ)\n"
        );
        let reworded = c.replace("i64_load8_u, u8,", "i64_load8_u, uint8_t,");
        let refused = free_reads(&reworded).unwrap_err();
        assert!(refused.contains("i64_load8_u"), "{refused}");
        assert!(refused.contains("0 times"), "{refused}");
        assert!(free_reads(&(c.to_string() + c)).is_err());
        let declared = "u64 w2c_prog_f1(w2c_prog*);\n";
        assert_eq!(free_reads(declared).unwrap(), declared);
    }

    /// The declaration and the definition change; the struct's own definition,
    /// a local of its type and a one-value function do not.
    #[test]
    fn only_multi_value_signatures_take_sysv_abi() {
        let c = "struct wasm_multi_jj {\n\
                 static struct wasm_multi_jj w2c_prog_f19(w2c_prog*, u64, u64);\n\
                 static u64 w2c_prog_f20(w2c_prog*, u32);\n\
                 struct wasm_multi_jj w2c_prog_f19(w2c_prog* instance, u64 var_p0, u64 var_p1) {\n\
                 \x20 struct wasm_multi_jj tmp = w2c_prog_f19(instance, 0, 0);\n";
        assert_eq!(
            sysv_multi_returns(c),
            "struct wasm_multi_jj {\n\
             static __attribute__((sysv_abi)) struct wasm_multi_jj w2c_prog_f19(w2c_prog*, u64, u64);\n\
             static u64 w2c_prog_f20(w2c_prog*, u32);\n\
             __attribute__((sysv_abi)) struct wasm_multi_jj w2c_prog_f19(w2c_prog* instance, u64 var_p0, u64 var_p1) {\n\
             \x20 struct wasm_multi_jj tmp = w2c_prog_f19(instance, 0, 0);\n"
        );
    }

    /// The C host defines each `crate::WASI_IMPORTS` call once, with its signature, and no other.
    /// wasm2c's header declares only the imports a program reaches, so the C compiler alone
    /// catches a missing or mistyped call only in a program that makes it.
    #[test]
    fn the_c_host_defines_exactly_the_declared_wasi_calls() {
        use std::collections::BTreeMap;
        use vyrn_frontend::loader::RtWord;
        let ty = |c: &str| match c {
            "uint32_t" => Some(RtWord::I32),
            "uint64_t" => Some(RtWord::I64),
            "guest" => Some(RtWord::Addr),
            _ => None,
        };
        let prefix = "w2c_wasi__snapshot__preview1_";
        let mut defined = BTreeMap::new();
        for (head, rest) in WASI_HOST_C
            .split(prefix)
            .zip(WASI_HOST_C.split(prefix).skip(1))
        {
            let (name, rest) = rest.split_once('(').expect("a definition");
            let (params, _) = rest.split_once(") {").expect("a definition");
            let ret = head.rsplit('\n').next().unwrap_or_default().trim();
            let params: Vec<RtWord> = params
                .split(',')
                .skip(1)
                .map(|p| ty(p.split_whitespace().next().unwrap_or_default()).expect(p))
                .collect();
            let old = defined.insert(name, (params, ty(ret).into_iter().collect()));
            assert!(old.is_none(), "{name} is defined twice");
        }
        let want: BTreeMap<_, (Vec<_>, Vec<_>)> = crate::WASI_IMPORTS
            .iter()
            .map(|(n, p, r)| (*n, (p.to_vec(), r.to_vec())))
            .collect();
        assert_eq!(defined, want);
    }

    /// A non-ASCII `extern fn` name is escaped by wasm2c, and the refusal must
    /// spell it as the other engines do.
    #[test]
    fn a_mangled_import_name_comes_back_as_the_name_the_program_wrote() {
        assert_eq!(demangle_w2c("jsAdd"), "jsAdd");
        assert_eq!(demangle_w2c("0x5Fstart"), "_start");
        assert_eq!(demangle_w2c("0xCE0xB4ata"), "\u{3b4}ata");
    }

    /// One test, so the variable is never raced; it restores it on exit.
    #[test]
    fn require_tools_fails_loud_only_when_the_environment_asks() {
        let saved = std::env::var_os("VYRN_REQUIRE_TOOLS");
        std::env::remove_var("VYRN_REQUIRE_TOOLS");
        assert!(require_tools("nothing", "NOTHING", None).is_none());

        std::env::set_var("VYRN_REQUIRE_TOOLS", "1");
        let missing = std::panic::catch_unwind(|| require_tools("nothing", "NOTHING", None));
        assert!(missing.is_err(), "a missing tool must not skip quietly");
        let here = PathBuf::from(".");
        assert_eq!(
            require_tools("here", "HERE", Some(here.clone())),
            Some(here)
        );

        match saved {
            Some(v) => std::env::set_var("VYRN_REQUIRE_TOOLS", v),
            None => std::env::remove_var("VYRN_REQUIRE_TOOLS"),
        }
    }
}
