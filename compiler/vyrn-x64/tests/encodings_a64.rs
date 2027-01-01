//! Each form of the AArch64 encoder against LLVM's assembler.

use vyrn_x64::a64::asm::*;
use vyrn_x64::a64::neon::Neon;
use vyrn_x64::target::*;

const REGS: [Reg; 4] = [Reg(0), Reg(9), Reg(19), Reg(30)];
const XMMS: [Xmm; 3] = [Xmm(0), Xmm(7), Xmm(31)];
const SIZES: [Size; 2] = [Size::B4, Size::B8];
const FLOATS: [Float; 2] = [Float::F32, Float::F64];
/// Constants of an operation: plain ones, runs of ones, and those neither form holds.
const IMMS: [i32; 9] = [1, 5, 4095, 4096, 0xFF, 0xFF00, 0x0F0F_0F0F, -2, -4096];

/// What LLVM is to write, and what the encoder wrote.
type Forms = Vec<(String, Vec<u8>)>;

fn one(o: &mut Forms, text: String, write: impl FnOnce(&mut Asm)) {
    let mut a = Asm::new();
    write(&mut a);
    let (code, _) = a.finish().unwrap();
    o.push((text, code));
}

fn name(r: Reg, s: Size) -> String {
    format!("{}{}", if s == Size::B8 { 'x' } else { 'w' }, r.0)
}

fn float(x: Xmm, f: Float) -> String {
    format!("{}{}", if f == Float::F64 { 'd' } else { 's' }, x.0)
}

fn integers(o: &mut Forms) {
    let shifts = [
        (Shift::Shl, "lsl"),
        (Shift::Shr, "lsr"),
        (Shift::Sar, "asr"),
        (Shift::Ror, "ror"),
    ];
    for s in SIZES {
        for to in REGS {
            for a in REGS {
                let two = format!("{}, {}", name(to, s), name(a, s));
                for by in [1, 31] {
                    for (op, n) in shifts {
                        let text = format!("{n} {two}, #{by}");
                        one(o, text, |x| x.shift_imm(op, s, to, a, by));
                    }
                }
                one(o, format!("clz {two}"), |x| x.zeros(s, to, a));
                one(o, format!("rbit {two}"), |x| x.turned(s, to, a));
                one(o, format!("mov {two}"), |x| x.mov(s, to, a));
                for b in REGS {
                    let three = format!("{two}, {}", name(b, s));
                    for (op, n) in [
                        (Alu::Add, "add"),
                        (Alu::Sub, "sub"),
                        (Alu::And, "and"),
                        (Alu::Or, "orr"),
                        (Alu::Xor, "eor"),
                    ] {
                        let text = format!("{n} {three}");
                        one(o, text, |x| x.compute(op, s, to, a, b));
                    }
                    for (op, n) in shifts {
                        let text = format!("{n} {three}");
                        one(o, text, |x| x.shift_by(op, s, to, a, b));
                    }
                    one(o, format!("mul {three}"), |x| x.multiply(s, to, a, b));
                    one(o, format!("sdiv {three}"), |x| {
                        x.quotient(true, s, to, a, b)
                    });
                    one(o, format!("udiv {three}"), |x| {
                        x.quotient(false, s, to, a, b)
                    });
                    let text = format!("msub {three}, {}", name(to, s));
                    one(o, text, |x| x.multiply_add(true, s, to, a, b, to));
                    let text = format!("add {three}, lsl #3");
                    one(o, text, |x| x.scaled(s, to, a, b, 3));
                    let text = format!("csel {three}, hi");
                    one(o, text, |x| x.csel(Cond::A, s, to, a, b));
                }
                for c in IMMS {
                    let small = c.unsigned_abs() < 4096 || c & 0xFFF == 0;
                    if small {
                        let text = format!("add {two}, #{c}");
                        one(o, text, |x| x.compute_imm(Alu::Add, s, to, a, c));
                        let text = format!("sub {two}, #{c}");
                        one(o, text, |x| x.compute_imm(Alu::Sub, s, to, a, c));
                    }
                    // 5 is no run of ones.
                    if c == 5 {
                        continue;
                    }
                    let c_text = match s {
                        Size::B4 => i64::from(c as u32),
                        Size::B8 => i64::from(c),
                    };
                    if s == Size::B8 && c == 0x0F0F_0F0F {
                        continue;
                    }
                    for (op, n) in [(Alu::And, "and"), (Alu::Or, "orr"), (Alu::Xor, "eor")] {
                        let text = format!("{n} {two}, #{c_text}");
                        one(o, text, |x| x.compute_imm(op, s, to, a, c));
                    }
                }
            }
            for c in IMMS.into_iter().filter(|c| c.unsigned_abs() < 4096) {
                let text = format!("cmp {}, #{c}", name(to, s));
                one(o, text, |x| x.compare_imm(s, to, c));
            }
            let text = format!("cset {}, lt", name(to, Size::B4));
            one(o, text, |x| x.set(vyrn_x64::func::Test::Is(Cond::L), to));
        }
    }
    for c in [
        0,
        1,
        0xFFFF,
        0x1_0000,
        0xFFFF_FFFE,
        -1,
        -2,
        1 << 40,
        i64::MIN,
        i64::MAX,
    ] {
        // LLVM writes a number of 32 bits in the wide form too.
        let to = if c >> 32 == 0 { "w3" } else { "x3" };
        one(o, format!("mov {to}, #{c}"), |x| x.mov_imm(Reg(3), c));
    }
    for (n, signed) in [("smulh", true), ("umulh", false)] {
        one(o, format!("{n} x1, x2, x30"), |x| {
            x.high(signed, Reg(1), Reg(2), Reg(30))
        });
    }
}

