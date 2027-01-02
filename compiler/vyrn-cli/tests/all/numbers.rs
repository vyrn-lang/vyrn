//! Pins the numeric conversions: text to `Int64`, saturating
//! float to integer, wrapping narrowings, and `std/numbers`'s formatter and parser
//! against Rust's.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::common;

fn repo_file(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
        .canonicalize()
        .unwrap()
}

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

fn unit_tests_green(rel: &str, expected: &str) {
    let module = repo_file(rel);
    let out = vyrn().arg("test").arg(&module).output().expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{rel} unit tests failed:\n{combined}");
    assert!(
        combined.contains(expected),
        "expected `{expected}`:\n{combined}"
    );
}

/// Nothing else runs an example's `test` blocks, so without this row the pins in
/// `examples/numbytes.vyrn` are decoration.
#[test]
fn number_conversion_pins_hold() {
    unit_tests_green("examples/numbytes.vyrn", "8 passed, 0 failed");
}

/// The text `f64Str` and `f32Str` write for a value whose `{:e}` text is `sci`:
/// the layout is `layout`'s in `std/numbers`.
fn float_text(sci: &str) -> String {
    let Some((mantissa, exp)) = sci.split_once('e') else {
        return sci.into();
    };
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits = mantissa.replace('.', "");
    // `digits` are the ones after the point of `0.ddd * 10^point`.
    let point = exp.parse::<i32>().unwrap() + 1;
    let n = digits.len() as i32;
    let body = if point > 16 || point < -3 {
        let rest = if n == 1 { "0" } else { &digits[1..] };
        format!("{}.{rest}e{}", &digits[..1], point - 1)
    } else if point <= 0 {
        format!("0.{}{digits}", "0".repeat(-point as usize))
    } else if point >= n {
        format!("{digits}{}.0", "0".repeat((point - n) as usize))
    } else {
        let (whole, part) = digits.split_at(point as usize);
        format!("{whole}.{part}")
    };
    format!("{sign}{body}")
}

/// The `{:e}` text of `$x` with the fewest digits that read back, and of those
/// the nearest. Rust takes the upper of two equally near ones and `std/numbers` the
/// even one, which `{:.n e}` gives wherever it reads back too.
macro_rules! shortest {
    ($x:expr) => {{
        let x = $x;
        let up = format!("{x:e}");
        let digits = up.bytes().take_while(|b| *b != b'e');
        let n = digits.filter(u8::is_ascii_digit).count().max(1) - 1;
        let even = format!("{x:.n$e}");
        if even.parse() == Ok(x) {
            even
        } else {
            up
        }
    }};
}

/// A fixed LCG, so a failure reproduces.
fn random() -> impl FnMut() -> u64 {
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed
    }
}

/// Runs `each`, a statement over the bits `b`, on every entry of `corpus` and
/// compares the lines it prints with `want`.
fn check_floats(tag: &str, each: &str, corpus: &[u64], want: impl Fn(u64) -> String) {
    let bytes: Vec<u8> = corpus.iter().flat_map(|b| b.to_be_bytes()).collect();
    let src = format!(
        r#"import {{ f64Str, f32Str, toFixed, float64FromBits, float32FromBits }} from "std/numbers"
import {{ readFileBytes }} from "std/files"
import {{ panic }} from "std/assert"
import {{ print }} from "std/io"
fn main() -> Int64 {{
    let all = match readFileBytes("bits") {{ Ok(x) => x, Err(e) => panic("\{{e}}") }}
    let mut b: UInt64 = 0
    let mut i = 0
    for byte in all {{
        b = (b << 8) | UInt64(byte)
        i = i + 1
        if i % 8 == 0 {{ {each} }}
    }}
    return 0
}}
"#
    );
    let dir = common::scratch(tag);
    std::fs::write(dir.join("floats.vyrn"), &src).unwrap();
    std::fs::write(dir.join("bits"), &bytes).unwrap();
    let out = (vyrn()
        .args(["run", "floats.vyrn"])
        .current_dir(&dir)
        .output())
    .expect("vyrn run");
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{tag} failed:\n{err}");
    let got: Vec<&str> = text.lines().collect();
    assert_eq!(got.len(), corpus.len(), "one line per input");
    let bad: Vec<String> = (corpus.iter().zip(&got))
        .filter(|(b, g)| want(**b) != **g)
        .map(|(b, g)| format!("{b}: {g}, Rust {}", want(*b)))
        .collect();
    let (n, of) = (bad.len(), corpus.len());
    assert!(bad.is_empty(), "{n} of {of} disagree:\n{}", bad.join("\n"));
}

