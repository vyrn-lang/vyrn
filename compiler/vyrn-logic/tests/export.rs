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

/// The constants of Lean's own that `base.ndjson` holds with all they reach:
/// those the elaborator and the tactics of `vyrn-prove` name.
const BASE: [&str; 22] = [
    "ite",
    "dite",
    "if_pos",
    "if_neg",
    "And.intro",
    "Iff.intro",
    "Or",
    "True.intro",
    "False.rec",
    "Bool.decEq",
    "instDecidableEqBool",
    "instDecidableNot",
    "instDecidableAnd",
    "instDecidableOr",
    "instDecidableForall",
    "decidable_of_decidable_of_iff",
    "of_decide_eq_true",
    "decide_eq_true_eq",
    "Eq.mpr",
    "Eq.symm",
    "Ne.symm",
    "congrArg",
];

fn logic_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("logic")
}

#[test]
fn the_base_rechecks() {
    let mut env = Env::default();
    let input = std::fs::File::open(logic_dir().join("base.ndjson")).expect("the export file");
    let report = export::check(&mut env, BufReader::new(input)).expect("a well-formed export");
    let refused: Vec<&str> = report.refused.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(refused, Vec::<&str>::new());
}

/// The images the compiler embeds, which `vyrn-cli`'s `logicimages` test
/// writes.
const IMAGES: [&str; 6] = [
    "base.image",
    "cert.image",
    "prove.image",
    "proofs.image",
    "seq.image",
    "body.image",
];

/// Loading an image and writing it again gives the same bytes.
#[test]
fn an_image_loads_to_itself() {
    for image_file in IMAGES {
        let kept = std::fs::read(logic_dir().join(image_file)).expect("the committed image");
        let env = image::load(&kept).expect("the committed image loads");
        assert!(image::write(&env) == kept, "{image_file}");
    }
}

/// The committed `base.ndjson` is what `leanexport` writes of Lean's `Init`
/// today.
#[test]
#[ignore]
fn the_base_is_the_export_of_init() {
    let made = Command::new(lean_prefix().join("bin/leanexport"))
        .args(["Init", "--"])
        .args(BASE)
        .output()
        .expect("leanexport");
    assert!(made.status.success(), "leanexport Init");
    let at = logic_dir().join("base.ndjson");
    if std::env::var("VYRN_PIN").as_deref() == Ok("write") {
        std::fs::write(&at, &made.stdout).expect("a writable export");
    }
    let kept = std::fs::read(&at).expect("the committed export");
    assert!(
        made.stdout == kept,
        "base.ndjson differs from the export of Init: run with VYRN_PIN=write"
    );
}

/// The image a theorem's export reads, written back as an export, checks to
/// the same constants: the writer is the reader's inverse up to binder names.
#[test]
fn an_image_writes_back_as_its_export() {
    for image_file in ["proofs.image"] {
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
