//! Re-checks Lean 4.36.0's `Init`, as `leanexport Init` writes it, through
//! the logic kernel. `VYRN_LEAN_EXPORT` names an export file; without it the
//! test runs `leanexport` from the toolchain `lean --print-prefix` names.

use std::io::BufReader;
use std::path::PathBuf;
use std::process::Command;
use vyrn_logic::{export, Env};

fn export_file() -> PathBuf {
    if let Some(p) = std::env::var_os("VYRN_LEAN_EXPORT") {
        return p.into();
    }
    let prefix = Command::new("lean")
        .arg("--print-prefix")
        .output()
        .expect("lean on PATH");
    let prefix = String::from_utf8(prefix.stdout).expect("a UTF-8 prefix");
    let out = std::env::temp_dir().join("vyrn-logic-init.ndjson");
    let file = std::fs::File::create(&out).expect("a writable temporary directory");
    let status = Command::new(PathBuf::from(prefix.trim()).join("bin").join("leanexport"))
        .arg("Init")
        .stdout(file)
        .status()
        .expect("leanexport in the toolchain");
    assert!(status.success(), "leanexport Init failed");
    out
}

#[test]
#[ignore]
fn init_rechecks() {
    let path = export_file();
    let start = std::time::Instant::now();
    let run = move || {
        let mut env = Env::default();
        let input =
            BufReader::with_capacity(1 << 20, std::fs::File::open(path).expect("the export file"));
        export::check(&mut env, input).expect("a well-formed export")
    };
    let report = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(run)
        .expect("a thread")
        .join()
        .unwrap();
    println!(
        "accepted {} declarations ({} constants), refused {}, in {:.1} s",
        report.accepted,
        report.constants,
        report.refused.len(),
        start.elapsed().as_secs_f64()
    );
    for (name, e) in report.refused.iter().take(40) {
        println!("refused {name}: {e}");
    }
    let refused: Vec<&str> = report.refused.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        refused,
        ["sorryAx"],
        "only the axiom outside the three is refused"
    );
}
