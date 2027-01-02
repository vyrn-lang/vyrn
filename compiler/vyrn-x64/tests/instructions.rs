//! Each instruction of a module on the values where one goes wrong, in each place an
//! operand can be, against wasmtime.
//!
//! One module exports a function per case, and one that calls the case of a number. A
//! program of C calls every one on every pair of values and prints what it gives; wasmtime
//! does the same here.
#![cfg(target_os = "linux")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use vyrn_x64::program;
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, ExportKind, ExportSection, Function,
    FunctionSection, GlobalSection, GlobalType, ImportSection, Instruction as I, MemArg,
    MemorySection, MemoryType, Module, TypeSection, ValType,
};
use ValType::{F32, F64, I32, I64, V128};

/// Whole numbers and the bits of floats: ends of ranges, zeros of both signs, NaN,
/// infinities, halves, and numbers past what a whole number holds.
const VALUES: [u64; 26] = [
    0,
    1,
    2,
    7,
    8,
    31,
    33,
    64,
    u64::MAX,
    u64::MAX - 1,
    i64::MAX as u64,
    i64::MIN as u64,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    0x1_0000_0000,
    0x3FF8_0000_3FC0_0000, // 1.5 of each width
    0xBFE0_0000_BF00_0000, // -0.5
    0x7FF8_0000_7FC0_0000, // NaN
    0x7FF0_0000_7F80_0000, // infinity as a Float32, a large number as a Float64
    0x7FF0_0000_0000_0000,
    0xFFF0_0000_0000_0000,
    0x43E0_0000_5F00_0000, // 2^63
    0x43F0_0000_5F80_0000, // 2^64
    0xC3E0_0000_DF00_0000, // -2^63
    0x0123_4567_89AB_CDEF,
];

type Op = (&'static str, Vec<ValType>, ValType, I<'static>);

macro_rules! ops {
    ($out:ident: $($args:expr => $res:expr; $($op:expr),*;)*) => {
        $($($out.push((stringify!($op), $args.to_vec(), $res, $op));)*)*
    };
}

fn ops() -> Vec<Op> {
    let mut o: Vec<Op> = Vec::new();
    ops!(o:
        [I32, I32] => I32; I::I32Add, I::I32Sub, I::I32Mul, I::I32And, I::I32Or, I::I32Xor,
            I::I32Shl, I::I32ShrS, I::I32ShrU, I::I32Rotl, I::I32Rotr, I::I32DivS, I::I32DivU,
            I::I32RemS, I::I32RemU, I::I32Eq, I::I32Ne, I::I32LtS, I::I32LtU, I::I32GtS,
            I::I32GtU, I::I32LeS, I::I32LeU, I::I32GeS, I::I32GeU;
        [I64, I64] => I64; I::I64Add, I::I64Sub, I::I64Mul, I::I64And, I::I64Or, I::I64Xor,
            I::I64Shl, I::I64ShrS, I::I64ShrU, I::I64Rotl, I::I64Rotr, I::I64DivS, I::I64DivU,
            I::I64RemS, I::I64RemU;
        [I64, I64] => I32; I::I64Eq, I::I64Ne, I::I64LtS, I::I64LtU, I::I64GtS, I::I64GtU,
            I::I64LeS, I::I64LeU, I::I64GeS, I::I64GeU;
        [I32] => I32; I::I32Clz, I::I32Ctz, I::I32Popcnt, I::I32Eqz, I::I32Extend8S,
            I::I32Extend16S;
        [I64] => I64; I::I64Clz, I::I64Ctz, I::I64Popcnt, I::I64Extend8S, I::I64Extend16S,
            I::I64Extend32S;
        [I64] => I32; I::I64Eqz, I::I32WrapI64;
        [I32] => I64; I::I64ExtendI32S, I::I64ExtendI32U;
        [F32, F32] => F32; I::F32Add, I::F32Sub, I::F32Mul, I::F32Div;
        [F64, F64] => F64; I::F64Add, I::F64Sub, I::F64Mul, I::F64Div;
        [F32, F32] => I32; I::F32Eq, I::F32Ne, I::F32Lt, I::F32Gt, I::F32Le, I::F32Ge;
        [F64, F64] => I32; I::F64Eq, I::F64Ne, I::F64Lt, I::F64Gt, I::F64Le, I::F64Ge;
        [F32] => F32; I::F32Sqrt, I::F32Neg, I::F32Abs, I::F32Floor, I::F32Ceil, I::F32Trunc,
            I::F32Nearest;
        [F64] => F64; I::F64Sqrt, I::F64Neg, I::F64Abs, I::F64Floor, I::F64Ceil, I::F64Trunc,
            I::F64Nearest;
        [F64] => F32; I::F32DemoteF64;
        [F32] => F64; I::F64PromoteF32;
        [I32] => F32; I::F32ConvertI32S, I::F32ConvertI32U;
        [I64] => F32; I::F32ConvertI64S, I::F32ConvertI64U;
        [I32] => F64; I::F64ConvertI32S, I::F64ConvertI32U;
        [I64] => F64; I::F64ConvertI64S, I::F64ConvertI64U;
        [F32] => I32; I::I32TruncSatF32S;
        [F64] => I32; I::I32TruncSatF64S;
        [F32] => I64; I::I64TruncSatF32S, I::I64TruncSatF32U;
        [F64] => I64; I::I64TruncSatF64S, I::I64TruncSatF64U;
        [V128, V128] => V128; I::I8x16Add, I::I16x8Add, I::I32x4Add, I::I64x2Add, I::I8x16Sub,
            I::I16x8Sub, I::I32x4Sub, I::I64x2Sub, I::I16x8Mul, I::I32x4Mul, I::I64x2Mul,
            I::I8x16MinS, I::I16x8MinS, I::I32x4MinS, I::I8x16MinU, I::I16x8MinU, I::I32x4MinU,
            I::I8x16MaxS, I::I16x8MaxS, I::I32x4MaxS, I::I8x16MaxU, I::I16x8MaxU, I::I32x4MaxU,
            I::I8x16Eq, I::I16x8Eq, I::I32x4Eq, I::I64x2Eq, I::I8x16Ne, I::I16x8Ne, I::I32x4Ne,
            I::I64x2Ne, I::I8x16LtS, I::I16x8LtS, I::I32x4LtS, I::I64x2LtS, I::I8x16GtS,
            I::I16x8GtS, I::I32x4GtS, I::I64x2GtS, I::I8x16LeS, I::I16x8LeS, I::I32x4LeS,
            I::I64x2LeS, I::I8x16GeS, I::I16x8GeS, I::I32x4GeS, I::I64x2GeS, I::I8x16LtU,
            I::I16x8LtU, I::I32x4LtU, I::I8x16GtU, I::I16x8GtU, I::I32x4GtU, I::I8x16LeU,
            I::I16x8LeU, I::I32x4LeU, I::I8x16GeU, I::I16x8GeU, I::I32x4GeU,
            I::I16x8ExtMulLowI8x16S, I::I16x8ExtMulHighI8x16S, I::I16x8ExtMulLowI8x16U,
            I::I16x8ExtMulHighI8x16U, I::I32x4ExtMulLowI16x8S, I::I32x4ExtMulHighI16x8U,
            I::I8x16NarrowI16x8S, I::I8x16NarrowI16x8U, I::I16x8NarrowI32x4S,
            I::I16x8NarrowI32x4U, I::V128And, I::V128Or, I::V128Xor, I::V128AndNot,
            I::F32x4Add, I::F32x4Sub, I::F32x4Mul, I::F32x4Div, I::F32x4Min, I::F32x4Max,
            I::F64x2Add, I::F64x2Sub, I::F64x2Mul, I::F64x2Div, I::F64x2Min, I::F64x2Max,
            I::F32x4Eq, I::F32x4Ne, I::F32x4Lt, I::F32x4Gt, I::F32x4Le, I::F32x4Ge, I::F64x2Eq,
            I::F64x2Ne, I::F64x2Lt, I::F64x2Gt, I::F64x2Le, I::F64x2Ge,
            I::I8x16Shuffle([0, 17, 2, 31, 4, 16, 6, 7, 30, 9, 10, 11, 1, 13, 14, 15]);
        [V128] => V128; I::I8x16Neg, I::I16x8Neg, I::I32x4Neg, I::I64x2Neg, I::V128Not,
            I::I16x8ExtendLowI8x16S, I::I16x8ExtendHighI8x16S, I::I16x8ExtendLowI8x16U,
            I::I16x8ExtendHighI8x16U, I::I32x4ExtendLowI16x8S, I::I32x4ExtendHighI16x8S,
            I::I32x4ExtendLowI16x8U, I::I32x4ExtendHighI16x8U, I::I64x2ExtendLowI32x4S,
            I::I64x2ExtendHighI32x4S, I::I64x2ExtendLowI32x4U, I::I64x2ExtendHighI32x4U,
            I::F32x4Sqrt, I::F64x2Sqrt, I::F32x4Neg, I::F64x2Neg, I::F32x4Abs, I::F64x2Abs,
            I::F32x4Nearest, I::F64x2Nearest, I::F32x4Floor, I::F64x2Floor, I::F32x4Ceil,
            I::F64x2Ceil, I::F32x4Trunc, I::F64x2Trunc;
        [V128] => I32; I::V128AnyTrue, I::I8x16AllTrue, I::I16x8AllTrue, I::I32x4AllTrue,
            I::I64x2AllTrue, I::I8x16ExtractLaneS(9), I::I8x16ExtractLaneU(9),
            I::I16x8ExtractLaneS(5), I::I16x8ExtractLaneU(5), I::I32x4ExtractLane(3);
        [V128] => I64; I::I64x2ExtractLane(1);
        [V128] => F32; I::F32x4ExtractLane(0), I::F32x4ExtractLane(2);
        [V128] => F64; I::F64x2ExtractLane(0), I::F64x2ExtractLane(1);
        [I32] => V128; I::I8x16Splat, I::I16x8Splat, I::I32x4Splat;
        [I64] => V128; I::I64x2Splat;
        [F32] => V128; I::F32x4Splat;
        [F64] => V128; I::F64x2Splat;
        [V128, I32] => V128; I::I8x16ReplaceLane(9), I::I16x8ReplaceLane(5),
            I::I32x4ReplaceLane(3);
        [V128, I64] => V128; I::I64x2ReplaceLane(1);
        [V128, F32] => V128; I::F32x4ReplaceLane(0), I::F32x4ReplaceLane(2);
        [V128, F64] => V128; I::F64x2ReplaceLane(0), I::F64x2ReplaceLane(1);
        [V128, V128, V128] => V128; I::V128Bitselect;
        [I32, I32, I32] => I32; I::Select;
        [F64, F64, I32] => F64; I::Select;
    );
    o
}

