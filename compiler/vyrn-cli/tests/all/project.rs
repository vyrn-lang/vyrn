//! Project mode: `vyrn new`, manifest-driven `run`/`check`, bare-specifier
//! dependencies, and `vyrn deps`. No clang needed.

use std::path::PathBuf;
use std::process::Command;

use crate::common;
use common::scratch;

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

#[test]
fn new_scaffolds_a_runnable_project() {
    let dir = scratch("scaffold");
    let out = vyrn()
        .current_dir(&dir)
        .args(["new", "app"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for f in ["vyrn.json", "src/main.vyrn", ".gitignore"] {
        assert!(dir.join("app").join(f).is_file(), "missing {f}");
    }
    // `vyrn run` with no file argument uses the manifest's main.
    let run = vyrn()
        .current_dir(dir.join("app"))
        .arg("run")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "hello from app"
    );
}

/// The directory is the claim: a second `vyrn new` of one name refuses and writes nothing.
#[test]
fn new_refuses_a_name_that_exists_and_creates_missing_parents() {
    let dir = scratch("scaffold-twice");
    let new = |name: &str| {
        vyrn()
            .current_dir(&dir)
            .args(["new", name])
            .output()
            .unwrap()
    };
    assert!(new("deep/app").status.success());
    std::fs::write(dir.join("deep/app/vyrn.json"), "{}").unwrap();
    let again = new("deep/app");
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("`deep/app` already exists"));
    assert_eq!(
        std::fs::read_to_string(dir.join("deep/app/vyrn.json")).unwrap(),
        "{}"
    );
}

/// The lock is held here, as a first `vyrn dev` holds it for its life.
#[test]
fn a_second_dev_server_of_one_project_refuses_and_names_the_first_port() {
    use vyrn_frontend::manifest::{dev_port_file, try_lock_dev};
    let dir = scratch("dev-twice");
    let manifest = r#"{"server": "server.vyrn", "client": "client.vyrn"}"#;
    std::fs::write(dir.join("vyrn.json"), manifest).unwrap();
    let first = try_lock_dev(&dir)
        .unwrap()
        .expect("nothing serves a fresh scratch project");
    std::fs::write(dev_port_file(&dir), "8123").unwrap();
    let out = vyrn().current_dir(&dir).arg("dev").output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        err.contains("already serves this project on http://localhost:8123"),
        "{err}"
    );
    drop(first);
    let _ = std::fs::remove_file(dev_port_file(&dir));
}

/// The build is staged beside the output and renamed, so a build that fails after
/// the emitter (here `wasm-opt`, pointed at a file that is no program) leaves the
/// last good output and no staged file.
#[test]
fn a_failed_build_leaves_the_last_output_whole() {
    let dir = scratch("build-staged");
    std::fs::write(dir.join("main.vyrn"), "fn main() -> Int64 { return 0 }\n").unwrap();
    std::fs::write(dir.join("out.wasm"), "the last good build").unwrap();
    std::fs::write(dir.join("not-wasm-opt"), "no program").unwrap();
    let out = vyrn()
        .current_dir(&dir)
        .env("VYRN_WASM_OPT", dir.join("not-wasm-opt"))
        .args([
            "--wasm-opt",
            "build",
            "main.vyrn",
            "--target",
            "wasm",
            "-o",
            "out.wasm",
        ])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(dir.join("out.wasm")).unwrap(),
        b"the last good build"
    );
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        3,
        "no staged file is left"
    );
}

