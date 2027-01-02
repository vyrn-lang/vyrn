//! The native route against the engine: every corpus
//! program built with `vyrn build` prints the same stdout and stderr bytes and
//! exits with the same code as its wasm under the `wasmtime` CLI.
//!
//! The comparison is on raw bytes. wasmtime runs the module of a web build, as
//! its WASI takes no memory with 64-bit addresses, which a native program has. So
//! the gate holds the host (`wasi_host.c`) and the width of an address.
//!
//! The comparisons are ignored by default. They need clang, wasmtime, and a
//! wabt release with simde under `tools/` (or `$VYRN_WASM2C` and `$VYRN_SIMDE`).
//! The tests of the native cache and of the split need no wasmtime and run on
//! every host. A missing tool is a SKIP; `VYRN_REQUIRE_TOOLS` turns the skip
//! into a failure.

mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The tools a native build needs.
fn native_tools() -> Option<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let wasm2c = match vyrn_codegen::toolchain::wasm2c_from(&root) {
        Ok(found) => found.map(|t| t.exe),
        Err(e) => panic!("{e}"),
    };
    require_tools("wasm2c", "VYRN_WASM2C", wasm2c)?;
    let simde = vyrn_codegen::toolchain::simde_from(&root).map(|(p, _)| p);
    require_tools("simde", "VYRN_SIMDE", simde)?;
    require_tools("clang", "CLANG", vyrn_codegen::toolchain::find_clang())?;
    Some(())
}

/// The example that flushes a directory to the disk.
const FLUSHES_A_DIRECTORY: &str = "file_operations.vyrn";

/// The wasmtime the route is compared against, when a native build has its tools too.
fn route_tools() -> Option<PathBuf> {
    native_tools()?;
    wasmtime()
}

