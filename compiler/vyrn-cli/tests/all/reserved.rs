//! A module may declare a function by the name of any builtin or intrinsic, and means
//! its own by it, whatever the rest of the program calls. The link renames the
//! declaration apart ([`vyrn_frontend::loader`]), so each spelling here runs: a call, a
//! function value, an import, a namespace and an alias.

use std::process::Command;

use crate::common;

fn vyrn(verb: &str, file: &std::path::Path) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg(verb)
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
        + &String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

/// Every name a program can spell that a prelude row or a std intrinsic has. A type's
/// own function (`Array.push`) is no top-level name.
fn names() -> Vec<String> {
    let rows = (vyrn_frontend::prelude::builtins().iter()).map(|b| b.name.to_string());
    let std = std::fs::read_dir(common::examples_dir().join("../std")).unwrap();
    let intrinsics = std
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .flat_map(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            let decl = |l: &str| {
                let l = l.strip_prefix("export ").unwrap_or(l);
                let name = l.strip_prefix("intrinsic fn ")?.split(['(', '<']).next()?;
                Some(name.to_string())
            };
            text.lines().filter_map(decl).collect::<Vec<_>>()
        });
    let mut out: Vec<String> = rows
        .chain(intrinsics)
        .filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric()))
        .collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn a_module_may_declare_any_builtins_name() {
    let names = names();
    assert!(names.len() > 100, "{names:?}");
    let dir = common::scratch("own-names");
    // One module that declares every name, and one root for each way to reach them.
    let write = |file: &str, text: String| {
        let f = dir.join(file);
        std::fs::write(&f, text).unwrap();
        f
    };
    let each = |f: &dyn Fn(usize, &str) -> String| -> String {
        (names.iter().enumerate()).map(|(i, n)| f(i, n)).collect()
    };
    let decls = |export: &str| {
        each(&|i, n| format!("{export}fn {n}(v: Int64) -> Int64 {{ return v + {i} }}\n"))
    };
    let main = |sum: String| {
        format!(
            "import {{ print as say }} from \"std/io\"\n\
             import {{ readFile as read }} from \"std/fs\"\n\
             fn main() -> Int64 {{\n    let mut sum = 0\n{sum}    \
             let missing = match read(\"no-such-file\") {{ Ok(t) => false, Err(e) => true }}\n    \
             say(\"\\{{sum}} \\{{missing}}\")\n    return 0\n}}\n"
        )
    };
    let want = format!("{} true\n", (0..names.len()).sum::<usize>());
    write("lib.vyrn", decls("export "));
    let own = write(
        "own.vyrn",
        decls("")
            + &main(each(&|i, n| {
                format!("    let f{i} = {n}\n    sum = sum + {n}(0) + f{i}(1) - {i} - 1\n")
            })),
    );
    let list = names.join(", ");
    let imported = write(
        "imported.vyrn",
        format!("import {{ {list} }} from \"./lib\"\n")
            + &main(each(&|_, n| format!("    sum = sum + {n}(0)\n"))),
    );
    let namespace = write(
        "namespace.vyrn",
        "import * as lib from \"./lib\"\n".to_string()
            + &main(each(&|_, n| format!("    sum = sum + lib.{n}(0)\n"))),
    );
    let aliases = each(&|i, n| format!("{n} as g{i}, "));
    let alias = write(
        "alias.vyrn",
        format!(
            "import {{ {} }} from \"./lib\"\n",
            aliases.trim_end_matches(", ")
        ) + &main(each(&|i, _| format!("    sum = sum + g{i}(0)\n"))),
    );
    for f in [own, imported, namespace, alias] {
        assert_eq!(vyrn("run", &f), want, "{}", f.display());
    }
}

/// An extern keeps its spelling, the host's, so it takes no builtin's name.
#[test]
fn an_extern_takes_no_builtins_name() {
    let dir = common::scratch("extern-name");
    let f = dir.join("r.vyrn");
    for name in ["bytes", "exit"] {
        let text = format!(
            "import {{ exit as quit }} from \"std/process\"\n\
             extern fn {name}(v: Int64) -> Int64\n\
             fn main() -> Int64 {{ quit(3) }}\n"
        );
        std::fs::write(&f, text).unwrap();
        let got = vyrn("check", &f);
        let want = format!("`{name}` is a reserved name");
        assert!(got.contains(&want), "{got}");
    }
}
