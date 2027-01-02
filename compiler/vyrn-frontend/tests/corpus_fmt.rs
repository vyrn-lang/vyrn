//! Corpus-wide guarantees for the formatter: over `examples/` and `std/` with
//! their folders, `fmt` is the identity, idempotent, and keeps the
//! token sequence but for `;` and a `,` before a closer.

use std::path::PathBuf;

use vyrn_frontend::document::Value;
use vyrn_frontend::fmt::Style;
use vyrn_frontend::lexer::{lex, Tok};

fn corpus() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    let mut dirs = vec![root.join("examples"), root.join("std")];
    while let Some(d) = dirs.pop() {
        let rd = std::fs::read_dir(&d)
            .unwrap_or_else(|e| panic!("corpus dir {} unreadable: {e}", d.display()));
        for p in rd.flatten().map(|entry| entry.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|e| e == "vyrn") {
                files.push(p);
            }
        }
    }
    files.sort();
    assert!(
        files.len() >= 300,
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
    let map = |of: &[(&str, Value)]| {
        Value::Map(of.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    };
    let most = map(&[
        ("parameters", Value::Int(1)),
        ("elements", Value::Int(3)),
        ("arguments", Value::Int(2)),
    ]);
    let styles = [
        map(&[]),
        map(&[("lineWidth", Value::Int(60))]),
        map(&[
            ("lineBreaks", Value::Text("fit".into())),
            ("lineWidth", Value::Int(40)),
            ("tabs", Value::Bool(true)),
        ]),
        map(&[
            ("braceOnOwnLine", Value::Bool(true)),
            ("lineWidth", Value::Int(50)),
            ("mostPerLine", most),
        ]),
    ];
    for rules in &styles {
        let style = Style::of(Some(rules));
        for f in corpus() {
            let src = read_lf(&f);
            let once = vyrn_frontend::fmt(&src, &style)
                .unwrap_or_else(|e| panic!("{}, by {rules:?}: {e:?}", f.display()));
            let twice = vyrn_frontend::fmt(&once, &style).expect("fmt again");
            assert_eq!(once, twice, "{}, by {rules:?}", f.display());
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
