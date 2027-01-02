//! An artifact with the target `library` is a Rust crate: the program `tests/rustcrate/app` uses
//! the functions of `shop.vyrn` through it.

use crate::common;
use common::*;
use std::path::Path;
use std::process::{Command, Output};

/// What the program prints.
const PRINTS: &str = "\
2142
0
validation failed for parameter `percent` of `total`
validation failed for `Line.count`
validation failed for `Name`
validation failed for `Share`
array index 3 out of bounds
division by zero
3
2 0
0
-1 255 -300 4000000000 18446744073709551615 1.5 -0.25 true -7 -9223372036854775808
-128 18446744073709551615 1.5 false
hello Zoë
Some(\"one\") None
nobody -1 0.5
Ada 7 2.5
Ok(42) Err(\"`x` is no number\")
Ok(true) Err(Mixed { big: -1, half: 0.5, low: -3, on: true })
Mixed { big: -1099511627776, half: -0.25, low: -9, on: false }
2
true
validation failed for `Share`
[Spot { share: 0.5, place: [1.0, 2.0, 0.0], small: 0 }, Spot { share: 0.5, place: [1.0, 2.0, 1.0], small: 1 }]
[6.0, 2.0, 4.0]
[195, 169, 0] []
printed
499999500000
true
ShopRules
1007 13
13 is refused (shop.vyrn:127)
an earlier call failed while it ran, so the state of this value is lost: make a new one
an earlier call failed while it ran, so the state of this value is lost: make a new one
0
13 is refused (plain.vyrn:6) [0, 1, 2]
";

fn project() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rustcrate")
}

/// `vyrn build` of `module`, into the folder `to`.
fn built(module: &str, to: &Path) -> Output {
    (vyrn().args(["build", module, "-o"]).arg(to))
        .current_dir(project())
        .output()
        .expect("run vyrn")
}

fn times(of: &Path) -> Vec<std::time::SystemTime> {
    let dir = std::fs::read_dir(of.join("src")).expect("read the crate");
    dir.map(|f| f.unwrap().metadata().unwrap().modified().unwrap())
        .collect()
}

#[test]
fn a_rust_program_calls_the_functions_of_a_module() {
    let dir = scratch("rustcrate");
    let krate = dir.join("shop-rules");
    let out = built("shop.vyrn", &krate);
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let out = built("plain.vyrn", &dir.join("plain"));
    assert!(out.status.success(), "{}", norm(&out.stderr));
    for file in ["Cargo.toml", "src/main.rs"] {
        let to = dir.join("app").join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(project().join("app").join(file), to).unwrap();
    }
    let out = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--offline"])
        .current_dir(dir.join("app"))
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("RUSTFLAGS", "-Dwarnings")
        .output()
        .expect("run cargo");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    assert_eq!(norm(&out.stdout), PRINTS);

    // What is as before keeps its time, so that cargo builds nothing again.
    let before = times(&krate);
    assert!(built("shop.vyrn", &krate).status.success());
    assert_eq!(times(&krate), before);
}

#[test]
fn a_file_that_the_build_did_not_write_stays() {
    let dir = scratch("rustcrate-mine");
    let mine = dir.join("Cargo.toml");
    std::fs::write(&mine, "[workspace]\n").unwrap();
    let out = built("shop.vyrn", &dir);
    assert!(!out.status.success());
    let said = norm(&out.stderr);
    assert!(said.contains("Cargo.toml"), "{said}");
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "[workspace]\n");
    assert!(!dir.join("src").exists());
}

#[test]
fn what_has_no_form_in_rust_is_refused_at_its_line() {
    let dir = scratch("rustcrate-refused");
    for (module, lines) in [
        (
            "shapes.vyrn",
            &[
                "shapes.vyrn:3:11: `open` is exported",
                "shapes.vyrn:5:11: `same` is exported",
                "shapes.vyrn:7:11: `words` is exported",
                "shapes.vyrn:9:11: `add` is exported",
            ][..],
        ),
        (
            "files.vyrn",
            &["files.vyrn:4:18: artifact `files` (library) cannot include"][..],
        ),
        (
            "waits.vyrn",
            &[
                "waits.vyrn:4:11: `later` is exported from a library for another language, and a \
               function that waits has no form there",
            ][..],
        ),
    ] {
        let out = built(module, &dir.join("out"));
        let said = norm(&out.stderr);
        assert!(!out.status.success(), "{said}");
        for line in lines {
            assert!(said.contains(line), "{line}\n{said}");
        }
        assert!(!dir.join("out").exists());
    }
}
