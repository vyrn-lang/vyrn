//! Each form of the encoder, read back by LLVM's disassembler, and the forms whose
//! bytes depend on more than their operands.

use vyrn_x64::target::*;
use vyrn_x64::x64::asm::*;
use vyrn_x64::x64::packed::Packed;

/// Registers whose numbers are special somewhere: `rsp`/`r12` need an index byte,
/// `rbp`/`r13` a displacement, `rsi` a prefix as a byte, 8 and up one bit more.
const REGS: [Reg; 8] = [
    Reg::Rax,
    Reg::Rcx,
    Reg::Rsp,
    Reg::Rbp,
    Reg::Rsi,
    Reg::R8,
    Reg::R12,
    Reg::R13,
];
const XMMS: [Xmm; 3] = [Xmm(0), Xmm(7), Xmm(13)];
const SIZES: [Size; 2] = [Size::B4, Size::B8];
const FLOATS: [Float; 2] = [Float::F32, Float::F64];
const IMMS: [i32; 6] = [0, 1, -1, 127, -129, i32::MAX];

fn name(r: Reg, s: Size) -> String {
    const NAMES: [&str; 8] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi"];
    let n = match NAMES.get(usize::from(r.0)) {
        Some(n) => n.to_string(),
        None => format!("r{}", r.0),
    };
    match s {
        Size::B8 => n,
        Size::B4 if r.0 > 7 => format!("{n}d"),
        Size::B4 => n.replacen('r', "e", 1),
    }
}

/// The low `n` bytes of `r`.
fn part(r: Reg, n: Narrow) -> String {
    let full = name(r, Size::B8);
    match (n, r.0) {
        (Narrow::B4, _) => name(r, Size::B4),
        (Narrow::B2, 8..) => format!("{full}w"),
        (Narrow::B2, _) => full[1..].to_string(),
        (Narrow::B1, 8..) => format!("{full}b"),
        (Narrow::B1, 0..=3) => format!("{}l", &full[1..2]),
        (Narrow::B1, _) => format!("{}l", &full[1..]),
    }
}

fn wide(s: Size) -> &'static str {
    match s {
        Size::B4 => "dword",
        Size::B8 => "qword",
    }
}

fn mems() -> Vec<Mem> {
    let mut out = Vec::new();
    for base in REGS {
        for disp in [0, 8, -128, 128, i32::MIN] {
            out.push(Mem::at(base, disp));
            out.push(Mem::at(base, disp).plus(Reg::Rbp, 0));
            out.push(Mem::at(base, disp).plus(Reg::R12, 3));
        }
    }
    out
}

fn place(m: Mem) -> String {
    let mut out = format!("[{}", name(m.base, Size::B8));
    if let Some((i, s)) = m.index {
        let by = if s == 0 {
            String::new()
        } else {
            format!("{}*", 1 << s)
        };
        out += &format!(" + {by}{}", name(i, Size::B8));
    }
    match m.disp {
        0 => {}
        d if d < 0 => out += &format!(" - {}", -i64::from(d)),
        d => out += &format!(" + {d}"),
    }
    out + "]"
}

/// The instructions so far, each with what a disassembler must call it.
#[derive(Default)]
struct Seen(Vec<(String, Vec<u8>)>);

impl Seen {
    fn one(&mut self, text: String, f: impl FnOnce(&mut Asm)) {
        let mut a = Asm::new();
        f(&mut a);
        self.0.push((text, a.finish().unwrap().0));
    }
}

