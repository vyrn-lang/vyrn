//! Every value-boundary check the engines carry: one row per rule, the engines
//! that state it themselves, and a program that fires it.
//!
//! A carrier is one engine's own statement of the condition; the wording is one
//! table (`vyrn_frontend::trap`). An engine that calls another carrier's
//! statement is not a carrier. The test runs each program under wasm and native
//! and asserts identical output. The native column needs clang and skips
//! without it, unless `VYRN_REQUIRE_TOOLS` is set.

use crate::common;
use common::*;

use std::path::{Path, PathBuf};

/// One engine's own statement of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carrier {
    Native,
    Wasm,
    Vyrn,
}

/// One row of the census: a rule, who states it, and a program that fires it.
pub struct Row {
    /// The rule's key, and the stem of its program under `tests/boundaries/`.
    pub rule: &'static str,
    /// Every engine that states the rule itself; `len()` is the copy count.
    pub carriers: &'static [Carrier],
}

/// Every value-boundary rule. The carriers were read,
/// not grepped: a mention of a wording is not a statement of a rule.
pub const ROWS: &[Row] = &[
    Row {
        rule: "array-index",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "string-index",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "int-div-zero",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "int-rem-zero",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "int-div-overflow",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "shift-range",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "int-narrowing",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "float-to-int",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    // The predicate and its refusal are a generated Vyrn function per
    // declaration (`vyrn_frontend::ctor`).
    Row {
        rule: "where-scalar",
        carriers: &[Carrier::Vyrn],
    },
    Row {
        rule: "where-record",
        carriers: &[Carrier::Vyrn],
    },
    // The end of a group of stores into a record's fields calls the same
    // constructor.
    Row {
        rule: "where-group",
        carriers: &[Carrier::Vyrn],
    },
    // The emitter writes a result clause's check before each return.
    Row {
        rule: "where-result",
        carriers: &[Carrier::Wasm],
    },
    // The emitter writes a `let` clause's check after each write of the
    // binding.
    Row {
        rule: "where-let",
        carriers: &[Carrier::Wasm],
    },
    // The check over the bytes is `std/text`'s `stringFault`, which every engine
    // calls; each engine keeps only the build, which allocates.
    Row {
        rule: "string-utf8",
        carriers: &[Carrier::Vyrn],
    },
    // The file rows keep their carriers: their bytes are never an `Array<UInt8>`,
    // so calling `stringFault` would copy every file read.
    Row {
        rule: "path-nul",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "file-utf8",
        carriers: &[Carrier::Native, Carrier::Vyrn],
    },
    Row {
        rule: "io-status",
        carriers: &[Carrier::Native, Carrier::Vyrn],
    },
    Row {
        rule: "stack-exhausted",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    // The shadow stack's own overflow: a frame push below the floor.
    Row {
        rule: "stack-floor",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "region-depth",
        carriers: &[Carrier::Native, Carrier::Wasm],
    },
    Row {
        rule: "json-decode",
        carriers: &[Carrier::Vyrn],
    },
    Row {
        rule: "char-boundary",
        carriers: &[Carrier::Vyrn],
    },
];

fn programs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("boundaries")
        .canonicalize()
        .expect("tests/boundaries")
}

/// One run's comparable output, CRLF-normalised by [`norm`]: a native binary on
/// Windows writes `\r\n`.
#[derive(PartialEq, Eq)]
struct Answer {
    out: String,
    err: String,
    code: String,
}

impl std::fmt::Display for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "exit {}\n  stdout {:?}\n  stderr {:?}",
            self.code, self.out, self.err
        )
    }
}

fn answer(out: std::process::Output) -> Answer {
    Answer {
        out: norm(&out.stdout),
        err: runtime_err(&out.stderr),
        code: out
            .status
            .code()
            .map_or("none".to_string(), |c| c.to_string()),
    }
}

