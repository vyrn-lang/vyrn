//! std's numbers, hashes, dates, JSON, encodings and packed data against Python's, on random
//! input. `tests/python/compare.py` makes the questions, and a Vyrn program answers them.
//! `VYRN_FUZZ_SEED` chooses them. `nightly.yml` runs it.

use crate::common::*;
use crate::process::hosts;
use std::path::Path;
use std::process::Command;

#[test]
#[ignore = "needs python3, and is a minute long: nightly.yml runs it"]
fn std_answers_as_python_does() {
    let dir = scratch("nightly-python");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/python");
    let seed = std::env::var("VYRN_FUZZ_SEED").unwrap_or("1".to_string());
    // The engine runs the same module, and has a host of its own.
    let counts = ["2000", "30000"];
    for (host, count) in hosts(&from, "answers.vyrn", &dir.join("answers.exe"))
        .iter()
        .zip(counts)
    {
        let mut python = Command::new("python3");
        python.arg("compare.py").args([&seed, count]);
        python.arg(host.get_program()).args(host.get_args());
        let ran = python.current_dir(&from).output().expect("run python3");
        let said = norm(&ran.stdout);
        print!("{said}");
        assert!(ran.status.success(), "{said}{}", norm(&ran.stderr));
    }
}