/// Where the operands of a case are. The two parameters are whole numbers of 64 bits.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// Each in a local.
    Locals,
    /// Each just computed.
    Fresh,
    /// The operand at the place is this value, the others in locals.
    Constant(usize, u64),
    /// The first operand and the others are these values.
    Known(u64, u64),
    /// In locals, and the result goes to the local of the operand at the place.
    Onto(usize),
    /// Locals of a function with more of them than registers.
    Crowded,
    /// The second operand reads the local a moment before it changes.
    Stale,
}

/// How many cases [`module`] wrote, by name.
struct Cases {
    wasm: Vec<u8>,
    names: Vec<String>,
}

/// Turns the 64 bits on the stack into a value of `t`.
fn from_bits(f: &mut Function, t: ValType) {
    match t {
        I32 => f.instruction(&I::I32WrapI64),
        F32 => f
            .instruction(&I::I32WrapI64)
            .instruction(&I::F32ReinterpretI32),
        F64 => f.instruction(&I::F64ReinterpretI64),
        V128 => {
            // Two halves that differ.
            f.instruction(&I::I64x2Splat);
            f.instruction(&I::V128Const(0x0102_0304_0506_0708_i128 << 64));
            f.instruction(&I::V128Xor)
        }
        _ => f,
    };
}

fn constant(f: &mut Function, t: ValType, bits: u64) {
    match t {
        I32 => f.instruction(&I::I32Const(bits as i32)),
        F32 => f.instruction(&I::F32Const(f32::from_bits(bits as u32))),
        F64 => f.instruction(&I::F64Const(f64::from_bits(bits))),
        V128 => f.instruction(&I::V128Const((u128::from(bits) << 64 | 0x7F) as i128)),
        _ => f.instruction(&I::I64Const(bits as i64)),
    };
}

/// Turns the value of `t` on the stack into 64 bits, a NaN always into the same.
fn to_bits(f: &mut Function, t: ValType, room: u32) {
    match t {
        I32 => f.instruction(&I::I64ExtendI32U),
        F32 | F64 => {
            let (get, set) = (I::LocalGet(room), I::LocalTee(room));
            f.instruction(&set);
            if t == F32 {
                f.instruction(&I::I32ReinterpretF32)
                    .instruction(&I::I64ExtendI32U);
            } else {
                f.instruction(&I::I64ReinterpretF64);
            }
            f.instruction(&I::I64Const(-1))
                .instruction(&get)
                .instruction(&get);
            f.instruction(if t == F32 { &I::F32Eq } else { &I::F64Eq });
            f.instruction(&I::Select)
        }
        V128 => {
            f.instruction(&I::LocalTee(room))
                .instruction(&I::I64x2ExtractLane(0));
            f.instruction(&I::LocalGet(room))
                .instruction(&I::I64x2ExtractLane(1));
            f.instruction(&I::I64Const(0x9E37_79B9_7F4A_7C15_u64 as i64));
            f.instruction(&I::I64Mul).instruction(&I::I64Add)
        }
        _ => f,
    };
}

fn body((name, args, res, op): &Op, shape: Shape) -> Option<Function> {
    let n = args.len() as u32;
    // The parameters, the operands, the result, and a crowd that is used after.
    let crowd = if matches!(shape, Shape::Crowded) {
        20
    } else {
        0
    };
    let mut locals: Vec<(u32, ValType)> = args.iter().map(|t| (1, *t)).collect();
    locals.push((1, *res));
    locals.push((crowd, I64));
    locals.push((crowd, F64));
    let mut f = Function::new(locals);
    let (result, first) = (2 + n, 3 + n);
    for (k, t) in args.iter().enumerate() {
        f.instruction(&I::LocalGet((k % 2) as u32));
        from_bits(&mut f, *t);
        if !matches!(shape, Shape::Fresh) {
            f.instruction(&I::LocalSet(2 + k as u32));
        }
    }
    for k in 0..crowd {
        f.instruction(&I::LocalGet(0))
            .instruction(&I::I64Const(i64::from(k)));
        f.instruction(&I::I64Add)
            .instruction(&I::LocalSet(first + k));
        f.instruction(&I::LocalGet(first + k))
            .instruction(&I::F64ConvertI64S);
        f.instruction(&I::LocalSet(first + crowd + k));
    }
    for (k, t) in args.iter().enumerate() {
        match shape {
            Shape::Fresh => {}
            Shape::Constant(at, bits) if at == k => constant(&mut f, *t, bits),
            Shape::Known(a, b) => constant(&mut f, *t, if k == 0 { a } else { b }),
            _ => {
                f.instruction(&I::LocalGet(2 + k as u32));
            }
        }
    }
    let mut to = result;
    match shape {
        Shape::Constant(at, _) if at >= args.len() => return None,
        Shape::Onto(at) if args.get(at) != Some(res) => return None,
        Shape::Onto(at) => to = 2 + at as u32,
        Shape::Stale => {
            constant(&mut f, args[args.len() - 1], 5);
            f.instruction(&I::LocalSet(1 + n));
        }
        _ => {}
    }
    f.instruction(op);
    f.instruction(&I::LocalSet(to))
        .instruction(&I::LocalGet(to));
    // Which NaN an operation on two of them gives is open, so all are one here.
    let equal = match (*res, &name[..8]) {
        (V128, "I::F32x4") => Some(I::F32x4Eq),
        (V128, "I::F64x2") => Some(I::F64x2Eq),
        _ => None,
    };
    if let Some(equal) = equal {
        f.instruction(&I::LocalGet(to))
            .instruction(&I::LocalGet(to));
        f.instruction(&equal).instruction(&I::V128And);
    }
    to_bits(&mut f, *res, to);
    for k in 0..crowd {
        f.instruction(&I::LocalGet(first + k))
            .instruction(&I::I64Xor);
        f.instruction(&I::LocalGet(first + crowd + k));
        f.instruction(&I::I64ReinterpretF64).instruction(&I::I64Xor);
    }
    f.instruction(&I::End);
    Some(f)
}

