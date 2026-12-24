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
    /// As `Names`, from every constant but the prefix's theorems that
    /// neither the text nor the tactics ([`vyrn_prove::APPLIED`]) name.
    Named(&'static str, String),
}

/// Each export the compiler embeds, the image of it checked that it embeds
/// instead, and what the image keeps.
const IMAGES: [(&str, &str, Keep); 1] = [(
    "toy.ndjson",
    "toy.image",
    Keep::Names(&["Vyrn.toy_sound", "Vyrn.Toy.refute", "Vyrn.Env.zero"]),
)];

/// The theorems of the std module at the kernel path `name`, `std.arith`,
/// proved from its Vyrn source.
fn proved(name: &str) -> (Env, String) {
    let path = repo_root().join(format!("{}.vyrn", name.replace('.', "/")));
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    let engine = vyrn_genwasm::engine();
    let src = std::fs::read_to_string(&path).expect("the module's source");
    let loaded = vyrn_lower::load_warned(
        &src,
        &slash(&path),
        &opts,
        &vyrn_frontend::loader::DiskResolver,
        Some(&*engine),
    );
    let (program, _) = match loaded.0 {
        Ok(loaded) => loaded,
        Err(why) => panic!("{name} loads: {why:?}"),
    };
    match vyrn_lower::theorem::library_laws(&program, name) {
        Ok(env) => env,
        Err(why) => panic!("{name}: {why}"),
    }
}

/// Lean's connectives, equality and decisions, checked on their own: the
/// ground std/arith is proved on.
fn base() -> Env {
    checked_on(Env::default(), "base.ndjson")
}

/// `file` checked over the foundation; panics on a refusal.
fn checked(file: &str) -> Env {
    checked_on(foundation(), file)
}

fn checked_on(mut env: Env, file: &str) -> Env {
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
    let base = base();
    for (_, to) in vyrn_logic::LEAN_LINKS {
        let held = |c: &vyrn_logic::Const| base.store.show_name(c.name) == to;
        assert!(
            !base.consts().iter().any(held),
            "base.ndjson declares `{to}`"
        );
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

/// Each image is its export checked over the foundation, or a std module's
/// theorems proved from its source: `proofs.image` is std/arith and what it
/// reads, over `base.image`, `prove.image` the statements of it a check reads,
/// `cert.image` the one theorem a removed check applies, and `prove.laws` what
/// its theorems take by their bounds. With `VYRN_PIN=write` it rewrites the image;
/// otherwise a stale image fails. The compiler embeds the images, so where
/// `base.image` or `proofs.image` moved, the images after it are written by
/// the next run.
#[test]
fn each_image_is_the_checked_export() {
    let pin = std::env::var("VYRN_PIN").is_ok_and(|v| v == "write");
    let (laws, path) = (proved("std.arith").1, logic_dir().join("prove.laws"));
    if pin {
        std::fs::write(&path, &laws).expect("a writable logic directory");
    }
    let kept = std::fs::read_to_string(&path).expect("the committed laws");
    assert!(laws == kept, "prove.laws is stale: run with VYRN_PIN=write");
    let arith = || proved("std.arith").0;
    let mut images: Vec<(Box<dyn Fn() -> Env>, &str, Keep)> = vec![
        (Box::new(base), "base.image", Keep::All),
        (Box::new(arith), "proofs.image", Keep::All),
        (
            Box::new(arith),
            "prove.image",
            Keep::Named("std.arith.", laws),
        ),
        (
            Box::new(arith),
            "cert.image",
            Keep::Names(&["std.arith.followsOf"]),
        ),
        (
            Box::new(|| proved("std.seqmodel").0),
            "seq.image",
            Keep::Prefix("std.seqmodel."),
        ),
    ];
    images.extend(IMAGES.map(|(file, image, keep)| {
        let made: Box<dyn Fn() -> Env> = Box::new(move || checked(file));
        (made, image, keep)
    }));
    for (env, image_file, keep) in images {
        let mut env = env();
        let made = match keep {
            Keep::All => image::write(&env),
            Keep::Names(rs) => {
                let rs: Vec<_> = rs.iter().map(|r| env.store.name(r)).collect();
                image::statements(&env, &rs)
            }
            Keep::Named(ns, text) => {
                let applied = vyrn_prove::APPLIED.map(|n| format!("{ns}{n}"));
                let named: std::collections::HashSet<&str> = (text.split_whitespace())
                    .chain(applied.iter().map(String::as_str))
                    .collect();
                let rs: Vec<_> = (env.consts().iter())
                    .filter(|c| {
                        let n = env.store.show_name(c.name);
                        let theorem = matches!(c.kind, Kind::Theorem { .. });
                        !(theorem && n.starts_with(ns)) || named.contains(&*n)
                    })
                    .map(|c| c.name)
                    .collect();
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
        if pin {
            std::fs::write(&path, &made).expect("a writable logic directory");
        }
        let kept = std::fs::read(&path).expect("the committed image");
        assert!(
            made == kept,
            "{image_file} is stale: run with VYRN_PIN=write"
        );
    }
}