fn memory(o: &mut Forms) {
    let base = Reg(28);
    let i = Reg(9);
    // The unit of an access, the constants that reach, and how it is written.
    let places = |unit: i32, scale: u8| {
        let mut out = Vec::new();
        for d in [0, unit, 4095 * unit, -unit, 255, -256] {
            let at = if d == 0 {
                "[x28]".into()
            } else {
                format!("[x28, #{d}]")
            };
            let far = d % unit != 0 || d < 0;
            out.push((far, at, Mem::at(base, d)));
        }
        out.push((false, "[x28, x9]".into(), Mem::at(base, 0).plus(i, 0)));
        if scale > 0 && scale < 4 {
            let at = format!("[x28, x9, lsl #{scale}]");
            out.push((false, at, Mem::at(base, 0).plus(i, scale)));
        }
        out
    };
    let form = |n: &str, far: bool| {
        if far {
            n.replacen("ldr", "ldur", 1).replacen("str", "stur", 1)
        } else {
            n.into()
        }
    };
    for r in REGS {
        for (s, log) in [(Size::B4, 2), (Size::B8, 3)] {
            for (far, at, m) in places(1 << log, log) {
                let r_name = name(r, s);
                let text = format!("{} {r_name}, {at}", form("ldr", far));
                one(o, text, |x| x.load(s, r, m));
                let text = format!("{} {r_name}, {at}", form("str", far));
                one(o, text, |x| x.store(s, m, r));
            }
        }
        for (n, log, t) in [
            (Narrow::B1, 0, "b"),
            (Narrow::B2, 1, "h"),
            (Narrow::B4, 2, ""),
        ] {
            for (far, at, m) in places(1 << log, log) {
                let (w, x_name) = (name(r, Size::B4), name(r, Size::B8));
                let text = format!("{}{t} {w}, {at}", form("ldr", far));
                one(o, text, |x| x.load_narrow(None, n, r, m));
                let text = format!("{}{t} {w}, {at}", form("str", far));
                one(o, text, |x| x.store_narrow(n, m, r));
                let signed = if t.is_empty() { "w" } else { t };
                let text = format!("{}s{signed} {x_name}, {at}", form("ldr", far));
                one(o, text, |x| x.load_narrow(Some(Size::B8), n, r, m));
                if n != Narrow::B4 {
                    let text = format!("{}s{t} {w}, {at}", form("ldr", far));
                    one(o, text, |x| x.load_narrow(Some(Size::B4), n, r, m));
                }
            }
            let part = if t.is_empty() { "w" } else { t };
            for a in REGS {
                let text = format!("sxt{part} {}, w{}", name(r, Size::B8), a.0);
                one(o, text, |x| x.extend(Some(Size::B8), n, r, a));
            }
        }
    }
    for v in XMMS {
        for (f, log) in [(Float::F32, 2), (Float::F64, 3)] {
            for (far, at, m) in places(1 << log, log) {
                let v_name = float(v, f);
                let text = format!("{} {v_name}, {at}", form("ldr", far));
                one(o, text, |x| x.fload(f, v, m));
                let text = format!("{} {v_name}, {at}", form("str", far));
                one(o, text, |x| x.fstore(f, m, v));
            }
        }
        for (far, at, m) in places(16, 0) {
            let text = format!("{} q{}, {at}", form("ldr", far), v.0);
            one(o, text, |x| x.vload(v, m));
            let text = format!("{} q{}, {at}", form("str", far), v.0);
            one(o, text, |x| x.vstore(m, v));
        }
    }
    for at in [0, 16, -32, 496] {
        let text = format!("ldp q1, q30, [sp, #{at}]");
        one(o, text, |x| x.pair(true, true, 1, 30, SP, at));
        let text = format!("stp x1, x30, [x5, #{at}]");
        one(o, text, |x| x.pair(false, false, 1, 30, Reg(5), at));
    }
    one(o, "sub sp, sp, #64".into(), |x| {
        x.add_imm(Size::B8, SP, SP, -64)
    });
}