fn arg(offset: u64) -> MemArg {
    MemArg {
        offset,
        align: 0,
        memory_index: 0,
    }
}

/// Functions that are more than one operation: memory, loops, calls.
fn wholes() -> Vec<(String, Function)> {
    let mut all = Vec::new();
    let near = |f: &mut Function, p: u32| {
        // An address from 64 to 319.
        f.instruction(&I::LocalGet(p)).instruction(&I::I32WrapI64);
        f.instruction(&I::I32Const(255)).instruction(&I::I32And);
    };
    // Every length around the edges of the copy, in both directions, over itself.
    for n in (0..70).chain([100, 1023, 1024, 1025, 3000]) {
        for (constant, kind) in [(true, "few"), (false, "many")] {
            if constant && n > 64 {
                continue;
            }
            for fill in [false, true] {
                let mut f = Function::new([(2, I64)]);
                near(&mut f, 0);
                f.instruction(&I::I32Const(64)).instruction(&I::I32Add);
                if fill {
                    f.instruction(&I::LocalGet(1)).instruction(&I::I32WrapI64);
                } else {
                    near(&mut f, 1);
                }
                if constant {
                    f.instruction(&I::I32Const(n));
                } else {
                    f.instruction(&I::I64Const(i64::from(n)))
                        .instruction(&I::LocalSet(2));
                    f.instruction(&I::LocalGet(2)).instruction(&I::I32WrapI64);
                }
                if fill {
                    f.instruction(&I::MemoryFill(0));
                } else {
                    f.instruction(&I::MemoryCopy {
                        src_mem: 0,
                        dst_mem: 0,
                    });
                }
                // A sum over all of the memory that could have changed.
                f.instruction(&I::I64Const(0)).instruction(&I::LocalSet(2));
                f.instruction(&I::Loop(BlockType::Empty));
                f.instruction(&I::LocalGet(3)).instruction(&I::I64Const(31));
                f.instruction(&I::I64Mul).instruction(&I::LocalGet(2));
                f.instruction(&I::I32WrapI64)
                    .instruction(&I::I64Load(arg(0)));
                f.instruction(&I::I64Add).instruction(&I::LocalSet(3));
                f.instruction(&I::LocalGet(2)).instruction(&I::I64Const(8));
                f.instruction(&I::I64Add).instruction(&I::LocalTee(2));
                f.instruction(&I::I64Const(4096)).instruction(&I::I64LtU);
                f.instruction(&I::BrIf(0)).instruction(&I::End);
                f.instruction(&I::LocalGet(3)).instruction(&I::End);
                all.push((format!("{kind} {n} {fill}"), f));
            }
        }
    }
    let loads = [
        I::I32Load8S(arg(3)),
        I::I32Load8U(arg(3)),
        I::I32Load16S(arg(3)),
        I::I32Load16U(arg(3)),
        I::I32Load(arg(3)),
    ];
    let stores = [
        I::I32Store8(arg(3)),
        I::I32Store16(arg(1)),
        I::I32Store(arg(0)),
        I::I32Store(arg(70_000)),
    ];
    for (k, s) in stores.iter().enumerate() {
        for (j, l) in loads.iter().enumerate() {
            let mut f = Function::new([]);
            near(&mut f, 0);
            f.instruction(&I::LocalGet(1)).instruction(&I::I32WrapI64);
            f.instruction(s);
            near(&mut f, 0);
            f.instruction(l)
                .instruction(&I::I64ExtendI32U)
                .instruction(&I::End);
            all.push((format!("store {k} load {j}"), f));
        }
    }
    let loads = [
        I::I64Load8S(arg(3)),
        I::I64Load8U(arg(3)),
        I::I64Load16S(arg(3)),
        I::I64Load16U(arg(3)),
        I::I64Load32S(arg(3)),
        I::I64Load32U(arg(3)),
        I::I64Load(arg(3)),
    ];
    for (k, s) in [
        I::I64Store8(arg(3)),
        I::I64Store32(arg(2)),
        I::I64Store(arg(0)),
    ]
    .iter()
    .enumerate()
    {
        for (j, l) in loads.iter().enumerate() {
            let mut f = Function::new([]);
            near(&mut f, 0);
            f.instruction(&I::LocalGet(1)).instruction(s);
            near(&mut f, 0);
            f.instruction(l).instruction(&I::End);
            all.push((format!("wide store {k} load {j}"), f));
        }
    }
    // A table of jumps, and one past its end.
    let mut f = Function::new([(1, I64)]);
    for _ in 0..4 {
        f.instruction(&I::Block(BlockType::Empty));
    }
    f.instruction(&I::LocalGet(0)).instruction(&I::I32WrapI64);
    f.instruction(&I::BrTable(vec![0, 1, 2].into(), 3));
    for k in 0..4 {
        f.instruction(&I::End).instruction(&I::LocalGet(2));
        f.instruction(&I::I64Const(10 + k)).instruction(&I::I64Mul);
        f.instruction(&I::LocalGet(1))
            .instruction(&I::I64Add)
            .instruction(&I::LocalSet(2));
    }
    f.instruction(&I::LocalGet(2)).instruction(&I::End);
    all.push(("table".into(), f));
    // A jump that takes a value, and the values that stay where it is not taken.
    let mut f = Function::new([]);
    f.instruction(&I::Block(BlockType::Result(I64)));
    f.instruction(&I::LocalGet(0))
        .instruction(&I::I64Const(3))
        .instruction(&I::I64Mul);
    f.instruction(&I::LocalGet(1))
        .instruction(&I::I64Const(5))
        .instruction(&I::I64Mul);
    f.instruction(&I::LocalGet(0))
        .instruction(&I::LocalGet(1))
        .instruction(&I::I64LtS);
    f.instruction(&I::BrIf(0))
        .instruction(&I::I64Sub)
        .instruction(&I::End);
    f.instruction(&I::End);
    all.push(("br_if with a value".into(), f));
    // Calls, with arguments past the registers and two results.
    let mut f = Function::new([]);
    for k in 0..9 {
        f.instruction(&I::LocalGet(k % 2))
            .instruction(&I::I64Const(i64::from(k)));
        f.instruction(&I::I64Add);
        if k == 4 {
            f.instruction(&I::LocalGet(1))
                .instruction(&I::F64ConvertI64S);
        }
    }
    f.instruction(&I::Call(1))
        .instruction(&I::I64Sub)
        .instruction(&I::End);
    all.push(("many arguments".into(), f));
    all.extend(scaled());
    all.push(("a loop with two ways back".into(), turns()));
    all.push(("locals over a call".into(), crossing()));
    all.extend((0..300).map(|n| {
        (
            format!("a mix of work done twice, {n}"),
            Mix::few(n).function(),
        )
    }));
    let many = |n| {
        (
            format!("a mix with calls and many locals, {n}"),
            Mix::many(n).function(),
        )
    };
    all.extend((0..300).map(many));
    all.push(("a copy read after its source changed".into(), copied()));
    all
}

