//! Corpus-wide guarantees for the formatter: over `examples/`,
//! `examples/lib/` and `std/`, `fmt` is the identity, idempotent, and keeps the
//! token sequence but for `;` and a `,` before a closer.

use std::path::PathBuf;

use vyrn_frontend::fmt::Style;
use vyrn_frontend::lexer::{lex, Tok};

fn corpus() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["examples", "examples/lib", "std"] {
        let d = root.join(dir);
        let rd = std::fs::read_dir(&d)
            .unwrap_or_else(|e| panic!("corpus dir {} unreadable: {e}", d.display()));
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("vyrn") {
                files.push(p);
            }
        }
    }
    files.sort();
    assert!(
        files.len() >= 45,
        "expected the full corpus, found {}",
        files.len()
    );
    files
}

/// Reads a corpus file as LF: a Windows checkout may convert line endings, and
/// the formatter is defined over LF.
fn read_lf(p: &PathBuf) -> String {
    std::fs::read_to_string(p)
        .unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
        .replace("\r\n", "\n")
}

/// The tokens of `src`, less each `;` and each `,` right before a closer. A hole keeps its
/// text without its line, which moves.
fn settled_tokens(src: &str) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    let all = lex(src)
        .expect("corpus file lexes")
        .into_iter()
        .map(|t| match t.tok {
            Tok::TemplateStr { parts, exprs } => {
                let holes: Vec<_> = exprs.iter().map(|e| &e.src).collect();
                Tok::Ident(format!("{parts:?} {holes:?}").as_str().into())
            }
            tok => tok,
        })
        .filter(|t| !matches!(t, Tok::Semi | Tok::Eof));
    for t in all {
        let closes = matches!(t, Tok::RParen | Tok::RBracket | Tok::RBrace);
        if closes && out.last() == Some(&Tok::Comma) {
            out.pop();
        }
        out.push(t);
    }
    out
}

#[test]
fn corpus_is_canonical() {
    let mut drifted = Vec::new();
    for f in corpus() {
        let src = read_lf(&f);
        let formatted = vyrn_frontend::fmt(&src, &Style::default())
            .unwrap_or_else(|e| panic!("fmt {} failed: {}", f.display(), e.render()));
        if formatted != src {
            drifted.push(f.display().to_string());
        }
    }
    assert!(
        drifted.is_empty(),
        "these corpus files are not canonical (run `vyrn fmt`):\n  {}",
        drifted.join("\n  ")
    );
}

/// Under rules far from the default too, where most lines break.
#[test]
fn corpus_fmt_is_idempotent() {
    let styles = [
        r#"{}"#,
        r#"{"lineWidth": 60}"#,
        r#"{"lineBreaks": "fit", "lineWidth": 40, "indent": "tab"}"#,
        r#"{"braceOnOwnLine": true, "lineWidth": 50, "mostPerLine": {"parameters": 1, "elements": 3, "arguments": 2}}"#,
    ];
    for rules in styles {
        let style = Style::of_manifest(&format!("{{\"format\": {rules}}}")).expect("the rules");
        for f in corpus() {
            let src = read_lf(&f);
            let once = vyrn_frontend::fmt(&src, &style).expect("fmt");
            let twice = vyrn_frontend::fmt(&once, &style).expect("fmt again");
            assert_eq!(once, twice, "{}, by {rules}", f.display());
        }
    }
}

#[test]
fn corpus_fmt_preserves_tokens() {
    for f in corpus() {
        let src = read_lf(&f);
        let formatted = vyrn_frontend::fmt(&src, &Style::default()).expect("fmt");
        assert_eq!(
            settled_tokens(&src),
            settled_tokens(&formatted),
            "fmt changed the token sequence of {}",
            f.display()
        );
    }
}

/// Formatting needs only lexing, so format-on-save works on a half-typed buffer.
#[test]
fn parse_error_file_still_formats() {
    let src = "fn main() -> Int64 {\nlet x =\nreturn 0\n}\n";
    let out = vyrn_frontend::fmt(src, &Style::default())
        .expect("lexable input formats even if unparseable");
    assert_eq!(out, "fn main() -> Int64 {\n    let x =\n    return 0\n}\n");
}
