//! `vyrn doc`: the byte-pinned golden output and the `--verify`
//! drift gate. No clang needed.
//!
//! The fixture holds every documented shape: a detached file header,
//! `fn`/`type`/`protocol` exports, a ` ```mermaid ` fence (passed verbatim), an
//! unclosed fence (the tool never eats content), a `///` block detached from its
//! declaration by a blank line (does not attach), a private declaration and a
//! `test` block (both omitted), and a protocol with one documented method (gets
//! a `###` section) beside one undocumented (does not).

use std::path::Path;
use std::process::Command;

use crate::common;
use common::scratch;

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

const FIXTURE: &str = r#"/// A tiny fixture module for `vyrn doc` golden output. It exercises the
/// file header, fenced diagrams, and the detached-block rule.

import { slice } from "std/strings"

/// Routes a request through the middleware chain.
///
/// ```mermaid
/// flowchart LR
///   req --> handler
/// ```
export fn route(req: Request) -> Response {
    return handle(req)
}

/// A rectangle the renderer knows how to draw.
///
/// ```text
/// unclosed fence on purpose
export type Shape = { width: Int64, height: Int64 }

/// Things that can render themselves to a `String`.
export protocol Show {
    /// The one-line form — for a log line or a table cell.
    fn toString(self) -> String

    fn debug(self) -> String
}

/// This block is DETACHED from the declaration below by a blank line.

export fn area(s: Shape) -> Int64 {
    return s.width * s.height
}

/// A private helper — omitted from the docs (not exported).
fn handle(req: Request) -> Response {
    return Response { ok: true, vary: "" }
}

export type Request = { path: String }

export type Response = { ok: Bool }

test "area multiplies" {
    assertEq(area(Shape { width: 2, height: 3 }), 6)
}
import { assertEq } from "std/assert"
"#;

/// Flush-left so the mermaid indentation survives verbatim. `area` has no doc
/// (its block is detached), `handle` is absent (private), and the unclosed
/// ` ```text ` fence is emitted verbatim.
const EXPECTED_PAGE: &str = r"# widgets

A tiny fixture module for `vyrn doc` golden output. It exercises the
file header, fenced diagrams, and the detached-block rule.

## route

```vyrn
fn route(req: Request) -> Response
```

Routes a request through the middleware chain.

```mermaid
flowchart LR
  req --> handler
```

## Shape

```vyrn
type Shape = { width: Int64, height: Int64 }
```

A rectangle the renderer knows how to draw.