/// `base + index * n`, which is one instruction, in each order and width.
fn scaled() -> Vec<(String, Function)> {
    let mut all = Vec::new();
    for wide in [true, false] {
        for (base, index) in [(0, 1), (1, 1)] {
            for (n, shift) in [(1, 1), (2, 1), (3, 1), (2, 0), (4, 0), (8, 0), (6, 0)] {
                for first in [true, false] {
                    let mut f = Function::new([]);
                    let get = |f: &mut Function, l: u32| {
                        f.instruction(&I::LocalGet(l));
                        if !wide {
                            f.instruction(&I::I32WrapI64);
                        }
                    };
                    if first {
                        get(&mut f, base);
                    }
                    get(&mut f, index);
                    let (by, op, add) = match (wide, shift == 1) {
                        (true, true) => (I::I64Const(n), I::I64Shl, I::I64Add),
                        (true, false) => (I::I64Const(n), I::I64Mul, I::I64Add),
                        (false, true) => (I::I32Const(n as i32), I::I32Shl, I::I32Add),
                        (false, false) => (I::I32Const(n as i32), I::I32Mul, I::I32Add),
                    };
                    f.instruction(&by).instruction(&op);
                    if !first {
                        get(&mut f, base);
                    }
                    f.instruction(&add);
                    if !wide {
                        f.instruction(&I::I64ExtendI32U);
                    }
                    f.instruction(&I::End);
                    all.push((
                        format!("scaled {wide} {base} {index} {n} {shift} {first}"),
                        f,
                    ));
                }
            }
        }
    }
    all
}

/// Writes functions that work the same values out again and again, with changes of locals
/// and memory between, in arms, blocks and loops: few locals, constants and operations.
///
/// Or functions with calls and more locals than registers, where a local waits in a slot for
/// what is made around a call.
struct Mix(u64, u64);

impl Mix {
    fn few(seed: u64) -> Mix {
        Mix(seed, 0)
    }

    fn many(seed: u64) -> Mix {
        Mix(seed, 16)
    }

    /// One of the numbers, which stand around the count of the turns and the address.
    fn local(&mut self) -> u32 {
        match self.below(5 + self.1) as u32 {
            l @ 0..5 => l,
            l => l + 2,
        }
    }

    /// A number below `n`.
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) % n
    }

    fn function(mut self) -> Function {
        // Five numbers, the count of the turns, and an address.
        let mut f = Function::new([(4, I64), (1, I32), (self.1 as u32, I64)]);
        let more = 7..7 + self.1 as u32;
        for l in (2..5).chain(more.clone()) {
            f.instruction(&I::LocalGet(l % 2))
                .instruction(&I::I64Const(i64::from(l)))
                .instruction(&I::I64Add)
                .instruction(&I::LocalSet(l));
        }
        for at in [0, 8, 16, 24] {
            f.instruction(&I::I32Const(64))
                .instruction(&I::LocalGet(0))
                .instruction(&I::I64Store(arg(at)));
        }
        self.steps(&mut f, 0, 0);
        for l in (1..5).chain(more) {
            f.instruction(&I::LocalGet(0))
                .instruction(&I::I64Const(31))
                .instruction(&I::I64Mul)
                .instruction(&I::LocalGet(l))
                .instruction(&I::I64Add)
                .instruction(&I::LocalSet(0));
        }
        f.instruction(&I::LocalGet(0));
        for at in [0, 8, 16, 24] {
            f.instruction(&I::I32Const(64))
                .instruction(&I::I64Load(arg(at)))
                .instruction(&I::I64Xor);
        }
        f.instruction(&I::End);
        f
    }

    /// Up to 9 steps, `open` blocks deep, of which `ways` can be left.
    fn steps(&mut self, f: &mut Function, open: u32, ways: u32) {
        for _ in 0..4 + self.below(6) {
            match self.below(if open < 4 { 14 } else { 8 }) {
                0..=3 => {
                    self.value(f, 2);
                    f.instruction(&I::LocalSet(self.local()));
                }
                4 | 5 => {
                    self.address(f);
                    self.value(f, 1);
                    let at = arg(8 * self.below(2));
                    f.instruction(&match self.below(3) {
                        0 => I::I64Store8(at),
                        _ => I::I64Store(at),
                    });
                }
                6 if ways > 0 => {
                    self.condition(f, 2);
                    f.instruction(&I::BrIf(self.below(ways.into()) as u32));
                }
                7 if ways > 0 => {
                    self.condition(f, 2);
                    f.instruction(&I::If(BlockType::Empty));
                    self.value(f, 1);
                    f.instruction(&I::LocalSet(self.local()))
                        .instruction(&I::Br(1 + self.below(ways.into()) as u32))
                        .instruction(&I::End);
                }
                8 | 9 => {
                    self.condition(f, 2);
                    f.instruction(&I::If(BlockType::Empty));
                    self.steps(f, open + 1, ways + 1);
                    self.leaves(f, ways + 1);
                    if self.below(2) == 0 {
                        f.instruction(&I::Else);
                        self.steps(f, open + 1, ways + 1);
                        self.leaves(f, ways + 1);
                    }
                    f.instruction(&I::End);
                }
                10 => {
                    f.instruction(&I::Block(BlockType::Empty));
                    self.steps(f, open + 1, ways + 1);
                    self.leaves(f, ways + 1);
                    f.instruction(&I::End);
                }
                11 if open == 0 => {
                    f.instruction(&I::I64Const(3))
                        .instruction(&I::LocalSet(5))
                        .instruction(&I::Loop(BlockType::Empty));
                    self.steps(f, open + 1, 0);
                    f.instruction(&I::LocalGet(5))
                        .instruction(&I::I64Const(1))
                        .instruction(&I::I64Sub)
                        .instruction(&I::LocalTee(5))
                        .instruction(&I::I64Const(0))
                        .instruction(&I::I64Ne)
                        .instruction(&I::BrIf(0))
                        .instruction(&I::End);
                }
                12 => self.twice(f),
                13 => self.opposites(f),
                _ => {}
            }
        }
    }

    /// Perhaps a jump at the end of a block, out of one of the `ways`.
    fn leaves(&mut self, f: &mut Function, ways: u32) {
        if self.below(3) == 0 {
            f.instruction(&I::Br(self.below(ways.into()) as u32));
        }
    }

    /// A value made for nothing, and the same one for a local.
    fn twice(&mut self, f: &mut Function) {
        let again = self.0;
        self.value(f, 2);
        f.instruction(&I::Drop);
        self.0 = again;
        self.value(f, 2);
        f.instruction(&I::LocalSet(self.local()));
    }

    /// A comparison, and in an arm its opposite, as a condition and then as a value.
    fn opposites(&mut self, f: &mut Function) {
        let again = self.0;
        let first = self.below(2) == 0;
        for (turn, less) in [first, !first, !first].into_iter().enumerate() {
            self.0 = again;
            self.value(f, 1);
            self.value(f, 1);
            f.instruction(if less { &I::I64LtS } else { &I::I64GeS });
            if turn < 2 {
                f.instruction(&I::If(BlockType::Empty));
                if turn == 0 {
                    f.instruction(&I::Else);
                }
            }
        }
        f.instruction(&I::I64ExtendI32U)
            .instruction(&I::LocalSet(self.local()))
            .instruction(&I::End)
            .instruction(&I::End);
    }

    /// One of four addresses, by one of two locals.
    fn address(&mut self, f: &mut Function) {
        f.instruction(&I::LocalGet(self.below(2) as u32))
            .instruction(&I::I32WrapI64)
            .instruction(&I::I32Const(8))
            .instruction(&I::I32And)
            .instruction(&I::I32Const(64))
            .instruction(&I::I32Add);
        if self.below(3) == 0 {
            f.instruction(&I::LocalTee(6));
        }
    }

    fn value(&mut self, f: &mut Function, deep: u32) {
        if deep > 0 && self.1 > 0 && self.below(8) == 0 {
            self.value(f, deep - 1);
            self.value(f, deep - 1);
            // Functions that no call has in its place: `long` and `reading`.
            f.instruction(&I::Call(3 + self.below(2) as u32));
            return;
        }
        match self.below(if deep > 0 { 9 } else { 3 }) {
            0 | 1 => f.instruction(&I::LocalGet(self.local())),
            2 => f.instruction(&I::I64Const([0, 1, 7, -1][self.below(4) as usize])),
            3 | 4 => {
                self.address(f);
                f.instruction(&I::I64Load(arg(8 * self.below(2))))
            }
            5 => {
                // A divisor of 7, or one that is not 0 and not -1.
                self.value(f, 0);
                if self.below(2) == 0 {
                    f.instruction(&I::I64Const(7));
                } else {
                    f.instruction(&I::LocalGet(self.below(2) as u32))
                        .instruction(&I::I64Const(6))
                        .instruction(&I::I64And)
                        .instruction(&I::I64Const(1))
                        .instruction(&I::I64Or);
                }
                f.instruction(&match self.below(4) {
                    0 => I::I64DivS,
                    1 => I::I64RemS,
                    2 => I::I64DivU,
                    _ => I::I64RemU,
                })
            }
            6 => {
                self.condition(f, 1);
                f.instruction(&I::I64ExtendI32U)
            }
            _ => {
                self.value(f, deep - 1);
                self.value(f, deep - 1);
                f.instruction(&match self.below(3) {
                    0 => I::I64Add,
                    1 => I::I64Mul,
                    _ => I::I64Sub,
                })
            }
        };
    }

    /// A comparison, or some that `&&`, `||` and jumps out of a block join.
    fn condition(&mut self, f: &mut Function, deep: u32) {
        let joined = BlockType::Result(I32);
        match self.below(if deep > 0 { 8 } else { 1 }) {
            1 | 2 => {
                self.condition(f, deep - 1);
                f.instruction(&I::If(joined));
                self.condition(f, deep - 1);
                f.instruction(&I::Else);
                match self.below(3) {
                    2 => self.condition(f, deep - 1),
                    c => drop(f.instruction(&I::I32Const(c as i32))),
                }
                f.instruction(&I::End);
            }
            3 => {
                self.condition(f, deep - 1);
                f.instruction(&I::If(joined))
                    .instruction(&I::I32Const(self.below(2) as i32))
                    .instruction(&I::Else);
                self.condition(f, deep - 1);
                f.instruction(&I::End);
            }
            4 => {
                f.instruction(&I::Block(joined));
                self.condition(f, deep - 1);
                self.condition(f, 0);
                f.instruction(&I::BrIf(0)).instruction(&I::Drop);
                self.condition(f, deep - 1);
                f.instruction(&I::End);
            }
            5 => {
                f.instruction(&I::Block(joined))
                    .instruction(&I::Block(BlockType::Empty));
                self.condition(f, 0);
                f.instruction(&I::BrIf(0));
                self.condition(f, deep - 1);
                f.instruction(&I::Br(1)).instruction(&I::End);
                self.condition(f, 0);
                f.instruction(&I::End);
            }
            _ => self.compare(f),
        }
        if self.below(3) == 0 {
            f.instruction(&I::I32Eqz);
        }
    }

    fn compare(&mut self, f: &mut Function) {
        self.value(f, 0);
        self.value(f, 0);
        f.instruction(&match self.below(6) {
            0 => I::I64Eq,
            1 => I::I64Ne,
            2 => I::I64LtS,
            3 => I::I64GtS,
            4 => I::I64LeU,
            _ => I::I64GeS,
        });
    }
}

