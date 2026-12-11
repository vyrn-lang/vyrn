//! Spike: what a String laid out as Array<UInt8>'s header costs in sizes.
//!
//! For every corpus root it loads the program, then measures each declared
//! non-generic type, each sum with a Array payload and each core body's
//! frame under the one-word String and under the three-word header
//! (`layout::STR_BYTES`). It prints one TSV block on stdout.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use vyrn_frontend::ast::{FnId, Type};
use vyrn_frontend::layout::{self, shape_of, Shape};

mod common;
use common::roots_in;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

type Decls = std::collections::HashMap<String, vyrn_frontend::ast::TypeDecl>;

fn size(ty: &Type, decls: &Decls, bytes: bool) -> Option<(u32, bool)> {
    layout::ARRAY_THIN.store(bytes, Ordering::SeqCst);
    let s = shape_of(ty, decls);
    let agg = matches!(s, Shape::Struct(_) | Shape::Array(..));
    let r = s.layout().ok().map(|l| (l.size, agg));
    layout::ARRAY_THIN.store(false, Ordering::SeqCst);
    r
}

#[test]
#[ignore]
fn thinarray_sizes() {
    let mut roots = Vec::new();
    for d in ["examples", "std", "site"] {
        roots_in(&repo_root().join(d), &mut roots);
    }
    roots.sort();
    // (module, name) -> (old, new)
    let mut decls_seen: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    // body name -> (old frame bytes, new frame bytes, array names)
    let mut frames: BTreeMap<String, (u64, u64, u32)> = BTreeMap::new();
    let mut boxed: BTreeMap<String, u32> = BTreeMap::new();
    let mut loaded = 0;
    let mut sum_names = 0u64;
    for path in &roots {
        let Ok(src) = std::fs::read_to_string(path) else {
            continue;
        };
        let manifest = path
            .parent()
            .and_then(|d| vyrn_frontend::manifest::find(d).ok().flatten());
        let opts = vyrn_frontend::loader::LoadOptions {
            std_root: Some(slash(&repo_root().join("std"))),
            artifacts: manifest.and_then(|m| m.artifacts),
            expansions: vyrn_frontend::project::Expansions::shared(),
            ..Default::default()
        };
        let engine = vyrn_genwasm::engine();
        let Ok((program, world)) = vyrn_lower::load_warned(
            &src,
            &slash(path),
            &opts,
            &vyrn_frontend::loader::DiskResolver,
            Some(&*engine),
        )
        .0
        else {
            continue;
        };
        loaded += 1;
        let decls = world.ownership.proto.types().clone();
        for d in &program.type_decls {
            if !d.type_params.is_empty() {
                continue;
            }
            let root = slash(path);
            let file = d.module.as_deref().unwrap_or(&root);
            let file = (file.rsplit_once("../../").or(file.rsplit_once("wt-h11/")))
                .map_or(file, |(_, f)| f);
            let _ = file;
            let key = d.name.clone();
            if decls_seen.contains_key(&key) {
                continue;
            }
            let ty = Type::Named(d.name.clone());
            if let (Some((a, _)), Some((b, _))) =
                (size(&ty, &decls, false), size(&ty, &decls, true))
            {
                decls_seen.insert(key.clone(), (a, b));
            }
            let resolved = vyrn_frontend::types::resolve(&ty, &decls);
            if let Type::Enum(vs) = resolved {
                let n = (vs.iter())
                    .filter(|v| {
                        v.payload.iter().any(|p| {
                            vyrn_frontend::types::resolve(p, &decls)
                                .array_of()
                                .is_some()
                        })
                    })
                    .count() as u32;
                if n > 0 {
                    boxed.insert(key, n);
                }
            }
        }
        let rows = world.fn_rows();
        for i in 0..rows.len() {
            let Some(body) = world.body_at(FnId::nth(i)) else {
                continue;
            };
            if frames.contains_key(&*body.name) {
                continue;
            }
            let (mut a, mut b, mut strs) = (0u64, 0u64, 0u32);
            for n in &body.names {
                let t = vyrn_frontend::types::resolve(&n.ty, &decls);
                if t.array_of().is_some() {
                    strs += 1;
                }
                if let Type::Enum(vs) = &t {
                    if vs.iter().any(|v| {
                        v.payload.iter().any(|p| {
                            vyrn_frontend::types::resolve(p, &decls)
                                .array_of()
                                .is_some()
                        })
                    }) {
                        sum_names += 1;
                    }
                }
                if let Some((sa, agg_a)) = size(&t, &decls, false) {
                    if agg_a {
                        a += u64::from(sa);
                    }
                }
                if let Some((sb, agg_b)) = size(&t, &decls, true) {
                    if agg_b {
                        b += u64::from(sb);
                    }
                }
            }
            frames.insert(body.name.to_string(), (a, b, strs));
        }
    }
    let grown: Vec<_> = decls_seen.iter().filter(|(_, (a, b))| a != b).collect();
    println!("roots\t{}\tloaded\t{loaded}", roots.len());
    println!("decls\t{}\tgrown\t{}", decls_seen.len(), grown.len());
    let mut deltas: Vec<i64> = grown
        .iter()
        .map(|(_, (a, b))| *b as i64 - *a as i64)
        .collect();
    deltas.sort();
    if !deltas.is_empty() {
        let sum: i64 = deltas.iter().sum();
        println!(
            "decl change bytes\tmedian\t{}\tmost shrunk\t{}\tsum\t{sum}",
            deltas[deltas.len() / 2],
            deltas[0]
        );
    }
    let mut worst: Vec<_> = grown.clone();
    worst.sort_by_key(|(_, (a, b))| *b as i64 - *a as i64);
    for (k, (a, b)) in worst.iter().take(5) {
        println!("decl\t{k}\t{a}\t{b}");
    }
    println!(
        "sums with a Array payload\t{}\tvariants\t{}",
        boxed.len(),
        boxed.values().sum::<u32>()
    );
    println!("body names of a sum with a Array payload\t{sum_names}");
    let fgrown: Vec<_> = frames.iter().filter(|(_, (a, b, _))| a != b).collect();
    let mut fd: Vec<i64> = fgrown
        .iter()
        .map(|(_, (a, b, _))| *b as i64 - *a as i64)
        .collect();
    fd.sort();
    println!("bodies\t{}\tframe grown\t{}", frames.len(), fgrown.len());
    if !fd.is_empty() {
        println!(
            "frame change bytes\tmedian\t{}\tmost shrunk\t{}\tsum\t{}",
            fd[fd.len() / 2],
            fd[0],
            fd.iter().sum::<i64>()
        );
    }
    let mut fw: Vec<_> = fgrown.clone();
    fw.sort_by_key(|(_, (a, b, _))| *b as i64 - *a as i64);
    for (k, (a, b, s)) in fw.iter().take(5) {
        println!("frame\t{k}\t{a}\t{b}\tarray names\t{s}");
    }
}