```text
unclosed fence on purpose

## Show

```vyrn
protocol Show { fn toString(self) -> String; fn debug(self) -> String }
```

Things that can render themselves to a `String`.

### `fn toString(self) -> String`

The one-line form — for a log line or a table cell.

## area

```vyrn
fn area(s: Shape) -> Int64
```

## Request

```vyrn
type Request = { path: String }
```

## Response

```vyrn
type Response = { ok: Bool }
```
";

const EXPECTED_INDEX: &str = r"# API Reference

- [widgets](widgets.md) — A tiny fixture module for `vyrn doc` golden output. It exercises the
";

/// Documents the fixture in directory mode, so the `import` line is parsed and
/// never resolved.
/// Runs `vyrn doc` on the fixture; the guard owns the directory, and `out` under it
/// holds the pages.
fn generate(name: &str) -> common::Scratch {
    let dir = scratch(name);
    std::fs::write(dir.join("widgets.vyrn"), FIXTURE).unwrap();
    let out = dir.join("out");
    let status = vyrn()
        .arg("doc")
        .arg(&dir)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(
        status.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    dir
}

#[test]
fn golden_module_page_is_byte_pinned() {
    let dir = generate("golden-page");
    let page = std::fs::read_to_string(dir.join("out/widgets.md")).unwrap();
    assert_eq!(
        page, EXPECTED_PAGE,
        "generated page drifted from the golden"
    );
}

#[test]
fn golden_index_is_byte_pinned() {
    let dir = generate("golden-index");
    let index = std::fs::read_to_string(dir.join("out/index.md")).unwrap();
    assert_eq!(
        index, EXPECTED_INDEX,
        "generated index drifted from the golden"
    );
}

#[test]
fn verify_passes_on_freshly_generated_docs() {
    let dir = scratch("verify-clean");
    std::fs::write(dir.join("widgets.vyrn"), FIXTURE).unwrap();
    let out = dir.join("out");
    assert_eq!(
        vyrn()
            .arg("doc")
            .arg(&dir)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap()
            .status
            .code(),
        Some(0)
    );
    let verified = vyrn()
        .arg("doc")
        .arg(&dir)
        .arg("-o")
        .arg(&out)
        .arg("--verify")
        .output()
        .unwrap();
    assert_eq!(
        verified.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&verified.stderr)
    );
}

#[test]
fn verify_flags_out_of_date_docs() {
    let dir = scratch("verify-drift");
    std::fs::write(dir.join("widgets.vyrn"), FIXTURE).unwrap();
    let out = dir.join("out");
    vyrn()
        .arg("doc")
        .arg(&dir)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    std::fs::write(out.join("widgets.md"), "stale\n").unwrap();
    let verified = vyrn()
        .arg("doc")
        .arg(&dir)
        .arg("-o")
        .arg(&out)
        .arg("--verify")
        .output()
        .unwrap();
    assert_eq!(verified.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&verified.stderr).contains("drift"),
        "expected a drift message"
    );
}

#[test]
fn verify_flags_a_stale_extra_page() {
    let dir = scratch("verify-stale");
    std::fs::write(dir.join("widgets.vyrn"), FIXTURE).unwrap();
    let out = dir.join("out");
    vyrn()
        .arg("doc")
        .arg(&dir)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    // A page the source does not generate, as after a removed module.
    std::fs::write(out.join("orphan.md"), "# gone\n").unwrap();
    let verified = vyrn()
        .arg("doc")
        .arg(&dir)
        .arg("-o")
        .arg(&out)
        .arg("--verify")
        .output()
        .unwrap();
    assert_eq!(verified.status.code(), Some(1));
}

/// Runs `vyrn doc` in `dir` with `args`.
fn doc_in(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut doc = vyrn();
    doc.arg("doc").args(args).current_dir(dir).output().unwrap()
}

#[test]
fn a_run_removes_only_the_pages_an_earlier_run_wrote() {
    let dir = scratch("doc-own-pages");
    std::fs::write(dir.join("a.vyrn"), "export fn a() -> Int64 { return 1 }\n").unwrap();
    std::fs::write(dir.join("b.vyrn"), "export fn b() -> Int64 { return 1 }\n").unwrap();
    std::fs::create_dir_all(dir.join("docs/api")).unwrap();
    std::fs::write(dir.join("docs/api/mine.md"), "# Mine\n").unwrap();
    assert!(doc_in(&dir, &["a.vyrn"]).status.success());
    // As git checks it out on Windows.
    let index = dir.join("docs/api/index.md");
    let crlf = (std::fs::read_to_string(&index).unwrap()).replace('\n', "\r\n");
    std::fs::write(index, crlf).unwrap();
    let second = doc_in(&dir, &["b.vyrn"]);
    assert_eq!(
        String::from_utf8_lossy(&second.stdout),
        "wrote 2 files to docs/api, removed 1 page of no module\n"
    );
    let page = |name: &str| dir.join("docs/api").join(name).exists();
    assert!(page("mine.md") && page("b.md") && !page("a.md"));
}

#[test]
fn a_page_never_replaces_a_file_of_somebody_else() {
    for own in ["a.md", "index.md"] {
        let dir = scratch("doc-own-file");
        std::fs::write(dir.join("a.vyrn"), "export fn a() -> Int64 { return 1 }\n").unwrap();
        std::fs::create_dir_all(dir.join("docs/api")).unwrap();
        std::fs::write(dir.join("docs/api").join(own), "# Mine\n").unwrap();
        let out = doc_in(&dir, &["a.vyrn"]);
        assert_eq!(out.status.code(), Some(1), "{own}");
        let kept = std::fs::read_to_string(dir.join("docs/api").join(own)).unwrap();
        assert_eq!(kept, "# Mine\n");
        let pages = std::fs::read_dir(dir.join("docs/api")).unwrap().count();
        assert_eq!(pages, 1, "a refused run writes nothing");
    }
}

#[test]
fn an_index_that_points_outside_the_docs_removes_nothing_there() {
    let dir = scratch("doc-outside");
    std::fs::write(dir.join("a.vyrn"), "export fn a() -> Int64 { return 1 }\n").unwrap();
    std::fs::write(dir.join("README.md"), "# Mine\n").unwrap();
    std::fs::create_dir_all(dir.join("docs/api")).unwrap();
    let index = "# API Reference\n\n- [x](../../README.md)\n";
    std::fs::write(dir.join("docs/api/index.md"), index).unwrap();
    assert!(doc_in(&dir, &["a.vyrn"]).status.success());
    assert!(dir.join("README.md").exists());
}

#[test]
fn every_page_stays_in_the_docs_and_beside_the_index() {
    let dir = scratch("doc-names");
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(dir.join("up.vyrn"), "export fn u() -> Int64 { return 1 }\n").unwrap();
    let index = "import { u } from \"../up\"\nexport fn i() -> Int64 { return u() }\n";
    std::fs::write(dir.join("app/index.vyrn"), index).unwrap();
    let app = dir.join("app");
    assert!(doc_in(&app, &["index.vyrn"]).status.success());
    let listed = std::fs::read_to_string(app.join("docs/api/index.md")).unwrap();
    assert_eq!(
        listed,
        "# API Reference\n\n- [../up](_up/up.md)\n- [index](_index.md)\n"
    );
    assert!(app.join("docs/api/_up/up.md").exists());
    assert!(app.join("docs/api/_index.md").exists());
    assert!(!app.join("docs/up.md").exists());
    assert!(doc_in(&app, &["index.vyrn", "--verify"]).status.success());
}

#[test]
fn a_signature_shows_the_bounds_of_its_parameters() {
    let dir = scratch("doc-bounds");
    let source = "export type Box<T: Ord> = { export v: T }\n\n\
        export fn low<K: Hashable + Ord, V: Mul<Other = K>>(k: K, v: V) -> K { return k }\n";
    std::fs::write(dir.join("a.vyrn"), source).unwrap();
    assert!(doc_in(&dir, &["a.vyrn"]).status.success());
    let page = std::fs::read_to_string(dir.join("docs/api/a.md")).unwrap();
    assert!(page.contains("type Box<T: Ord> = "), "{page}");
    assert!(
        page.contains("fn low<K: Hashable + Ord, V: Mul<Other = K>>(k: K, v: V) -> K"),
        "{page}"
    );
}

/// The faults of the code blocks in the doc comments of `source`, each with its line: a
/// block without a language, one that is only indented, and Vyrn or JSON that does not
/// parse. A block of Vyrn is a module or the statements of a body.
fn block_faults(source: &str) -> Vec<(usize, String)> {
    let mut faults = Vec::new();
    let mut open: Option<(usize, String, String)> = None;
    let (mut last, mut item) = (String::new(), false);
    for (i, line) in source.lines().chain([""]).enumerate() {
        let Some(text) = line.trim_start().strip_prefix("///") else {
            if let Some((at, ..)) = open.take() {
                faults.push((at, "the block does not end".to_string()));
            }
            (last, item) = (String::new(), false);
            continue;
        };
        let text = text.strip_prefix(' ').unwrap_or(text);
        let flat = text.trim();
        if let Some((at, lang, mut body)) = open.take() {
            if flat != "```" {
                body.push_str(text);
                body.push('\n');
                open = Some((at, lang, body));
            } else if let Err(why) = reads_as(&lang, &body) {
                faults.push((at, why));
            }
        } else if let Some(lang) = flat.strip_prefix("```") {
            if lang.is_empty() {
                faults.push((i + 1, "the block names no language".to_string()));
            }
            open = Some((i + 1, lang.to_string(), String::new()));
        } else {
            let digits = flat.trim_start_matches(|c: char| c.is_ascii_digit());
            let starts =
                flat.starts_with("- ") || digits.len() < flat.len() && digits.starts_with(". ");
            item = starts || item && !flat.is_empty();
            let begins = last.is_empty() || last.ends_with(':');
            if text.starts_with("  ") && !flat.is_empty() && !item && begins {
                faults.push((i + 1, "the block is only indented".to_string()));
            }
        }
        last = flat.to_string();
    }
    faults
}