/// A copy read in a loop and once more after it, when its source holds something else.
fn copied() -> Function {
    let mut f = Function::new([(3, I64)]);
    let (count, copy, sum) = (2, 3, 4);
    f.instruction(&I::LocalGet(0))
        .instruction(&I::LocalSet(copy));
    f.instruction(&I::Loop(BlockType::Empty))
        .instruction(&I::LocalGet(copy))
        .instruction(&I::LocalGet(sum))
        .instruction(&I::I64Add)
        .instruction(&I::LocalSet(sum))
        .instruction(&I::LocalGet(count))
        .instruction(&I::I64Const(1))
        .instruction(&I::I64Add)
        .instruction(&I::LocalTee(count))
        .instruction(&I::I64Const(3))
        .instruction(&I::I64LtS)
        .instruction(&I::BrIf(0))
        .instruction(&I::End);
    f.instruction(&I::LocalGet(1))
        .instruction(&I::LocalSet(0))
        .instruction(&I::LocalGet(copy))
        .instruction(&I::LocalGet(0))
        .instruction(&I::I64Const(31))
        .instruction(&I::I64Mul)
        .instruction(&I::I64Add)
        .instruction(&I::LocalGet(sum))
        .instruction(&I::I64Xor)
        .instruction(&I::End);
    f
}

/// More whole and float locals than registers, used often in a loop, with a call between
/// the values and the loop.
fn crossing() -> Function {
    const WHOLE: u32 = 9;
    const FLOATS: u32 = 14;
    let mut f = Function::new([(WHOLE + 1, I64), (FLOATS, F64)]);
    let (count, whole, floats) = (2, 3, 3 + WHOLE);
    for k in 0..WHOLE + FLOATS {
        f.instruction(&I::LocalGet(k % 2))
            .instruction(&I::I64Const(i64::from(k) * 77 + 1))
            .instruction(&I::I64Add);
        if k >= WHOLE {
            f.instruction(&I::F64ConvertI64S);
        }
        f.instruction(&I::LocalSet(whole + k));
    }
    for k in 0..9 {
        f.instruction(&I::LocalGet(k % 2));
        if k == 4 {
            f.instruction(&I::LocalGet(floats));
        }
    }
    f.instruction(&I::Call(1))
        .instruction(&I::I64Xor)
        .instruction(&I::LocalSet(0));
    f.instruction(&I::Loop(BlockType::Empty));
    for k in 0..WHOLE {
        f.instruction(&I::LocalGet(whole + k))
            .instruction(&I::LocalGet(whole + (k + 1) % WHOLE))
            .instruction(&I::I64Add)
            .instruction(&I::LocalSet(whole + k));
    }
    for k in 0..FLOATS {
        f.instruction(&I::LocalGet(floats + k))
            .instruction(&I::LocalGet(floats + (k + 1) % FLOATS))
            .instruction(&I::F64Add)
            .instruction(&I::LocalSet(floats + k));
    }
    f.instruction(&I::LocalGet(count))
        .instruction(&I::I64Const(1))
        .instruction(&I::I64Add)
        .instruction(&I::LocalTee(count));
    f.instruction(&I::I64Const(3))
        .instruction(&I::I64LtS)
        .instruction(&I::BrIf(0))
        .instruction(&I::End);
    f.instruction(&I::LocalGet(0));
    for k in 0..WHOLE + FLOATS {
        f.instruction(&I::I64Const(31))
            .instruction(&I::I64Mul)
            .instruction(&I::LocalGet(whole + k));
        if k >= WHOLE {
            f.instruction(&I::I64ReinterpretF64);
        }
        f.instruction(&I::I64Add);
    }
    f.instruction(&I::End);
    f
}

/// Counts to 20 with a test at the start of the loop. One way back skips an addition, and
/// a copy of the counter is read after the counter changed.
fn turns() -> Function {
    let mut f = Function::new([(3, I64)]);
    let (count, copy, sum) = (2, 3, 4);
    f.instruction(&I::Block(BlockType::Empty))
        .instruction(&I::Loop(BlockType::Empty));
    f.instruction(&I::LocalGet(count))
        .instruction(&I::I64Const(20))
        .instruction(&I::I64GeS)
        .instruction(&I::BrIf(1));
    f.instruction(&I::LocalGet(count))
        .instruction(&I::LocalSet(copy));
    f.instruction(&I::LocalGet(count))
        .instruction(&I::I64Const(1))
        .instruction(&I::I64Add)
        .instruction(&I::LocalSet(count));
    f.instruction(&I::LocalGet(copy))
        .instruction(&I::LocalGet(0))
        .instruction(&I::I64And)
        .instruction(&I::I64Eqz);
    f.instruction(&I::If(BlockType::Empty))
        .instruction(&I::Br(1))
        .instruction(&I::End);
    f.instruction(&I::LocalGet(sum))
        .instruction(&I::LocalGet(copy))
        .instruction(&I::LocalGet(1))
        .instruction(&I::I64Mul);
    f.instruction(&I::I64Add).instruction(&I::LocalSet(sum));
    f.instruction(&I::Br(0))
        .instruction(&I::End)
        .instruction(&I::End);
    f.instruction(&I::LocalGet(sum)).instruction(&I::End);
    f
}

