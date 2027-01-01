//! The images the compiler embeds, each of a std module proved from its Vyrn
//! source.

use std::path::{Path, PathBuf};
use vyrn_logic::{image, Env, Kind};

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

/// What an image keeps of its export.
enum Keep {
    /// Every constant, with its proofs.
    All,
    /// The constants these names reach, each theorem by its statement alone
    /// ([`image::statements`]): a check the compiler runs needs no proof's
    /// value.
    Names(&'static [&'static str]),
    /// As `Names`, from every constant whose name starts with one of these.
    Prefix(&'static [&'static str]),
    /// As `Names`, from every constant but the prefix's theorems that
    /// neither the text nor the tactics ([`vyrn_prove::APPLIED`]) name.
    Named(&'static str, String),
}

/// The theorems of the std module at the kernel path `name`, `std.logic.arithmetic`,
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

/// Each image is a std module's theorems proved from its source:
/// `logic.image` is std/logic, over nothing, `proofs.image` is std/logic/arithmetic and
/// what it reads, over `logic.image`, `prove.image` the statements of it a
/// check reads, `cert.image` the one theorem a removed check applies, and
/// `prove.laws` what its theorems take by their bounds. With `VYRN_PIN=write`
/// it rewrites the image; otherwise a stale image fails. The compiler embeds
/// the images, so where `logic.image` or `proofs.image` moved, the images
/// after it are written by the next run.
#[test]
fn each_image_is_the_checked_export() {
    let pin = std::env::var("VYRN_PIN").is_ok_and(|v| v == "write");
    hold("logic.image", &image::write(&proved("std.logic").0), pin);
    let (laws, path) = (
        proved("std.logic.arithmetic").1,
        logic_dir().join("prove.laws"),
    );
    if pin {
        std::fs::write(&path, &laws).expect("a writable logic directory");
    }
    let kept = std::fs::read_to_string(&path).expect("the committed laws");
    assert!(laws == kept, "prove.laws is stale: run with VYRN_PIN=write");
    let arith = || proved("std.logic.arithmetic").0;
    let images: Vec<(Box<dyn Fn() -> Env>, &str, Keep)> = vec![
        (Box::new(arith), "proofs.image", Keep::All),
        (
            Box::new(arith),
            "prove.image",
            Keep::Named("std.logic.arithmetic.", laws),
        ),
        (
            Box::new(arith),
            "cert.image",
            Keep::Names(&["std.logic.arithmetic.followsOf"]),
        ),
        (
            Box::new(|| proved("std.logic.array-model").0),
            "seq.image",
            Keep::Prefix(&["std.logic.array-model."]),
        ),
        (
            Box::new(|| proved("std.logic.body-model").0),
            "body.image",
            Keep::Prefix(&["std.logic.body-model.", "std.logic.arithmetic.claimsGive"]),
        ),
    ];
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
            Keep::Prefix(of) => {
                let rs: Vec<_> = (env.consts().iter())
                    .filter(|c| {
                        let n = env.store.show_name(c.name);
                        of.iter().any(|p| n.starts_with(p))
                    })
                    .map(|c| c.name)
                    .collect();
                image::statements(&env, &rs)
            }
        };
        hold(image_file, &made, pin);
    }
}

/// Fails where the committed image `file` is not `made`, or with `pin`
/// writes it.
fn hold(file: &str, made: &[u8], pin: bool) {
    let path = logic_dir().join(file);
    if pin {
        std::fs::write(&path, made).expect("a writable logic directory");
    }
    let kept = std::fs::read(&path).expect("the committed image");
    assert!(made == kept, "{file} is stale: run with VYRN_PIN=write");
}