fn reads_as(lang: &str, body: &str) -> Result<(), String> {
    let parses = |src: &str| {
        let tokens = vyrn_frontend::lexer::lex(src).map_err(|d| d.message)?;
        vyrn_frontend::parser::parse(tokens)
            .map(drop)
            .map_err(|d| d.message)
    };
    match lang {
        "vyrn" => parses(body).or_else(|why| {
            parses(&format!("fn body() {{\n{body}\n}}\n"))
                .map_err(|_| format!("the Vyrn does not parse: {why}"))
        }),
        "json" => vyrn_frontend::schema::parse_json(body).map(drop),
        _ => Ok(()),
    }
}

#[test]
fn a_code_block_in_std_names_its_language_and_parses() {
    let mut faults = Vec::new();
    let mut paths = Vec::new();
    common::roots_in(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std"),
        &mut paths,
    );
    assert!(!paths.is_empty());
    for path in paths {
        let source = std::fs::read_to_string(&path).expect("a std module reads");
        for (line, why) in block_faults(&source) {
            faults.push(format!("{}:{line}: {why}", path.display()));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn a_code_block_without_a_language_or_with_broken_vyrn_is_a_fault() {
    let lines = |src: &str| {
        let faults = block_faults(src);
        faults.into_iter().map(|(line, _)| line).collect::<Vec<_>>()
    };
    assert_eq!(lines("/// So:\n///   let a = 1\nfn f() {}\n"), [2]);
    assert_eq!(lines("/// So.\n///\n///     a  the first\n"), [3]);
    assert_eq!(lines("/// ```\n/// a\n/// ```\n"), [1]);
    assert_eq!(
        lines("/// ```vyrn\n/// fn <Name>() -> Html\n/// ```\n"),
        [1]
    );
    assert_eq!(lines("/// ```json\n/// { a }\n/// ```\n"), [1]);
    assert_eq!(lines("/// ```vyrn\n/// let a = 1\n"), [1]);
    assert!(lines("/// ```vyrn\n/// f(1)\n/// ```\n").is_empty());
    assert!(lines("/// - a\n///   b\n///\n/// 1. c:\n///    d\n").is_empty());
}

/// Returns the line and the text of each Vyrn block in the comments of `source` that
/// imports something, which makes it a file of its own and no piece of one.
fn examples(source: &str) -> Vec<(usize, String)> {
    let comment = |line: &str| {
        let text = line.trim_start().strip_prefix("///")?;
        Some(text.strip_prefix(' ').unwrap_or(text).to_string())
    };
    let mut found = blocks(source.lines().map(comment));
    found.retain(|(_, body)| body.lines().any(|line| line.starts_with("import ")));
    found
}

/// Returns the line and the text of each closed Vyrn block. A `None` is a line outside
/// of the text, which ends a block.
fn blocks(lines: impl Iterator<Item = Option<String>>) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut open: Option<(usize, String)> = None;
    for (i, line) in lines.enumerate() {
        match line.as_deref() {
            None => open = None,
            Some("```vyrn") => open = Some((i + 1, String::new())),
            Some("```") => found.extend(open.take()),
            Some(text) => {
                if let Some((_, body)) = &mut open {
                    body.push_str(text);
                    body.push('\n');
                }
            }
        }
    }
    found
}

/// Checks each block, a place and a program, as a file of `dir`, and fails with what the
/// compiler says of the wrong ones. A block whose first line is `// name.vyrn` takes that
/// name, so a later block can import it.
fn all_compile(dir: &Path, examples: Vec<(String, String)>) {
    assert!(!examples.is_empty());
    let mut cases = Vec::new();
    for (at, body) in examples {
        let first = body
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("// "));
        let file = match first.filter(|name| name.ends_with(".vyrn")) {
            Some(name) => name.to_string(),
            None => format!("example-{}.vyrn", cases.len()),
        };
        std::fs::write(dir.join(&file), body).expect("the example is written");
        cases.push((at, file));
    }
    let check = |(at, file): &(String, String)| {
        let out = common::vyrn()
            .arg("check")
            .arg(file)
            .current_dir(dir)
            .output();
        let out = out.expect("vyrn runs");
        (!out.status.success()).then(|| format!("{at}: {}", common::norm(&out.stderr)))
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let faults: Vec<String> = std::thread::scope(|s| {
        let parts = cases.chunks(cases.len().div_ceil(threads));
        let runs: Vec<_> = parts
            .map(|part| s.spawn(|| part.iter().filter_map(check).collect::<Vec<_>>()))
            .collect();
        let faults = runs
            .into_iter()
            .flat_map(|run| run.join().expect("a check ends"));
        faults.collect()
    });
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// An example is checked beside the files of `tests/stdexamples`.
#[test]
fn an_example_in_std_compiles() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = scratch("std-examples");
    common::copy_dir(&tests.join("tests/stdexamples"), &dir);
    let mut paths = Vec::new();
    common::roots_in(&tests.join("../../std"), &mut paths);
    let mut found = Vec::new();
    for path in paths {
        let source = std::fs::read_to_string(&path).expect("a std module reads");
        let at = |(line, body)| (format!("{}:{line}", path.display()), body);
        found.extend(examples(&source).into_iter().map(at));
    }
    all_compile(&dir, found);
}

/// Each block of the language reference is a program of its own, beside the files of
/// `tests/languageexamples`.
#[test]
fn an_example_of_the_language_reference_compiles() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = scratch("language-examples");
    common::copy_dir(&tests.join("tests/languageexamples"), &dir);
    let pages = tests.join("../../site/content/language");
    let mut found = Vec::new();
    for page in std::fs::read_dir(pages).expect("the pages are listed") {
        let path = page.expect("a page is listed").path();
        let text = std::fs::read_to_string(&path).expect("a page reads");
        let lines = text.lines().map(|line| Some(line.to_string()));
        let at = |(line, body)| (format!("{}:{line}", path.display()), body);
        found.extend(blocks(lines).into_iter().map(at));
    }
    all_compile(&dir, found);
}
