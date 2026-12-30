//! SPIR-V for the kernels of a root file ([`compile`], `vyrn build --target spirv`).
//!
//! The module holds one compute entry point per kernel ([`vyrn_lower::verdict`]) whose last
//! parameter is an integer. That parameter is the lane: one dispatch runs the function once per
//! lane and stores each result at the lane's index, so the kernel fills an array. The host binds
//! descriptor set 0:
//!
//! - binding 0, the slots: 8 bytes per parameter, then 8 for the number of lanes, then, in a
//!   module [`called`] writes, 8 that a lane which fails a check makes 1. A slot holds a
//!   scalar parameter's value, a `read` array's length, or, for the last parameter, the first
//!   lane, each in its low bytes at the parameter's width, at least 32 bits.
//! - binding 1, the results, laid out as `Array` of the result type.
//! - binding 2 and up, each `read` array's elements, in parameter order.
//!
//! A record parameter is each scalar and array it holds, in field order, as a parameter of its
//! own ([`verdict::leaves`]).
//!
//! A group is [`GROUP`] lanes, a row of a dispatch is [`ROW`] groups, and a lane past the number of lanes stores nothing.
//!
//! The values are the ones `direct` computes, bit for bit: an integer narrower than 32 bits rides
//! a 32-bit one and is renormalized after each operator that can leave its range. Each type is
//! declared with its sign, which SPIR-V leaves to the operator: naga takes the sign of a shift
//! and of a widening from the type.
//!
//! A kernel of [`compile`] is trap-free. One of [`called`] holds its checks: a lane that fails one
//! leaves each function it is in, stores no result and says so in its slot. The program then runs
//! the lanes on the CPU, in order, and the first that fails prints what it prints there.
//!
//! `Float32` is the device's own. A module that computes with it asks for each of the
//! [`FLOAT_CONTROLS`] and no contraction, under which the operations a kernel may run round as the CPU's do; only
//! the payload of a NaN is open. A driver need not offer the controls, so a host passes the
//! module through `gpu.c`'s `vyrn_gpu_adapt`, which refuses a device that lacks one, or drops it
//! where the module was built with `--native-float`.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use vyrn_frontend::ast::{BinOp, Capability, FnId, Function, Program, Type, UnOp};
use vyrn_frontend::core::check::{Atom, Guard, Side};
use vyrn_frontend::core::{rows, Arg, Body, Callee, Lit, Name, Op, Place, Rhs, St, Target, Val};
use vyrn_frontend::prelude::{Away, Spec};
use vyrn_frontend::validate;
use vyrn_lower::verdict::{self, Erased};
use vyrn_lower::{lanes, World};

use crate::direct::Num;

/// The lanes of one group.
pub const GROUP: u32 = 64;

/// A module and what it holds.
pub struct Module {
    pub bytes: Vec<u8>,
    /// Each entry point, by its function's name.
    pub entries: Vec<String>,
    /// Each kernel with no entry point, and why.
    pub refused: Vec<(String, String)>,
}

/// Each float control a module that computes with `Float32` asks for: its capability and its
/// execution mode.
const FLOAT_CONTROLS: [(u32, u32); 3] = [
    (spv::DENORM_PRESERVE, spv::MODE_DENORM_PRESERVE),
    (spv::ROUND_TO_EVEN, spv::MODE_ROUND_TO_EVEN),
    (spv::SIGNED_ZERO_INF_NAN, spv::MODE_SIGNED_ZERO_INF_NAN),
];

/// What a module built with `--native-float` names in its `OpModuleProcessed`.
const NATIVE: &str = "native-float";

/// The most buffers one kernel binds: what every device allows a stage.
const MOST_SPANS: u32 = 16;

/// The entry point of a module [`called`] or [`turns`] writes.
const ENTRY: &str = "main";

/// The groups in one row of a dispatch: the most every device allows.
pub const ROW: u32 = 65535;

/// Returns the module of `program`'s root kernels. It runs only on a device that promises
/// the CPU's `Float32` results, a `native` one on any.
pub fn compile(program: &Program, world: &World, native: bool) -> Result<Module, String> {
    crate::check_instantiations(program, world)?;
    let kernels: Vec<FnId> = (verdict::table(program, world).into_iter())
        .filter(|v| v.kernel.is_ok() && v.trap.is_none())
        .map(|v| v.id)
        .collect();
    let erased = verdict::erased(program, world);
    let mut m = Emitter::new(program, world, &erased);
    let (mut entries, mut refused) = (Vec::new(), Vec::new());
    for (source, body) in vyrn_lower::insight::root_frames(program, world) {
        if body.name.contains("@lambda") || !kernels.contains(&source) {
            continue;
        }
        let f = &program.functions[source.index()];
        // The predicate of a type's `where` clause is a function no source declares.
        if f.line == 0 {
            continue;
        }
        let name = f.name.to_string();
        // A refused kernel leaves nothing behind.
        let before = m.out.clone();
        let entered = match m.precondition(Some(f), body) {
            Some(why) => Err(why),
            None if m.relies(body) => Err(
                "it relies on what each of its callers proves, and a host proves nothing".into(),
            ),
            None => m.entry(&name, body, &[]),
        };
        match entered {
            Ok(()) => entries.push(name),
            Err(why) => {
                m.out = before;
                refused.push((name, why));
            }
        }
    }
    Ok(Module {
        bytes: m.out.bytes(native),
        entries,
        refused,
    })
}

/// Returns the module of one kernel, `body`, a function the program hands to `std/gpu` or a
/// lambda whose captures come before the lane. It answers `returns`, and its entry point is
/// [`ENTRY`]. Each capture is a value the program holds, so its type's `where` clause holds.
///
/// # Errors
///
/// The refusal of a function no kernel is: what it has, and the calls that reach it.
pub fn called(
    program: &Program,
    world: &World,
    erased: &Erased,
    targets: &[Target],
    returns: &Type,
    floats: bool,
) -> Result<Vec<u8>, String> {
    let [target] = targets else {
        return Err("a GPU runs one function".into());
    };
    let Some(body) = target_body(world, target) else {
        return Err("a GPU cannot run a function the compiler does not know at the call".into());
    };
    let body = &*body;
    let mut m = Emitter::new(program, world, erased);
    m.fails = true;
    m.floats = floats;
    m.returns.extend(body.id.map(|id| (id, returns.clone())));
    let declared =
        (body.id.and_then(|id| program.functions.get(id.index()))).filter(|f| f.name == *body.name);
    let made = match m.precondition(declared, body) {
        Some(why) => Err(why),
        None => m.entry(ENTRY, body, targets),
    };
    made.map_err(|why| m.refusal(body, &why))?;
    Ok(m.out.bytes(program.host.native_float))
}

/// Returns the module whose lane `i` runs turn `i` of the loop `body` holds alone, and what it
/// takes: the slots hold each capture, then the first lane, the count of lanes and whether one
/// failed, and each array is bound after them, in order. `given` tells the parameters of
/// `body` apart, and the lanes write the arrays at `writes`: the elements of those in `totals`
/// any lane may update.
///
/// # Errors
///
/// The refusal of a loop no kernel is.
#[allow(clippy::too_many_arguments)]
pub fn turns(
    program: &Program,
    world: &World,
    erased: &Erased,
    body: &Body,
    given: &[Given],
    writes: &[lanes::Path],
    totals: &[(lanes::Path, BinOp)],
    floats: bool,
    line: usize,
) -> Result<(Vec<u8>, Vec<Capture>), String> {
    let mut m = Emitter::new(program, world, erased);
    m.fails = true;
    m.floats = floats;
    m.returns.extend(body.id.map(|id| (id, Type::Unit)));
    let turns = |s: &St| matches!(s, St::Loop { lanes: Some(_), .. });
    let made = match rows(&body.stmts).any(|(s, _)| turns(s)) {
        false => m.turns(body, given, writes, totals),
        true => Err("another `parallel` loop, which only a CPU runs inside a turn".into()),
    };
    let what = format!("the `parallel` loop of line {line}");
    let captures = made.map_err(|why| m.refused(&what, body, &why))?;
    Ok((m.out.bytes(program.host.native_float), captures))
}

/// Whether `program` runs and may hand a function to `std/gpu`. Only the emitter knows which, so a check
/// of such a program emits it.
pub fn calls(program: &Program) -> bool {
    let runs = program.functions.iter().any(|f| f.name == *"main");
    let lanes = |f: &Function| {
        matches!(
            vyrn_frontend::prelude::intrinsic_op(&f.name).map(|o| &o.spec),
            Some(Spec::Kernels(_) | Spec::DeviceTurns(_))
        )
    };
    runs && program.intrinsics().iter().any(lanes)
}

/// The SPIR-V numbers this module writes, from the specification's tables.
mod spv {
    pub const MAGIC: u32 = 0x0723_0203;
    pub const VERSION_1_3: u32 = 0x0001_0300;

    pub const NAME: u16 = 5;
    pub const EXTENSION: u16 = 10;
    pub const MEMORY_MODEL: u16 = 14;
    pub const ENTRY_POINT: u16 = 15;
    pub const EXECUTION_MODE: u16 = 16;
    pub const CAPABILITY: u16 = 17;
    pub const TYPE_VOID: u16 = 19;
    pub const TYPE_BOOL: u16 = 20;
    pub const TYPE_INT: u16 = 21;
    pub const TYPE_FLOAT: u16 = 22;
    pub const TYPE_VECTOR: u16 = 23;
    pub const TYPE_RUNTIME_ARRAY: u16 = 29;
    pub const TYPE_STRUCT: u16 = 30;
    pub const TYPE_POINTER: u16 = 32;
    pub const TYPE_FUNCTION: u16 = 33;
    pub const CONSTANT_TRUE: u16 = 41;
    pub const CONSTANT_FALSE: u16 = 42;
    pub const CONSTANT: u16 = 43;
    pub const CONSTANT_NULL: u16 = 46;
    pub const FUNCTION: u16 = 54;
    pub const FUNCTION_PARAMETER: u16 = 55;
    pub const FUNCTION_END: u16 = 56;
    pub const FUNCTION_CALL: u16 = 57;
    pub const VARIABLE: u16 = 59;
    pub const LOAD: u16 = 61;
    pub const STORE: u16 = 62;
    pub const ACCESS_CHAIN: u16 = 65;
    pub const DECORATE: u16 = 71;
    pub const MEMBER_DECORATE: u16 = 72;
    pub const COMPOSITE_EXTRACT: u16 = 81;
    pub const S_TO_F: u16 = 111;
    pub const U_TO_F: u16 = 112;
    pub const U_CONVERT: u16 = 113;
    pub const S_CONVERT: u16 = 114;
    pub const BITCAST: u16 = 124;
    pub const F_NEGATE: u16 = 127;
    pub const I_ADD: u16 = 128;
    pub const F_ADD: u16 = 129;
    pub const I_SUB: u16 = 130;
    pub const F_SUB: u16 = 131;
    pub const I_MUL: u16 = 132;
    pub const F_MUL: u16 = 133;
    pub const U_DIV: u16 = 134;
    pub const S_DIV: u16 = 135;
    pub const U_MOD: u16 = 137;
    pub const LOGICAL_EQUAL: u16 = 164;
    pub const LOGICAL_NOT_EQUAL: u16 = 165;
    pub const LOGICAL_OR: u16 = 166;
    pub const LOGICAL_AND: u16 = 167;
    pub const LOGICAL_NOT: u16 = 168;
    pub const SELECT: u16 = 169;
    pub const I_EQUAL: u16 = 170;
    pub const I_NOT_EQUAL: u16 = 171;
    pub const U_GREATER: u16 = 172;
    pub const S_GREATER: u16 = 173;
    pub const U_GREATER_EQUAL: u16 = 174;
    pub const S_GREATER_EQUAL: u16 = 175;
    pub const U_LESS: u16 = 176;
    pub const S_LESS: u16 = 177;
    pub const U_LESS_EQUAL: u16 = 178;
    pub const S_LESS_EQUAL: u16 = 179;
    pub const SHIFT_RIGHT_LOGICAL: u16 = 194;
    pub const SHIFT_RIGHT_ARITHMETIC: u16 = 195;
    pub const SHIFT_LEFT: u16 = 196;
    pub const BIT_OR: u16 = 197;
    pub const BIT_XOR: u16 = 198;
    pub const BIT_AND: u16 = 199;
    pub const BIT_NOT: u16 = 200;
    pub const ATOMIC_LOAD: u16 = 227;
    pub const ATOMIC_STORE: u16 = 228;
    pub const ATOMIC_COMPARE_EXCHANGE: u16 = 230;
    pub const ATOMIC_I_ADD: u16 = 234;
    pub const ATOMIC_AND: u16 = 240;
    pub const ATOMIC_OR: u16 = 241;
    pub const ATOMIC_XOR: u16 = 242;
    pub const LOOP_MERGE: u16 = 246;
    pub const SELECTION_MERGE: u16 = 247;
    pub const LABEL: u16 = 248;
    pub const BRANCH: u16 = 249;
    pub const BRANCH_CONDITIONAL: u16 = 250;
    pub const RETURN: u16 = 253;
    pub const RETURN_VALUE: u16 = 254;
    pub const UNREACHABLE: u16 = 255;
    pub const MODULE_PROCESSED: u16 = 330;

