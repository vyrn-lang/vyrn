//! The images the compiler embeds, written from `Logic.lean`'s exports over
//! std/logic's types declared from their Vyrn source
//! ([`vyrn_lower::theorem::foundation`]), and the identity test: each Lean
//! name [`vyrn_logic::LEAN_LINKS`] links reads as the Vyrn declaration, or the
//! export is refused. The kernel never takes a linked type from Lean.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use vyrn_logic::{export, image, Env, Kind};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root")
}

fn logic_dir() -> PathBuf {
    repo_root().join("compiler/vyrn-logic/logic")
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A logic holding std/logic's linked types, declared from std/logic.vyrn.
fn foundation() -> Env {
    let path = repo_root().join("examples/foundation.vyrn");
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    let engine = vyrn_genwasm::engine();
    let src = "import { Nat } from \"std/logic\"\n";
    let loaded = vyrn_lower::load_warned(
        src,
        &slash(&path),
        &opts,
        &vyrn_frontend::loader::DiskResolver,
        Some(&*engine),
    );
    let Ok((program, _)) = loaded.0 else {
        panic!("a root importing std/logic loads");
    };
    vyrn_lower::theorem::foundation(&program).expect("std/logic declares every linked type")
}

/// What an image keeps of its export.
enum Keep {
    /// Every constant, with its proofs.
    All,
    /// The constants these names reach, each theorem by its statement alone
    /// ([`image::statements`]): a check the compiler runs needs no proof's
    /// value.
    Names(&'static [&'static str]),
    /// As `Names`, from every constant whose name starts with the prefix.
    Prefix(&'static str),
}

/// Each export the compiler embeds, the image of it checked that it embeds
/// instead, and what the image keeps.
const IMAGES: [(&str, &str, Keep); 3] = [
    (
        "cert.ndjson",
        "cert.image",
        Keep::Names(&["Vyrn.check_sound"]),
    ),
    ("prove.ndjson", "prove.image", Keep::All),
    (
        "toy.ndjson",
        "toy.image",
        Keep::Names(&["Vyrn.toy_sound", "Vyrn.Toy.refute", "Vyrn.Env.zero"]),
    ),
];

/// std/seqmodel's theorems, proved from its Vyrn source: the image the
/// fact judgment's certificates read.
fn seq_model() -> Env {
    let path = repo_root().join("std/seqmodel.vyrn");
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    let engine = vyrn_genwasm::engine();
    let src = std::fs::read_to_string(&path).expect("std/seqmodel.vyrn");
    let loaded = vyrn_lower::load_warned(
        &src,
        &slash(&path),
        &opts,
        &vyrn_frontend::loader::DiskResolver,
        Some(&*engine),
    );
    let Ok((program, _)) = loaded.0 else {
        panic!("std/seqmodel loads");
    };
    vyrn_lower::theorem::library(&program, "std.seqmodel").expect("std/seqmodel's theorems prove")
}

/// `file` checked over the foundation; panics on a refusal.
fn checked(file: &str) -> Env {
    let mut env = foundation();
    let input = std::fs::File::open(logic_dir().join(file)).expect("the export file");
    let report = export::check(&mut env, BufReader::new(input)).expect("a well-formed export");
    let refused: Vec<String> = (report.refused.iter())
        .map(|(n, e)| format!("{n}: {e}"))
        .collect();
    assert!(refused.is_empty(), "{file} refuses {refused:?}");
    env
}

/// Each linked Lean type reads as std/logic's, declared from Vyrn: the
/// export adds no constant under a linked name, and the constructors are the
/// Vyrn source's, in its order.
#[test]
fn each_link_is_its_vyrn_declaration() {
    let ground = foundation();
    let count = |env: &Env| env.consts().len();
    for (file, _, _) in IMAGES {
        let env = checked(file);
        assert!(
            count(&env) > count(&ground),
            "{file} adds its own constants"
        );
        for (lean, to) in vyrn_logic::LEAN_LINKS {
            let held = |e: &Env| {
                let c = e.consts().iter().find(|c| e.store.show_name(c.name) == to);
                c.map(|c| (c.ty, kind(&c.kind)))
            };
            assert!(held(&ground).is_some(), "std/logic declares `{to}`");
            assert_eq!(held(&env), held(&ground), "{file}: `{lean}` is `{to}`");
        }
    }
}

/// The shape of a constant's kind, without store indices.
fn kind(k: &Kind) -> &'static str {
    match k {
        Kind::Inductive { .. } => "inductive",
        Kind::Ctor { .. } => "constructor",
        Kind::Rec(_) => "recursor",
        _ => "other",
    }
}

/// Each image is its export checked over the foundation, and `seq.image`
/// std/seqmodel's theorems proved from its source. With `VYRN_PIN=write` it
/// rewrites the image; otherwise a stale image fails.
#[test]
fn each_image_is_the_checked_export() {
    let images = IMAGES
        .into_iter()
        .map(|(file, image, keep)| (Some(file), image, keep));
    let seq = (None, "seq.image", Keep::Prefix("std.seqmodel."));
    for (file, image_file, keep) in images.chain([seq]) {
        let mut env = match file {
            Some(file) => checked(file),
            None => seq_model(),
        };
        let made = match keep {
            Keep::All => image::write(&env),
            Keep::Names(rs) => {
                let rs: Vec<_> = rs.iter().map(|r| env.store.name(r)).collect();
                image::statements(&env, &rs)
            }
            Keep::Prefix(ns) => {
                let rs: Vec<_> = (env.consts().iter())
                    .filter(|c| env.store.show_name(c.name).starts_with(ns))
                    .map(|c| c.name)
                    .collect();
                image::statements(&env, &rs)
            }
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
