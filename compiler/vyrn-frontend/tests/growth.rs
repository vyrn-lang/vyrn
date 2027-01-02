//! How the time of the editor and the formatter grows with the document. The counters of
//! `vyrn-cli/tests/compiler_scaling.rs` see no search, so this measures time, with room for a
//! busy machine: eight times the document takes 8 times as long where the time is linear, 64
//! times where it is the square and 512 where it is the cube.

use std::time::{Duration, Instant};

use vyrn_frontend::{analyze, fmt, fmt::Style, inlay_hints, semantic_tokens};

/// The best of three runs of `work` over `text(n)`.
fn best<T>(n: usize, text: impl Fn(usize) -> T, work: impl Fn(&T)) -> Duration {
    let text = text(n);
    let once = |_| {
        let start = Instant::now();
        work(&text);
        start.elapsed()
    };
    (0..3).map(once).min().unwrap()
}

/// Fails where eight times the document takes more than `most` times as long.
fn grows<T>(what: &str, most: u32, n: usize, text: impl Fn(usize) -> T, work: impl Fn(&T)) {
    let (small, large) = (best(n, &text, &work), best(8 * n, &text, &work));
    assert!(
        large < most * small,
        "{what}: {small:?} at {n}, {large:?} at {}",
        8 * n
    );
}

fn functions(n: usize) -> String {
    (0..n)
        .map(|i| {
            format!(
                "type R{i} = {{ a: Int64, b: Int64 }}\n\
                 fn f{i}(r: R{i}, k: Int64) -> Int64 {{\n    let s = r.a + k\n    \
                 let t = f{}(R{} {{ a: s, b: k }}, r.b)\n    return s + t\n}}\n",
                i / 2,
                i / 2
            )
        })
        .collect()
}

#[test]
fn colours_and_hints_grow_with_the_document() {
    // A copy per run: the analysis keeps the orders it built.
    grows(
        "colours and hints",
        24,
        250,
        |n| analyze(&functions(n)),
        |a| {
            let a = a.clone();
            assert!(!semantic_tokens(&a).is_empty());
            inlay_hints(&a);
        },
    );
}

#[test]
fn a_long_line_is_broken_in_time_with_its_length() {
    let sum = |n: usize| {
        format!(
            "fn f(x: Int64) -> Int64 {{ return x{} }}\n",
            " + x".repeat(n)
        )
    };
    let list = |n: usize| format!("let xs: Array<Int64> = [1{}]\n", ", 1".repeat(n));
    let work = |text: &String| assert!(fmt::fmt(text, &Style::default()).is_ok());
    // Each line it makes reads the rest of the sum once: the square.
    grows("fmt of a sum", 150, 500, sum, work);
    grows("fmt of an array", 150, 500, list, work);
}