    pub const LOGICAL: u32 = 0;
    pub const GLSL450: u32 = 1;
    pub const GL_COMPUTE: u32 = 5;
    pub const LOCAL_SIZE: u32 = 17;

    pub const SHADER: u32 = 1;
    pub const INT64: u32 = 11;
    pub const STORAGE_16: u32 = 4433;
    pub const STORAGE_8: u32 = 4448;
    pub const STORAGE_8_EXTENSION: &str = "SPV_KHR_8bit_storage";

    pub const DENORM_PRESERVE: u32 = 4464;
    pub const SIGNED_ZERO_INF_NAN: u32 = 4466;
    pub const ROUND_TO_EVEN: u32 = 4467;
    pub const MODE_DENORM_PRESERVE: u32 = 4459;
    pub const MODE_SIGNED_ZERO_INF_NAN: u32 = 4461;
    pub const MODE_ROUND_TO_EVEN: u32 = 4462;
    pub const FLOAT_CONTROLS_EXTENSION: &str = "SPV_KHR_float_controls";

    pub const DEVICE_SCOPE: u32 = 1;

    pub const INPUT: u32 = 1;
    pub const PRIVATE: u32 = 6;
    pub const LOCAL: u32 = 7;
    pub const STORAGE_BUFFER: u32 = 12;

    pub const BLOCK: u32 = 2;
    pub const ARRAY_STRIDE: u32 = 6;
    pub const BUILT_IN: u32 = 11;
    pub const NON_WRITABLE: u32 = 24;
    pub const BINDING: u32 = 33;
    pub const DESCRIPTOR_SET: u32 = 34;
    pub const OFFSET: u32 = 35;
    pub const NO_CONTRACTION: u32 = 42;
    pub const GLOBAL_INVOCATION_ID: u32 = 28;
}

/// Appends one instruction.
fn put(out: &mut Vec<u32>, op: u16, operands: &[u32]) {
    out.push((operands.len() as u32 + 1) << 16 | u32::from(op));
    out.extend_from_slice(operands);
}

/// A string operand: UTF-8, ended by a zero byte and padded to a word.
fn text(s: &str) -> Vec<u32> {
    let mut bytes = s.as_bytes().to_vec();
    bytes.resize(bytes.len() / 4 * 4 + 4, 0);
    (bytes.chunks_exact(4))
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// What a kernel holds in a name of its own.
#[derive(Clone, Copy, PartialEq)]
enum Scalar {
    Bool,
    Int(Num),
    Float32,
}

/// What counts lanes and elements.
const INDEX: Num = Num {
    bits: 32,
    signed: false,
};

impl Scalar {
    fn signed(self) -> bool {
        matches!(self, Scalar::Int(n) if n.signed)
    }

    /// The bits of what holds the value in a slot or a function.
    fn carrier_bits(self) -> u32 {
        match self {
            Scalar::Int(n) if n.wide() => 64,
            _ => 32,
        }
    }

    /// The bits of the value in an array.
    fn element_bits(self) -> u32 {
        match self {
            Scalar::Bool => 8,
            Scalar::Int(n) => u32::from(n.bits),
            Scalar::Float32 => 32,
        }
    }
}

/// A `read` array of an entry point.
#[derive(Clone, Copy)]
struct Buffer {
    var: u32,
    element: Scalar,
    slots: u32,
    slot: u32,
    /// Whether a lane may write it.
    written: bool,
    /// How lanes join a value to an element any of them may update. The buffer is then one of
    /// 32-bit words, which every device has atomic operations of.
    total: Option<BinOp>,
}

/// An array an entry point binds: its element, the slot of its length, and what the lanes do
/// to it.
#[derive(Clone, Copy)]
struct Bound {
    element: Scalar,
    slot: u32,
    written: bool,
    total: Option<BinOp>,
}

/// How an entry point gets a parameter of its body, or a leaf of one.
enum Take {
    /// The lane, and the lane past it.
    Lane,
    Past,
    /// The value in this slot.
    Slot(u32, Scalar),
}

/// A value the program holds and a kernel of a loop takes.
pub struct Capture {
    /// The parameter of the loop's body, and the fields from it to this one.
    pub param: usize,
    pub path: Vec<String>,
    pub ty: Type,
    /// Whether it is an array, which is bound, and whether the lanes write it.
    pub array: bool,
    pub written: bool,
}

/// A parameter of a loop's body.
pub enum Given {
    /// The first turn, and the one past the last.
    First,
    End,
    /// What is at a place outside the loop.
    At(lanes::Path),
}

/// The sections of a module, in the order the specification lays them out, and what is
/// already in them.
#[derive(Clone, Default)]
struct Sections {
    ids: u32,
    capabilities: BTreeSet<u32>,
    entries: Vec<u32>,
    /// Each entry point's function.
    mains: Vec<u32>,
    modes: Vec<u32>,
    names: Vec<u32>,
    decorations: Vec<u32>,
    globals: Vec<u32>,
    functions: Vec<u32>,
    /// Each type and constant by its instruction.
    interned: HashMap<(u16, Vec<u32>), u32>,
    /// Each function by its row and the buffers its array parameters read: a buffer is no value
    /// a SPIR-V function takes.
    emitted: Vec<(Emitted, u32)>,
    buffers: Vec<Buffer>,
    /// The slots of the entry point being written.
    slots_var: u32,
    lane: Option<u32>,
    /// The invocation's `Bool` that a failed check makes true.
    failed: Option<u32>,
    /// Each function that may make it true.
    failing: BTreeSet<u32>,
    floats: bool,
}

impl Sections {
    fn id(&mut self) -> u32 {
        self.ids += 1;
        self.ids
    }

    fn bytes(mut self, native: bool) -> Vec<u8> {
        if self.floats {
            for (capability, mode) in FLOAT_CONTROLS {
                self.capabilities.insert(capability);
                for main in &self.mains {
                    put(&mut self.modes, spv::EXECUTION_MODE, &[*main, mode, 32]);
                }
            }
            if native {
                put(&mut self.names, spv::MODULE_PROCESSED, &text(NATIVE));
            }
        }
        let mut words = vec![spv::MAGIC, spv::VERSION_1_3, 0, self.ids + 1, 0];
        put(&mut words, spv::CAPABILITY, &[spv::SHADER]);
        for c in &self.capabilities {
            put(&mut words, spv::CAPABILITY, &[*c]);
        }
        if self.capabilities.contains(&spv::STORAGE_8) {
            put(&mut words, spv::EXTENSION, &text(spv::STORAGE_8_EXTENSION));
        }
        if self.floats {
            put(
                &mut words,
                spv::EXTENSION,
                &text(spv::FLOAT_CONTROLS_EXTENSION),
            );
        }
        put(&mut words, spv::MEMORY_MODEL, &[spv::LOGICAL, spv::GLSL450]);
        for section in [
            self.entries,
            self.modes,
            self.names,
            self.decorations,
            self.globals,
            self.functions,
        ] {
            words.extend(section);
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The type `op operands`.
    fn ty(&mut self, op: u16, operands: &[u32]) -> u32 {
        if let Some(id) = self.interned.get(&(op, operands.to_vec())) {
            return *id;
        }
        let id = self.id();
        put(&mut self.globals, op, &[&[id], operands].concat());
        self.interned.insert((op, operands.to_vec()), id);
        id
    }

    /// The constant `op value` of type `ty`.
    fn constant(&mut self, op: u16, ty: u32, value: &[u32]) -> u32 {
        let key = (op, [&[ty], value].concat());
        if let Some(id) = self.interned.get(&key) {
            return *id;
        }
        let id = self.id();
        put(&mut self.globals, op, &[&[ty, id], value].concat());
        self.interned.insert(key, id);
        id
    }

    fn int(&mut self, bits: u32, signed: bool) -> u32 {
        match bits {
            8 => _ = self.capabilities.insert(spv::STORAGE_8),
            16 => _ = self.capabilities.insert(spv::STORAGE_16),
            64 => _ = self.capabilities.insert(spv::INT64),
            _ => {}
        }
        self.ty(spv::TYPE_INT, &[bits, u32::from(signed)])
    }

    /// The type a function holds `s` in.
    fn held(&mut self, s: Scalar) -> u32 {
        match s {
            Scalar::Bool => self.ty(spv::TYPE_BOOL, &[]),
            Scalar::Int(_) | Scalar::Float32 => self.memory(s, s.carrier_bits()),
        }
    }

    /// The type of `bits` a buffer holds `s` in: no buffer holds a `Bool`.
    fn memory(&mut self, s: Scalar, bits: u32) -> u32 {
        match s {
            Scalar::Bool | Scalar::Int(_) => self.int(bits, s.signed()),
            Scalar::Float32 => {
                self.floats = true;
                self.ty(spv::TYPE_FLOAT, &[bits])
            }
        }
    }

    fn pointer(&mut self, class: u32, to: u32) -> u32 {
        self.ty(spv::TYPE_POINTER, &[class, to])
    }

    /// `v` as an integer constant in the carrier of `n`.
    fn number(&mut self, n: Num, v: i64) -> u32 {
        let ty = self.held(Scalar::Int(n));
        let words = [v as u32, (v >> 32) as u32];
        self.constant(spv::CONSTANT, ty, &words[..1 + usize::from(n.wide())])
    }

    fn float(&mut self, v: f32) -> u32 {
        let ty = self.held(Scalar::Float32);
        self.constant(spv::CONSTANT, ty, &[v.to_bits()])
    }

    fn decorate(&mut self, target: u32, with: &[u32]) {
        put(
            &mut self.decorations,
            spv::DECORATE,
            &[&[target], with].concat(),
        );
    }

    /// A storage buffer of `block` at `binding`.
    fn buffer(&mut self, block: u32, binding: u32, written: bool) -> u32 {
        let ty = self.pointer(spv::STORAGE_BUFFER, block);
        let var = self.id();
        put(
            &mut self.globals,
            spv::VARIABLE,
            &[ty, var, spv::STORAGE_BUFFER],
        );
        self.decorate(var, &[spv::DESCRIPTOR_SET, 0]);
        self.decorate(var, &[spv::BINDING, binding]);
        if !written {
            self.decorate(var, &[spv::NON_WRITABLE]);
        }
        var
    }

    /// The block of an array of `element`.
    fn array(&mut self, element: Scalar) -> u32 {
        let bits = element.element_bits();
        let held = self.memory(element, bits);
        let known = self
            .interned
            .contains_key(&(spv::TYPE_RUNTIME_ARRAY, vec![held]));
        let array = self.ty(spv::TYPE_RUNTIME_ARRAY, &[held]);
        let block = self.ty(spv::TYPE_STRUCT, &[array]);
        if !known {
            self.decorate(array, &[spv::ARRAY_STRIDE, bits / 8]);
            self.decorate(block, &[spv::BLOCK]);
            put(
                &mut self.decorations,
                spv::MEMBER_DECORATE,
                &[block, 0, spv::OFFSET, 0],
            );
        }
        block
    }

    /// The block of slots that hold each of `held`.
    fn slots(&mut self, held: &[Scalar]) -> u32 {
        let members: Vec<u32> = (held.iter())
            .map(|s| self.memory(*s, s.carrier_bits()))
            .collect();
        let known = (self.interned).contains_key(&(spv::TYPE_STRUCT, members.clone()));
        let block = self.ty(spv::TYPE_STRUCT, &members);
        if !known {
            self.decorate(block, &[spv::BLOCK]);
            for i in 0..members.len() as u32 {
                put(
                    &mut self.decorations,
                    spv::MEMBER_DECORATE,
                    &[block, i, spv::OFFSET, 8 * i],
                );
            }
        }
        block
    }

    /// The invocation's place in the dispatch.
    fn lane(&mut self) -> u32 {
        if let Some(v) = self.lane {
            return v;
        }
        let int = self.held(Scalar::Int(INDEX));
        let vector = self.ty(spv::TYPE_VECTOR, &[int, 3]);
        let ty = self.pointer(spv::INPUT, vector);
        let var = self.id();
        put(&mut self.globals, spv::VARIABLE, &[ty, var, spv::INPUT]);
        self.decorate(var, &[spv::BUILT_IN, spv::GLOBAL_INVOCATION_ID]);
        self.lane = Some(var);
        var
    }
}

impl Sections {
    /// [`Sections::failed`], made on first use.
    fn failed(&mut self) -> u32 {
        if let Some(v) = self.failed {
            return v;
        }
        let bool = self.held(Scalar::Bool);
        let no = self.constant(spv::CONSTANT_FALSE, bool, &[]);
        let ty = self.pointer(spv::PRIVATE, bool);
        let var = self.id();
        put(
            &mut self.globals,
            spv::VARIABLE,
            &[ty, var, spv::PRIVATE, no],
        );
        self.failed = Some(var);
        var
    }
}

/// A function of the module: its row, the functions it takes, the buffers it reads and which
/// parameters it modifies.
type Emitted = (FnId, Vec<Target>, Vec<usize>, Vec<bool>);

/// The body `target` runs, specialized over the functions it captures.
fn target_body<'w>(world: &'w World, target: &Target) -> Option<Cow<'w, Body>> {
    match target {
        Target::Fn(name) => world.body_of(name).map(Cow::Borrowed),
        Target::Lambda(name, _, _, fns) if fns.is_empty() => world.body_of(name).map(Cow::Borrowed),
        Target::Lambda(name, _, _, fns) => {
            let body = world.body_of(name)?;
            let known = |n: &Name| {
                let source = &body.names[n.index()].source;
                Some((*n, fns.iter().find(|(s, _)| s == source)?.1.clone()))
            };
            let bound: Vec<_> = body.params.iter().filter_map(known).collect();
            vyrn_lower::core::specialize(body, &bound).map(Cow::Owned)
        }
        Target::Param(..) | Target::Value(_) => None,
    }
}

/// A function being read.
struct Reading {
    of: FnId,
    /// The functions it takes.
    targets: Vec<Target>,
    name: String,
    /// `None` for the program's root file.
    file: Option<String>,
    /// The line being read.
    line: usize,
}

/// What a kernel's name is.
#[derive(Clone)]
enum Held {
    /// The variable that holds it.
    Var(u32, Scalar),
    /// The array it borrows, in [`Sections::buffers`].
    Array(usize),
    /// The record it borrows: what each of its [`verdict::leaves`] is.
    Record(Vec<(Vec<String>, Held)>),
}

impl Held {
    /// What the field `f` of it is; `None` where it has none.
    fn field(&self, f: &str) -> Option<Held> {
        let Held::Record(leaves) = self else {
            return None;
        };
        let inside: Vec<_> = (leaves.iter())
            .filter(|(path, _)| path.first().is_some_and(|p| p == f))
            .map(|(path, held)| (path[1..].to_vec(), held.clone()))
            .collect();
        match inside.as_slice() {
            [] => None,
            [(path, held)] if path.is_empty() => Some(held.clone()),
            _ => Some(Held::Record(inside)),
        }
    }
}

struct Emitter<'p> {
    program: &'p Program,
    world: &'p World,
    erased: &'p Erased,
    /// The result of each lambda, which no declaration states.
    returns: HashMap<FnId, Type>,
    /// Whether the entry point has a slot for a failed check.
    fails: bool,
    /// Whether a kernel may compute `Float32`.
    floats: bool,
    /// The functions being read, the outermost first.
    path: Vec<Reading>,
    out: Sections,
}