/// Choices whose arms do the same work, or nearly: each may stand without a jump, and some
/// may not.
fn choices() -> Vec<(String, Function)> {
    let near = [I::LocalGet(1), I::I32WrapI64, I::I32Const(255), I::I32And];
    let value = || BlockType::Result(I64);
    let mut all: Vec<(&str, Vec<I>)> = Vec::new();
    let mut choice =
        |name, ty, yes: Vec<I<'static>>, no: Option<Vec<I<'static>>>, end: &[I<'static>]| {
            // An odd number chooses the first arm.
            let mut c = vec![
                I::LocalGet(0),
                I::I64Const(1),
                I::I64And,
                I::I64Const(0),
                I::I64Ne,
            ];
            c.push(I::If(ty));
            c.extend(yes);
            if let Some(no) = no {
                c.push(I::Else);
                c.extend(no);
            }
            c.push(I::End);
            c.extend_from_slice(end);
            all.push((name, c));
        };
    // A test of the address and the address itself, both kept in a local of the arm.
    let load = |kept: u32, offset: u64| {
        let mut f = near.to_vec();
        f.extend([
            I::LocalTee(kept),
            I::I32Const(250),
            I::I32GeU,
            I::If(BlockType::Empty),
        ]);
        f.extend([I::I64Const(-5), I::LocalSet(2), I::Br(2), I::End]);
        f.extend([I::LocalGet(kept), I::I64Load(arg(offset))]);
        f
    };
    let after = [I::LocalSet(2)];
    choice(
        "two fields",
        value(),
        load(5, 16),
        Some(load(6, 24)),
        &after,
    );
    choice(
        "two fields of one local",
        value(),
        load(5, 24),
        Some(load(5, 16)),
        &after,
    );
    let read = [
        I::LocalSet(2),
        I::LocalGet(5),
        I::I64ExtendI32U,
        I::LocalGet(2),
        I::I64Add,
        I::LocalSet(2),
    ];
    choice(
        "a local read after",
        value(),
        load(5, 16),
        Some(load(6, 24)),
        &read,
    );
    choice(
        "the other read after",
        value(),
        load(6, 16),
        Some(load(5, 24)),
        &read,
    );
    let far = |offset| {
        vec![
            near[0].clone(),
            I::I32WrapI64,
            I::I32Const(255),
            I::I32And,
            I::I64Load8U(arg(offset)),
        ]
    };
    choice("far fields", value(), far(70_000), Some(far(3)), &after);
    choice(
        "one value",
        BlockType::Empty,
        vec![I::LocalGet(1), I::LocalSet(2)],
        None,
        &[],
    );
    choice(
        "one number",
        BlockType::Empty,
        vec![I::I64Const(1 << 40), I::LocalSet(2)],
        None,
        &[],
    );
    let pick = |v: I<'static>| vec![v, I::I64Const(3), I::I64Mul];
    choice(
        "two values",
        value(),
        pick(I::LocalGet(0)),
        Some(pick(I::LocalGet(1))),
        &after,
    );
    choice(
        "a value or a number",
        value(),
        vec![I::LocalGet(1)],
        Some(vec![I::I64Const(9)]),
        &after,
    );
    // The second value is one that the arm changes before it reads it.
    let changed = |v: u32| vec![I::I64Const(4), I::LocalSet(3), I::LocalGet(v)];
    choice(
        "a changed value",
        value(),
        changed(3),
        Some(changed(1)),
        &after,
    );
    // A loop changes what it read on an earlier turn.
    let turns = |v: u32| {
        let mut f = vec![
            I::I64Const(0),
            I::LocalSet(4),
            I::I64Const(1),
            I::LocalSet(3),
        ];
        f.extend([
            I::Loop(BlockType::Empty),
            I::LocalGet(4),
            I::LocalGet(v),
            I::I64Add,
        ]);
        f.extend([
            I::LocalSet(4),
            I::LocalGet(3),
            I::I64Const(1),
            I::I64Add,
            I::LocalTee(3),
        ]);
        f.extend([
            I::I64Const(6),
            I::I64LtS,
            I::BrIf(0),
            I::End,
            I::LocalGet(4),
        ]);
        f
    };
    choice("a loop", value(), turns(3), Some(turns(1)), &after);
    // An arm that ends early.
    let early = |n| {
        vec![
            I::LocalGet(1),
            I::LocalGet(1),
            I::I64Eqz,
            I::BrIf(0),
            I::Drop,
            I::I64Const(n),
        ]
    };
    choice("an early end", value(), early(5), Some(early(6)), &after);
    let store = |n| {
        let mut f = near.to_vec();
        f.extend([I::I64Const(n), I::I64Store(arg(0))]);
        f.extend(near.clone());
        f.extend([I::I64Load(arg(0))]);
        f
    };
    choice("a store", value(), store(77), Some(store(-3)), &after);
    let build = |(name, code): (&str, Vec<I>)| {
        let mut f = Function::new([(3, I64), (2, I32)]);
        f.instruction(&I::Block(BlockType::Empty));
        for i in &code {
            f.instruction(i);
        }
        f.instruction(&I::End)
            .instruction(&I::LocalGet(2))
            .instruction(&I::End);
        (format!("a choice: {name}"), f)
    };
    all.into_iter().map(build).collect()
}

fn module() -> Cases {
    /// The index of the first case, behind the functions no case names.
    const CASES: u32 = 3;
    let mut types = TypeSection::new();
    types.ty().function([I64, I64], [I64]);
    let mut nine = vec![I64; 9];
    nine.insert(5, F64);
    types.ty().function(nine, [I64, I64]);
    types.ty().function([I32], []);
    types.ty().function([I64, I32, I64], [I64]);
    let mut imports = ImportSection::new();
    imports.import(
        "wasi_snapshot_preview1",
        "proc_exit",
        wasm_encoder::EntityType::Function(2),
    );
    let (mut funcs, mut exports, mut code) = (
        FunctionSection::new(),
        ExportSection::new(),
        CodeSection::new(),
    );
    let mut names = Vec::new();
    // Each argument weighs differently, so that no two can change places.
    funcs.function(1);
    let mut f = Function::new([]);
    f.instruction(&I::I64Const(1));
    for k in 0..10 {
        f.instruction(&I::I64Const(7))
            .instruction(&I::I64Mul)
            .instruction(&I::LocalGet(k));
        if k == 5 {
            f.instruction(&I::I64ReinterpretF64);
        }
        f.instruction(&I::I64Add);
    }
    f.instruction(&I::LocalGet(9)).instruction(&I::End);
    code.function(&f);
    // No host calls this one, and one case does.
    funcs.function(0);
    code.function(&kept());
    let mut add = |name: String, f: Function| {
        exports.export(
            &format!("f{}", names.len()),
            ExportKind::Func,
            CASES + names.len() as u32,
        );
        names.push(name);
        funcs.function(0);
        code.function(&f);
    };
    let mut shapes = vec![
        Shape::Locals,
        Shape::Fresh,
        Shape::Onto(0),
        Shape::Onto(1),
        Shape::Crowded,
        Shape::Stale,
    ];
    for at in 0..2 {
        for v in [0, 1, 8, 10, u64::MAX, 0x8000_0000, 0x1_0000_0000, 1 << 63] {
            shapes.push(Shape::Constant(at, v));
        }
    }
    for (a, b) in [
        (0, 0),
        (0, 33),
        (8, 3),
        (1, u64::MAX),
        (u64::MAX, 1),
        (0x8000_0000, 31),
        (0x7FFF_FFFF, 0x8000_0000),
        (1 << 63, 63),
        (1 << 40, 1 << 63),
    ] {
        shapes.push(Shape::Known(a, b));
    }
    // What a division by a constant turns into depends on the constant.
    let divisors = [
        2,
        3,
        5,
        6,
        7,
        60,
        641,
        1000,
        1_000_000_007,
        0x7FFF_FFFF,
        0xFFFF_FFFE,
        0xFFFF_FFF9,
        6_700_417_000_001,
        u64::MAX - 1,
        u64::MAX - 2,
        u64::MAX - 9,
        i64::MAX as u64,
    ]
    .map(|v| Shape::Constant(1, v));
    add("a long function".into(), long());
    add("a function that only reads".into(), reading());
    add("calls that only read".into(), asked());
    add("a dropped call that fails".into(), dropped());
    for known in [-1, 0, 7, 99, 100, 1 << 40] {
        add(format!("a long function of {known}"), calls(3, known));
    }
    add("a value below a block".into(), kept());
    add("a function called from one place".into(), only(2));
    for first in [true, false] {
        add(format!("an arm that fails, first {first}"), fails(first));
    }
    for op in ops() {
        let divides = op.0.contains("Div") || op.0.contains("Rem");
        let more = divisors
            .iter()
            .filter(|_| divides && op.1[0] != F64 && op.1[0] != F32);
        for &s in shapes.iter().chain(more) {
            if let Some(f) = body(&op, s) {
                add(format!("{} {:?} {s:?}", op.0, op.1), f);
            }
        }
    }
    for (name, f) in wholes().into_iter().chain(choices()) {
        add(name, f);
    }
    // The entry: the case of its second argument, of the other two. It asks a function that
    // knows some of them, as the generator takes long for one with a call of each.
    const SOME: u32 = 64;
    let count = names.len() as u32;
    let some = count.div_ceil(SOME);
    for k in 0..some {
        let of = CASES + k * SOME..CASES + ((k + 1) * SOME).min(count);
        funcs.function(3);
        code.function(&picks(of, &[0, 2], |f| {
            f.instruction(&I::I32Const(SOME as i32))
                .instruction(&I::I32RemU)
        }));
    }
    exports.export("__vyrn_wake", ExportKind::Func, CASES + count + some);
    funcs.function(3);
    code.function(&picks(
        CASES + count..CASES + count + some,
        &[0, 1, 2],
        |f| {
            f.instruction(&I::I32Const(SOME as i32))
                .instruction(&I::I32DivU)
        },
    ));
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 2,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut globals = GlobalSection::new();
    let ty = GlobalType {
        val_type: I32,
        mutable: true,
        shared: false,
    };
    globals.global(ty, &ConstExpr::i32_const(65_536));
    exports.export("__stack_pointer", ExportKind::Global, 0);
    exports.export("memory", ExportKind::Memory, 0);
    let mut data = DataSection::new();
    let bytes: Vec<u8> = (0..4096u32).map(|k| ((k * 151) >> 3) as u8).collect();
    data.active(0, &ConstExpr::i32_const(0), bytes);
    let mut m = Module::new();
    m.section(&types)
        .section(&imports)
        .section(&funcs)
        .section(&memories);
    m.section(&globals)
        .section(&exports)
        .section(&code)
        .section(&data);
    Cases {
        wasm: m.finish(),
        names,
    }
}