fn integers(o: &mut Seen) {
    for s in SIZES {
        for a in REGS {
            let ra = name(a, s);
            for b in REGS {
                let rb = name(b, s);
                o.one(format!("mov {ra}, {rb}"), |x| x.mov(s, a, b));
                o.one(format!("imul {ra}, {rb}"), |x| x.imul(s, a, b));
                o.one(format!("cmovl {ra}, {rb}"), |x| x.cmov(Cond::L, s, a, b));
                o.one(format!("test {ra}, {rb}"), |x| x.test(s, a, b));
                for (op, t) in [
                    (Bits::Popcnt, "popcnt"),
                    (Bits::Bsf, "bsf"),
                    (Bits::Bsr, "bsr"),
                ] {
                    o.one(format!("{t} {ra}, {rb}"), |x| x.bits(op, s, a, b));
                }
                for v in IMMS {
                    o.one(format!("imul {ra}, {rb}, {v}"), |x| x.imul_imm(s, a, b, v));
                }
                for (op, t) in ALUS {
                    o.one(format!("{t} {ra}, {rb}"), |x| x.alu(op, s, a, b));
                }
            }
            for v in IMMS {
                for (op, t) in ALUS {
                    o.one(format!("{t} {ra}, {v}"), |x| x.alu_imm(op, s, a, v));
                }
                o.one(format!("test {ra}, {v}"), |x| x.test_imm(s, a, v));
            }
            for (op, t) in [
                (Unary::Not, "not"),
                (Unary::Neg, "neg"),
                (Unary::Mul, "mul"),
                (Unary::Imul, "imul"),
                (Unary::Div, "div"),
                (Unary::Idiv, "idiv"),
            ] {
                o.one(format!("{t} {ra}"), |x| x.unary(op, s, a));
            }
            for (op, t) in [
                (Shift::Rol, "rol"),
                (Shift::Ror, "ror"),
                (Shift::Shl, "shl"),
                (Shift::Shr, "shr"),
                (Shift::Sar, "sar"),
            ] {
                o.one(format!("{t} {ra}, cl"), |x| x.shift_cl(op, s, a));
                o.one(format!("{t} {ra}, 31"), |x| x.shift_imm(op, s, a, 31));
            }
        }
    }
    for r in REGS {
        let n = name(r, Size::B8);
        o.one(format!("push {n}"), |x| x.push(r));
        o.one(format!("pop {n}"), |x| x.pop(r));
        o.one(format!("jmp {n}"), |x| x.jmp_reg(r));
        o.one(format!("call {n}"), |x| x.call_reg(r));
        for v in [0, i64::from(i32::MAX), i64::from(u32::MAX)] {
            let v32 = v as u32 as i32;
            o.one(format!("mov {}, {v32}", name(r, Size::B4)), |x| {
                x.mov_imm(r, v)
            });
        }
        o.one(format!("mov {n}, -2"), |x| x.mov_imm(r, -2));
        o.one(format!("movabs {n}, {}", i64::MIN), |x| {
            x.mov_imm(r, i64::MIN)
        });
    }
    o.one("cdq".into(), |x| x.sign_to_rdx(Size::B4));
    o.one("cqo".into(), |x| x.sign_to_rdx(Size::B8));
    o.one("ret".into(), Asm::ret);
    o.one("ud2".into(), Asm::ud2);
    o.one("syscall".into(), Asm::syscall);
}

const ALUS: [(Alu, &str); 6] = [
    (Alu::Add, "add"),
    (Alu::Or, "or"),
    (Alu::And, "and"),
    (Alu::Sub, "sub"),
    (Alu::Xor, "xor"),
    (Alu::Cmp, "cmp"),
];

fn memory(o: &mut Seen) {
    for m in mems() {
        let p = place(m);
        for r in [Reg::Rax, Reg::Rsi, Reg::R13] {
            for s in SIZES {
                let (n, w) = (name(r, s), wide(s));
                o.one(format!("mov {n}, {w} ptr {p}"), |x| x.load(s, r, m));
                o.one(format!("mov {w} ptr {p}, {n}"), |x| x.store(s, m, r));
                o.one(format!("lea {n}, {p}"), |x| x.lea(s, r, m));
                o.one(format!("sub {n}, {w} ptr {p}"), |x| {
                    x.alu_mem(Alu::Sub, s, r, m)
                });
            }
            for (n, w) in NARROWS {
                let low = part(r, n);
                o.one(format!("mov {w} ptr {p}, {low}"), |x| {
                    x.store_narrow(n, m, r)
                });
                for signed in [None, Some(Size::B4), Some(Size::B8)] {
                    let t = extends(n, signed, r);
                    o.one(format!("{t}, {w} ptr {p}"), |x| {
                        x.load_narrow(signed, n, r, m)
                    });
                }
            }
        }
        for s in SIZES {
            let w = wide(s);
            o.one(format!("mov {w} ptr {p}, -7"), |x| x.store_imm(s, m, -7));
            o.one(format!("add {w} ptr {p}, 1"), |x| {
                x.alu_mem_imm(Alu::Add, s, m, 1)
            });
            o.one(format!("cmp {w} ptr {p}, 300"), |x| {
                x.alu_mem_imm(Alu::Cmp, s, m, 300)
            });
        }
        o.one(format!("call qword ptr {p}"), |x| x.call_mem(m));
        for f in FLOATS {
            let (t, w) = float(f);
            for v in XMMS {
                let v_ = v.0;
                o.one(format!("mov{t} xmm{v_}, {w} ptr {p}"), |x| x.fload(f, v, m));
                o.one(format!("mov{t} {w} ptr {p}, xmm{v_}"), |x| {
                    x.fstore(f, m, v)
                });
                o.one(format!("add{t} xmm{v_}, {w} ptr {p}"), |x| {
                    x.float_mem(FloatOp::Add, f, v, m)
                });
            }
        }
    }
    for a in REGS {
        for b in REGS {
            for (n, _) in NARROWS {
                for signed in [None, Some(Size::B4), Some(Size::B8)] {
                    let (t, from) = (extends(n, signed, a), part(b, n));
                    o.one(format!("{t}, {from}"), |x| x.extend(signed, n, a, b));
                }
            }
        }
    }
}