impl<'p> Emitter<'p> {
    fn scalar(&self, written: &Type) -> Result<Scalar, String> {
        let ty = vyrn_frontend::types::resolve(written, self.world.ownership.proto.types());
        match Num::of(&ty) {
            Some(n) => Ok(Scalar::Int(n)),
            None if ty == Type::Bool => Ok(Scalar::Bool),
            None if ty == Type::Float32 && !self.floats => {
                Err("a `Float32`, which only a GPU that promises the CPU's results computes".into())
            }
            None if ty == Type::Float32 => Ok(Scalar::Float32),
            None if matches!(ty, Type::Fn(..)) => Err(format!(
                "a `{written}` it calls as a value, and a kernel calls a function known at the call"
            )),
            None => Err(format!("a `{written}`, which no kernel holds")),
        }
    }

    /// The sentence that refuses `body` for `why`, met where [`Emitter::path`] stands.
    fn refusal(&self, body: &Body, why: &str) -> String {
        let speech = body.speech();
        let said = |name: &str| match name.rsplit_once("@lambda:") {
            Some((_, at)) => format!("the lambda of line {}", at.split(':').next().unwrap_or(at)),
            None => format!("`{}`", speech.name(name)),
        };
        self.refused(&said(&body.name), body, why)
    }

    /// [`Emitter::refusal`] of `what`, a part of `body`.
    fn refused(&self, what: &str, body: &Body, why: &str) -> String {
        let speech = body.speech();
        let said = |name: &str| match name.rsplit_once("@lambda:") {
            Some((_, at)) => format!("the lambda of line {}", at.split(':').next().unwrap_or(at)),
            None => format!("`{}`", speech.name(name)),
        };
        let std = vyrn_frontend::manifest::std_root();
        let shown = |file: &str| vyrn_frontend::loader::shown_key(file, std.as_deref());
        let mut out = format!("a GPU cannot run {what}: ");
        if let Some(file) = body.file.as_deref() {
            out = format!("{}: {out}", shown(file));
        }
        for (i, calls) in self.path.windows(2).enumerate() {
            let who = if i == 0 { "it" } else { "which" };
            let (at, to) = (calls[0].line, said(&calls[1].name));
            let of = match &calls[1].file {
                file if *file == calls[0].file => String::new(),
                Some(file) => format!(" of {}", shown(file)),
                None => " of the program".into(),
            };
            out += &format!("{who} calls {to}{of} at line {at}, ");
        }
        let has = match self.path.len() {
            0 | 1 => "it has",
            _ => "which has",
        };
        let line = self.path.last().map_or(0, |p| p.line);
        out += &format!("{has} {why}");
        if line > 0 {
            out += &format!(", at line {line}");
        }
        out
    }

    /// Whether `ty` is a `String`.
    fn text(&self, ty: &Type) -> bool {
        vyrn_frontend::types::resolve(ty, self.world.ownership.proto.types()).is_string()
    }

    /// The element of an array type.
    fn element(&self, ty: &Type) -> Result<Option<Scalar>, String> {
        let ty = vyrn_frontend::types::resolve(ty, self.world.ownership.proto.types());
        (ty.elem().filter(|_| ty.is_seq()))
            .map(|e| self.scalar(e))
            .transpose()
    }

    /// [`verdict::leaves`] of `ty`.
    fn leaves(&self, ty: &Type) -> Vec<(Vec<String>, Type)> {
        verdict::leaves(ty, self.world.ownership.proto.types())
    }

    /// The result of `body`; `None` for a function that answers nothing.
    fn result(&self, body: &Body) -> Result<Option<Scalar>, String> {
        let id = body.id.ok_or("a frame with no row")?;
        let ty = match self.returns.get(&id) {
            Some(ty) => ty.clone(),
            None => verdict::result(self.program, self.world, id).ok_or("a result with no type")?,
        };
        match ty {
            Type::Unit => Ok(None),
            ty => (self.scalar(&ty).map(Some)).map_err(|why| why.replacen("a ", "a result of ", 1)),
        }
    }

    fn new(program: &'p Program, world: &'p World, erased: &'p Erased) -> Self {
        Emitter {
            program,
            world,
            erased,
            returns: HashMap::new(),
            fails: false,
            floats: true,
            path: Vec::new(),
            out: Sections::default(),
        }
    }

    /// What `body` assumes of its arguments, which a caller proves or a check row at the call
    /// holds. A host does neither, so an index the assumption proves would leave its buffer.
    fn precondition(&self, f: Option<&Function>, body: &Body) -> Option<String> {
        for (p, n) in f.iter().flat_map(|f| &f.params).zip(&body.params) {
            if p.clause.is_some() {
                let name = &p.name;
                return Some(format!(
                    "a `where` clause on `{name}`, which nothing checks for a lane"
                ));
            }
            if let Some(ty) = self.refined(&body.names[n.index()].ty) {
                let name = &p.name;
                return Some(format!(
                    "a `where` clause on `{ty}`, the type of `{name}`, which nothing checks for a \
                     lane"
                ));
            }
        }
        None
    }

    /// Whether `body` relies on what its callers prove. The program that hands a function to
    /// `std/gpu` calls it for each lane too, where a check fails, so its lanes hold that.
    fn relies(&self, body: &Body) -> bool {
        let inferred = |id| self.world.summaries().requires(id);
        !body.assumes.is_empty() || body.id.is_some_and(inferred)
    }

    /// The type with a `where` clause that `ty` or its element is.
    fn refined<'t>(&'t self, mut ty: &'t Type) -> Option<&'t str> {
        let types = self.world.ownership.proto.types();
        while let Type::Named(n) = ty {
            let d = types.get(n.as_str())?;
            if d.predicate.is_some() {
                return Some(n.as_str());
            }
            ty = &d.base;
        }
        self.refined(ty.elem()?)
    }

    /// The entry point `name`, which runs `body` once per lane.
    fn entry(&mut self, name: &str, body: &Body, targets: &[Target]) -> Result<(), String> {
        let types: Vec<Type> = (body.params.iter())
            .flat_map(|p| self.leaves(&body.names[p.index()].ty))
            .map(|(_, ty)| ty)
            .collect();
        let lane = match types.last().map(|t| self.scalar(t)) {
            Some(Ok(s @ Scalar::Int(_))) => s,
            _ => return Err("its last parameter, the lane, is not an integer".into()),
        };
        let result = self.result(body)?.ok_or("no result")?;
        let (mut held, mut takes, mut arrays) = (Vec::new(), Vec::new(), Vec::new());
        let (_, captures) = types.split_last().expect("the lane just read");
        for (slot, ty) in (0..).zip(captures) {
            held.push(match self.element(ty)? {
                Some(element) => {
                    arrays.push(Bound {
                        element,
                        slot,
                        written: false,
                        total: None,
                    });
                    Scalar::Int(INDEX)
                }
                None => {
                    let s = self.scalar(ty)?;
                    takes.push(Take::Slot(slot, s));
                    s
                }
            });
        }
        takes.push(Take::Lane);
        let bound = |held: &mut Self, arrays| held.arrays(arrays, 2);
        self.enter(
            name,
            body,
            targets,
            (held, lane),
            takes,
            arrays,
            Some(result),
            &bound,
        )
    }