/// Calls the function of `all` whose place `place` makes of the second argument, with `args`.
fn picks(
    all: std::ops::Range<u32>,
    args: &[u32],
    place: impl Fn(&mut Function) -> &mut Function,
) -> Function {
    let mut f = Function::new([]);
    let count = all.len() as u32;
    for _ in 0..=count {
        f.instruction(&I::Block(BlockType::Empty));
    }
    place(f.instruction(&I::LocalGet(1)))
        .instruction(&I::BrTable((0..count).collect(), count))
        .instruction(&I::End);
    for k in all {
        for x in args {
            f.instruction(&I::LocalGet(*x));
        }
        f.instruction(&I::Call(k))
            .instruction(&I::Return)
            .instruction(&I::End);
    }
    f.instruction(&I::Unreachable).instruction(&I::End);
    f
}

/// A function that no call has in its place, and that is short if the first argument is
/// known to be below 100.
fn long() -> Function {
    let mut f = Function::new([(1, I64)]);
    f.instruction(&I::LocalGet(0))
        .instruction(&I::I64Const(100))
        .instruction(&I::I64LtU)
        .instruction(&I::If(BlockType::Empty))
        .instruction(&I::LocalGet(0))
        .instruction(&I::I64Clz)
        .instruction(&I::LocalGet(1))
        .instruction(&I::I64Mul)
        .instruction(&I::Return)
        .instruction(&I::End);
    for k in 0..40 {
        f.instruction(&I::LocalGet(k % 2))
            .instruction(&I::LocalGet(2))
            .instruction(&I::I64Const(i64::from(k) * 91 + 3))
            .instruction(&I::I64Mul)
            .instruction(&I::I64Add)
            .instruction(&I::LocalSet(2));
    }
    f.instruction(&I::LocalGet(2)).instruction(&I::End);
    f
}

/// The first argument for which [`reading`] ends the program.
const ENDS: i64 = 0x7777;

/// A function that no call has in its place and that gives a sum of what the memory holds.
fn reading() -> Function {
    let mut f = Function::new([(1, I64)]);
    f.instruction(&I::LocalGet(0))
        .instruction(&I::I64Const(ENDS))
        .instruction(&I::I64Eq)
        .instruction(&I::If(BlockType::Empty))
        .instruction(&I::Unreachable)
        .instruction(&I::End);
    for k in 0..40 {
        f.instruction(&I::LocalGet(k % 2))
            .instruction(&I::I32WrapI64)
            .instruction(&I::I32Const(8))
            .instruction(&I::I32And)
            .instruction(&I::I64Load(arg(64 + 8 * u64::from(k / 2 % 2))))
            .instruction(&I::LocalGet(2))
            .instruction(&I::I64Const(i64::from(k) * 91 + 3))
            .instruction(&I::I64Mul)
            .instruction(&I::I64Add)
            .instruction(&I::LocalSet(2));
    }
    f.instruction(&I::LocalGet(2)).instruction(&I::End);
    f
}

/// The same call of [`reading`] three times, with a store before the last, and one with its
/// arguments the other way round.
fn asked() -> Function {
    let mut f = Function::new([]);
    let call = |f: &mut Function, a: u32| {
        f.instruction(&I::LocalGet(a))
            .instruction(&I::LocalGet(1 - a))
            .instruction(&I::Call(4));
    };
    f.instruction(&I::I32Const(64))
        .instruction(&I::LocalGet(0))
        .instruction(&I::I64Store(arg(0)));
    call(&mut f, 0);
    for a in [0, 1] {
        call(&mut f, a);
        f.instruction(&I::I64Const(31))
            .instruction(&I::I64Mul)
            .instruction(&I::I64Add);
    }
    f.instruction(&I::I32Const(64))
        .instruction(&I::LocalGet(1))
        .instruction(&I::I64Store(arg(0)));
    call(&mut f, 0);
    f.instruction(&I::I64Xor).instruction(&I::End);
    f
}

/// A call of [`reading`] that ends the program, though nothing reads what it gives.
fn dropped() -> Function {
    let mut f = Function::new([]);
    for _ in 0..2 {
        f.instruction(&I::I64Const(ENDS))
            .instruction(&I::LocalGet(1))
            .instruction(&I::Call(4))
            .instruction(&I::Drop);
    }
    f.instruction(&I::LocalGet(0)).instruction(&I::End);
    f
}

/// A value made before a block that three ways lead out of, and behind it a jump that takes
/// the value along. It has more operations than a function that stands in each caller.
fn kept() -> Function {
    let mut f = Function::new([(1, I64)]);
    f.instruction(&I::LocalGet(0)).instruction(&I::LocalSet(2));
    for k in 0..12 {
        f.instruction(&I::LocalGet(2))
            .instruction(&I::I64Const(k * 91 + 3))
            .instruction(&I::I64Mul)
            .instruction(&I::LocalGet(1))
            .instruction(&I::I64Add)
            .instruction(&I::LocalSet(2));
    }
    f.instruction(&I::Block(BlockType::Result(I64)))
        .instruction(&I::LocalGet(0))
        .instruction(&I::LocalGet(1))
        .instruction(&I::I64Sub)
        .instruction(&I::Block(BlockType::Empty));
    for (below, gives) in [(1, 5), (100, 6)] {
        f.instruction(&I::LocalGet(1))
            .instruction(&I::I64Const(below))
            .instruction(&I::I64LtU)
            .instruction(&I::If(BlockType::Empty))
            .instruction(&I::LocalGet(2))
            .instruction(&I::I64Const(gives))
            .instruction(&I::I64Add)
            .instruction(&I::LocalSet(2))
            .instruction(&I::Br(1))
            .instruction(&I::End);
    }
    f.instruction(&I::LocalGet(2))
        .instruction(&I::I64Const(7))
        .instruction(&I::I64Xor)
        .instruction(&I::LocalSet(2))
        .instruction(&I::End)
        .instruction(&I::Br(0))
        .instruction(&I::Unreachable)
        .instruction(&I::End)
        .instruction(&I::LocalGet(2))
        .instruction(&I::I64Xor)
        .instruction(&I::End);
    f
}