#[test]
fn bare_specifiers_resolve_through_the_manifest() {
    let dir = scratch("aliases");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("dep")).unwrap();
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "main": "src/main.vyrn", "dependencies": {"money": "./dep/money"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("dep/money.vyrn"),
        "export fn addTax(n: Int64) -> Int64 { return n * 120 / 100 }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.vyrn"),
        "import { addTax } from \"money\"\nfn main() -> Int64 { print(addTax(1000)) return 0 }\nimport { print } from \"std/io\"\n",
    )
    .unwrap();
    let run = vyrn().current_dir(&dir).arg("run").output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "1200");

    let deps = vyrn().current_dir(&dir).arg("deps").output().unwrap();
    let text = String::from_utf8_lossy(&deps.stdout);
    assert!(text.contains("dep/money.vyrn"), "{text}");
    assert!(text.contains("-> "), "{text}");
}

/// The `toolchain:` section: a row per tool, with the path used, its version,
/// and why that path was chosen.
///
/// The environment override is set on the child process, never on this one:
/// `set_var` beside another test thread's `getenv` is a race. The shape of the
/// report is asserted, not which tools this runner has.
#[test]
fn deps_reports_the_toolchain_and_why() {
    let dir = scratch("toolchain");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "main": "src/main.vyrn"}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.vyrn"),
        "fn main() -> Int64 { return 0 }\n",
    )
    .unwrap();

    // No `toolchain` key: every row is a discovery. `VYRN_WASMTIME` is removed
    // because CI exports it, and the override would otherwise answer every case.
    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .arg("deps")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("toolchain:"), "{text}");
    for tool in ["clang", "wasmtime", "wasm2c", "simde", "wasm-opt"] {
        assert!(
            text.lines().any(|l| l.trim_start().starts_with(tool)),
            "no row for {tool}: {text}"
        );
    }
    assert!(!text.contains("(pinned)"), "{text}");

    // A pin whose bytes are not cached: the row prints the refusal, and `deps`
    // still answers.
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "main": "src/main.vyrn", "toolchain": {"wasmtime": "46.0.1"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("vyrn.lock"),
        format!(
            "tool:wasmtime@46.0.1/x86_64-linux\thttps://example.invalid/w\t{}\n",
            "d".repeat(64)
        ),
    )
    .unwrap();
    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .arg("deps")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let row = row_for(&text, "wasmtime");
    assert!(row.contains("unresolved"), "{row}");
    assert!(row.contains("46.0.1"), "{row}");

    // The environment override beats the pin, and prints as an override.
    let hatch = PathBuf::from(env!("CARGO_BIN_EXE_vyrn"));
    let out = vyrn()
        .current_dir(&dir)
        .env("VYRN_WASMTIME", &hatch)
        .arg("deps")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let row = row_for(&text, "wasmtime");
    assert!(row.contains("(override: environment)"), "{row}");
    assert!(!row.contains("(pinned)"), "{row}");
}

/// The `toolchain:` row for one tool.
fn row_for(text: &str, tool: &str) -> String {
    text.lines()
        .find(|l| l.trim_start().starts_with(tool))
        .unwrap_or_else(|| panic!("no {tool} row in:\n{text}"))
        .to_string()
}