    /// Reads the loop `body` as [`turns`] says.
    fn turns(
        &mut self,
        body: &Body,
        given: &[Given],
        writes: &[lanes::Path],
        totals: &[(lanes::Path, BinOp)],
    ) -> Result<Vec<Capture>, String> {
        let mut captures: Vec<Capture> = Vec::new();
        let mut known: Vec<lanes::Path> = Vec::new();
        let (mut held, mut takes, mut arrays) = (Vec::new(), Vec::new(), Vec::new());
        // The array each array parameter is, by its place in `arrays`.
        let mut bound = Vec::new();
        for (param, (n, given)) in body.params.iter().zip(given).enumerate() {
            let at = match given {
                Given::First => {
                    takes.push(Take::Lane);
                    continue;
                }
                Given::End => {
                    takes.push(Take::Past);
                    continue;
                }
                Given::At(at) => at,
            };
            let info = &body.names[n.index()];
            if self.text(&info.ty) {
                continue;
            }
            for (path, ty) in self.leaves(&info.ty) {
                let mut whole = at.clone();
                whole.1.extend(path.iter().cloned());
                let slot = captures.len() as u32;
                let element = self.element(&ty).map_err(|why| {
                    format!(
                        "`{}`, an array of {}",
                        info.source,
                        why.trim_start_matches("a ")
                    )
                })?;
                let mut written = false;
                if let Some(element) = element {
                    if let Some(i) = known.iter().position(|k| *k == whole) {
                        bound.push(i);
                        continue;
                    }
                    written = writes.contains(&whole);
                    bound.push(known.len());
                    let total = totals.iter().find(|(p, _)| *p == whole).map(|t| t.1);
                    known.push(whole);
                    arrays.push(Bound {
                        element,
                        slot,
                        written,
                        total,
                    });
                    held.push(Scalar::Int(INDEX));
                } else {
                    let s = self.scalar(&ty)?;
                    takes.push(Take::Slot(slot, s));
                    held.push(s);
                }
                captures.push(Capture {
                    param,
                    path,
                    ty,
                    array: element.is_some(),
                    written,
                });
            }
        }
        if arrays.len() as u32 >= MOST_SPANS {
            return Err(format!(
                "{} arrays, and a kernel binds at most {}",
                arrays.len(),
                MOST_SPANS - 1
            ));
        }
        let lane = (held, Scalar::Int(Num::PLAIN));
        let order = |m: &mut Self, arrays| {
            let made = m.arrays(arrays, 1);
            bound.iter().map(|i| made[*i]).collect()
        };
        self.enter(ENTRY, body, &[], lane, takes, arrays, None, &order)?;
        Ok(captures)
    }

    /// The buffers of `arrays`, bound from `first` on.
    fn arrays(&mut self, arrays: Vec<Bound>, first: u32) -> Vec<usize> {
        let slots = self.out.slots_var;
        (first..)
            .zip(arrays)
            .map(|(binding, b)| {
                let block = self.out.array(match b.total {
                    Some(_) => Scalar::Int(INDEX),
                    None => b.element,
                });
                let var = self.out.buffer(block, binding, b.written);
                self.out.buffers.push(Buffer {
                    var,
                    element: b.element,
                    slots,
                    slot: b.slot,
                    written: b.written,
                    total: b.total,
                });
                self.out.buffers.len() - 1
            })
            .collect()
    }

    /// The entry point `name`: each lane runs `body` once with what `takes` says, and stores
    /// what it answers. The slots hold a value of each of `held`, and then the first lane as a
    /// `lane`.
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &mut self,
        name: &str,
        body: &Body,
        targets: &[Target],
        (mut held, lane): (Vec<Scalar>, Scalar),
        takes: Vec<Take>,
        arrays: Vec<Bound>,
        result: Option<Scalar>,
        bind: &dyn Fn(&mut Self, Vec<Bound>) -> Vec<usize>,
    ) -> Result<(), String> {
        let first = held.len() as u32;
        held.push(lane);
        held.push(Scalar::Int(INDEX));
        if self.fails {
            held.push(Scalar::Int(INDEX));
        }
        let block = self.out.slots(&held);
        let slots = self.out.buffer(block, 0, self.fails);
        self.out.slots_var = slots;
        let results = result.map(|s| {
            let block = self.out.array(s);
            (self.out.buffer(block, 1, true), s)
        });
        let bound = bind(self, arrays);
        let callee = self.function(body, targets, &bound, &[])?;

        let mut f = Frame::new(self, None, Vec::new());
        let int = f.m.out.held(Scalar::Int(INDEX));
        let input = f.m.out.lane();
        let vector = f.m.out.ty(spv::TYPE_VECTOR, &[int, 3]);
        let id = f.value(spv::LOAD, vector, &[input]);
        let x = f.value(spv::COMPOSITE_EXTRACT, int, &[id, 0]);
        let row = f.value(spv::COMPOSITE_EXTRACT, int, &[id, 1]);
        let per = f.m.out.constant(spv::CONSTANT, int, &[ROW * GROUP]);
        let before = f.value(spv::I_MUL, int, &[row, per]);
        let at = f.value(spv::I_ADD, int, &[before, x]);
        let lanes = f.slot(slots, first + 1, Scalar::Int(INDEX));
        let bool = f.m.out.held(Scalar::Bool);
        let runs = f.value(spv::U_LESS, bool, &[at, lanes]);
        let (then, end) = (f.m.out.id(), f.m.out.id());
        f.ins(spv::SELECTION_MERGE, &[end, 0]);
        f.ins(spv::BRANCH_CONDITIONAL, &[runs, then, end]);
        f.ins(spv::LABEL, &[then]);
        let mut args = Vec::new();
        for take in takes {
            let (slot, s) = match take {
                Take::Slot(slot, s) => (slot, s),
                Take::Lane | Take::Past => (first, lane),
            };
            let mut v = f.slot(slots, slot, s);
            if !matches!(take, Take::Slot(..)) {
                let ty = f.m.out.held(lane);
                let step = f.converted(at, Scalar::Int(INDEX), lane)?;
                v = f.value(spv::I_ADD, ty, &[v, step]);
            }
            if let (Take::Past, Scalar::Int(n)) = (&take, lane) {
                let ty = f.m.out.held(lane);
                let one = f.m.out.number(n, 1);
                v = f.value(spv::I_ADD, ty, &[v, one]);
            }
            args.push(match s {
                Scalar::Bool => f.truth(v),
                Scalar::Int(n) => f.renorm(v, n),
                Scalar::Float32 => v,
            });
        }
        let ty = f.returns(result);
        let v = f.value(spv::FUNCTION_CALL, ty, &[&[callee], &args[..]].concat());
        if f.m.out.failing.contains(&callee) {
            let (fail, pass) = (f.m.out.id(), f.m.out.id());
            let failed = f.has_failed();
            f.ins(spv::SELECTION_MERGE, &[pass, 0]);
            f.ins(spv::BRANCH_CONDITIONAL, &[failed, fail, pass]);
            f.ins(spv::LABEL, &[fail]);
            let int = f.m.out.pointer(spv::STORAGE_BUFFER, int);
            let slot = f.m.out.number(INDEX, i64::from(first) + 2);
            let to = f.value(spv::ACCESS_CHAIN, int, &[slots, slot]);
            let one = f.m.out.number(INDEX, 1);
            let scope = f.m.out.number(INDEX, spv::DEVICE_SCOPE.into());
            let relaxed = f.m.out.number(INDEX, 0);
            f.ins(spv::ATOMIC_STORE, &[to, scope, relaxed, one]);
            f.ins(spv::RETURN, &[]);
            f.ins(spv::LABEL, &[pass]);
        }
        if let Some((results, s)) = results {
            let stored = f.stored(v, s);
            let to = f.element(results, s, at);
            f.ins(spv::STORE, &[to, stored]);
        }
        f.ins(spv::BRANCH, &[end]);
        f.ins(spv::LABEL, &[end]);
        f.ins(spv::RETURN, &[]);
        let void = f.m.out.ty(spv::TYPE_VOID, &[]);
        let main = f.close(void, &[], &[]);

        let entry = [&[spv::GL_COMPUTE, main], &text(name)[..], &[input]].concat();
        put(&mut self.out.entries, spv::ENTRY_POINT, &entry);
        self.out.mains.push(main);
        let size = [main, spv::LOCAL_SIZE, GROUP, 1, 1];
        put(&mut self.out.modes, spv::EXECUTION_MODE, &size);
        Ok(())
    }

    /// The function of `body` whose array parameters read `buffers`, in order. Each parameter
    /// `modified` marks is the caller's variable.
    fn function(
        &mut self,
        body: &Body,
        targets: &[Target],
        buffers: &[usize],
        modified: &[bool],
    ) -> Result<u32, String> {
        let of = body.id.ok_or("a frame with no row")?;
        let key = (of, targets.to_vec(), buffers.to_vec(), modified.to_vec());
        if let Some((_, id)) = self.out.emitted.iter().find(|(k, _)| *k == key) {
            return Ok(*id);
        }
        if (self.path.iter()).any(|p| p.of == of && p.targets == targets) {
            return Err("a call of itself".into());
        }
        self.path.push(Reading {
            of,
            targets: targets.to_vec(),
            name: body.name.to_string(),
            file: body.file.as_deref().map(str::to_string),
            line: 0,
        });
        let result = self.result(body)?;
        let mut f = Frame::new(self, Some((body, result)), vec![None; body.names.len()]);
        let mut arrays = buffers.iter();
        let (mut types, mut params) = (Vec::new(), Vec::new());
        for (i, p) in body.params.iter().enumerate() {
            // Only a `panic` reads a text, and the CPU prints it.
            if f.m.text(&body.names[p.index()].ty) {
                continue;
            }
            let mut held = Vec::new();
            for (path, ty) in f.m.leaves(&body.names[p.index()].ty) {
                if f.m.element(&ty)?.is_some() {
                    let b = arrays.next().ok_or("an array parameter with no buffer")?;
                    held.push((path, Held::Array(*b)));
                    continue;
                }
                let s = f.m.scalar(&ty)?;
                let (to, id) = (f.m.out.held(s), f.m.out.id());
                params.push(id);
                if modified.get(i) == Some(&true) {
                    types.push(f.m.out.pointer(spv::LOCAL, to));
                    held.push((path, Held::Var(id, s)));
                    continue;
                }
                let var = f.local(s);
                types.push(to);
                f.ins(spv::STORE, &[var, id]);
                held.push((path, Held::Var(var, s)));
            }
            f.held[p.index()] = Some(match held.as_slice() {
                [(path, one)] if path.is_empty() => one.clone(),
                _ => Held::Record(held),
            });
        }
        if f.stmts(&body.stmts)? {
            match result {
                Some(_) => return Err("a path returns nothing".into()),
                None => f.ins(spv::RETURN, &[]),
            }
        }
        let ty = f.returns(result);
        let fails = f.fails;
        let id = f.close(ty, &types, &params);
        if fails {
            self.out.failing.insert(id);
        }
        self.path.pop();
        put(
            &mut self.out.names,
            spv::NAME,
            &[&[id], &text(&body.name)[..]].concat(),
        );
        self.out.emitted.push((key, id));
        Ok(id)
    }
}

/// One function while its rows are read.
struct Frame<'m, 'p, 'b> {
    m: &'m mut Emitter<'p>,
    /// The body and its result; `None` in an entry point.
    of: Option<(&'b Body, Option<Scalar>)>,
    /// Whether a check of it, or of a function it calls, may fail.
    fails: bool,
    /// What each name of the body is, once a row binds it.
    held: Vec<Option<Held>>,
    vars: Vec<u32>,
    code: Vec<u32>,
    /// Per open loop, the block after it, the block that repeats it, and whether a row leaves it.
    loops: Vec<(u32, u32, bool)>,
}