#[test]
#[ignore = "needs clang, wasmtime, wasm2c and simde; run explicitly: cargo test -p vyrn-cli --release --test route -- --ignored"]
fn every_example_agrees_between_the_wasm2c_route_and_the_wasm_engine() {
    let Some(wasmtime) = route_tools() else {
        eprintln!("SKIP: the wasm2c route's tools are not all present");
        return;
    };
    let dir = examples_dir();
    let out_dir = scratch("route-corpus");

    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no examples found in {}", dir.display());

    let mut failures: Vec<String> = Vec::new();
    let (mut checked, mut skipped) = (0usize, 0usize);
    for path in &names {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        // Each exclusion is a program that cannot be compared: two lists that
        // never build, one whose imports only a browser page supplies, and one
        // whose trap the `wasmtime` CLI words itself.
        let skip = KNOWN_DIVERGENT
            .iter()
            .map(|(n, why)| (*n, *why))
            .chain(EXPECTED_CHECK_FAILURE.iter().map(|(n, why, _)| (*n, *why)))
            .chain([("mallocround.vyrn", "it fills a 32-bit memory")])
            .chain(
                WASM_ONLY
                    .iter()
                    .chain(ENGINE_TRAP)
                    .map(|(n, why)| (*n, *why)),
            )
            .find(|(n, _)| *n == name);
        if let Some((_, why)) = skip {
            eprintln!("SKIP  {name}  ({why})");
            skipped += 1;
            continue;
        }
        let stdin_fixture = path.with_extension("stdin");
        let prog_args = read_args(&path.with_extension("args"));

        let exe = out_dir.join(format!("{name}.exe"));
        let build = vyrn()
            .args(["build", "--clang"])
            .arg(path)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("build");
        if !build.status.success() {
            failures.push(format!(
                "{name}: wasm2c route build failed:\n{}{}",
                norm(&build.stdout),
                norm(&build.stderr)
            ));
            continue;
        }
        let mut route_cmd = Command::new(&exe);
        route_cmd.args(&prog_args);
        let r = run_io(route_cmd, &dir, &stdin_fixture);

        let module = out_dir.join(format!("{name}.web.wasm"));
        let web = (vyrn().args(["build", "--target", "wasm"]).arg(path))
            .arg("-o")
            .arg(&module)
            .output()
            .expect("build for the web");
        if !web.status.success() {
            failures.push(format!("{name}: web build failed:\n{}", norm(&web.stderr)));
            continue;
        }
        // The `wasmtime` CLI supplies neither the host's waits nor its workers, and its
        // `fd_sync` refuses a directory, so `vyrn run` is the reference for a module that
        // needs one of these.
        let hosted = std::fs::read(&module).is_ok_and(|bytes| {
            [
                vyrn_codegen::direct::WAIT_IMPORTS,
                vyrn_codegen::direct::PAR_IMPORTS,
            ]
            .iter()
            .any(|import| bytes.windows(import.len()).any(|w| w == import.as_bytes()))
        });
        let mut wasm_cmd = if hosted || name == FLUSHES_A_DIRECTORY {
            let mut run = vyrn();
            run.arg("run").arg(path);
            run
        } else {
            let mut run = Command::new(&wasmtime);
            // The guest sees the environment the native binary does, fixed clock and seed included.
            run.args(["run", "--dir", ".", "-S", "inherit-env"]);
            run.arg(&module);
            run
        };
        wasm_cmd.args(&prog_args);
        let w = run_io(wasm_cmd, &dir, &stdin_fixture);

        let (r_code, w_code) = (r.status.code(), w.status.code());
        if r.stdout != w.stdout || r.stderr != w.stderr || r_code != w_code {
            let (r_out, w_out) = (norm(&r.stdout), norm(&w.stdout));
            let (r_err, w_err) = (norm(&r.stderr), norm(&w.stderr));
            failures.push(format!(
                "{name}: ROUTE DIVERGED\n  exit: wasm2c {r_code:?} vs wasm {w_code:?}\n{}{}",
                first_diff("stdout", "wasm2c", &r_out, "wasm", &w_out).unwrap_or_default(),
                first_diff("stderr", "wasm2c", &r_err, "wasm", &w_err).unwrap_or_default(),
            ));
            continue;
        }
        checked += 1;
        eprintln!("ok    {name}");
    }
    eprintln!(
        "\nroute: {checked} checked, {skipped} skipped, {} failed",
        failures.len()
    );
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// The examples the `wasmtime` CLI cannot stand in for: a `WASM_ONLY` example
/// calls an `extern fn` whose `vyrn` import namespace only a browser page
/// supplies, and an `ENGINE_TRAP` example ends in a stack overflow the CLI words
/// itself. `vyrn run` is the reference for both; `examples/expected` pins each
/// exit code.
#[test]
#[ignore = "needs clang, wasm2c and simde; run explicitly: cargo test -p vyrn-cli --release --test route -- --ignored"]
fn the_examples_the_cli_cannot_run_agree_between_the_route_and_vyrn_run() {
    if route_tools().is_none() {
        eprintln!("SKIP: the wasm2c route's tools are not all present");
        return;
    }
    let dir = examples_dir();
    let out_dir = scratch("route-trap");
    for (name, _) in WASM_ONLY.iter().chain(ENGINE_TRAP) {
        let path = dir.join(name);
        let engine = vyrn().arg("run").arg(&path).output().expect("vyrn run");

        let exe = out_dir.join(format!("{name}.exe"));
        let build = vyrn()
            .args(["build", "--clang"])
            .arg(&path)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("build");
        assert!(
            build.status.success(),
            "{name}: the route must build it:\n{}{}",
            norm(&build.stdout),
            norm(&build.stderr)
        );
        let route = Command::new(&exe).output().expect("run the route's binary");
        assert_eq!(
            route.status.code(),
            engine.status.code(),
            "{name}: exit code"
        );
        assert_eq!(
            norm(&route.stderr),
            norm(&engine.stderr),
            "{name}: stderr byte-identical"
        );
        assert_eq!(
            norm(&route.stdout),
            norm(&engine.stdout),
            "{name}: stdout identical too"
        );
    }
}

/// `--wasm-opt` rewrites the module and keeps what the program prints: one
/// float-heavy example, built natively with and without it.
#[test]
#[ignore = "needs clang, wasm2c, simde and wasm-opt; run explicitly: cargo test -p vyrn-cli --release --test route -- --ignored"]
fn wasm_opt_rewrites_the_module_and_keeps_the_output() {
    if route_tools().is_none() {
        eprintln!("SKIP: the wasm2c route's tools are not all present");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = vyrn_codegen::toolchain::wasm_opt_from(&root).unwrap_or_else(|e| panic!("{e}"));
    if require_tools("wasm-opt", "VYRN_WASM_OPT", found.map(|(p, _)| p)).is_none() {
        eprintln!("SKIP: wasm-opt is not present");
        return;
    }
    let path = examples_dir().join("nbody.vyrn");
    let out_dir = scratch("route-wasm-opt");
    let built = |name: &str, flag: Option<&str>| {
        let exe = out_dir.join(name);
        let build = vyrn()
            .args(flag)
            .args(["build", "--clang"])
            .arg(&path)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("build");
        assert!(
            build.status.success(),
            "{name}:\n{}{}",
            norm(&build.stdout),
            norm(&build.stderr)
        );
        let run = Command::new(&exe).output().expect("run");
        (std::fs::read(exe.with_extension("wasm")).unwrap(), run)
    };
    let (plain_wasm, plain) = built("plain.exe", None);
    let (opt_wasm, opt) = built("opt.exe", Some("--wasm-opt"));
    assert_ne!(
        plain_wasm, opt_wasm,
        "--wasm-opt left the module as emitted"
    );
    assert_eq!(opt.status.code(), plain.status.code());
    assert_eq!(norm(&opt.stdout), norm(&plain.stdout));
    assert_eq!(norm(&opt.stderr), norm(&plain.stderr));
}

/// Native builds under a home of their own, so their cache starts empty.
struct Fresh {
    dir: Scratch,
    wasm2c: PathBuf,
    simde: PathBuf,
}

impl Fresh {
    /// The pinned tools live under the real home, so they are resolved there
    /// and handed over by override.
    fn new(name: &str) -> Fresh {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let wasm2c = vyrn_codegen::toolchain::wasm2c_from(&root);
        Fresh {
            dir: scratch(name),
            wasm2c: wasm2c.unwrap().unwrap().exe,
            simde: vyrn_codegen::toolchain::simde_from(&root).unwrap().0,
        }
    }

    /// What the binary built from `path` prints.
    fn prints(&self, path: &Path) -> String {
        let home = self.dir.join("home");
        let exe = self.dir.join("built.exe");
        let build = vyrn()
            .env("VYRN_WASM2C", &self.wasm2c)
            .env("VYRN_SIMDE", &self.simde)
            .env("USERPROFILE", &home)
            .env("HOME", &home)
            .args(["build", "--clang"])
            .arg(path)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("build");
        assert!(build.status.success(), "{}", norm(&build.stderr));
        assert_eq!(norm(&build.stderr), "", "a native build warns");
        norm(&Command::new(&exe).output().expect("run").stdout)
    }

    /// The one toolchain directory of the cache.
    fn cache(&self) -> PathBuf {
        let mut dirs = std::fs::read_dir(self.dir.join("home/.vyrn/cache/native")).unwrap();
        dirs.next().unwrap().unwrap().path()
    }

    /// The cached objects of the programs' own code, by name.
    fn parts(&self) -> std::collections::BTreeSet<String> {
        std::fs::read_dir(self.cache())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("part-") && n.ends_with(".o"))
            .collect()
    }
}

/// A cached object that fails its `.sum` is rebuilt, never linked: a truncated
/// object and a deleted one both leave the build green and its output the same.
#[test]
fn a_damaged_native_cache_entry_is_rebuilt() {
    if native_tools().is_none() {
        eprintln!("SKIP: the wasm2c route's tools are not all present");
        return;
    }
    let path = examples_dir().join("nbody.vyrn");
    let fresh = Fresh::new("route-native-cache");
    let want = fresh.prints(&path);
    let part = fresh.parts().pop_first().unwrap();
    for name in ["wasm-rt-impl.o", part.as_str()] {
        let entry = fresh.cache().join(name);
        // A COFF object carries its build time, so a rebuild matches in length only.
        let whole = std::fs::read(&entry).unwrap();
        std::fs::write(&entry, &whole[..whole.len() / 2]).unwrap();
        assert_eq!(fresh.prints(&path), want);
        assert_eq!(std::fs::read(&entry).unwrap().len(), whole.len(), "{name}");
        std::fs::remove_file(&entry).unwrap();
        assert_eq!(fresh.prints(&path), want);
        assert!(entry.exists(), "{name}");
    }
}

/// `build --quick` finds no clang, no wabt and no simde, and needs none, for a program that
/// opens TLS sessions and one that calls the library of `std/gpu` too. Its bytes depend
/// neither on the folder nor on the number of threads.
#[test]
fn a_quick_build_needs_no_tools() {
    if vyrn_x64::target::Arch::HERE.is_none() {
        eprintln!("SKIP: vyrn-x64 writes no program for this machine");
        return;
    }
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    quick_build_is_whole(&examples_dir().join("nbody.vyrn"));
    quick_build_is_whole(&here.join("tests/fetch/tls.vyrn"));
    quick_build_is_whole(&here.join("../../site/guide/gpumap.vyrn"));
}

/// A value worked out for nothing is worked out again where it is used.
#[test]
fn a_quick_build_keeps_what_follows_a_dropped_value() {
    if vyrn_x64::target::Arch::HERE.is_none() {
        eprintln!("SKIP: vyrn-x64 writes no program for this machine");
        return;
    }
    let dir = scratch("quick-dropped");
    let path = dir.join("dropped.vyrn");
    std::fs::write(
        &path,
        "import { print } from \"std/io\"

fn product(a: Int64, b: Int64) -> Int64 {
    a * b
    return a * b
}

fn square(a: Int64) -> Int64 {
    return a * a
}

fn called(a: Int64) -> Int64 {
    square(a)
    return square(a)
}

fn divided(a: Int64, b: Int64) -> Int64 {
    a / b
    return a / b * 100 + a % b
}

fn read(xs: Array<Int64>, i: Int64) -> Int64 {
    xs[i]
    return xs[i]
}

fn main() -> Int64 {
    print(product(7, 3))
    print(called(9))
    print(divided(47, 5))
    print(read([4, 5, 6], 2))
    return 0
}
",
    )
    .unwrap();
    quick_build_is_whole(&path);
}

/// An address that is read for the last time before a call waits in its slot, and the call
/// saves a register there: the second `copy` of `kept` then shares its array.
#[test]
fn a_quick_build_keeps_what_waits_in_a_slot() {
    if vyrn_x64::target::Arch::HERE.is_none() {
        eprintln!("SKIP: vyrn-x64 writes no program for this machine");
        return;
    }
    let dir = scratch("quick-waits");
    let path = dir.join("waits.vyrn");
    std::fs::write(
        &path,
        "import { print } from \"std/io\"

type Small = {
    a: Float64,
    b: Float64,
    list: Array<Int64>,
}

type Names = {
    names: Array<String>,
}

type Large = {
    rows: Array<Array<Int32>>,
    one: Small,
    two: Small,
}

type Any = Small | Names | Large

fn main() -> Int64 {
    let mut kept: Small = Small { a: 1.0, b: 1.0, list: [2] }
    for i in 0..1 {
        if i == 0 {
            let mut all: Array<Any> = [Small { a: 3.5, b: 0.1, list: [i] }, Large { rows: [[Int32(3)], [Int32(0)]], one: kept.copy(), two: kept.copy() }]
        }
    }
    kept.list[kept.list.length - 1] += 1
    for i in 0..1 {
        let lanes = Simd<Float64, 2>.of([1.0, 1.0])
        for k in 0..2 {
            let y = lanes.lane(k)
            print(y)
        }
    }
    print(kept.list)
    return 0
}
",
    )
    .unwrap();
    quick_build_is_whole(&path);
}

/// Each worker holds a memory of its own, and a computer may have many threads. A worker that
/// gets no memory is one worker fewer: the last run leaves room for one or two.
#[test]
fn a_program_with_many_workers_has_memory_for_all() {
    if vyrn_x64::target::Arch::HERE.is_none() {
        eprintln!("SKIP: vyrn-x64 writes no program for this machine");
        return;
    }
    let dir = scratch("quick-workers");
    let path = dir.join("workers.vyrn");
    std::fs::write(
        &path,
        "import { print } from \"std/io\"
import { parallelMap } from \"std/parallel\"

fn filled(n: Int64) -> Int64 {
    let mut xs: Array<Int64> = []
    for i in 0..n {
        xs.push(i % 7)
    }
    let mut sum = 0
    for x in xs {
        sum += x
    }
    return sum
}

fn main() -> Int64 {
    let mut sizes: Array<Int64> = []
    for i in 0..200 {
        sizes.push(if i % 50 == 0 { 3000000 } else { 1000 + i })
    }
    print(parallelMap(sizes, n -> filled(n)))
    return 0
}
",
    )
    .unwrap();
    let built = quick_build_is_whole(&path);
    let exe = built.join("built.exe");
    let prints = |run: &mut Command| {
        let out = run.output().expect("run the program");
        assert_eq!(norm(&out.stderr), "");
        assert!(out.status.success());
        norm(&out.stdout)
    };
    let want = prints(Command::new(&exe).env("VYRN_WORKERS", "1"));
    for many in ["64", "300"] {
        assert_eq!(prints(Command::new(&exe).env("VYRN_WORKERS", many)), want);
    }
    if cfg!(target_os = "linux") {
        let mut few = Command::new("sh");
        few.args(["-c", "ulimit -v 40000000 && exec \"$0\""])
            .arg(&exe);
        assert_eq!(prints(few.env("VYRN_WORKERS", "64")), want);
    }
}

/// The division ends the program on each way, so the arm of the `parallel` loop that starts
/// threads stands at the end of the function. It goes on to the `print`, as the other arm does.
#[test]
fn a_quick_build_comes_back_from_an_arm_it_set_aside() {
    if vyrn_x64::target::Arch::HERE.is_none() {
        eprintln!("SKIP: vyrn-x64 writes no program for this machine");
        return;
    }
    let dir = scratch("quick-aside");
    let path = dir.join("aside.vyrn");
    std::fs::write(
        &path,
        "import { print } from \"std/io\"
import { Cpu, Kernels } from \"std/gpu/kernels\"

fn main() -> Int64 {
    let mut a: Array<Int64> = [1]
    let none = a.length - 1
    parallel i in Cpu.threads().lanes(a.length) {
        a[i] = 3
    }
    print(a)
    print(3 % none)
    return 0
}
",
    )
    .unwrap();
    quick_build_is_whole(&path);
}

/// Builds the program at `path` with `--quick` and holds it against `vyrn run`. Returns the
/// folder of `built.exe`.
fn quick_build_is_whole(path: &Path) -> Scratch {
    let dirs = [scratch("quick-one"), scratch("quick-four")];
    let build = |dir: &Path, threads: &str| {
        let exe = dir.join("built.exe");
        let built = vyrn()
            .args(["build", "--quick"])
            .arg(path)
            .arg("-o")
            .arg(&exe)
            .env("HOME", dir)
            .env("PATH", dir)
            .env("CLANG", dir.join("none"))
            .env("VYRN_WASM2C", dir.join("none"))
            .env("VYRN_SIMDE", dir.join("none"))
            .env("VYRN_THREADS", threads)
            .output()
            .expect("build --quick");
        assert!(built.status.success(), "{}", norm(&built.stderr));
        assert_eq!(norm(&built.stderr), "");
        exe
    };
    let (one, four) = (build(&dirs[0], "1"), build(&dirs[1], "4"));
    assert!(std::fs::read(&one).unwrap() == std::fs::read(&four).unwrap());
    let run = vyrn().arg("run").arg(path).output().expect("vyrn run");
    let own = Command::new(&one).output().expect("run the program");
    assert_eq!(norm(&own.stdout), norm(&run.stdout));
    assert_eq!(own.status.code(), run.status.code());
    let [one, _] = dirs;
    one
}

/// A native program names no folder of the tools it was built with.
#[test]
fn a_native_program_holds_no_path_of_its_tools() {
    if native_tools().is_none() {
        eprintln!("SKIP: the wasm2c route's tools are not all present");
        return;
    }
    let fresh = Fresh::new("route-no-path");
    fresh.prints(&examples_dir().join("nbody.vyrn"));
    let exe = std::fs::read(fresh.dir.join("built.exe")).unwrap();
    let text = String::from_utf8_lossy(&exe).replace('\\', "/");
    let at = text.find("/wasm2c/wasm-rt");
    assert_eq!(
        at.map(|i| text[..i].chars().rev().take(99).collect::<String>()),
        None
    );
}

/// A module of 128 KiB compiles in several objects, prints what `vyrn run`
/// prints, and compiles one object again when one constant changes. Each
/// function returns two values through a small one that other objects call too.
#[test]
fn a_large_module_compiles_in_parts() {
    if native_tools().is_none() {
        eprintln!("SKIP: the wasm2c route's tools are not all present");
        return;
    }
    let fresh = Fresh::new("route-split");
    let path = fresh.dir.join("large.vyrn");
    let write = |constant: u32| {
        let step = |i: u32| format!("    n = (n * {} + {i}) % 1000003\n", 2 * i + 3);
        let steps: String = (0..40).map(step).collect();
        let mut text = String::from(
            "import { print } from \"std/io\"\n\n\
             type Pair = { a: Int64, b: Int64 }\n\n\
             fn pair(a: Int64, b: Int64) -> Pair {\n    return Pair { a: a, b: b % 7 }\n}\n\n",
        );
        let mut calls = String::new();
        for f in 0..250 {
            let first = if f == 100 { constant } else { 11 };
            text += &format!(
                "fn f{f}(x: Int64) -> Pair {{\n    let mut n = x + {first}\n{steps}    return pair(n, x)\n}}\n\n"
            );
            calls += &format!("    let p{f} = f{f}(n)\n    n = p{f}.a + p{f}.b\n");
        }
        text += &format!(
            "fn main() -> Int64 {{\n    let mut n = 1\n{calls}    print(n)\n    return 0\n}}\n"
        );
        std::fs::write(&path, text).unwrap();
        let run = vyrn().arg("run").arg(&path).output().expect("vyrn run");
        assert!(run.status.success(), "{}", norm(&run.stderr));
        norm(&run.stdout)
    };
    let want = write(11);
    assert_eq!(fresh.prints(&path), want);
    let before = fresh.parts();
    assert!(before.len() > 2, "{before:?}");
    assert_eq!(fresh.prints(&path), want);
    assert_eq!(fresh.parts(), before, "an unchanged program compiled again");
    let want = write(12);
    assert_eq!(fresh.prints(&path), want);
    assert_eq!(fresh.parts().difference(&before).count(), 1);
}