/// `VYRN_WASMTIME` is removed because CI exports it, and a report about a
/// discovered tool must not be answered by this runner's environment.
#[test]
fn deps_reports_every_declared_artifact() {
    // Not `artifacts`: another test owns that scratch name, and a shared
    // directory is a race.
    let dir = scratch("artifact-graphs");
    std::fs::create_dir_all(dir.join("client")).unwrap();
    std::fs::create_dir_all(dir.join("shared")).unwrap();
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "artifacts": {
             "api": {"entry": "server.vyrn", "target": "native"},
             "app": {"entry": "client/boot.vyrn", "target": "browser"}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("shared/wire.vyrn"),
        "export fn tag() -> Int64 { return 7 }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("server.vyrn"),
        "import { tag } from \"./shared/wire\"\nfn main() -> Int64 { return tag() }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("client/boot.vyrn"),
        "import { tag } from \"../shared/wire\"\nfn main() -> Int64 { return tag() }\n",
    )
    .unwrap();

    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .arg("deps")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    // The entry as the manifest writes it, relative to the project.
    assert!(
        text.contains("artifact `api` (native) — server.vyrn"),
        "{text}"
    );
    assert!(
        text.contains("artifact `app` (browser) — client/boot.vyrn"),
        "{text}"
    );
    assert!(text.contains("shared/wire.vyrn"), "{text}");
    // One toolchain section: the tools are the project's, not the artifact's.
    assert_eq!(text.matches("toolchain:").count(), 1, "{text}");

    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .args(["deps", "app"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("artifact `app` (browser)"), "{text}");
    assert!(!text.contains("artifact `api`"), "{text}");

    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .args(["deps", "nope"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("no artifact `nope`"), "{err}");
    assert!(err.contains("api, app"), "{err}");
}

/// A project declaring only `main` gets no artifact header at all.
#[test]
fn the_entry_point_keys_are_artifacts_to_deps_too() {
    let dir = scratch("artifact-sugar");
    std::fs::create_dir_all(dir.join("client")).unwrap();
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "server": "server.vyrn", "client": "client/boot.vyrn"}"#,
    )
    .unwrap();
    let src = "fn main() -> Int64 { return 0 }\n";
    std::fs::write(dir.join("server.vyrn"), src).unwrap();
    std::fs::write(dir.join("client/boot.vyrn"), src).unwrap();
    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .arg("deps")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("artifact `server` (native)"), "{text}");
    assert!(text.contains("artifact `client` (browser)"), "{text}");

    let dir = scratch("artifact-main-only");
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "main": "main.vyrn"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("main.vyrn"), src).unwrap();
    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .arg("deps")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("artifact `"), "{text}");
    // The first line is the entry, not a header. The path is not compared whole:
    // a temp directory reached through a symlink is canonicalized.
    assert!(
        text.lines()
            .next()
            .is_some_and(|l| l.ends_with("main.vyrn")),
        "{text}"
    );
    assert!(text.contains("toolchain:"), "{text}");
}

/// The repository's own root is such a manifest.
#[test]
fn deps_answers_a_toolchain_only_manifest() {
    let dir = scratch("toolchain-only");
    std::fs::write(dir.join("vyrn.json"), r#"{"toolchain": {}}"#).unwrap();
    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .arg("deps")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "a toolchain-only manifest is not an error: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("declares no artifacts"), "{text}");
    assert!(text.contains("toolchain:"), "{text}");
    assert!(row_for(&text, "clang").contains("clang"), "{text}");

    let out = vyrn()
        .current_dir(&dir)
        .env_remove("VYRN_WASMTIME")
        .args(["deps", "app"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("declares no artifacts"), "{err}");
}

#[test]
fn unknown_bare_specifier_names_the_manifest_fix() {
    let dir = scratch("unknown");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "main": "src/main.vyrn"}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.vyrn"),
        "import { x } from \"nope\"\nfn main() -> Int64 { return 0 }\n",
    )
    .unwrap();
    let run = vyrn().current_dir(&dir).arg("run").output().unwrap();
    assert!(!run.status.success());
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(
        err.contains("vyrn.json"),
        "should point at the manifest: {err}"
    );
}

#[test]
fn no_file_and_no_manifest_is_a_clear_error() {
    let dir = scratch("bare");
    let run = vyrn().current_dir(&dir).arg("run").output().unwrap();
    assert!(!run.status.success());
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("no input file"), "{err}");
}