fn floats(o: &mut Forms) {
    for f in FLOATS {
        for to in XMMS {
            for a in XMMS {
                let two = format!("{}, {}", float(to, f), float(a, f));
                let rounds = [
                    (Round::Nearest, "frintn"),
                    (Round::Down, "frintm"),
                    (Round::Up, "frintp"),
                    (Round::Zero, "frintz"),
                ];
                for (mode, n) in rounds {
                    one(o, format!("{n} {two}"), |x| x.round(mode, f, to, a));
                }
                one(o, format!("fsqrt {two}"), |x| x.sqrt(f, to, a));
                one(o, format!("fcmp {two}"), |x| x.compare_floats(f, to, a));
                for (op, n) in [
                    (FloatOp::Add, "fadd"),
                    (FloatOp::Sub, "fsub"),
                    (FloatOp::Mul, "fmul"),
                    (FloatOp::Div, "fdiv"),
                    (FloatOp::Min, "fmin"),
                    (FloatOp::Max, "fmax"),
                ] {
                    let text = format!("{n} {two}, {}", float(a, f));
                    one(o, text, |x| x.float_compute(op, f, to, a, a));
                }
            }
            for (s, r) in SIZES.into_iter().flat_map(|s| REGS.map(|r| (s, r))) {
                let (v, r_name) = (float(to, f), name(r, s));
                for (signed, n, back) in [(true, "scvtf", "fcvtzs"), (false, "ucvtf", "fcvtzu")] {
                    let text = format!("{n} {v}, {r_name}");
                    one(o, text, |x| x.from_int(signed, f, s, to, r));
                    let text = format!("{back} {r_name}, {v}");
                    one(o, text, |x| x.to_int(signed, f, s, r, to));
                }
            }
        }
    }
    one(o, "fcvt s3, d4".into(), |x| {
        x.float_to_float(Float::F64, Xmm(3), Xmm(4))
    });
    one(o, "fcvt d3, s4".into(), |x| {
        x.float_to_float(Float::F32, Xmm(3), Xmm(4))
    });
    for (s, v) in [(Size::B4, "s4"), (Size::B8, "d4")] {
        let r = name(Reg(3), s);
        one(o, format!("fmov {v}, {r}"), |x| {
            x.int_to_bits(s, Xmm(4), Reg(3))
        });
        one(o, format!("fmov {r}, {v}"), |x| {
            x.bits_to_int(s, Reg(3), Xmm(4))
        });
    }
}