/// Every exponent with the mantissas at its ends, where the interval is
/// narrower and where a carry starts, then random bit patterns and random
/// values of the sizes programs print. 7836143207619277836 is the one
/// `Float64` whose product `scaled` cannot tell from an integer.
#[test]
fn a_float_prints_the_shortest_text_that_reads_back() {
    let mut next = random();
    let mut wide: Vec<u64> = vec![7836143207619277836, 1 << 63, u64::MAX, 0xFFF << 52];
    let mut narrow: Vec<u64> = vec![1 << 31, u32::MAX as u64, 0x1FF << 23];
    for e in 0..2048u64 {
        wide.extend([0, 1, (1 << 52) - 1].map(|m| e << 52 | m));
    }
    for e in 0..256u64 {
        narrow.extend([0, 1, (1 << 23) - 1].map(|m| e << 23 | m));
    }
    for _ in 0..3000 {
        wide.push(next());
        narrow.push(next() >> 32);
        let m = (next() >> 11) as f64 / (1u64 << 53) as f64;
        let x = m * 10f64.powi((next() >> 32) as i32 % 21);
        wide.push(x.to_bits());
        narrow.push((x as f32).to_bits() as u64);
        // Short decimals, whose digits must come back unchanged.
        let cents = (next() >> 40) as f64 / 100.0;
        wide.push(cents.to_bits());
        narrow.push((cents as f32).to_bits() as u64);
    }
    check_floats("f64str", "print(f64Str(float64FromBits(b)))", &wide, |b| {
        float_text(&shortest!(f64::from_bits(b)))
    });
    check_floats(
        "f32str",
        "print(f32Str(float32FromBits(UInt32(b))))",
        &narrow,
        |b| float_text(&shortest!(f32::from_bits(b as u32))),
    );
}

/// The places are the exact decimal value of a binary fraction, up to 1074
/// digits, and any implementation in floating point is wrong somewhere.
#[test]
fn to_fixed_rounds_the_exact_value() {
    let mut next = random();
    let mut corpus: Vec<u64> = [
        0.0,
        -0.0,
        // Exact ties: half to even keeps the even digit and rounds the odd one up.
        0.5,
        1.5,
        -2.5,
        0.125,
        0.375,
        0.0078125,
        0.0234375,
        // A carry that runs out of the top of the number.
        0.9999999,
        -0.9999999,
        9.9999995,
        1e300,
        4503599627370495.5,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ]
    .map(f64::to_bits)
    .into();
    corpus.extend([1, (1 << 52) - 1, 1 << 63 | 1]);
    for _ in 0..300 {
        corpus.push(next());
        let m = (next() >> 11) as f64 / (1u64 << 53) as f64;
        corpus.push((m * 10f64.powi((next() >> 32) as i32 % 31)).to_bits());
    }
    for places in [0usize, 1, 2, 6, 7, 30, 1100] {
        let each = format!("print(toFixed(float64FromBits(b), {places}))");
        check_floats(&format!("tofixed{places}"), &each, &corpus, |b| {
            format!("{:.places$}", f64::from_bits(b))
        });
    }
}