const NARROWS: [(Narrow, &str); 3] = [
    (Narrow::B1, "byte"),
    (Narrow::B2, "word"),
    (Narrow::B4, "dword"),
];

/// The name of the move and its destination that fills `r` from `n` bytes.
fn extends(n: Narrow, signed: Option<Size>, r: Reg) -> String {
    let to = name(r, signed.unwrap_or(Size::B4));
    match (n, signed) {
        (Narrow::B4, Some(Size::B8)) => format!("movsxd {to}"),
        (Narrow::B4, _) => format!("mov {to}"),
        (_, None) => format!("movzx {to}"),
        (_, Some(_)) => format!("movsx {to}"),
    }
}

fn float(f: Float) -> (&'static str, &'static str) {
    match f {
        Float::F32 => ("ss", "dword"),
        Float::F64 => ("sd", "qword"),
    }
}

fn floats(o: &mut Seen) {
    for a in XMMS {
        for b in XMMS {
            let (na, nb) = (a.0, b.0);
            o.one(format!("movaps xmm{na}, xmm{nb}"), |x| x.movaps(a, b));
            o.one(format!("xorps xmm{na}, xmm{nb}"), |x| x.fxor(a, b));
            o.one(format!("andps xmm{na}, xmm{nb}"), |x| x.fand(a, b));
            for f in FLOATS {
                let t = float(f).0;
                for (op, n) in [
                    (FloatOp::Sqrt, "sqrt"),
                    (FloatOp::Add, "add"),
                    (FloatOp::Mul, "mul"),
                    (FloatOp::Sub, "sub"),
                    (FloatOp::Min, "min"),
                    (FloatOp::Div, "div"),
                    (FloatOp::Max, "max"),
                ] {
                    o.one(format!("{n}{t} xmm{na}, xmm{nb}"), |x| x.float(op, f, a, b));
                }
                o.one(format!("ucomi{t} xmm{na}, xmm{nb}"), |x| x.fcmp(f, a, b));
                let other = if f == Float::F32 { "sd" } else { "ss" };
                o.one(format!("cvt{t}2{other} xmm{na}, xmm{nb}"), |x| {
                    x.float_to_float(f, a, b)
                });
                for (mode, v) in [(Round::Nearest, 8), (Round::Zero, 11)] {
                    o.one(format!("round{t} xmm{na}, xmm{nb}, {v}"), |x| {
                        x.round(mode, f, a, b)
                    });
                }
            }
        }
        for r in REGS {
            let v = a.0;
            for s in SIZES {
                let (n, m) = (name(r, s), if s == Size::B8 { "movq" } else { "movd" });
                o.one(format!("{m} xmm{v}, {n}"), |x| x.int_to_bits(s, a, r));
                o.one(format!("{m} {n}, xmm{v}"), |x| x.bits_to_int(s, r, a));
                for f in FLOATS {
                    let t = float(f).0;
                    o.one(format!("cvtsi2{t} xmm{v}, {n}"), |x| {
                        x.int_to_float(f, s, a, r)
                    });
                    o.one(format!("cvtt{t}2si {n}, xmm{v}"), |x| {
                        x.float_to_int(f, s, r, a)
                    });
                }
            }
        }
    }
}