impl<'m, 'p, 'b> Frame<'m, 'p, 'b> {
    fn new(
        m: &'m mut Emitter<'p>,
        of: Option<(&'b Body, Option<Scalar>)>,
        held: Vec<Option<Held>>,
    ) -> Self {
        Frame {
            m,
            of,
            fails: false,
            held,
            vars: Vec::new(),
            code: Vec::new(),
            loops: Vec::new(),
        }
    }

    /// Writes the function into the module.
    fn close(self, result: u32, types: &[u32], params: &[u32]) -> u32 {
        let out = &mut self.m.out;
        let ty = out.ty(spv::TYPE_FUNCTION, &[&[result], types].concat());
        let (id, label) = (out.id(), out.id());
        put(&mut out.functions, spv::FUNCTION, &[result, id, 0, ty]);
        for (ty, p) in types.iter().zip(params) {
            put(&mut out.functions, spv::FUNCTION_PARAMETER, &[*ty, *p]);
        }
        put(&mut out.functions, spv::LABEL, &[label]);
        out.functions.extend(self.vars);
        out.functions.extend(self.code);
        put(&mut out.functions, spv::FUNCTION_END, &[]);
        id
    }

    fn body(&self) -> Result<(&'b Body, Option<Scalar>), String> {
        self.of.ok_or_else(|| "an entry point has no body".into())
    }

    /// The type a function that answers `result` has.
    fn returns(&mut self, result: Option<Scalar>) -> u32 {
        match result {
            Some(s) => self.m.out.held(s),
            None => self.m.out.ty(spv::TYPE_VOID, &[]),
        }
    }

    /// Whether a check of this invocation has failed.
    fn has_failed(&mut self) -> u32 {
        let (var, bool) = (self.m.out.failed(), self.m.out.held(Scalar::Bool));
        self.value(spv::LOAD, bool, &[var])
    }

    /// Leaves the function where a check failed.
    fn leave(&mut self) -> Result<(), String> {
        self.fails = true;
        match self.body()?.1 {
            Some(s) => {
                let ty = self.m.out.held(s);
                let none = self.m.out.constant(spv::CONSTANT_NULL, ty, &[]);
                self.ins(spv::RETURN_VALUE, &[none]);
            }
            None => self.ins(spv::RETURN, &[]),
        }
        Ok(())
    }

    /// Fails the check, and leaves the function.
    fn fail(&mut self) -> Result<(), String> {
        if !self.m.fails {
            return Err("a check that may fail".into());
        }
        let bool = self.m.out.held(Scalar::Bool);
        let yes = self.m.out.constant(spv::CONSTANT_TRUE, bool, &[]);
        let var = self.m.out.failed();
        self.ins(spv::STORE, &[var, yes]);
        self.leave()
    }

    /// Goes on only where `holds` does.
    fn require(&mut self, holds: u32) -> Result<(), String> {
        let (fail, pass) = (self.m.out.id(), self.m.out.id());
        self.ins(spv::SELECTION_MERGE, &[pass, 0]);
        self.ins(spv::BRANCH_CONDITIONAL, &[holds, pass, fail]);
        self.ins(spv::LABEL, &[fail]);
        self.fail()?;
        self.ins(spv::LABEL, &[pass]);
        Ok(())
    }

    /// The check a row runs, as `direct` runs it.
    fn check(&mut self, guard: &Guard) -> Result<(), String> {
        let zero = Val::Lit(Lit::Int(0));
        let holds = match guard {
            Guard::Index(base, at) => {
                let (length, plain) = self.length(base)?;
                let v = self.val(at, plain)?;
                let zero = self.val(&zero, plain)?;
                let bool = self.m.out.held(Scalar::Bool);
                let from = self.value(spv::S_GREATER_EQUAL, bool, &[v, zero]);
                let to = self.value(spv::S_LESS, bool, &[v, length]);
                self.value(spv::LOGICAL_AND, bool, &[from, to])
            }
            Guard::NonZero(v) => self.binary(BinOp::NotEq, v, &zero)?.0,
            Guard::NoOverflow(a, b, bits) => {
                let least = Val::Lit(Lit::Int(i64::MIN >> (64 - u32::from(*bits))));
                let a = self.binary(BinOp::NotEq, a, &least)?.0;
                let b = self.binary(BinOp::NotEq, b, &Val::Lit(Lit::Int(-1)))?.0;
                let bool = self.m.out.held(Scalar::Bool);
                self.value(spv::LOGICAL_OR, bool, &[a, b])
            }
            Guard::Shift(v, bits) => {
                let bits = Val::Lit(Lit::Int((*bits).into()));
                let from = self.binary(BinOp::GtEq, v, &zero)?.0;
                let to = self.binary(BinOp::Lt, v, &bits)?.0;
                let bool = self.m.out.held(Scalar::Bool);
                self.value(spv::LOGICAL_AND, bool, &[from, to])
            }
            Guard::Clause { atoms, or, .. } => {
                let mut holds = self.all(atoms)?;
                let bool = self.m.out.held(Scalar::Bool);
                let mut one = None;
                for case in or {
                    let case = self.all(case)?;
                    one = Some(match one {
                        Some(v) => self.value(spv::LOGICAL_OR, bool, &[v, case]),
                        None => case,
                    });
                }
                if let Some(one) = one {
                    holds = self.value(spv::LOGICAL_AND, bool, &[holds, one]);
                }
                holds
            }
            Guard::Span(..) | Guard::Range(..) => return Err("a run of elements".into()),
            Guard::Scalar(n, ty) => self.ruled(ty, &Val::Name(*n))?,
            Guard::Rule(_) => return Err("a record its type's `where` rule checks".into()),
        };
        self.require(holds)
    }

    /// Whether the `where` rule of the type `ty` holds of `v`: its predicate, which runs as any
    /// function of the kernel does.
    fn ruled(&mut self, ty: &str, v: &Val) -> Result<u32, String> {
        let pred = self.m.world.body_of(&vyrn_frontend::ctor::pred_name(ty));
        let args = [(Arg::Val(v.clone()), Capability::Read)];
        let holds = self.run(pred.ok_or("a `where` rule with no body")?, &[], &args)?;
        Ok(holds.ok_or("a `where` rule that answers nothing")?.0)
    }

    /// The value `rhs` makes of a type with a `where` rule from one of its base, `None` where it
    /// makes none. A row states the check of an integer named ([`Guard::Scalar`]).
    fn refines(&mut self, rhs: &Rhs) -> Result<Option<(u32, Scalar)>, String> {
        let Rhs::Call {
            callee, args, kind, ..
        } = rhs
        else {
            return Ok(None);
        };
        let types = self.m.world.ownership.proto.types();
        let (Callee::Named | Callee::Proven, [(Arg::Val(v), _)]) = (kind, args.as_slice()) else {
            return Ok(None);
        };
        if types
            .get(callee.as_str())
            .is_none_or(|d| d.predicate.is_none())
        {
            return Ok(None);
        }
        let s = self.m.scalar(&Type::Named(callee.clone().into()))?;
        let stated = vyrn_frontend::core::check::scalar_arg(rhs, types).is_some();
        if matches!(kind, Callee::Named) && !stated {
            let holds = self.ruled(callee, v)?;
            self.require(holds)?;
        }
        Ok(Some((self.val(v, s)?, s)))
    }

    /// Whether each of `atoms` holds.
    fn all(&mut self, atoms: &[Atom]) -> Result<u32, String> {
        let bool = self.m.out.held(Scalar::Bool);
        let mut all = self.m.out.constant(spv::CONSTANT_TRUE, bool, &[]);
        for a in atoms {
            let s = self.m.scalar(&a.ty)?;
            let (l, r) = (self.side(&a.l, s)?, self.side(&a.r, s)?);
            let holds = self.compared(a.op, s, l, r)?;
            all = self.value(spv::LOGICAL_AND, bool, &[all, holds]);
        }
        Ok(all)
    }

    /// One side of a clause's comparison, as a `want`.
    fn side(&mut self, side: &Side, want: Scalar) -> Result<u32, String> {
        let one = side.alone().ok_or("a `where` clause that adds")?;
        match (&one.of, one.part.as_deref()) {
            (v, None) => self.val(v, want),
            (Val::Name(n), Some(part)) if vyrn_frontend::prelude::is_length(part) => {
                let (v, s) = self.length(&Place::Name(*n))?;
                self.converted(v, s, want)
            }
            _ => Err("a `where` clause over a part of a value".into()),
        }
    }

    /// The length of the array `base`.
    fn length(&mut self, base: &Place) -> Result<(u32, Scalar), String> {
        let b = self.array(base).ok_or("a length of no `read` array")?;
        let b = self.m.out.buffers[b];
        let (index, plain) = (Scalar::Int(INDEX), Scalar::Int(Num::PLAIN));
        let v = self.slot(b.slots, b.slot, index);
        Ok((self.converted(v, index, plain)?, plain))
    }

    fn ins(&mut self, op: u16, operands: &[u32]) {
        put(&mut self.code, op, operands);
    }

    /// The value of type `ty` that `op` makes.
    fn value(&mut self, op: u16, ty: u32, operands: &[u32]) -> u32 {
        let id = self.m.out.id();
        self.ins(op, &[&[ty, id], operands].concat());
        id
    }

    /// What holds a `held` in `slot`.
    fn slot(&mut self, slots: u32, slot: u32, held: Scalar) -> u32 {
        let of = self.m.out.memory(held, held.carrier_bits());
        let ty = self.m.out.pointer(spv::STORAGE_BUFFER, of);
        let slot = self.m.out.number(INDEX, i64::from(slot));
        let at = self.value(spv::ACCESS_CHAIN, ty, &[slots, slot]);
        self.value(spv::LOAD, of, &[at])
    }

    /// The address of element `at`, an [`INDEX`], of the array block `var`.
    fn element(&mut self, var: u32, of: Scalar, at: u32) -> u32 {
        let held = self.m.out.memory(of, of.element_bits());
        let ty = self.m.out.pointer(spv::STORAGE_BUFFER, held);
        let first = self.m.out.number(INDEX, 0);
        self.value(spv::ACCESS_CHAIN, ty, &[var, first, at])
    }

    /// `v`, an [`INDEX`], as a `Bool`.
    fn truth(&mut self, v: u32) -> u32 {
        let (bool, zero) = (self.m.out.held(Scalar::Bool), self.m.out.number(INDEX, 0));
        self.value(spv::I_NOT_EQUAL, bool, &[v, zero])
    }

    /// The integer `v` at `bits`, wider or narrower, with the sign `signed` it has.
    fn resized(&mut self, v: u32, signed: bool, bits: u32) -> u32 {
        let int = self.m.out.int(bits, signed);
        let op = match signed {
            true => spv::S_CONVERT,
            false => spv::U_CONVERT,
        };
        self.value(op, int, &[v])
    }

    /// `v` as an array of `s` holds it.
    fn stored(&mut self, v: u32, s: Scalar) -> u32 {
        let v = match s {
            Scalar::Bool => {
                let (one, zero) = (self.m.out.number(INDEX, 1), self.m.out.number(INDEX, 0));
                let int = self.m.out.held(Scalar::Int(INDEX));
                self.value(spv::SELECT, int, &[v, one, zero])
            }
            Scalar::Int(_) | Scalar::Float32 => v,
        };
        match s.element_bits() == s.carrier_bits() {
            true => v,
            false => self.resized(v, s.signed(), s.element_bits()),
        }
    }

    /// The value the element `v` of an array of `s` stands for.
    fn loaded(&mut self, v: u32, s: Scalar) -> u32 {
        let v = match s.element_bits() == s.carrier_bits() {
            true => v,
            false => self.resized(v, s.signed(), s.carrier_bits()),
        };
        match s {
            Scalar::Bool => self.truth(v),
            Scalar::Int(_) | Scalar::Float32 => v,
        }
    }

    /// `v` put back in the range of `n`, as `direct` renormalizes a narrow integer.
    fn renorm(&mut self, v: u32, n: Num) -> u32 {
        if n.bits >= 32 {
            return v;
        }
        let int = self.m.out.held(Scalar::Int(n));
        if !n.signed {
            let mask = self.m.out.number(INDEX, (1 << n.bits) - 1);
            return self.value(spv::BIT_AND, int, &[v, mask]);
        }
        let by = self.m.out.number(INDEX, 32 - i64::from(n.bits));
        let up = self.value(spv::SHIFT_LEFT, int, &[v, by]);
        self.value(spv::SHIFT_RIGHT_ARITHMETIC, int, &[up, by])
    }

    /// `v` of type `from` as a `to`.
    fn converted(&mut self, mut v: u32, from: Scalar, to: Scalar) -> Result<u32, String> {
        let (f, t) = match (from, to) {
            _ if from == to => return Ok(v),
            (Scalar::Int(f), Scalar::Int(t)) => (f, t),
            (Scalar::Int(f), Scalar::Float32) => {
                let float = self.m.out.held(to);
                let op = if f.signed { spv::S_TO_F } else { spv::U_TO_F };
                return Ok(self.value(op, float, &[v]));
            }
            _ => return Err("a conversion no kernel makes".into()),
        };
        if f.wide() != t.wide() {
            v = self.resized(v, f.signed, to.carrier_bits());
        }
        if f.signed != t.signed {
            let ty = self.m.out.held(to);
            v = self.value(spv::BITCAST, ty, &[v]);
        }
        Ok(self.renorm(v, t))
    }

    /// The variable of the scalar name `n`, made where the first row names it.
    fn var(&mut self, n: Name) -> Result<(u32, Scalar), String> {
        match self.held[n.index()] {
            Some(Held::Var(v, s)) => return Ok((v, s)),
            Some(Held::Array(_)) => return Err("an array read as a scalar".into()),
            Some(Held::Record(_)) => return Err("a record read as a scalar".into()),
            None => {}
        }
        let s = self.m.scalar(&self.body()?.0.names[n.index()].ty)?;
        let id = self.local(s);
        self.held[n.index()] = Some(Held::Var(id, s));
        Ok((id, s))
    }

    /// A new variable of the function that holds an `s`.
    fn local(&mut self, s: Scalar) -> u32 {
        let held = self.m.out.held(s);
        let ty = self.m.out.pointer(spv::LOCAL, held);
        let id = self.m.out.id();
        put(&mut self.vars, spv::VARIABLE, &[ty, id, spv::LOCAL]);
        id
    }

    /// The type of `v`; a literal integer has none of its own.
    fn type_of(&self, v: &Val) -> Result<Option<Scalar>, String> {
        match v {
            Val::Name(n) => (self.m.scalar(&self.body()?.0.names[n.index()].ty)).map(Some),
            Val::Lit(Lit::Bool(_)) => Ok(Some(Scalar::Bool)),
            // No kernel holds a `Float64`.
            Val::Lit(Lit::Float(_)) => Ok(Some(Scalar::Float32)),
            Val::Lit(Lit::Int(_) | Lit::Byte(_)) => Ok(None),
            Val::Lit(_) => Err("a literal no kernel holds".into()),
        }
    }

    /// `v` as a `want`.
    fn val(&mut self, v: &Val, want: Scalar) -> Result<u32, String> {
        let lit = match v {
            Val::Name(n) => {
                let (var, s) = self.var(*n)?;
                let ty = self.m.out.held(s);
                let v = self.value(spv::LOAD, ty, &[var]);
                return self.converted(v, s, want);
            }
            Val::Lit(Lit::Bool(b)) if want == Scalar::Bool => {
                let ty = self.m.out.held(want);
                let op = match b {
                    true => spv::CONSTANT_TRUE,
                    false => spv::CONSTANT_FALSE,
                };
                return Ok(self.m.out.constant(op, ty, &[]));
            }
            Val::Lit(Lit::Float(v)) if want == Scalar::Float32 => {
                return Ok(self.m.out.float(*v as f32));
            }
            Val::Lit(Lit::Int(v)) => *v,
            Val::Lit(Lit::Byte(v)) => i64::from(*v),
            Val::Lit(_) => return Err("a literal no kernel holds".into()),
        };
        match want {
            Scalar::Int(n) => {
                let v = validate::wrap(lit, n.bits, n.signed);
                Ok(self.m.out.number(n, v))
            }
            Scalar::Float32 => Ok(self.m.out.float(lit as f32)),
            Scalar::Bool => Err("an integer literal as a `Bool`".into()),
        }
    }

    /// What `place` is, where a row bound it whole.
    fn whole(&self, place: &Place) -> Option<Held> {
        match place {
            Place::Name(n) => self.held[n.index()].clone(),
            Place::Field(base, f) => self.whole(base)?.field(f),
            _ => None,
        }
    }

    /// The array `place` names, if it names one.
    fn array(&self, place: &Place) -> Option<usize> {
        match self.whole(place) {
            Some(Held::Array(b)) => Some(b),
            _ => None,
        }
    }

    fn load(&mut self, var: u32, s: Scalar) -> u32 {
        let ty = self.m.out.held(s);
        self.value(spv::LOAD, ty, &[var])
    }

    fn read(&mut self, place: &Place) -> Result<(u32, Scalar), String> {
        match place {
            Place::Name(n) => {
                let (var, s) = self.var(*n)?;
                Ok((self.load(var, s), s))
            }
            Place::Elem(base, at) => {
                let b = self.array(base).ok_or("an element of no `read` array")?;
                let b = self.m.out.buffers[b];
                // A buffer holds less than 2^32 elements, and the index is proved inside it.
                let at = self.val(at, Scalar::Int(INDEX))?;
                Ok((self.element_at(b, at), b.element))
            }
            Place::Field(base, _) => match self.whole(place) {
                Some(Held::Var(var, s)) => Ok((self.load(var, s), s)),
                Some(_) => Err("a part of a record read as a scalar".into()),
                // An array's one field is its length.
                None => self.length(base),
            },
            Place::Global(_) => Err("a read of module state".into()),
            Place::Key(..) => Err("a read of a map".into()),
        }
    }

    /// The scalar type of an element or field a store writes.
    fn place_scalar(&self, place: &Place) -> Result<Scalar, String> {
        match (place, self.whole(place)) {
            (_, Some(Held::Var(_, s))) => Ok(s),
            (Place::Elem(base, _), None) => {
                let b = self.array(base).ok_or("a store into no array it holds")?;
                Ok(self.m.out.buffers[b].element)
            }
            _ => Err("a store into a part of a value".into()),
        }
    }

    /// Stores `v`, an `s`, in the element or field `place`.
    fn write(&mut self, place: &Place, v: u32, s: Scalar) -> Result<(), String> {
        if let Some(Held::Var(var, _)) = self.whole(place) {
            self.ins(spv::STORE, &[var, v]);
            return Ok(());
        }
        let Place::Elem(base, at) = place else {
            return Err("a store into a part of a value".into());
        };
        let b = self.written(base)?;
        let at = self.val(at, Scalar::Int(INDEX))?;
        self.store_at(b, at, v, s)
    }

    /// The array `base`, which the lanes write.
    fn written(&self, base: &Place) -> Result<Buffer, String> {
        let b = self.array(base).ok_or("a store into no array it holds")?;
        let b = self.m.out.buffers[b];
        match b.written {
            true => Ok(b),
            false => Err("a store into an array it only reads".into()),
        }
    }

    /// Element `at` of `b`.
    fn element_at(&mut self, b: Buffer, at: u32) -> u32 {
        // The turn only joins a value to a total, so it does that to what joins to nothing.
        if let (Some(op), Scalar::Int(n)) = (b.total, b.element) {
            return self.m.out.number(
                n,
                match op {
                    BinOp::BitAnd if n.signed || n.bits >= 32 => -1,
                    BinOp::BitAnd => (1 << n.bits) - 1,
                    _ => 0,
                },
            );
        }
        let from = self.element(b.var, b.element, at);
        let of = (self.m.out).memory(b.element, b.element.element_bits());
        let v = self.value(spv::LOAD, of, &[from]);
        self.loaded(v, b.element)
    }

    /// Joins `v`, an `n`, to element `at` of the total `b` by `op`, in one step no lane sees
    /// between.
    fn join_at(&mut self, b: Buffer, op: BinOp, n: Num, at: u32, v: u32) {
        let int = self.m.out.held(Scalar::Int(INDEX));
        let num = |f: &mut Self, v: i64| f.m.out.number(INDEX, v);
        let atomic = match op {
            BinOp::BitAnd => spv::ATOMIC_AND,
            BinOp::BitOr => spv::ATOMIC_OR,
            BinOp::BitXor => spv::ATOMIC_XOR,
            _ => spv::ATOMIC_I_ADD,
        };
        let (scope, relaxed) = (num(self, spv::DEVICE_SCOPE.into()), num(self, 0));
        let word = |f: &mut Self, at: u32| f.element(b.var, Scalar::Int(INDEX), at);
        let bits = i64::from(n.bits);
        if n.wide() {
            // Two words, each joined alone: no lane reads the total, so only the last value
            // counts. The low word's sum tells what it carries to the high one.
            let (one, by) = (num(self, 1), self.m.out.number(n, 32));
            let low = self.value(spv::SHIFT_LEFT, int, &[at, one]);
            let high = self.value(spv::BIT_OR, int, &[low, one]);
            let lo = self.resized(v, false, 32);
            let held = self.m.out.held(Scalar::Int(n));
            let up = self.value(spv::SHIFT_RIGHT_LOGICAL, held, &[v, by]);
            let mut hi = self.resized(up, false, 32);
            let to = word(self, low);
            let was = self.value(atomic, int, &[to, scope, relaxed, lo]);
            if atomic == spv::ATOMIC_I_ADD {
                let (bool, zero) = (self.m.out.held(Scalar::Bool), num(self, 0));
                let sum = self.value(spv::I_ADD, int, &[was, lo]);
                let over = self.value(spv::U_LESS, bool, &[sum, lo]);
                let carry = self.value(spv::SELECT, int, &[over, one, zero]);
                hi = self.value(spv::I_ADD, int, &[hi, carry]);
            }
            let to = word(self, high);
            self.value(atomic, int, &[to, scope, relaxed, hi]);
            return;
        }
        let v = match n.signed {
            true => self.value(spv::BITCAST, int, &[v]),
            false => v,
        };
        if bits == 32 {
            let to = word(self, at);
            self.value(atomic, int, &[to, scope, relaxed, v]);
            return;
        }
        // One of the elements in a word.
        let (per, mask) = (num(self, 32 / bits - 1), num(self, (1 << bits) - 1));
        let by = num(self, i64::from((32 / n.bits).trailing_zeros()));
        let wide = num(self, i64::from(n.bits.trailing_zeros()));
        let place = self.value(spv::SHIFT_RIGHT_LOGICAL, int, &[at, by]);
        let nth = self.value(spv::BIT_AND, int, &[at, per]);
        let shift = self.value(spv::SHIFT_LEFT, int, &[nth, wide]);
        let to = word(self, place);
        let own = self.value(spv::SHIFT_LEFT, int, &[mask, shift]);
        let rest = self.value(spv::BIT_NOT, int, &[own]);
        if atomic != spv::ATOMIC_I_ADD {
            let v = self.value(spv::BIT_AND, int, &[v, mask]);
            let mut v = self.value(spv::SHIFT_LEFT, int, &[v, shift]);
            if atomic == spv::ATOMIC_AND {
                v = self.value(spv::BIT_OR, int, &[v, rest]);
            }
            self.value(atomic, int, &[to, scope, relaxed, v]);
            return;
        }
        // A sum may carry into the next element, so the word is replaced, if no lane did
        // since it was read.
        let up = self.value(spv::SHIFT_LEFT, int, &[v, shift]);
        let (head, again, end) = (self.m.out.id(), self.m.out.id(), self.m.out.id());
        self.ins(spv::BRANCH, &[head]);
        self.ins(spv::LABEL, &[head]);
        let was = self.value(spv::ATOMIC_LOAD, int, &[to, scope, relaxed]);
        let sum = self.value(spv::I_ADD, int, &[was, up]);
        let sum = self.value(spv::BIT_AND, int, &[sum, own]);
        let kept = self.value(spv::BIT_AND, int, &[was, rest]);
        let new = self.value(spv::BIT_OR, int, &[kept, sum]);
        let args = [to, scope, relaxed, relaxed, new, was];
        let met = self.value(spv::ATOMIC_COMPARE_EXCHANGE, int, &args);
        let bool = self.m.out.held(Scalar::Bool);
        let done = self.value(spv::I_EQUAL, bool, &[met, was]);
        self.ins(spv::LOOP_MERGE, &[end, again, 0]);
        self.ins(spv::BRANCH_CONDITIONAL, &[done, end, again]);
        self.ins(spv::LABEL, &[again]);
        self.ins(spv::BRANCH, &[head]);
        self.ins(spv::LABEL, &[end]);
    }

    /// Stores `v`, an `s`, as element `at` of `b`.
    fn store_at(&mut self, b: Buffer, at: u32, v: u32, s: Scalar) -> Result<(), String> {
        let v = self.converted(v, s, b.element)?;
        if let (Some(op), Scalar::Int(n)) = (b.total, b.element) {
            self.join_at(b, op, n, at, v);
            return Ok(());
        }
        let v = self.stored(v, b.element);
        let to = self.element(b.var, b.element, at);
        self.ins(spv::STORE, &[to, v]);
        Ok(())
    }

    fn rhs(&mut self, rhs: &Rhs) -> Result<(u32, Scalar), String> {
        match rhs {
            Rhs::Val(v) => {
                let s = self.type_of(v)?.unwrap_or(Scalar::Int(Num::PLAIN));
                Ok((self.val(v, s)?, s))
            }
            Rhs::Read(p) => self.read(p),
            Rhs::Prim(Op::Un(op), vs, _) if vs.len() == 1 => self.unary(*op, &vs[0]),
            Rhs::Prim(Op::Bin(op), vs, _) if vs.len() == 2 => self.binary(*op, &vs[0], &vs[1]),
            Rhs::Prim(Op::Conv(to), vs, _) if vs.len() == 1 => {
                let to = self.m.scalar(to)?;
                Ok((self.val(&vs[0], to)?, to))
            }
            Rhs::Call { .. } => self
                .call(rhs)?
                .ok_or_else(|| "a call that answers nothing".into()),
            Rhs::Prim(..) | Rhs::Take(_) | Rhs::Make(..) => Err("a value no kernel makes".into()),
        }
    }

    /// The value a call answers, `None` where it answers nothing.
    fn call(&mut self, rhs: &Rhs) -> Result<Option<(u32, Scalar)>, String> {
        if let Some(made) = self.refines(rhs)? {
            return Ok(Some(made));
        }
        let Rhs::Call {
            callee,
            kind,
            args,
            solved,
            targets,
            ..
        } = rhs
        else {
            return Err("no call".into());
        };
        if let (vyrn_lower::core::COPY, [(arg, _)]) = (callee.as_str(), args.as_slice()) {
            return self.copied(arg).map(Some);
        }
        if let Some(Spec::Away(op)) = vyrn_frontend::prelude::intrinsic_op(callee).map(|o| &o.spec)
        {
            return self.on_device(*op, callee, args).map(Some);
        }
        let world = self.m.world;
        let body = match (kind, Target::called(callee, targets)) {
            (Callee::Bound, Some(t)) => target_body(world, t),
            (Callee::Bound, None) => world.body_of(callee).map(Cow::Borrowed),
            (Callee::Fn(id), _) => {
                let f = &self.m.program.functions[id.index()];
                let args = f.type_params.iter().map(|p| {
                    let solved = solved.iter().find(|(n, _)| *n == p.name);
                    solved.map(|(_, b)| b.clone())
                });
                let args = args.collect::<Option<Vec<_>>>();
                match args.as_deref() {
                    Some([]) => world.body_at(*id),
                    Some(args) => world.body_of(&vyrn_lower::spell(&f.name, args)),
                    None => None,
                }
                .map(Cow::Borrowed)
            }
            _ => return Err(format!("a call to `{callee}`")),
        };
        let body = body.ok_or("a call to a function with no body")?;
        if targets.is_empty() || matches!(kind, Callee::Bound) {
            if let (Some(id), Some(Target::Lambda(_, _, Type::Fn(_, ret), _))) =
                (body.id, targets.first())
            {
                self.m.returns.insert(id, (**ret).clone());
            }
            return self.run(&body, targets, args);
        }
        let unknown = "a call that passes on a function the compiler does not know";
        let types = body.params.iter().map(|n| &body.names[n.index()].ty);
        let args = vyrn_lower::core::in_order(types, targets, args).ok_or(unknown)?;
        let takes = |n: &Name| matches!(body.names[n.index()].ty, Type::Fn(..));
        let taken = body.params.iter().copied().filter(takes);
        let bound: Vec<_> = taken.zip(targets.iter().cloned()).collect();
        let body = vyrn_lower::core::specialize(&body, &bound).ok_or(unknown)?;
        self.run(&body, targets, &args)
    }

    /// What an operation on an array a device holds answers in a lane, where each array is.
    fn on_device(
        &mut self,
        op: Away,
        callee: &str,
        args: &[(Arg, Capability)],
    ) -> Result<(u32, Scalar), String> {
        match (op, args) {
            (Away::Home, _) => {
                let bool = self.m.out.held(Scalar::Bool);
                let yes = self.m.out.constant(spv::CONSTANT_TRUE, bool, &[]);
                Ok((yes, Scalar::Bool))
            }
            (Away::Count, [(Arg::Val(Val::Name(n)), _)]) => self.length(&Place::Name(*n)),
            (Away::Count, [(Arg::Place(p), _)]) => self.length(p),
            _ => Err(format!("a call to `{callee}`")),
        }
    }

    /// The value a copy of `arg` is: a kernel holds each value by itself.
    fn copied(&mut self, arg: &Arg) -> Result<(u32, Scalar), String> {
        match arg {
            Arg::Val(v) => {
                let s = self.type_of(v)?.ok_or("a copy of an untyped value")?;
                Ok((self.val(v, s)?, s))
            }
            Arg::Place(p) => self.read(p),
        }
    }

    /// The value `body` answers for `args`, `None` where it answers nothing.
    fn run(
        &mut self,
        body: &Body,
        targets: &[Target],
        args: &[(Arg, Capability)],
    ) -> Result<Option<(u32, Scalar)>, String> {
        let (mut buffers, mut values, mut through) = (Vec::new(), Vec::new(), Vec::new());
        let modified: Vec<bool> = (args.iter())
            .map(|(_, c)| *c == Capability::Modify)
            .collect();
        for ((arg, c), p) in args.iter().zip(&body.params) {
            let ty = &body.names[p.index()].ty;
            if self.m.text(ty) {
                continue;
            }
            let whole = match arg {
                Arg::Val(Val::Name(n)) => self.whole(&Place::Name(*n)),
                Arg::Val(_) => None,
                Arg::Place(p) => self.whole(p),
            };
            match &whole {
                Some(Held::Array(b)) => {
                    buffers.push(*b);
                    continue;
                }
                Some(Held::Record(leaves)) => {
                    for (_, leaf) in leaves {
                        match leaf {
                            Held::Array(b) => buffers.push(*b),
                            Held::Var(var, _) if *c == Capability::Modify => values.push(*var),
                            Held::Var(var, s) => values.push(self.load(*var, *s)),
                            Held::Record(_) => return Err("a record in a leaf".into()),
                        }
                    }
                    continue;
                }
                Some(Held::Var(..)) | None => {}
            }
            let want = self.m.scalar(ty)?;
            if *c == Capability::Modify {
                let place = match arg {
                    Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) => {
                        values.push(self.var(*n)?.0);
                        continue;
                    }
                    Arg::Place(p) => p,
                    Arg::Val(_) => return Err("a call that modifies no place".into()),
                };
                if let Some(Held::Var(var, _)) = whole {
                    values.push(var);
                    continue;
                }
                // A call takes a variable of the function, so an element goes through one.
                let Place::Elem(base, at) = place else {
                    return Err("a call that modifies a part of a value".into());
                };
                let at = self.val(at, Scalar::Int(INDEX))?;
                let b = self.written(base)?;
                let v = self.element_at(b, at);
                let v = self.converted(v, b.element, want)?;
                let var = self.local(want);
                self.ins(spv::STORE, &[var, v]);
                values.push(var);
                through.push((b, at, var, want));
                continue;
            }
            values.push(match arg {
                Arg::Val(v) => self.val(v, want)?,
                Arg::Place(p) => {
                    let (v, s) = self.read(p)?;
                    self.converted(v, s, want)?
                }
            });
        }
        let callee = self.m.function(body, targets, &buffers, &modified)?;
        let result = self.m.result(body)?;
        let ty = self.returns(result);
        let v = self.value(spv::FUNCTION_CALL, ty, &[&[callee], &values[..]].concat());
        if self.m.out.failing.contains(&callee) {
            let (fail, pass) = (self.m.out.id(), self.m.out.id());
            let failed = self.has_failed();
            self.ins(spv::SELECTION_MERGE, &[pass, 0]);
            self.ins(spv::BRANCH_CONDITIONAL, &[failed, fail, pass]);
            self.ins(spv::LABEL, &[fail]);
            self.leave()?;
            self.ins(spv::LABEL, &[pass]);
        }
        for (b, at, var, s) in through {
            let v = self.load(var, s);
            self.store_at(b, at, v, s)?;
        }
        Ok(result.map(|s| (v, s)))
    }