#[test]
fn every_boundary_row_says_the_same_thing_in_every_engine() {
    let dir = programs_dir();
    let native = vyrn_codegen::toolchain::find_clang();
    let native = require_tools("clang", "VYRN_CLANG", native).is_some();
    if !native {
        eprintln!("SKIP the native column (no clang); the wasm column still runs");
    }
    let scratch = scratch("boundaries");

    let mut failures: Vec<String> = Vec::new();
    for row in ROWS {
        let file = format!("{}.vyrn", row.rule);
        assert!(
            dir.join(&file).exists(),
            "row `{}` has no program: {}",
            row.rule,
            dir.join(&file).display()
        );
        let wasm = {
            let mut cmd = vyrn();
            cmd.arg("run");
            cmd.arg(&file);
            answer(run_io(cmd, &dir, &dir.join("nostdin")))
        };
        if !native {
            eprintln!("ok    {:<16} wasm answered {wasm}", row.rule);
            continue;
        }
        let exe = scratch.join(format!("{}.exe", row.rule));
        let build = vyrn()
            .current_dir(&dir)
            .arg("build")
            .arg(&file)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("build");
        if !build.status.success() {
            failures.push(format!(
                "{}: native build failed:\n{}{}",
                row.rule,
                norm(&build.stdout),
                norm(&build.stderr)
            ));
            continue;
        }
        let got = answer(run_io(
            std::process::Command::new(&exe),
            &dir,
            &dir.join("nostdin"),
        ));
        if wasm != got {
            failures.push(format!(
                "{}: wasm and native differ\n  wasm   {wasm}\n  native {got}",
                row.rule
            ));
            continue;
        }
        eprintln!("ok    {:<16} wasm == native", row.rule);
    }

    let copies: usize = ROWS.iter().map(|r| r.carriers.len()).sum();
    eprintln!(
        "\nboundaries: {} rows, {copies} copies, {} failed{}",
        ROWS.len(),
        failures.len(),
        if native { "" } else { " (native skipped)" }
    );
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// The native overflow trap runs on the overflowed stack, below the exception
/// frame Windows writes there, and the CPU's XSAVE state sizes that frame. A
/// frame 12 KiB wider still ends in the `stack-exhausted` row's sentence.
#[cfg(windows)]
#[test]
fn the_stack_row_survives_a_wider_exception_frame() {
    use vyrn_codegen::toolchain::{find_clang, simde_from, wasm2c_from};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let w2c = wasm2c_from(&root).unwrap_or_else(|e| panic!("{e}"));
    let w2c_exe = w2c.as_ref().map(|t| t.exe.clone());
    let simde = simde_from(&root).map(|(p, _)| p);
    let (Some(_), Some(simde), Some(clang)) = (
        require_tools("wasm2c", "VYRN_WASM2C", w2c_exe),
        require_tools("simde", "VYRN_SIMDE", simde),
        require_tools("clang", "VYRN_CLANG", find_clang()),
    ) else {
        eprintln!("SKIP: the native route's tools are missing");
        return;
    };
    let w2c = w2c.expect("wasm2c");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("boundaries");
    let scratch = scratch("boundaries-frame");
    let exe = scratch.join("stack.exe");
    let build = vyrn()
        .current_dir(&dir)
        .args(["build", "--clang"])
        .arg("stack-exhausted.vyrn")
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("build");
    assert!(build.status.success(), "{}", norm(&build.stderr));
    // The program's C and its host again, with the wider frame linked in.
    let c = scratch.join("stack.w2c.c");
    let translated = std::process::Command::new(&w2c.exe)
        .args(["--enable-memory64", "-n", "prog"])
        .arg(exe.with_extension("wasm"))
        .arg("-o")
        .arg(&c)
        .output()
        .expect("wasm2c");
    assert!(translated.status.success(), "{}", norm(&translated.stderr));
    let header = std::fs::read_to_string(c.with_extension("h")).expect("wasm2c's header");
    let host = scratch.join("stack.host.c");
    std::fs::write(&host, vyrn_codegen::toolchain::wasi_host_c(&header, &[])).unwrap();
    let wide = scratch.join("wide.exe");
    let link = std::process::Command::new(clang)
        .arg(&c)
        .arg(&host)
        .arg(dir.join("stack-exhausted-frame.c"))
        .arg(w2c.runtime.join("wasm-rt-impl.c"))
        .arg(w2c.runtime.join("wasm-rt-mem-impl.c"))
        .arg(format!("-I{}", w2c.include.display()))
        .arg(format!("-I{}", w2c.runtime.display()))
        .arg(format!("-I{}", simde.display()))
        .arg("-DWASM_RT_NONCONFORMING_UNCHECKED_STACK_EXHAUSTION=1")
        .arg("-Dwmain=vyrn_host_main")
        .arg("-O2")
        .arg("-lbcrypt")
        .arg("-o")
        .arg(&wide)
        .output()
        .expect("clang");
    assert!(link.status.success(), "{}", norm(&link.stderr));
    let got = answer(run_io(
        std::process::Command::new(&wide),
        &dir,
        &dir.join("nostdin"),
    ));
    let trap = vyrn_frontend::trap::line(vyrn_frontend::trap::STACK_EXHAUSTED);
    assert_eq!(got.err, trap, "{got}");
    assert_eq!(got.code, "1", "{got}");
}
