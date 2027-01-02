//! Which `std/` modules export the same top-level name, as a reviewed list.
//!
//! A module cannot import two std modules' exports of one name flat; it
//! reaches one through a namespace import. A reviewed collision stays with its
//! reason; a new one fails here. A std name colliding with a user's name is out
//! of scope: the loader reports it at the point of use.

use crate::common;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn std_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../std")
        .canonicalize()
        .expect("the std directory")
}

/// Every `export`ed top-level name in `src`, with the line it is on.
///
/// A textual scan, so it keeps working when a module fails to parse.
fn exported_names(src: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (i, line) in src.lines().enumerate() {
        let Some(rest) = line.strip_prefix("export ") else {
            continue;
        };
        for kw in ["fn ", "type ", "protocol ", "contract ", "gen fn "] {
            if let Some(after) = rest.strip_prefix(kw) {
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    out.push((name, i + 1));
                }
                break;
            }
        }
    }
    out
}

/// Collisions that have been reviewed and kept, with why.
const REVIEWED: &[(&str, &str)] = &[
    (
        "Channel",
        "std/graphics/gltf-file's part of a motion, glTF's own word, and std/parallel's line to a thread; a program that needs both renames one",
    ),
    (
        "Shape",
        "std/geometry's protocol of shapes and std/foreign's record a library of another language takes; a program that needs both renames one",
    ),
    (
        "Answer",
        "std/generator/checked-code's and std/foreign's result of a function; a translator and a module that builds libraries each read one",
    ),
    (
        "Box",
        "std/geometry's shape and std/desktop/layout's place of a widget; a program that needs both renames one",
    ),
    (
        "Triangle",
        "std/geometry's shape and std/graphics/scene's numbers of three corners; a program that needs both renames one",
    ),
    (
        "Binary",
        "std/binary's protocol of what has a form in bytes and std/generator/checked-code's operation with two sides, which only a generator reads",
    ),
    (
        "Cycle",
        "std/graph's places that lead to each other and std/generator/checked-code's loop, which only a generator reads",
    ),
    (
        "Error",
        "std/log's highest level and std/generator/diagnostics's worst severity; a program that needs both renames one",
    ),
    (
        "Frame",
        "std/web/http-messages's message of a WebSocket and std/graphics/scene's picture being drawn; a program that needs both renames one",
    ),
    (
        "Group",
        "std/task's tasks that end together and std/sound's sounds that share a volume; a program that needs both renames one",
    ),
    (
        "Ink",
        "std/highlight's colored part of a text and std/graphics/scene's color of a pixel; a program that needs both renames one",
    ),
    (
        "Key",
        "std/html's attribute that keys an element and std/map/known-keys' key a container holds; a program that needs both renames one",
    ),
    (
        "Ring",
        "std/collections/ring's last values of a stream and std/logic/arithmetic's numbers with the laws of `+` and `*`, which proofs read",
    ),
    (
        "Set",
        "std/collections/set's collection and std/logic/body-model's assignment statement in proofs",
    ),
    (
        "Skip",
        "std/test's mark of a test and std/logic/body-model's empty statement in proofs",
    ),
    (
        "Step",
        "std/graph's step to the next place and std/logic/body-model's statement in proofs",
    ),
    (
        "join",
        "std/generator/code joins pieces and std/task joins a task; a program that needs both renames one",
    ),
    (
        "append",
        "std/arrays/fixed appends an element to an inline array and std/logic appends two lists in proofs",
    ),
    (
        "library",
        "the function by which std/foreign names a module that builds a library, in std/foreign/c and std/foreign/rust; vyrn.json names the module, and no program imports one",
    ),
];

#[test]
fn no_two_std_modules_export_the_same_name() {
    let dir = std_dir();
    let mut homes: BTreeMap<String, Vec<String>> = BTreeMap::new();

    let files: Vec<PathBuf> = (common::std_files(&dir).into_iter())
        // A twin exports the names of the module it stands for.
        .filter(|p| {
            let p = p.to_string_lossy();
            !p.ends_with(".page.vyrn") && !p.ends_with(".native.vyrn")
        })
        .collect();
    assert!(files.len() > 20, "only {} std modules found", files.len());

    for path in &files {
        let module = path.strip_prefix(&dir).unwrap().with_extension("");
        let module = module.to_string_lossy().replace('\\', "/");
        let src = std::fs::read_to_string(path).expect("read a std module");
        for (name, line) in exported_names(&src) {
            homes
                .entry(name)
                .or_default()
                .push(format!("std/{module}.vyrn:{line}"));
        }
    }

    let reviewed: std::collections::BTreeSet<&str> = REVIEWED.iter().map(|(n, _)| *n).collect();

    let fresh: Vec<String> = homes
        .iter()
        .filter(|(_, where_)| where_.len() > 1)
        .filter(|(name, _)| !reviewed.contains(name.as_str()))
        .map(|(name, where_)| format!("`{name}` — {}", where_.join(", ")))
        .collect();

    assert!(
        fresh.is_empty(),
        "a NEW top-level name is exported by two std modules, so no module can \
         import both flat:\n  {}\nRename one, or add it to REVIEWED with the \
         reason sharing the name is right.",
        fresh.join("\n  ")
    );

    let stale: Vec<&str> = REVIEWED
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| homes.get(*n).is_none_or(|w| w.len() < 2))
        .collect();
    assert!(
        stale.is_empty(),
        "REVIEWED names that no longer collide — delete the row(s): {}",
        stale.join(", ")
    );
}