    fn unary(&mut self, op: UnOp, v: &Val) -> Result<(u32, Scalar), String> {
        let s = self.type_of(v)?.unwrap_or(Scalar::Int(Num::PLAIN));
        let v = self.val(v, s)?;
        let ty = self.m.out.held(s);
        let v = match (op, s) {
            (UnOp::Not, Scalar::Bool) => self.value(spv::LOGICAL_NOT, ty, &[v]),
            (UnOp::Neg, Scalar::Int(_)) => {
                let zero = self.val(&Val::Lit(Lit::Int(0)), s)?;
                self.value(spv::I_SUB, ty, &[zero, v])
            }
            (UnOp::BitNot, Scalar::Int(_)) => self.value(spv::BIT_NOT, ty, &[v]),
            (UnOp::Neg, Scalar::Float32) => self.value(spv::F_NEGATE, ty, &[v]),
            _ => return Err(format!("`{op:?}` on its operand")),
        };
        Ok(match s {
            Scalar::Int(n) => (self.renorm(v, n), s),
            Scalar::Bool | Scalar::Float32 => (v, s),
        })
    }

    /// The width `l op r` runs at, as `direct` picks it: a plain `Int` on the left takes the
    /// width of a sized name on the right.
    fn width(&self, l: &Val, r: &Val) -> Result<Scalar, String> {
        let plain = Scalar::Int(Num::PLAIN);
        let left = self.type_of(l)?.unwrap_or(plain);
        Ok(match self.type_of(r)? {
            Some(right) if left == plain => right,
            _ => left,
        })
    }

