//! `vyrn.von`, the project file: what its type `Project` of `std/project` does not say alone.

use std::path::Path;
use std::process::Command;

use crate::common;
use common::scratch;
use vyrn_frontend::manifest::{self, Manifest};

/// Writes the project file of `dir` with the fields `fields` of its `Project`.
fn write(dir: &Path, fields: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let text = format!(
        "import type {{ Project }} from \"std/project\"\n\
         import type {{ CLibrary }} from \"std/foreign/c\"\n\nProject {{ {fields} }}\n"
    );
    std::fs::write(dir.join("vyrn.von"), text).unwrap();
}

fn read(dir: &Path) -> Result<Manifest, String> {
    vyrn_lower::read_documents();
    manifest::find(dir).map(|m| m.expect("there is a project file"))
}

/// Two lists of the compiler stand in `std/project` as types: a tool or a list that one of them
/// lacks fails here.
#[test]
fn the_types_of_std_project_name_what_the_compiler_knows() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std/project.vyrn");
    let text = std::fs::read_to_string(path).unwrap();
    let union = |name: &str| -> Vec<String> {
        let head = format!("export type {name} = ");
        let line = text.lines().find_map(|l| l.strip_prefix(&head));
        let of = line.expect("std/project declares it").split(" | ");
        of.map(|w| w.trim_matches('"').to_string()).collect()
    };
    assert_eq!(union("Tool"), vyrn_frontend::toolpin::KNOWN_TOOLS);
    assert_eq!(union("ListKind"), vyrn_frontend::recognizer::LISTS);
}

/// One form alone is read, so the older file is refused and not passed over.
#[test]
fn a_folder_with_the_older_file_is_refused_with_a_hint() {
    let dir = scratch("old-project-file");
    std::fs::write(dir.join("vyrn.json"), "{ \"main\": \"main.vyrn\" }").unwrap();
    std::fs::write(dir.join("main.vyrn"), "fn main() -> Int64 { return 0 }\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .args(["check", "main.vyrn"])
        .current_dir(&*dir)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("vyrn.json") && said.contains("vyrn.von"),
        "{said}"
    );
}

/// What the project says in `changes` replaces a field of the library's own record, and each
/// path starts at the folder of the file that holds it.
#[test]
fn a_package_gives_its_library_and_the_project_changes_it() {
    let dir = scratch("project-package");
    write(
        &dir.join("lib"),
        r#"libraries: ["z": CLibrary { headers: ["z.h"], link: ["z"] }]"#,
    );
    write(
        &dir,
        r#"libraries: ["z": Package { from: "lib", changes: Some(CLibrary { link: ["zlib"] }) }]"#,
    );
    let m = read(&dir).unwrap();
    let here = m.dir.clone();
    let said: Vec<(&str, &str, bool)> = (m.libraries[0].settings.iter())
        .map(|s| (s.name.as_str(), s.values[0].as_str(), s.folder == here))
        .collect();
    assert_eq!(said, [("headers", "z.h", false), ("link", "zlib", true)]);
    assert_eq!(m.libraries[0].by.0, "std/foreign/c");
}

#[test]
fn a_package_of_a_package_or_of_an_address_is_refused() {
    let dir = scratch("project-package-refused");
    write(
        &dir.join("lib"),
        r#"libraries: ["z": Package { from: "deep" }]"#,
    );
    for (from, says) in [
        ("lib", "takes `z` from another directory: name that one"),
        (
            "https://h/z",
            "`from` must be a directory on this machine or in a repository",
        ),
        ("none", "`libraries.z`"),
    ] {
        write(
            &dir,
            &format!(r#"libraries: ["z": Package {{ from: "{from}" }}]"#),
        );
        let said = read(&dir).err().expect("it is refused");
        assert!(said.contains(says), "{said}");
    }
}