/// The refusal arrives on the unreadable-manifest channel, before anything
/// compiles. A silent fallback would build for a target nobody declared.
#[test]
fn an_unknown_artifact_target_names_the_artifact_and_the_valid_ones() {
    let dir = scratch("artifacts");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/main.vyrn"),
        "fn main() -> Int64 { print(1) return 0 }\nimport { print } from \"std/io\"\n",
    )
    .unwrap();
    let manifest = |artifacts: &str| {
        std::fs::write(
            dir.join("vyrn.json"),
            format!(r#"{{"name":"t","main":"src/main.vyrn","artifacts":{artifacts}}}"#),
        )
        .unwrap()
    };

    manifest(r#"{"app":{"entry":"src/main.vyrn","target":"wasm"}}"#);
    let out = vyrn().current_dir(&dir).arg("run").output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    for want in [
        "artifact `app`",
        "wasm",
        "vyrn.json",
        "native, wasi, browser",
    ] {
        assert!(err.contains(want), "missing {want:?} in: {err}");
    }

    // The long form of the `main` key runs as the short form does.
    manifest(r#"{"main":{"entry":"src/main.vyrn","target":"native"}}"#);
    let run = vyrn().current_dir(&dir).arg("run").output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "1");
}

/// The refusal comes before clang is looked for. A silent fallback to the
/// default would ship a binary built for a target the project did not write.
#[test]
fn an_unknown_native_target_names_the_manifest_key() {
    let dir = scratch("nativetarget");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"name": "t", "main": "src/main.vyrn", "nativeTarget": "haswell"}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.vyrn"),
        "fn main() -> Int64 { return 0 }\n",
    )
    .unwrap();
    let out = vyrn()
        .current_dir(&dir)
        .args(["build", "src/main.vyrn"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    for want in [
        "nativeTarget",
        "haswell",
        "vyrn.json",
        "v1, v2, v3, v4, native",
    ] {
        assert!(err.contains(want), "missing {want:?} in: {err}");
    }
    // `--native-target` wins. Asserted as "does not complain about the key",
    // not "succeeds", because this suite runs without clang.
    let ov = vyrn()
        .current_dir(&dir)
        .args(["--native-target", "v2", "build", "src/main.vyrn"])
        .output()
        .unwrap();
    let ov_err = String::from_utf8_lossy(&ov.stderr);
    assert!(
        !ov_err.contains("nativeTarget"),
        "the override did not win: {ov_err}"
    );

    // A wasm build ignores the key, and needs no clang.
    let w = vyrn()
        .current_dir(&dir)
        .args(["build", "src/main.vyrn", "--target", "wasm"])
        .output()
        .unwrap();
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
}

/// CI's cache-miss path needs this: plain `vyrn update` would write whatever
/// arrived into the lock. The fetch is a `file://` URL, so no network is needed.
#[test]
fn update_locked_verifies_against_the_lock_and_never_rewrites_it() {
    use vyrn_frontend::toolpin::{host_platform, tool_spec};
    let dir = scratch("update-locked");
    let archive = dir.join("not-really-wasmtime.tar.gz");
    std::fs::write(&archive, b"these bytes are not the pinned bytes").unwrap();
    let url = format!(
        "file:///{}",
        archive
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    std::fs::write(
        dir.join("vyrn.json"),
        r#"{"toolchain": {"wasmtime": "9.9.9"}}"#,
    )
    .unwrap();
    let lock = format!(
        "{}\t{url}\t{}\n",
        tool_spec("wasmtime", "9.9.9", &host_platform()),
        "e".repeat(64)
    );
    std::fs::write(dir.join("vyrn.lock"), &lock).unwrap();

    let out = vyrn()
        .current_dir(&dir)
        .args(["update", "--locked"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "a hash mismatch must not pass");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("the upstream changed under an immutable URL"),
        "{err}"
    );
    assert!(err.contains(&"e".repeat(64)), "{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("vyrn.lock")).unwrap(),
        lock
    );
}

/// A file the `languages` of its manifest give a module is checked by that module, as the editor
/// checks it, and no command takes it for a program.
#[test]
fn a_file_of_a_projects_language_is_read_by_its_module() {
    let dir = scratch("languages");
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dsl");
    std::fs::create_dir_all(dir.join("calc.errors")).unwrap();
    for f in [
        "vyrn.json",
        "calc.vyrn",
        "calc.syntax",
        "calc.editor.vyrn",
        "calc.svg",
        "main.vyrn",
        "orders.calc",
        "calc.errors/en.json",
    ] {
        std::fs::copy(example.join(f), dir.join(f)).unwrap();
    }
    std::fs::write(dir.join("unknown.calc"), "pay rent 1\npay yacht 2\n").unwrap();
    std::fs::write(dir.join("broken.calc"), "pay rent\n").unwrap();
    std::fs::write(dir.join("bad.syntax"), "Start = Nothing\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "fn\n").unwrap();
    // Windows may spell the directory by a short name too.
    let here = [std::fs::canonicalize(&dir).unwrap(), dir.to_path_buf()].map(|d| {
        let d = d.to_string_lossy().replace('\\', "/");
        d.trim_start_matches("//?/").to_string()
    });
    let said = |args: &[&str]| {
        let out = vyrn().current_dir(&dir).args(args).output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
        (out.status.code(), text(&out.stdout) + &text(&out.stderr))
    };
    assert_eq!(said(&["check", "orders.calc"]), (Some(0), "ok\n".into()));
    assert_eq!(said(&["check", "calc.syntax"]), (Some(0), "ok\n".into()));
    let whole = dir.join("orders.calc");
    let whole = whole.to_str().unwrap();
    assert_eq!(said(&["check", whole]), (Some(0), "ok\n".into()));
    let mut all = String::new();
    for args in [
        &["check", "unknown.calc"][..],
        &["check", "unknown.calc", "--json"],
        &["check", "./unknown.calc"],
        &["check", "calc.errors/../unknown.calc"],
        &["check", "broken.calc"],
        &["check", "bad.syntax"],
        &["run", "orders.calc"],
    ] {
        let (code, text) = said(args);
        assert_eq!(code, Some(1), "{text}");
        all += &format!("$ vyrn {}\n{text}", args.join(" "));
    }
    let plain = r#"{ "languages": [{ "files": "*.txt", "module": null }, { "files": "*.calc", "module": "./plain" }] }"#;
    std::fs::write(dir.join("vyrn.json"), plain).unwrap();
    std::fs::write(dir.join("plain.vyrn"), "export fn f() {}\n").unwrap();
    for file in ["notes.txt", "orders.calc"] {
        let (code, text) = said(&["check", file]);
        assert_eq!(code, Some(1), "{text}");
        all += &format!("$ vyrn check {file}\n{text}");
    }
    std::fs::write(dir.join("plain.vyrn"), "export fn f( -> Int64\n").unwrap();
    let broken = said(&["check", "orders.calc"]).1;
    all += &here.iter().fold(broken, |t, d| t.replace(d, ".."));
    assert_eq!(
        all,
        r#"$ vyrn check unknown.calc
unknown.calc:2:5: the ledger knows no account `yacht`
$ vyrn check unknown.calc --json
[
  {"file": "unknown.calc", "line": 2, "col": 5, "endCol": 0, "severity": "error", "rule": null, "message": "the ledger knows no account `yacht`", "fixes": [], "note": null, "edits": []}
]
$ vyrn check ./unknown.calc
./unknown.calc:2:5: the ledger knows no account `yacht`
$ vyrn check calc.errors/../unknown.calc
calc.errors/../unknown.calc:2:5: the ledger knows no account `yacht`
$ vyrn check broken.calc
broken.calc:2:1: a ledger line cannot hold `` here
$ vyrn check bad.syntax
bad.syntax:1:16: rule Start: undefined rule `Nothing`
$ vyrn run orders.calc
orders.calc:0:0: this file is not a Vyrn program: `./calc` reads it, and `vyrn check` checks it
$ vyrn check notes.txt
notes.txt:0:0: `languages` in vyrn.json leaves this file as plain text
$ vyrn check orders.calc
orders.calc:0:0: `./plain` reads this file, and it states no grammar and no check
../plain.vyrn:1:14: expected identifier, found `->`
"#
    );
}