    fn binary(&mut self, op: BinOp, l: &Val, r: &Val) -> Result<(u32, Scalar), String> {
        let s = self.width(l, r)?;
        let (a, b) = (self.val(l, s)?, self.val(r, s)?);
        if op.compare().is_some() {
            return Ok((self.compared(op, s, a, b)?, Scalar::Bool));
        }
        let ty = self.m.out.held(s);
        let bool = self.m.out.held(Scalar::Bool);
        let n = match s {
            Scalar::Int(n) => n,
            Scalar::Float32 => return self.float_binary(op, a, b),
            Scalar::Bool => {
                let v = match op {
                    BinOp::And => self.value(spv::LOGICAL_AND, bool, &[a, b]),
                    BinOp::Or => self.value(spv::LOGICAL_OR, bool, &[a, b]),
                    BinOp::Implies => {
                        let not = self.value(spv::LOGICAL_NOT, bool, &[a]);
                        self.value(spv::LOGICAL_OR, bool, &[not, b])
                    }
                    _ => return Err(format!("`{op:?}` on `Bool`")),
                };
                return Ok((v, s));
            }
        };
        let pick = |signed, unsigned| if n.signed { signed } else { unsigned };
        let ins = match op {
            BinOp::Add => spv::I_ADD,
            BinOp::Sub => spv::I_SUB,
            BinOp::Mul => spv::I_MUL,
            BinOp::Div => pick(spv::S_DIV, spv::U_DIV),
            BinOp::Rem if n.signed => return Ok((self.signed_rem(a, b, n), s)),
            BinOp::Rem => spv::U_MOD,
            BinOp::BitAnd => spv::BIT_AND,
            BinOp::BitOr => spv::BIT_OR,
            BinOp::BitXor => spv::BIT_XOR,
            BinOp::Shl => spv::SHIFT_LEFT,
            BinOp::Shr => pick(spv::SHIFT_RIGHT_ARITHMETIC, spv::SHIFT_RIGHT_LOGICAL),
            _ => return Err(format!("`{op:?}` on an integer")),
        };
        let v = self.value(ins, ty, &[a, b]);
        Ok((self.renorm(v, n), s))
    }

