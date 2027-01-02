//! Splits the C of a large module into texts that compile apart.
//!
//! Clang takes 24 s for `site/export.vyrn`'s 14 MB of C in one file, and one
//! thread. Apart, the texts compile in parallel, and an edit compiles again
//! only the texts it changes.
//!
//! A call into another text cannot inline, which made `spectralnorm` 3.5 times
//! slower. So each text also holds the small functions its own functions call,
//! as `gnu_inline` copies: clang may inline a copy and never emits it.
//!
//! Every text is self-contained and holds only the declarations it names, so a
//! declaration added elsewhere leaves it unchanged.

use std::collections::BTreeSet;
use vyrn_frontend::hash::QuickMap;

/// The length from which a module is split, in bytes of wasm. A shorter one
/// stays one file, where clang sees every call; it compiles in about 2 s.
pub const SPLIT_FROM: usize = 128 << 10;

/// The C a text gathers before the next one starts, copies not counted.
const PART: usize = 256 << 10;

/// The most lines of a function that callers in other texts get a copy of.
const COPIED: usize = 40;

/// What every function the module defines is named by, before its number.
const FUNCTION: &str = "w2c_prog_f";

/// The includes of wasm2c's outputs, which name the shared declarations.
const SHARED: &str = "#include \"prog-impl.h\"\n";

struct Function<'a> {
    name: &'a str,
    text: &'a str,
    small: bool,
}

/// The texts of a module whose shared declarations are `shared` and whose
/// definitions are `code`, both as wasm2c writes them for several outputs. The
/// first holds everything but the numbered functions, which follow in order.
pub fn parts(shared: &str, code: &str) -> Vec<String> {
    let (rest, functions) = functions(code);
    let by_name: QuickMap<&str, &Function> = functions.iter().map(|f| (f.name, f)).collect();

    let mut groups: Vec<Vec<&Function>> = Vec::new();
    let mut held = PART;
    for f in &functions {
        if held >= PART {
            groups.push(Vec::new());
            held = 0;
        }
        held += f.text.len();
        if let Some(group) = groups.last_mut() {
            group.push(f);
        }
    }

    let mut texts = vec![format!("{shared}{rest}")];
    texts.extend(groups.iter().map(|own| part(shared, own, &by_name)));
    texts
}

/// The text of the functions `own`: the declarations they name, the copies of
/// the small functions they reach through small ones, then `own`.
fn part(shared: &str, own: &[&Function], by_name: &QuickMap<&str, &Function>) -> String {
    let mine: BTreeSet<&str> = own.iter().map(|f| f.name).collect();
    let mut copies = BTreeSet::new();
    // Measure: `copies` only grows, and each function enters `todo` for each
    // function that joins it.
    let mut todo: Vec<&str> = own.iter().flat_map(|f| named(f.text)).collect();
    while let Some(name) = todo.pop() {
        if let Some(f) = by_name.get(name).filter(|f| f.small) {
            if !mine.contains(name) && copies.insert(name) {
                todo.extend(named(f.text));
            }
        }
    }
    let mut body = String::new();
    for name in &copies {
        body.push_str("extern inline __attribute__((gnu_inline)) ");
        body.push_str(by_name[name].text);
    }
    for f in own {
        body.push_str(f.text);
    }
    let used: BTreeSet<&str> = symbols(&body).collect();
    let mut text: String = shared
        .split_inclusive('\n')
        .filter(|line| declared(line).is_none_or(|s| used.contains(s)))
        .collect();
    text.push_str(&body);
    text
}

/// The text of `code` outside its numbered functions, and those functions.
/// wasm2c starts a definition at column 0, ends its first line with `) {` and
/// closes it with a `}` alone on a line.
fn functions(code: &str) -> (String, Vec<Function<'_>>) {
    let mut rest = String::new();
    let mut found = Vec::new();
    let mut lines = code.split_inclusive('\n');
    let mut at = 0;
    while let Some(line) = lines.next() {
        let start = at;
        at += line.len();
        let head = !line.starts_with([' ', '#']) && line.ends_with(") {\n");
        let Some(name) = named(line).next().filter(|_| head) else {
            if line != SHARED && line != "\n" {
                rest.push_str(line);
            }
            continue;
        };
        let mut count = 1;
        for line in lines.by_ref() {
            at += line.len();
            count += 1;
            if line == "}\n" {
                break;
            }
        }
        found.push(Function {
            name,
            text: &code[start..at],
            small: count <= COPIED,
        });
    }
    (rest, found)
}