fn vectors(o: &mut Forms) {
    for (op, text) in Neon::ALL {
        let v = Xmm(0);
        one(o, text.to_string(), |x| x.neon_one(*op, v, v));
    }
    one(o, "add v1.4s, v2.4s, v30.4s".into(), |x| {
        x.neon(Neon::Add4, Xmm(1), Xmm(2), Xmm(30))
    });
    one(o, "mov v1.16b, v2.16b".into(), |x| x.fmov(Xmm(1), Xmm(2)));
    one(o, "movi v9.2d, #0".into(), |x| x.fzero(Xmm(9)));
    for (l, t, k) in [
        (Lane::B1, 'b', 9),
        (Lane::B2, 'h', 5),
        (Lane::B4, 's', 3),
        (Lane::B8, 'd', 1),
    ] {
        let (all, r) = match l {
            Lane::B1 => ("16b", "w3"),
            Lane::B2 => ("8h", "w3"),
            Lane::B4 => ("4s", "w3"),
            Lane::B8 => ("2d", "x3"),
        };
        let (v, i) = (Xmm(4), Reg(3));
        one(o, format!("dup v4.{all}, {r}"), |x| x.splat(l, v, i));
        one(o, format!("dup v4.{all}, v5.{t}[{k}]"), |x| {
            x.splat_lane(l, v, Xmm(5), k)
        });
        one(o, format!("mov v4.{t}[{k}], {r}"), |x| {
            x.int_to_lane(l, v, i, k)
        });
        one(o, format!("umov {r}, v4.{t}[{k}]"), |x| {
            x.lane_to_int(l, false, i, v, k)
        });
        one(o, format!("mov v4.{t}[{k}], v5.{t}[1]"), |x| {
            x.lane_to_lane(l, v, k, Xmm(5), 1)
        });
        if matches!(l, Lane::B1 | Lane::B2) {
            one(o, format!("smov w3, v4.{t}[{k}]"), |x| {
                x.lane_to_int(l, true, i, v, k)
            });
        }
    }
}

/// Needs `llvm-mc`, so it is run by hand after a change of the encoder.
#[test]
#[ignore = "needs llvm-mc"]
fn llvm_writes_each_form_the_same() {
    use std::io::Write;
    let mut forms = Forms::new();
    integers(&mut forms);
    memory(&mut forms);
    floats(&mut forms);
    vectors(&mut forms);
    let text: String = forms.iter().map(|(t, _)| format!("{t}\n")).collect();
    let mut mc = std::process::Command::new("llvm-mc")
        .args(["--triple=aarch64", "--show-encoding"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("llvm-mc");
    let mut stdin = mc.stdin.take().unwrap();
    let feed = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    let out = mc.wait_with_output().unwrap();
    feed.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let want: Vec<Vec<u8>> = (out.lines())
        .filter_map(|l| l.split_once("encoding: [")?.1.strip_suffix(']'))
        .map(|l| {
            let byte = |b: &str| u8::from_str_radix(b.trim_start_matches("0x"), 16).unwrap();
            l.split(',').map(byte).collect()
        })
        .collect();
    assert_eq!(forms.len(), want.len(), "LLVM takes each line");
    let wrong: Vec<_> = (forms.iter().zip(&want))
        .filter(|((_, got), want)| got != *want)
        .map(|((text, got), want)| format!("{text}: {got:02x?}, LLVM {want:02x?}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(40)].join("\n")
    );
    println!("{} forms", forms.len());
}

fn words(write: impl FnOnce(&mut Asm)) -> Vec<u32> {
    let mut a = Asm::new();
    write(&mut a);
    let (code, _) = a.finish().unwrap();
    (code.chunks(4))
        .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
        .collect()
}

#[test]
fn a_test_for_0_is_part_of_the_jump() {
    let jump = |cond| {
        words(|a| {
            let l = a.label();
            a.compare_imm(Size::B8, Reg(3), 0);
            a.jcc(cond, l);
            a.bind(l);
        })
    };
    assert_eq!(jump(Cond::E), [0xB400_0023]); // cbz x3
    assert_eq!(jump(Cond::Ne), [0xB500_0023]); // cbnz x3
    assert_eq!(jump(Cond::L).len(), 2);
}

#[test]
fn a_sum_is_kept_until_a_part_of_it_changes() {
    let two = |between: Option<Reg>| {
        let m = |d| Mem::at(Reg(28), d).plus(Reg(8), 0);
        words(|a| {
            a.load(Size::B8, Reg(0), m(8));
            if let Some(r) = between {
                a.mov_imm(r, 1);
            }
            a.load(Size::B8, Reg(1), m(16));
        })
        .len()
    };
    assert_eq!(two(None), 3);
    assert_eq!(two(Some(Reg(9))), 4);
    assert_eq!(two(Some(Reg(8))), 5);
}
