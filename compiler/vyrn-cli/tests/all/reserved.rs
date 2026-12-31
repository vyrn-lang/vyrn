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

/// A type word converts where it is called, so no function takes one. The refusal names
/// the declaration alone, in the root and in an imported module, though std's own text
/// spells most of the words.
#[test]
fn no_function_takes_a_type_word() {
    let dir = common::scratch("type-words");
    let words: Vec<&str> = (vyrn_frontend::lexer::CONTEXTUAL.iter().copied())
        .filter(|w| w.starts_with(|c: char| c.is_ascii_uppercase()))
        .collect();
    assert!(words.contains(&"Int64"), "{words:?}");
    let main = "import { print } from \"std/io\"\n\
                import { parseInt64 } from \"std/num\"\n\
                fn main() -> Int64 {\n    print(parseInt64(\"1\") ?? 0)\n    return 0\n}\n";
    let (own, root) = (dir.join("own.vyrn"), dir.join("root.vyrn"));
    std::fs::write(&root, format!("import {{ one }} from \"./lib\"\n{main}")).unwrap();
    for w in words {
        let decl = format!("fn {w}(x: String) -> String {{ return x }}\n");
        std::fs::write(&own, format!("{decl}{main}")).unwrap();
        let lib = format!("{decl}export fn one() -> Int64 {{ return 1 }}\n");
        std::fs::write(dir.join("lib.vyrn"), lib).unwrap();
        for (f, at) in [(&own, "own.vyrn:1:4"), (&root, "lib.vyrn:1:4")] {
            let got = vyrn("check", f);
            let want = format!("{at}: `{w}` is a reserved name\n");
            assert!(got.ends_with(&want) && got.lines().count() == 1, "{got}");
        }
    }
}

/// Beside another module's declaration of a builtin's name, imported as something else,
/// the name still means the builtin.
#[test]
fn an_alias_leaves_the_builtin_its_name() {
    let dir = common::scratch("alias-beside");
    let write = |file: &str, text: &str| {
        let f = dir.join(file);
        std::fs::write(&f, text).unwrap();
        f
    };
    write(
        "lib.vyrn",
        "export fn toJson(v: Int64) -> String { return \"mine\" }\n",
    );
    let f = write(
        "r.vyrn",
        "import { toJson as lj } from \"./lib\"\n\
         import { print } from \"std/io\"\n\
         type P = { a: Int64 }\n\
         fn main() -> Int64 {\n    \
         print(\"\\{lj(1)} \\{toJson(P { a: 1 })}\")\n    return 0\n}\n",
    );
    assert_eq!(vyrn("run", &f), "mine {\"a\":1}\n");
    // The other rows take arguments of their own, so only the scope is read here.
    for b in vyrn_frontend::prelude::builtins() {
        let n = b.name;
        if !n.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        write(
            "lib.vyrn",
            &format!("export fn {n}(v: Int64) -> Int64 {{ return v }}\n"),
        );
        let f = write(
            "r.vyrn",
            &format!(
                "import {{ {n} as mine }} from \"./lib\"\n\
                 fn main() -> Int64 {{\n    let x = {n}(1)\n    return mine(0)\n}}\n"
            ),
        );
        let got = vyrn("check", &f);
        assert!(!got.contains("is not in scope"), "{n}: {got}");
    }
}

/// `at(w, 0)` is the `at` of `w`'s own type, not the built-in a generator calls.
#[test]
fn a_projection_called_by_its_name_is_its_receivers() {
    let example = common::examples_dir().join("projectionfree.vyrn");
    assert_eq!(vyrn("run", &example), "2\n2\n3\n");
}