/// The only call of the function `index`, whose result goes on into a sum.
fn only(index: u32) -> Function {
    let mut f = Function::new([]);
    f.instruction(&I::LocalGet(1))
        .instruction(&I::LocalGet(1))
        .instruction(&I::LocalGet(0))
        .instruction(&I::Call(index))
        .instruction(&I::I64Add)
        .instruction(&I::End);
    f
}

/// The function `index` of `known` and the second argument, and of both arguments.
fn calls(index: u32, known: i64) -> Function {
    let mut f = Function::new([]);
    f.instruction(&I::I64Const(known))
        .instruction(&I::LocalGet(1))
        .instruction(&I::Call(index))
        .instruction(&I::LocalGet(0))
        .instruction(&I::LocalGet(1))
        .instruction(&I::Call(index))
        .instruction(&I::I64Xor)
        .instruction(&I::End);
    f
}

/// A loop with values on the stack around an `if` of which one arm ends the program, if the
/// arguments are equal.
fn fails(first: bool) -> Function {
    let mut f = Function::new([(2, I64)]);
    let fail = [
        I::LocalGet(2),
        I::LocalGet(0),
        I::I64Add,
        I::LocalSet(2),
        I::Unreachable,
    ];
    let go = [
        I::LocalGet(0),
        I::LocalGet(2),
        I::I64Mul,
        I::LocalGet(1),
        I::I64Add,
    ];
    f.instruction(&I::Loop(BlockType::Empty))
        .instruction(&I::LocalGet(1))
        .instruction(&I::LocalGet(2))
        .instruction(&I::I64Const(3))
        .instruction(&I::I64Mul)
        .instruction(&I::I64Add)
        .instruction(&I::LocalGet(0))
        .instruction(&I::LocalGet(1))
        .instruction(if first { &I::I64Eq } else { &I::I64Ne })
        .instruction(&I::If(BlockType::Result(I64)));
    for op in if first { &fail } else { &go } {
        f.instruction(op);
    }
    f.instruction(&I::Else);
    for op in if first { &go } else { &fail } {
        f.instruction(op);
    }
    f.instruction(&I::End)
        .instruction(&I::I64Xor)
        .instruction(&I::I64Const(1))
        .instruction(&I::I64Or)
        .instruction(&I::LocalSet(2))
        .instruction(&I::LocalGet(3))
        .instruction(&I::I64Const(1))
        .instruction(&I::I64Add)
        .instruction(&I::LocalTee(3))
        .instruction(&I::I64Const(3))
        .instruction(&I::I64LtS)
        .instruction(&I::BrIf(0))
        .instruction(&I::End)
        .instruction(&I::LocalGet(2))
        .instruction(&I::End);
    f
}

/// What wasmtime gives: a line for each case and pair of values.
fn expected(c: &Cases) -> String {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, &c.wasm).expect("a valid module");
    let mut store = wasmtime::Store::new(&engine, ());
    let exit = wasmtime::Func::wrap(&mut store, |_: i32| {});
    let i = wasmtime::Instance::new(&mut store, &module, &[exit.into()]).unwrap();
    let mut out = String::new();
    for k in 0..c.names.len() {
        let f = i
            .get_typed_func::<(i64, i64), i64>(&mut store, &format!("f{k}"))
            .unwrap();
        for a in VALUES {
            for b in VALUES {
                match f.call(&mut store, (a as i64, b as i64)) {
                    Ok(v) => writeln!(out, "{k} {a:x} {b:x} {v:x}"),
                    Err(_) => writeln!(out, "{k} {a:x} {b:x} trap"),
                }
                .unwrap();
            }
        }
    }
    out
}

/// The host: C that calls every case through the module's one entry. Its trap handler is
/// wasm-rt's name.
fn caller(c: &Cases) -> String {
    let mut out = String::from(
        "#include <setjmp.h>\n#include <stdint.h>\n#include <stdio.h>\n#include \"wasm-rt.h\"\n\
         #include \"program.h\"\n\
         static jmp_buf back;\n\
         void wasm_rt_trap(wasm_rt_trap_t t) { longjmp(back, 1); }\n\
         void w2c_wasi__snapshot__preview1_proc_exit(void* w, u32 c) {}\n\
         static const u64 values[] = {",
    );
    for v in VALUES {
        write!(out, "{v}ull,").unwrap();
    }
    write!(
        out,
        "}};\nint main(void) {{\n  static w2c_prog p;\n  instantiate(&p);\n\
         \x20 for (volatile int k = 0; k < {}; k++)\n\
         \x20   for (volatile int a = 0; a < {n}; a++)\n\
         \x20     for (volatile int b = 0; b < {n}; b++) {{\n\
         \x20       printf(\"%d %llx %llx \", k, (unsigned long long)values[a], (unsigned long long)values[b]);\n\
         \x20       if (setjmp(back)) puts(\"trap\");\n\
         \x20       else printf(\"%llx\\n\", (unsigned long long)CALL(WAKE, u64 (*)(w2c_prog*, u64, u32, u64))(&p, values[a], k, values[b]));\n\
         \x20     }}\n  return 0;\n}}\n",
        c.names.len(),
        n = VALUES.len()
    )
    .unwrap();
    out
}

/// Needs clang.
#[test]
#[cfg(target_arch = "x86_64")]
#[ignore = "needs clang"]
fn each_instruction_gives_what_wasmtime_gives() {
    let clang = std::env::var_os("CLANG").unwrap_or("clang".into());
    compare(Path::new(&clang), &[]);
}

/// Needs `aarch64-linux-gnu-gcc` and `qemu-aarch64`.
#[test]
#[ignore = "needs a compiler for AArch64 and qemu"]
fn each_instruction_gives_what_wasmtime_gives_on_aarch64() {
    let run = ["qemu-aarch64", "-L", "/usr/aarch64-linux-gnu"];
    compare(Path::new("aarch64-linux-gnu-gcc"), &run);
}

/// Builds a host with `cc`, puts the module's program behind it, runs it behind `run`, and compares.
fn compare(cc: &Path, run: &[&str]) {
    let c = module();
    let dir = std::env::temp_dir().join(format!("vyrn-cases-{}-{}", run.len(), std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let at = |n: &str| dir.join(n);
    std::fs::write(at("main.c"), caller(&c)).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let built = Command::new(cc)
        .args(["-O1", "-w", "-fPIE", "-pie", "-I"])
        .arg(src.join("host"))
        .args([at("main.c"), src.join("memory.c")])
        .arg("-o")
        .arg(at("host"))
        .status()
        .unwrap();
    assert!(built.success(), "built {}", dir.display());
    let host = std::fs::read(at("host")).unwrap();
    let none = |_: &str| None;
    let made = program::finish(&[&host], &c.wasm, 4, 1 << 20, none, str::to_string, "").unwrap();
    // The copy is as executable as the host.
    std::fs::copy(at("host"), at("p")).unwrap();
    std::fs::write(at("p"), made).unwrap();
    let (want, got) = std::thread::scope(|s| {
        let want = s.spawn(|| expected(&c));
        let line: Vec<PathBuf> = run.iter().map(PathBuf::from).chain([at("p")]).collect();
        let got = Command::new(&line[0]).args(&line[1..]).output().unwrap();
        (want.join().unwrap(), got)
    });
    let got = String::from_utf8(got.stdout).unwrap();
    let mut wrong = Vec::new();
    for (w, g) in want.lines().zip(got.lines()).filter(|(w, g)| w != g) {
        let k: usize = w.split(' ').next().unwrap().parse().unwrap();
        wrong.push(format!("{}: want {w}, got {g}", c.names[k]));
    }
    let ran = got.lines().count();
    assert!(
        wrong.is_empty(),
        "{} of {ran} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(40)].join("\n")
    );
    assert_eq!(ran, want.lines().count(), "the program ran to its end");
    println!("{} cases, {ran} results", c.names.len());
    std::fs::remove_dir_all(&dir).unwrap();
}