fn every_form() -> Vec<(String, Vec<u8>)> {
    let mut o = Seen::default();
    integers(&mut o);
    memory(&mut o);
    floats(&mut o);
    vectors(&mut o);
    o.0
}

/// Needs `llvm-mc`, so it is run by hand after a change of the encoder:
/// `cargo test -p vyrn-x64 -- --ignored`.
#[test]
#[ignore = "needs llvm-mc"]
fn llvm_reads_each_form_as_it_is_meant() {
    use std::io::Write;
    let forms = every_form();
    let mut text = String::new();
    for (_, bytes) in &forms {
        text.extend(bytes.iter().map(|b| format!("0x{b:02x} ")));
        text.push('\n');
    }
    let mut mc = std::process::Command::new("llvm-mc")
        .args(["--disassemble", "--triple=x86_64", "--output-asm-variant=1"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("llvm-mc");
    let mut stdin = mc.stdin.take().unwrap();
    let feed = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    let out = mc.wait_with_output().unwrap();
    feed.join().unwrap().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let read: Vec<String> = (out.lines())
        .map(|l| {
            l.split('#')
                .next()
                .unwrap()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|l| !l.is_empty() && !l.starts_with('.'))
        .map(signed)
        .collect();
    let wrong: Vec<_> = (forms.iter().zip(&read))
        .filter(|((want, _), got)| want != *got)
        .map(|((want, bytes), got)| format!("{want} | {got} | {bytes:02x?}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(40)].join("\n")
    );
    assert_eq!(forms.len(), read.len(), "each form is one instruction");
    println!("{} forms", forms.len());
}

/// `line` with its last number as the encoder takes it: LLVM prints a 32-bit constant
/// without its sign.
fn signed(line: String) -> String {
    let Some((rest, last)) = line.rsplit_once(' ') else {
        return line;
    };
    match last.parse::<u32>() {
        Ok(v) => format!("{rest} {}", v as i32),
        Err(_) => line,
    }
}

/// The instructions of `packed.rs`, whose rows LLVM knows by the same name.
fn vectors(o: &mut Seen) {
    for a in XMMS {
        for b in XMMS {
            let both = format!("xmm{}, xmm{}", a.0, b.0);
            for &op in Packed::ALL {
                let name = format!("{op:?}").to_lowercase();
                match (op, op.has_byte()) {
                    (_, false) => o.one(format!("{name} {both}"), |x| x.packed(op, a, b)),
                    (Packed::Cmpps | Packed::Cmppd, _) => {
                        let kind = &name[3..];
                        for (k, t) in [(0, "eq"), (1, "lt"), (2, "le"), (3, "unord"), (4, "neq")] {
                            let text = format!("cmp{t}{kind} {both}");
                            o.one(text, |x| x.packed_by(op, a, b, k));
                        }
                    }
                    _ => o.one(format!("{name} {both}, 16"), |x| x.packed_by(op, a, b, 16)),
                }
            }
        }
        let x = format!("xmm{}", a.0);
        for (s, t) in [(Size::B4, 'd'), (Size::B8, 'q')] {
            o.one(format!("psll{t} {x}, 9"), |c| {
                c.shift_lanes(Shift::Shl, s, a, 9)
            });
            o.one(format!("psrl{t} {x}, 9"), |c| {
                c.shift_lanes(Shift::Shr, s, a, 9)
            });
        }
        for r in REGS {
            for (l, t, s) in [
                (Lane::B1, 'b', Size::B4),
                (Lane::B2, 'w', Size::B4),
                (Lane::B4, 'd', Size::B4),
                (Lane::B8, 'q', Size::B8),
            ] {
                let r_name = name(r, s);
                let text = format!("pextr{t} {r_name}, {x}, 1");
                o.one(text, |c| c.lane_to_int(l, r, a, 1));
                let text = format!("pinsr{t} {x}, {r_name}, 1");
                o.one(text, |c| c.int_to_lane(l, a, r, 1));
            }
        }
        for m in mems() {
            let p = place(m);
            o.one(format!("movups {x}, xmmword ptr {p}"), |c| c.vload(a, m));
            o.one(format!("movups xmmword ptr {p}, {x}"), |c| c.vstore(m, a));
        }
    }
}

fn hex(f: impl FnOnce(&mut Asm)) -> String {
    let mut a = Asm::new();
    f(&mut a);
    a.finish()
        .unwrap()
        .0
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The registers whose number has a second meaning in the operand byte.
#[test]
fn a_special_base_takes_its_longer_form() {
    let load = |m: Mem| hex(|a| a.load(Size::B8, Reg::Rax, m));
    assert_eq!(load(Mem::at(Reg::Rcx, 0)), "488b01");
    assert_eq!(load(Mem::at(Reg::Rsp, 0)), "488b0424");
    assert_eq!(load(Mem::at(Reg::R12, 0)), "498b0424");
    assert_eq!(load(Mem::at(Reg::Rbp, 0)), "488b4500");
    assert_eq!(load(Mem::at(Reg::R13, 0)), "498b4500");
    assert_eq!(load(Mem::at(Reg::Rcx, 128)), "488b8180000000");
    assert_eq!(load(Mem::at(Reg::Rcx, 0).plus(Reg::R12, 3)), "4a8b04e1");
    // `dh` without the prefix.
    assert_eq!(
        hex(|a| a.store_narrow(Narrow::B1, Mem::at(Reg::Rax, 0), Reg::Rsi)),
        "408830"
    );
}

#[test]
fn a_constant_takes_its_shortest_form() {
    assert_eq!(hex(|a| a.mov_imm(Reg::Rax, 5)), "b805000000");
    assert_eq!(hex(|a| a.mov_imm(Reg::Rax, -1)), "48c7c0ffffffff");
    assert_eq!(hex(|a| a.mov_imm(Reg::R9, 1 << 40)), "49b90000000000010000");
}

#[test]
fn a_jump_back_is_short_where_it_reaches() {
    let back = |n: usize| {
        let mut a = Asm::new();
        let top = a.label();
        a.bind(top);
        for _ in 0..n {
            a.ret();
        }
        a.jcc(Cond::Ne, top);
        a.finish().unwrap().0.split_off(n)
    };
    assert_eq!(back(126), [0x75, 0x80]);
    assert_eq!(back(127), [0x0F, 0x85, 0x7B, 0xFF, 0xFF, 0xFF]);
    let mut a = Asm::new();
    let end = a.label();
    a.jmp(end);
    a.ret();
    a.bind(end);
    assert_eq!(a.finish().unwrap().0, [0xE9, 1, 0, 0, 0, 0xC3]);
}

#[test]
fn a_symbol_leaves_a_field_to_fill() {
    let mut a = Asm::new();
    a.call(7);
    a.lea_symbol(Reg::R9, 8);
    let (code, relocs) = a.finish().unwrap();
    assert_eq!(code, [0xE8, 0, 0, 0, 0, 0x4C, 0x8D, 0x0D, 0, 0, 0, 0]);
    let at = |at, symbol| Reloc { at, symbol };
    assert_eq!(relocs, [at(1, 7), at(8, 8)]);
}

#[test]
fn a_condition_turns_and_swaps() {
    for c in Cond::ALL {
        assert_eq!(c.inverse().inverse(), c);
        assert_eq!(c.swapped().swapped(), c);
    }
    assert_eq!(Cond::L.inverse(), Cond::Ge);
    assert_eq!(Cond::B.swapped(), Cond::A);
}

#[test]
fn code_put_in_between_moves_what_is_behind_it() {
    let mut a = Asm::new();
    let (top, last) = (a.label(), a.label());
    a.bind(top);
    a.jcc(Cond::Ne, last);
    let mark = a.mark();
    a.bind(last);
    a.jmp(top);
    a.call(7);
    a.insert(mark, &[0xC3; 3]);
    let (code, relocs) = a.finish().unwrap();
    let back = [0xE9, 0xF2, 0xFF, 0xFF, 0xFF];
    let want = [
        &[0x0F, 0x85, 3, 0, 0, 0, 0xC3, 0xC3, 0xC3][..],
        &back,
        &[0xE8, 0, 0, 0, 0],
    ];
    assert_eq!(code, want.concat());
    assert_eq!(relocs.iter().map(|r| r.at).collect::<Vec<_>>(), [15]);
}
