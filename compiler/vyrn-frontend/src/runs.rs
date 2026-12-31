//! What a reader can run from a text: its `main`, its tests and its benches. The editor and
//! the playground draw a lens over each from this one list.

use crate::{lexer, parser};

/// What a press on a lens runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Run,
    Test,
    Bench,
}

impl Act {
    /// The command of `vyrn` that runs it.
    pub fn verb(self) -> &'static str {
        match self {
            Act::Run => "run",
            Act::Test => "test",
            Act::Bench => "bench",
        }
    }
}

/// One block of a text a command runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub act: Act,
    /// 1-based line.
    pub line: usize,
    /// The name of a test or a bench, as `--name` takes it; `main` of the program's.
    pub name: String,
}

/// The program's `main`, then its tests, then its benches, each in source order. A text that
/// does not parse gives what its recovery read, and one that does not lex nothing.
pub fn runs(src: &str) -> Vec<Run> {
    let Ok(tokens) = lexer::lex(src) else {
        return Vec::new();
    };
    let program = parser::parse_accum(tokens).0;
    let run = |act, line, name: &str| Run {
        act,
        line,
        name: name.to_string(),
    };
    let main = program.functions.iter().filter(|f| f.name == "main");
    (main.map(|f| run(Act::Run, f.line, &f.name)))
        .chain(
            program
                .tests
                .iter()
                .map(|t| run(Act::Test, t.line, &t.name)),
        )
        .chain((program.benches.iter()).map(|b| run(Act::Bench, b.line, &b.name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A comment or a string that reads like a block is none, a name keeps its escapes'
    /// meaning, and an indented block counts.
    #[test]
    fn the_blocks_are_the_parsers() {
        let src =
            "// fn main() {}\nlet s = \"test \\\"x\\\"\"\n  fn main() -> Int64 { return 0 }\n\
                   test \"a \\\"b\\\"\" { }\nbench \"c\" { }\n";
        let got: Vec<(Act, usize, String)> = (runs(src).into_iter())
            .map(|r| (r.act, r.line, r.name))
            .collect();
        assert_eq!(
            got,
            [
                (Act::Run, 3, "main".to_string()),
                (Act::Test, 4, "a \"b\"".to_string()),
                (Act::Bench, 5, "c".to_string()),
            ]
        );
    }
}
