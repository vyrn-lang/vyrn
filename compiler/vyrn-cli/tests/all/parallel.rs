//! Holds every output of the checker, the placer and the emitter independent of
//! how many threads type, build, place and emit bodies, and of the order they
//! take them in (`VYRN_THREADS`, `VYRN_SHUFFLE`). Each root is checked, reported by `vyrn
//! why --cost`, printed by `vyrn emit-lowered` and built to wasm, and every
//! byte must equal the one-thread run's: the typing refusals, the cost rows,
//! the placed releases and the facts the emitter reads.

use crate::common;
use common::*;
use std::path::Path;

/// The corpus's largest roots by lines read, and the root the checker
/// refuses most often: 170 lines of refusals across its bodies.
const ROOTS: &[&str] = &[
    "site/export.vyrn",
    "site/app/docshell.vyrn",
    "site/app/search.vyrn",
    "examples/pagesdemo.vyrn",
    "examples/graphql.vyrn",
    "examples/rest.vyrn",
    "compiler/vyrn-cli/tests/checker-rules.vyrn",
];

/// `(VYRN_THREADS, VYRN_SHUFFLE)`. The first run is the reference.
const RUNS: &[(&str, Option<&str>)] = &[("1", None), ("8", None), ("8", Some("7"))];

/// A program of three generators, one more than a load runs before it runs the
/// rest ahead. `wrap` writes a module that itself imports one, and `bad` stops
/// where `main` asks it to.
const GENERATORS: &[(&str, &str)] = &[
    (
        "kit.vyrn",
        "export gen fn kit(n: String) -> Code {\n\
         \x20   return vyrn\"export fn value() -> String { return \\{n} }\\n\"\n\
         }\n",
    ),
    (
        "wrap.vyrn",
        "export gen fn wrap(n: String) -> Code {\n\
         \x20   return vyrn\"import { kit } from \\\"./kit\\\"\\nimport { value } from kit(\\{n})\\nexport fn wrapped() -> String { return value() }\\n\"\n\
         }\n",
    ),
    (
        "bad.vyrn",
        "import { panic } from \"std/assert\"\n\
         export gen fn bad(n: String) -> Code {\n\
         \x20   if n == \"stop\" { panic(\"bad was asked to stop\") }\n\
         \x20   return vyrn\"export fn fine() -> String { return \\{n} }\\n\"\n\
         }\n",
    ),
];

/// `main` of [`GENERATORS`], which gives `bad` the text `ask`.
fn asks(ask: &str) -> String {
    format!(
        "import {{ print }} from \"std/io\"\n\
         import {{ kit }} from \"./kit\"\n\
         import {{ wrap }} from \"./wrap\"\n\
         import {{ bad }} from \"./bad\"\n\
         import {{ value }} from kit(\"one\")\n\
         import {{ wrapped }} from wrap(\"two\")\n\
         import {{ fine }} from bad(\"{ask}\")\n\
         import * as four from wrap(\"four\")\n\
         fn main() -> Int64 {{\n\
         \x20   print(value() + wrapped() + fine())\n\
         \x20   return 0\n\
         }}\n"
    )
}

/// A load with threads runs its generators before it reaches them, so what
/// they write, and what a failing one says, must be the one-thread load's.
#[test]
fn generators_run_side_by_side_write_and_refuse_as_one_after_another() {
    for (ask, says) in [("three", "onetwothree"), ("stop", "bad was asked to stop")] {
        let dir = scratch("generators");
        for (name, text) in GENERATORS {
            std::fs::write(dir.join(name), text).unwrap();
        }
        std::fs::write(dir.join("main.vyrn"), asks(ask)).unwrap();
        let run = |threads: &str, cmd: &str| {
            let out = vyrn()
                .current_dir(&*dir)
                .args([cmd, "main.vyrn"])
                .env("VYRN_THREADS", threads)
                .env("VYRN_GEN_CACHE_DIR", dir.join(format!("{cmd}{threads}")))
                .output()
                .expect("run vyrn");
            let text = norm(&out.stdout) + &norm(&out.stderr);
            (text, out.status.code())
        };
        for cmd in ["run", "emit-gen"] {
            let one = run("1", cmd);
            assert_eq!(one, run("4", cmd), "{cmd} with \"{ask}\"");
            assert!(cmd != "run" || one.0.contains(says), "{}", one.0);
        }
    }
}

/// The transcript of every command over `file`, and the wasm it built to
/// `wasm`, a path every run shares: `vyrn build` prints it.
fn outputs(file: &str, wasm: &Path, (threads, shuffle): (&str, Option<&str>)) -> (String, Vec<u8>) {
    let root = examples_dir().parent().unwrap().to_path_buf();
    let _ = std::fs::remove_file(wasm);
    // Each run writes its own generator cache, so each runs the generators.
    let cache = wasm.with_extension(format!("cache-{threads}-{}", shuffle.unwrap_or("0")));
    let wasm_arg = wasm.to_string_lossy().into_owned();
    let mut text = String::new();
    for args in [
        vec!["check", file],
        vec!["why", "--cost", file],
        vec!["emit-lowered", file],
        vec!["build", file, "--target", "wasm", "-o", &wasm_arg],
    ] {
        let mut cmd = vyrn();
        cmd.current_dir(&root)
            .args(&args)
            .env("VYRN_GEN_CACHE_DIR", &cache)
            .env("VYRN_THREADS", threads);
        match shuffle {
            Some(seed) => cmd.env("VYRN_SHUFFLE", seed),
            None => cmd.env_remove("VYRN_SHUFFLE"),
        };
        let o = cmd.output().expect("run vyrn");
        text.push_str(&format!("$ vyrn {} -> {:?}\n", args[0], o.status.code()));
        text.push_str(&norm(&o.stdout));
        text.push_str(&norm(&o.stderr));
    }
    (text, std::fs::read(wasm).unwrap_or_default())
}

#[test]
#[ignore = "runs the largest roots on one thread and many; run explicitly: cargo test -p vyrn-cli --test all -- --ignored parallel::"]
fn every_output_is_the_same_on_one_thread_many_and_a_shuffled_order() {
    let mut failures = Vec::new();
    for file in ROOTS {
        let out = scratch("parallel");
        let wasm = out.join("out.wasm");
        let (want, want_wasm) = outputs(file, &wasm, RUNS[0]);
        for &run in &RUNS[1..] {
            let (got, got_wasm) = outputs(file, &wasm, run);
            let name = format!("{run:?}");
            if let Some(d) = first_diff(file, "1 thread", &want, &name, &got) {
                failures.push(d);
            }
            if got_wasm != want_wasm {
                failures.push(format!("  {file}: the wasm differs under {name}\n"));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
