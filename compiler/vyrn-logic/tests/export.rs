//! Re-checks Lean 4.36.0's `Init`, as `leanexport Init` writes it, through
//! the logic kernel. `VYRN_LEAN_EXPORT` names an export file; without it the
//! test runs `leanexport` from the toolchain `lean --print-prefix` names.

use std::io::BufReader;
use std::path::PathBuf;
use std::process::Command;
use vyrn_logic::{export, image, Env};

fn lean_prefix() -> PathBuf {
    let prefix = Command::new("lean")
        .arg("--print-prefix")
        .output()
        .expect("lean on PATH");
    PathBuf::from(
        String::from_utf8(prefix.stdout)
            .expect("a UTF-8 prefix")
            .trim(),
    )
}

fn export_file() -> PathBuf {
    if let Some(p) = std::env::var_os("VYRN_LEAN_EXPORT") {
        return p.into();
    }
    let out = std::env::temp_dir().join("vyrn-logic-init.ndjson");
    let file = std::fs::File::create(&out).expect("a writable temporary directory");
    let status = Command::new(lean_prefix().join("bin").join("leanexport"))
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

/// The std/logic exports and the declarations each closes over. `logic.ndjson`
/// holds every theorem the compiler applies; `cert.ndjson` holds only a
/// certificate's soundness theorem and what its check evaluates, which the
/// compiler loads at run time;
/// `prove.ndjson` holds what the tactics of `vyrn-prove` name; `toy.ndjson`
/// holds what `vyrn_lower::vcgen` applies to a body's model.
const LOGIC: [(&str, &[&str]); 4] = [
    (
        "logic.ndjson",
        &[
            "Vyrn.toy_sound",
            "Vyrn.check_sound",
            "Vyrn.Triple.refute",
            "Vyrn.Toy.refute",
            "Vyrn.exec",
            "Vyrn.Env.zero",
        ],
    ),
    ("cert.ndjson", &["Vyrn.check_sound"]),
    (
        "prove.ndjson",
        &[
            "std.logic.Nat.ring_eq",
            "std.logic.Nat.ofNat",
            "std.logic.List",
            "std.logic.Nat.omega_eq",
            "std.logic.Nat.omega_le",
            "std.logic.Nat.lt.dec",
            "std.logic.Nat.lt_of_not_le",
            "std.logic.Nat.le_of_not_lt",
            "ite",
            "dite",
            "if_pos",
            "if_neg",
            "Bool.decEq",
            "std.logic.Nat.decEq",
            "std.logic.decNot",
            "std.logic.decAnd",
            "std.logic.decOr",
            "std.logic.decImp",
            "of_decide_eq_true",
            "Eq.mpr",
            "congrArg",
        ],
    ),
    (
        "toy.ndjson",
        &["Vyrn.toy_sound", "Vyrn.Toy.refute", "Vyrn.Env.zero"],
    ),
];

fn logic_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("logic")
}

#[test]
fn std_logic_rechecks() {
    for (file, _) in LOGIC {
        let mut env = Env::default();
        let input = std::fs::File::open(logic_dir().join(file)).expect("the export file");
        let report = export::check(&mut env, BufReader::new(input)).expect("a well-formed export");
        let refused: Vec<&str> = report.refused.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(refused, Vec::<&str>::new(), "{file}");
    }
}

/// Each export the compiler embeds, the image of it checked that it embeds
/// instead, and, for an image that keeps its theorems as statements alone,
/// its roots: a check the compiler runs needs no proof's value.
const IMAGES: [(&str, &str, Option<&[&str]>); 3] = [
    ("cert.ndjson", "cert.image", Some(&["Vyrn.check_sound"])),
    ("prove.ndjson", "prove.image", None),
    (
        "toy.ndjson",
        "toy.image",
        Some(&["Vyrn.toy_sound", "Vyrn.Toy.refute", "Vyrn.Env.zero"]),
    ),
];

/// Each image is its export, checked. With `VYRN_PIN=write` it rewrites the
/// image; otherwise a stale image fails.
#[test]
fn each_image_is_the_checked_export() {
    for (file, image_file, roots) in IMAGES {
        let mut env = Env::default();
        let input = std::fs::File::open(logic_dir().join(file)).expect("the export file");
        let report = export::check(&mut env, BufReader::new(input)).expect("a well-formed export");
        assert!(report.refused.is_empty(), "{file} checks");
        let made = match roots {
            Some(rs) => {
                let rs: Vec<_> = rs.iter().map(|r| env.store.name(r)).collect();
                image::statements(&env, &rs)
            }
            None => image::write(&env),
        };
        let path = logic_dir().join(image_file);
        if std::env::var("VYRN_PIN").is_ok_and(|v| v == "write") {
            std::fs::write(&path, &made).expect("a writable logic directory");
        }
        let kept = std::fs::read(&path).expect("the committed image");
        assert!(
            made == kept,
            "{image_file} is stale: run with VYRN_PIN=write"
        );
    }
}

/// Loading an image and writing it again gives the same bytes.
#[test]
fn an_image_loads_to_itself() {
    for (_, image_file, _) in IMAGES {
        let kept = std::fs::read(logic_dir().join(image_file)).expect("the committed image");
        let env = image::load(&kept).expect("the committed image loads");
        assert!(image::write(&env) == kept, "{image_file}");
    }
}

/// Elaborates `Logic.lean` with `lean` and exports it again: the committed
/// exports are what `leanexport` writes today.
#[test]
#[ignore]
fn std_logic_is_the_export_of_its_source() {
    let bin = lean_prefix().join("bin");
    let out = std::env::temp_dir().join("vyrn-logic-olean");
    std::fs::create_dir_all(&out).expect("a writable temporary directory");
    let status = Command::new(bin.join("lean"))
        .current_dir(logic_dir())
        .arg("-o")
        .arg(out.join("Logic.olean"))
        .arg("Logic.lean")
        .status()
        .expect("lean");
    assert!(status.success(), "Logic.lean elaborates");
    let lib = Command::new(bin.join("lean"))
        .arg("--print-libdir")
        .output()
        .expect("lean");
    let lib = String::from_utf8(lib.stdout).expect("a UTF-8 path");
    let sep = if cfg!(windows) { ";" } else { ":" };
    let path = format!("{}{sep}{}", out.display(), lib.trim());
    for (file, roots) in LOGIC {
        let made = Command::new(bin.join("leanexport"))
            .env("LEAN_PATH", &path)
            .arg("Logic")
            .arg("--")
            .args(roots)
            .output()
            .expect("leanexport");
        assert!(made.status.success(), "leanexport {file}");
        let kept = std::fs::read(logic_dir().join(file)).expect("the committed export");
        assert!(
            made.stdout == kept,
            "{file} differs from the export of Logic.lean"
        );
    }
}

/// The image the elaborator embeds, written back as an export, checks to
/// the same constants: the writer is the reader's inverse up to binder names.
#[test]
fn an_image_writes_back_as_its_export() {
    for image_file in ["prove.image"] {
        let kept = std::fs::read(logic_dir().join(image_file)).expect("the committed image");
        let env = image::load(&kept).expect("the committed image loads");
        let roots: Vec<_> = env.consts().iter().map(|c| c.name).collect();
        let mut out = Vec::new();
        export::write(&env, &roots, &mut out).expect("every root is a constant");
        let mut again = Env::default();
        let report = export::check(&mut again, &out[..]).expect("a well-formed export");
        let refused: Vec<&str> = report.refused.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(refused, Vec::<&str>::new(), "{image_file}");
        assert_eq!(report.constants, env.consts().len(), "{image_file}");
    }
}