    /// The comparison `a op b` of two values of `s`.
    fn compared(&mut self, op: BinOp, s: Scalar, a: u32, b: u32) -> Result<u32, String> {
        let pick = |signed, unsigned| if s.signed() { signed } else { unsigned };
        let ins = match (s, op) {
            (Scalar::Float32, _) => return self.float_order(op, a, b),
            (Scalar::Bool, BinOp::Eq) => spv::LOGICAL_EQUAL,
            (Scalar::Bool, BinOp::NotEq) => spv::LOGICAL_NOT_EQUAL,
            (Scalar::Int(_), BinOp::Eq) => spv::I_EQUAL,
            (Scalar::Int(_), BinOp::NotEq) => spv::I_NOT_EQUAL,
            (Scalar::Int(_), BinOp::Lt) => pick(spv::S_LESS, spv::U_LESS),
            (Scalar::Int(_), BinOp::LtEq) => pick(spv::S_LESS_EQUAL, spv::U_LESS_EQUAL),
            (Scalar::Int(_), BinOp::Gt) => pick(spv::S_GREATER, spv::U_GREATER),
            (Scalar::Int(_), BinOp::GtEq) => pick(spv::S_GREATER_EQUAL, spv::U_GREATER_EQUAL),
            _ => return Err(format!("`{op:?}` on its operands")),
        };
        let bool = self.m.out.held(Scalar::Bool);
        Ok(self.value(ins, bool, &[a, b]))
    }

    /// `a op b` on `Float32`: the operations `vyrn_lower::verdict` admits, each rounded alone.
    fn float_binary(&mut self, op: BinOp, a: u32, b: u32) -> Result<(u32, Scalar), String> {
        let ins = match op {
            BinOp::Add => spv::F_ADD,
            BinOp::Sub => spv::F_SUB,
            BinOp::Mul => spv::F_MUL,
            BinOp::Div => {
                return Err("a division of `Float32`, which a GPU rounds in its own way".into())
            }
            _ => return Err(format!("`{op:?}` on a `Float32`")),
        };
        let ty = self.m.out.held(Scalar::Float32);
        let v = self.value(ins, ty, &[a, b]);
        self.m.out.decorate(v, &[spv::NO_CONTRACTION]);
        Ok((v, Scalar::Float32))
    }

    /// `a op b` over the bits: a device may take a subnormal operand of a float comparison as
    /// zero. A magnitude with its sign orders as the float does, and one past infinity's is NaN.
    fn float_order(&mut self, op: BinOp, a: u32, b: u32) -> Result<u32, String> {
        let ins = match op {
            BinOp::Eq | BinOp::NotEq => spv::I_EQUAL,
            BinOp::Lt => spv::S_LESS,
            BinOp::LtEq => spv::S_LESS_EQUAL,
            BinOp::Gt => spv::S_GREATER,
            BinOp::GtEq => spv::S_GREATER_EQUAL,
            _ => return Err(format!("`{op:?}` on a `Float32`")),
        };
        let bits = Num {
            signed: true,
            ..INDEX
        };
        let (int, bool) = (
            self.m.out.held(Scalar::Int(bits)),
            self.m.out.held(Scalar::Bool),
        );
        let top = self.m.out.number(bits, 31);
        let rest = self.m.out.number(bits, i32::MAX.into());
        let infinity = self.m.out.number(bits, f32::INFINITY.to_bits().into());
        let mut ordered = |v| {
            let word = self.value(spv::BITCAST, int, &[v]);
            let magnitude = self.value(spv::BIT_AND, int, &[word, rest]);
            let sign = self.value(spv::SHIFT_RIGHT_ARITHMETIC, int, &[word, top]);
            let flipped = self.value(spv::BIT_XOR, int, &[magnitude, sign]);
            let order = self.value(spv::I_SUB, int, &[flipped, sign]);
            (
                order,
                self.value(spv::S_LESS_EQUAL, bool, &[magnitude, infinity]),
            )
        };
        let ((a, number_a), (b, number_b)) = (ordered(a), ordered(b));
        let holds = self.value(ins, bool, &[a, b]);
        let numbers = self.value(spv::LOGICAL_AND, bool, &[number_a, number_b]);
        let v = self.value(spv::LOGICAL_AND, bool, &[holds, numbers]);
        Ok(match op {
            BinOp::NotEq => self.value(spv::LOGICAL_NOT, bool, &[v]),
            _ => v,
        })
    }

    /// `a % b` with the sign of `a`, over the magnitudes: Vulkan leaves `OpSRem` undefined where
    /// an operand is negative.
    fn signed_rem(&mut self, a: u32, b: u32, n: Num) -> u32 {
        let ty = self.m.out.held(Scalar::Int(n));
        let magnitudes = Num { signed: false, ..n };
        let unsigned = self.m.out.held(Scalar::Int(magnitudes));
        let top = self.m.out.number(INDEX, if n.wide() { 63 } else { 31 });
        let sign = |f: &mut Self, v| f.value(spv::SHIFT_RIGHT_ARITHMETIC, ty, &[v, top]);
        // `(v ^ m) - m` negates `v` where the mask `m` is all ones.
        let flip = |f: &mut Self, v, m| {
            let v = f.value(spv::BIT_XOR, ty, &[v, m]);
            f.value(spv::I_SUB, ty, &[v, m])
        };
        let (of, by) = (sign(self, a), sign(self, b));
        let (a, b) = (flip(self, a, of), flip(self, b, by));
        let a = self.value(spv::BITCAST, unsigned, &[a]);
        let b = self.value(spv::BITCAST, unsigned, &[b]);
        let v = self.value(spv::U_MOD, unsigned, &[a, b]);
        let v = self.value(spv::BITCAST, ty, &[v]);
        flip(self, v, of)
    }

    /// Emits `ss` and returns whether control leaves their end.
    fn stmts(&mut self, ss: &'b [St]) -> Result<bool, String> {
        for s in ss {
            if !self.stmt(s)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn stmt(&mut self, s: &'b St) -> Result<bool, String> {
        if let (Some(at), Some(line)) = (self.m.path.last_mut(), line_of(s, self.of)) {
            at.line = line;
        }
        match s {
            St::Let(n, rhs) => {
                let borrowed = match rhs {
                    Rhs::Val(Val::Name(from)) => self.whole(&Place::Name(*from)),
                    Rhs::Read(p) => self.whole(p),
                    _ => None,
                };
                if let Some(whole @ (Held::Array(_) | Held::Record(_))) = borrowed {
                    self.held[n.index()] = Some(whole);
                    return Ok(true);
                }
                let (v, from) = self.rhs(rhs)?;
                let (var, to) = self.var(*n)?;
                let v = self.converted(v, from, to)?;
                self.ins(spv::STORE, &[var, v]);
            }
            St::Store {
                place: Place::Name(n),
                value,
                ..
            } => {
                let (var, s) = self.var(*n)?;
                let v = self.val(value, s)?;
                self.ins(spv::STORE, &[var, v]);
            }
            St::Store { place, value, .. } => {
                let s = self.place_scalar(place)?;
                let v = self.val(value, s)?;
                self.write(place, v, s)?;
            }
            St::Check(c) if c.runs() => self.check(&c.guard)?,
            // A kernel's names own no heap.
            St::Drop(..) | St::Row { .. } | St::Check(_) => {}
            // The trap after it fails the lane, and the CPU prints the message.
            St::Do {
                rhs: Rhs::Call { callee, .. },
                ..
            } if vyrn_frontend::ast::is_panic(callee) || lanes::claims(callee) => {}
            St::Do { rhs, .. } => {
                if !self.m.erased.erases(self.m.world, s) {
                    match rhs {
                        Rhs::Call { .. } => _ = self.call(rhs)?,
                        rhs => _ = self.rhs(rhs)?,
                    }
                }
            }
            St::Block { body, .. } => return self.stmts(body),
            St::If {
                cond, then, els, ..
            } => {
                let cond = self.val(cond, Scalar::Bool)?;
                let (yes, no, end) = (self.m.out.id(), self.m.out.id(), self.m.out.id());
                self.ins(spv::SELECTION_MERGE, &[end, 0]);
                self.ins(spv::BRANCH_CONDITIONAL, &[cond, yes, no]);
                let mut goes = false;
                for (label, arm) in [(yes, then), (no, els)] {
                    self.ins(spv::LABEL, &[label]);
                    if self.stmts(arm)? {
                        self.ins(spv::BRANCH, &[end]);
                        goes = true;
                    }
                }
                return Ok(self.join(end, goes));
            }
            St::Loop { body, .. } => {
                let (head, first) = (self.m.out.id(), self.m.out.id());
                let (again, end) = (self.m.out.id(), self.m.out.id());
                self.ins(spv::BRANCH, &[head]);
                self.ins(spv::LABEL, &[head]);
                self.ins(spv::LOOP_MERGE, &[end, again, 0]);
                self.ins(spv::BRANCH, &[first]);
                self.ins(spv::LABEL, &[first]);
                self.loops.push((end, again, false));
                if self.stmts(body)? {
                    self.ins(spv::BRANCH, &[again]);
                }
                let left = self.loops.pop().is_some_and(|l| l.2);
                self.ins(spv::LABEL, &[again]);
                self.ins(spv::BRANCH, &[head]);
                return Ok(self.join(end, left));
            }
            St::Break { .. } => {
                let l = self.loops.last_mut().ok_or("a `break` outside a loop")?;
                l.2 = true;
                let to = l.0;
                self.ins(spv::BRANCH, &[to]);
                return Ok(false);
            }
            St::Continue { .. } => {
                let to = self.loops.last().ok_or("a `continue` outside a loop")?.1;
                self.ins(spv::BRANCH, &[to]);
                return Ok(false);
            }
            St::Return { value: Some(v), .. } => {
                let result = self.body()?.1.ok_or("a value nothing returns")?;
                let v = self.val(v, result)?;
                self.ins(spv::RETURN_VALUE, &[v]);
                return Ok(false);
            }
            St::Return { value: None, .. } => {
                self.ins(spv::RETURN, &[]);
                return Ok(false);
            }
            St::Switch { .. } => return Err("a `match`".into()),
            St::Trap => {
                self.fail()?;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Opens the block `end` where a construct's paths meet; `goes` says whether one does.
    fn join(&mut self, end: u32, goes: bool) -> bool {
        self.ins(spv::LABEL, &[end]);
        if !goes {
            self.ins(spv::UNREACHABLE, &[]);
        }
        goes
    }
}

/// The source line of the row `s` of the body `of` has; `None` for a row without one.
fn line_of(s: &St, of: Option<(&Body, Option<Scalar>)>) -> Option<usize> {
    verdict::line_of(s, of?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host's C states each number a module is written by a second time.
    #[test]
    fn the_host_reads_the_numbers_a_module_is_written_by() {
        let stated = |name: &str| {
            (include_str!("gpu.h").lines())
                .find_map(|l| {
                    l.strip_prefix("#define ")?
                        .strip_prefix(name)?
                        .strip_prefix(' ')
                })
                .unwrap_or_else(|| panic!("gpu.h defines no `{name}`"))
        };
        assert_eq!(stated("VYRN_ENTRY"), format!("{ENTRY:?}"));
        assert_eq!(stated("VYRN_NATIVE"), format!("{NATIVE:?}"));
        assert_eq!(stated("VYRN_ROW"), format!("{ROW}u"));
        let controls = ["VYRN_DENORM_PRESERVE", "VYRN_ROUND_RTE", "VYRN_SIGNED_ZERO"];
        for (name, (capability, mode)) in controls.iter().zip(FLOAT_CONTROLS) {
            assert_eq!(stated(name), capability.to_string(), "{name}");
            assert_eq!(stated(&format!("{name}_MODE")), mode.to_string(), "{name}");
        }
    }
}