/// The symbol of the module that `line` of the shared declarations declares:
/// a function, a type or a data segment.
fn declared(line: &str) -> Option<&str> {
    let own = !line.starts_with([' ', '#', '}']) && line.ends_with(";\n");
    symbols(line).next().filter(|_| own)
}

/// The numbered functions `text` names, in order, with repeats.
fn named(text: &str) -> impl Iterator<Item = &str> {
    symbols(text).filter(|s| {
        let number = s.strip_prefix(FUNCTION);
        number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The identifiers in `text` that hold `w2c_prog_`, which every symbol of the
/// module does. The instance's own type is `w2c_prog`.
fn symbols(text: &str) -> impl Iterator<Item = &str> {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    text.match_indices("w2c_prog_").map(move |(at, _)| {
        let bytes = text.as_bytes();
        let start = (0..at).rev().take_while(|&i| word(bytes[i])).last();
        let end = (at..bytes.len()).find(|&i| !word(bytes[i]));
        &text[start.unwrap_or(at)..end.unwrap_or(bytes.len())]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECLARED: &str = "typedef int u32;\nu32 w2c_prog_f1(w2c_prog*);\n\
u32 w2c_prog_f2(w2c_prog*);\nu32 w2c_prog_f10(w2c_prog*);\n\
extern const u8 data_segment_data_w2c_prog_d0[];\n";

    fn function(name: &str, calls: &str, lines: usize) -> String {
        let filler = "  x += 1;\n".repeat(lines);
        format!("u32 {name}(w2c_prog* instance) {{\n{filler}  {calls}\n}}\n\n")
    }

    /// Two functions too large for one text, each calling the small `f10`.
    fn split() -> Vec<String> {
        let large = PART / 10 + 1;
        let code = [
            SHARED.to_string(),
            "const u8 data_segment_data_w2c_prog_d0[] = {\n  0x1,\n};\n".to_string(),
            function("w2c_prog_f1", "w2c_prog_f10(instance);", large),
            SHARED.to_string(),
            function("w2c_prog_f2", "w2c_prog_f10(instance);", large),
            function("w2c_prog_f10", "return 1;", 1),
        ];
        parts(DECLARED, &code.concat())
    }

    #[test]
    fn each_function_is_defined_once() {
        let texts = split();
        assert_eq!(texts.len(), 4);
        for name in ["w2c_prog_f1", "w2c_prog_f2", "w2c_prog_f10"] {
            let head = format!("\nu32 {name}(w2c_prog* instance) {{\n");
            assert_eq!(texts.concat().matches(&head).count(), 1, "{name}");
        }
    }

    #[test]
    fn a_caller_holds_a_copy_of_a_small_callee() {
        let copy = "gnu_inline)) u32 w2c_prog_f10(w2c_prog* instance) {";
        let copied: Vec<bool> = split().iter().map(|t| t.contains(copy)).collect();
        assert_eq!(copied, [false, true, true, false]);
    }

    #[test]
    fn a_text_holds_only_the_declarations_it_names() {
        let texts = split();
        assert!(texts[0].starts_with(DECLARED));
        assert!(texts[1].starts_with(
            "typedef int u32;\nu32 w2c_prog_f1(w2c_prog*);\nu32 w2c_prog_f10(w2c_prog*);\n"
        ));
        assert!(!texts[1].contains("w2c_prog_f2") && !texts[1].contains("_d0"));
    }

    #[test]
    fn no_text_includes_the_shared_declarations_by_name() {
        assert!(split().iter().all(|t| !t.contains("prog-impl.h")));
    }
}