/// `Float64.parse` and `Float32.parse` against an implementation known to be
/// correctly rounded. The corpus is the standard list of values that break
/// naive parsers, the borders of `std/numbers`'s paths, random digit strings at
/// random exponents, and non-numbers such as `"1 "` a parser must refuse.
#[test]
fn parsefloat_is_bit_identical_to_rusts_own_parser() {
    let mut corpus: Vec<String> = vec![
        "0",
        "-0",
        "0.0",
        "1",
        "-1",
        "1.5",
        "-1.5",
        "0.1",
        "0.2",
        "0.3",
        "1e0",
        "1E0",
        "+1.5",
        "1e3",
        "1e-3",
        "-2.5E-1",
        "123456789.123456789",
        "3.141592653589793",
        "2.718281828459045",
        // The exact ties at 2^53, where half-to-even decides the last bit.
        "9007199254740992",
        "9007199254740993",
        "9007199254740994",
        "9007199254740995",
        "9007199254740996",
        // The two literals that hung PHP and Java, on both sides.
        "2.2250738585072011e-308",
        "2.2250738585072012e-308",
        "2.2250738585072014e-308",
        // Both ends of the subnormal range, and half of the smallest one: a tie
        // that must round down to zero.
        "5e-324",
        "4.9406564584124654e-324",
        "2.4703282292062327e-324",
        "2.4703282292062328e-324",
        "1e-323",
        "2.2250738585072009e-308",
        // The largest finite double, the first value past it, and beyond.
        "1.7976931348623157e308",
        "1.7976931348623158e308",
        "1.8e308",
        "1e309",
        "1e400",
        "-1e400",
        "1e-400",
        "1e-1000",
        // A rounding carry out of the top mantissa bit: each rounds up to a power
        // of two, so the encoding must raise the exponent rather than OR a bit
        // into it. An OR fails only for an odd biased exponent, hence both parities.
        "9223372036854775807",
        "9223372036854775808",
        "0.9999999999999999999",
        "1.9999999999999999999",
        "3.9999999999999999999",
        "7.9999999999999999999",
        "0.49999999999999999999",
        "0.24999999999999999999",
        "18446744073709551615",
        "4611686018427387903",
        "1.4999999999999999999",
        "2.9999999999999999999",
        // Powers of ten, which are exact in decimal and not in binary.
        "1e22",
        "1e23",
        "1e-22",
        "1e-23",
        "1e100",
        "-1e100",
        "1e-100",
        // Values that a fast path computed in floating point gets wrong.
        "8.98846567431158e307",
        "7.8459735791271921e65",
        "3.5844466002796428e298",
        "9.194366959071701e-91",
        "7.4e47",
        "5.9e-8",
        // The integer path: 19 digits at its exponent ends and one past them,
        // 20 digits, and ties its division and its product resolve.
        "9999999999999999999e27",
        "9999999999999999999e28",
        "9999999999999999999e-23",
        "9999999999999999999e-26",
        "9999999999999999999e-27",
        "99999999999999999999e-27",
        "1e-26",
        "1844674407370955161e27",
        "45035996273704965e-1",
        "45035996273704967e-1",
        "16777217",
        "16777219e3",
        "335544331e-1",
        "3.4028235e38",
        "3.4028236e38",
        "1.4e-45",
        "7.006492e-46",
        // Forms the scanner has to accept, and edges of its own grammar.
        "000123",
        "0.000000000000000000001",
        "123000000000000000000000",
        ".5",
        "5.",
        "-.5",
        "1e+3",
        "1e-0",
        "0e999999999",
        "-0e-99",
        // Refusals.
        "",
        "-",
        "+",
        ".",
        "abc",
        "1 ",
        " 1",
        "1x",
        "1e",
        "1e+",
        "1.2.3",
        "--1",
        "1_000",
        "NaN",
        "inf",
        "0x10",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();

    // Past the 800-digit cap, so the truncation flag decides the rounding;
    // dropping the tail silently would produce an exact power of ten instead.
    corpus.push(format!("1.{}1e-5", "0".repeat(898)));
    corpus.push(format!("{}5", "9".repeat(400)));

    // A fixed LCG, so a failure reproduces.
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = |m: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % m
    };
    for _ in 0..220 {
        let ndig = 1 + next(19) as usize;
        let digits: String = (0..ndig).map(|_| (b'0' + next(10) as u8) as char).collect();
        let exp = next(61) as i64 - 30;
        corpus.push(format!(
            "{}{}e{}",
            if next(2) == 0 { "-" } else { "" },
            digits,
            exp
        ));
    }

    let calls: String = corpus
        .iter()
        .map(|s| {
            format!(
                "    print(match Float64.parse(\"{0}\") {{ Some(v) => float64Bits(v).toString(), None => \"None\" }})\n    print(match Float32.parse(\"{0}\") {{ Some(v) => float32Bits(v).toString(), None => \"None\" }})\n",
                s.replace('\\', "\\\\").replace('"', "\\\"")
            )
        })
        .collect();
    let src = format!(
        "import {{ float32Bits, float64Bits }} from \"std/numbers\"\nimport {{ print }} from \"std/io\"\nfn main() -> Int64 {{\n{calls}    return 0\n}}\n"
    );

    let dir = common::scratch("m4a-strtod");
    let file = dir.join("strtod.vyrn");
    std::fs::write(&file, &src).unwrap();
    let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
    assert!(
        out.status.success(),
        "differential program failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let got: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();
    assert_eq!(got.len(), 2 * corpus.len(), "two lines per input");

    // Rust accepts `inf` and `NaN`, which `std/numbers` refuses on purpose.
    let number = |input: &str| input.contains(|c: char| c.is_ascii_digit());
    let mut bad: Vec<String> = Vec::new();
    for (input, mine) in corpus.iter().zip(got.chunks(2)) {
        let wide = match input.parse::<f64>() {
            Ok(v) if v.is_finite() || number(input) => v.to_bits().to_string(),
            _ => "None".to_string(),
        };
        let narrow = match input.parse::<f32>() {
            Ok(v) if v.is_finite() || number(input) => v.to_bits().to_string(),
            _ => "None".to_string(),
        };
        if mine[0] != wide || mine[1] != narrow {
            bad.push(format!(
                "{input:?}: std/numbers {} {}, Rust {wide} {narrow}",
                mine[0], mine[1]
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} disagree:\n{}",
        bad.len(),
        corpus.len(),
        bad.join("\n")
    );
}

/// A program links the float formatter only where a module writes a float type
/// or literal, so each program here prints a float it writes neither of: one
/// from a library, one from the formatter's own module, one of each width.
#[test]
fn a_float_no_program_text_names_still_prints() {
    let cases = [
        ("pi", "std/math", "print(pi())", "3.141592653589793"),
        (
            "parseFloat64Range",
            "std/numbers",
            r#"if let Some(x) = parseFloat64Range("2.5", 0, 3) { print("\{x}") }"#,
            "2.5",
        ),
        (
            "float64FromBits",
            "std/numbers",
            "print(float64FromBits(4609434218613702656))",
            "1.5",
        ),
        (
            "float32FromBits",
            "std/numbers",
            "print(float32FromBits(1069547520))",
            "1.5",
        ),
    ];
    let dir = common::scratch("unwritten-float");
    for (name, from, each, want) in cases {
        let src = format!(
            "import {{ {name} }} from \"{from}\"\nimport {{ print }} from \"std/io\"\n\
             fn main() -> Int64 {{\n    {each}\n    return 0\n}}\n"
        );
        std::fs::write(dir.join("p.vyrn"), &src).unwrap();
        let out = (vyrn().args(["run", "p.vyrn"]).current_dir(&dir).output()).expect("vyrn run");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim_end(),
            want,
            "{name}: {err}"
        );
    }
}

/// Reading a number of a stranger costs no more than its length allows: four times the text may
/// take a float eight times as long and a long number twelve, for a product of long numbers is
/// split in three smaller ones. Quadratic work takes sixteen. The best of five runs counts.
#[test]
fn a_strangers_numbers_take_time_by_their_length() {
    let src = r#"
fn floats(text: String) -> Bool {
    return match fromJson<Array<Float64>>(text) { Valid(xs) => xs.length > 0, Invalid(_) => false }
}

fn float(text: String) -> Bool { return (Float64.parse(text) ?? -1.0) >= 0.0 }

fn whole(text: String) -> Bool { return BigInt.parse(text) != None }

fn decimal(text: String) -> Bool { return Decimal.parse(text) != None }

fn refused(text: String) -> Bool { return Decimal.parse(text) == None }

fn grows(name: String, text: fn(Int64) -> String, read: fn(String) -> Bool, most: Int64) {
    let mut took: Array<Duration> = []
    for n in [50000, 200000] {
        let t = text(n)
        let mut least = Duration.hours(1)
        for _ in 0..5 {
            let from = monotonic()
            let held = read(t)
            let now = monotonic() - from
            if !held { print("\{name}: not read") }
            least = if now < least { now } else { least }
        }
        took.push(least)
    }
    if took[1] > took[0] * most { print("\{name}: \{took[0]}, then \{took[1]}") }
}

fn main() -> Int64 {
    grows("large floats", n -> "[" + "1e300,".repeat(n / 6) + "1]", t -> floats(t), 8)
    grows("small floats", n -> "[" + "1e-300,".repeat(n / 7) + "1]", t -> floats(t), 8)
    grows("halfway floats", n -> "[" + "9007199254740993e290,".repeat(n / 21) + "1]", t -> floats(t), 8)
    grows("one float", n -> "9".repeat(n), t -> float(t), 8)
    grows("zeros of a float", n -> "0." + "0".repeat(n) + "1", t -> float(t), 8)
    grows("a BigInt", n -> "9".repeat(n), t -> whole(t), 12)
    grows("zeros of a BigInt", n -> "0".repeat(n) + "7", t -> whole(t), 12)
    grows("a Decimal", n -> "9".repeat(n), t -> decimal(t), 12)
    grows("places of a Decimal", n -> "1." + "0".repeat(n) + "1", t -> refused(t), 12)
    return 0
}
import { print } from "std/io"
import { monotonic } from "std/time"
import { Duration } from "std/time/duration"
import { Parse } from "std/parse"
import { BigInt } from "std/bigint"
import { Decimal } from "std/decimal"
"#;
    let dir = common::scratch("numbers-of-strangers");
    std::fs::write(dir.join("grows.vyrn"), src).unwrap();
    let out = vyrn().arg("run").arg(dir.join("grows.vyrn")).output();
    let out = out.expect("vyrn run");
    let errs = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{errs}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(said, "", "these grow faster than their text");
}
