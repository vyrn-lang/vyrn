//! `vyrn build --target spirv`: the module validates, and each kernel of
//! `tests/spirv/kernels.vyrn` gives on every Vulkan device of this machine what `vyrn run` gives.
//!
//! The inputs come from each kernel's signature: arrays of 0, 1 and 100 elements, and scalars and
//! first lanes at the edges of their type, so the lanes also wrap. A new kernel in the file is
//! tested with no line here. Ignored, because it needs `spirv-val` and a Vulkan driver: run it with
//! `cargo test --release -p vyrn-cli --test spirv -- --ignored --nocapture`. Mesa's `lavapipe`
//! is a driver that needs no GPU (`scripts/ci/spirv.sh`).

mod common;
#[path = "spirv/vulkan.rs"]
mod vulkan;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;

const KERNELS: &str = include_str!("spirv/kernels.vyrn");

/// Not a multiple of the group size, so the last group has lanes that store nothing.
const LANES: usize = 130;

/// What a lane that stores nothing leaves.
const UNWRITTEN: u8 = 0xAA;

/// A scalar type: its name, its bits in an array and its sign.
#[derive(Clone, Copy)]
struct Scalar {
    name: &'static str,
    bits: u32,
    signed: bool,
}

const SCALARS: &[Scalar] = &[
    scalar("Bool", 8, false),
    scalar("Int8", 8, true),
    scalar("Int16", 16, true),
    scalar("Int32", 32, true),
    scalar("Int64", 64, true),
    scalar("UInt8", 8, false),
    scalar("UInt16", 16, false),
    scalar("UInt32", 32, false),
    scalar("UInt64", 64, false),
];

const fn scalar(name: &'static str, bits: u32, signed: bool) -> Scalar {
    Scalar { name, bits, signed }
}

impl Scalar {
    fn named(name: &str) -> Scalar {
        *(SCALARS.iter().find(|s| s.name == name)).unwrap_or_else(|| panic!("a type `{name}`"))
    }

    fn is_bool(self) -> bool {
        self.name == "Bool"
    }

    /// The value the low bits of `v` spell.
    fn wrap(self, v: i128) -> i128 {
        if self.is_bool() {
            return v & 1;
        }
        let v = v & ((1 << self.bits) - 1);
        match self.signed && v >> (self.bits - 1) == 1 {
            true => v - (1 << self.bits),
            false => v,
        }
    }

    /// The `i`th input: the edges of the type, then values spread over it.
    fn input(self, i: usize) -> i128 {
        let min = if self.signed {
            -(1i128 << (self.bits - 1))
        } else {
            0
        };
        let edges = [0, 1, -1, min, min - 1, 3, min - 65, -65];
        let spread = |i: usize| (i as i128).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 7;
        self.wrap(edges.get(i).copied().unwrap_or_else(|| spread(i)))
    }

    /// `v` as an expression of this type. No literal spells the least `Int64` or an unsigned
    /// value past the greatest.
    fn spelled(self, v: i128) -> String {
        if self.is_bool() {
            return (v == 1).to_string();
        }
        let v = v as i64;
        match v == i64::MIN {
            true => format!("{}({} - 1)", self.name, v + 1),
            false => format!("{}({v})", self.name),
        }
    }

    fn bytes(self, v: i128) -> Vec<u8> {
        v.to_le_bytes()[..self.bits as usize / 8].to_vec()
    }

    fn parse(self, line: &str) -> i128 {
        match line {
            "true" => 1,
            "false" => 0,
            _ => line
                .parse()
                .unwrap_or_else(|_| panic!("a number, not `{line}`")),
        }
    }
}

/// A function of the kernels' file: its name, its parameters and whether each is an array, and
/// its result.
struct Signature {
    name: String,
    params: Vec<(Scalar, bool)>,
    result: Scalar,
}

fn signature(line: &str) -> Option<Signature> {
    let (name, rest) = line.strip_prefix("fn ")?.split_once('(')?;
    let (params, result) = rest.split_once(") -> ")?;
    let params = params.split(", ").map(|p| {
        let ty = p.split_once(": ").expect("a typed parameter").1;
        match ty.strip_prefix("read Array<") {
            Some(e) => (Scalar::named(e.trim_end_matches('>')), true),
            None => (Scalar::named(ty), false),
        }
    });
    Some(Signature {
        name: name.into(),
        params: params.collect(),
        result: Scalar::named(result.trim_end_matches(" {")),
    })
}

/// One dispatch: a kernel and its arguments, the last being the first lane.
struct Case {
    of: Signature,
    args: Vec<Vec<i128>>,
}

impl Case {
    fn new(of: Signature, turn: usize) -> Case {
        let args = (of.params.iter().enumerate())
            .map(|(at, (s, array))| match array {
                // Two arrays of one call differ in every third turn only.
                true => {
                    let from = if turn % 3 == 0 { at } else { 0 };
                    let n = [100, 1, 0][turn % 3];
                    (from..from + n).map(|i| s.input(i)).collect()
                }
                false => vec![s.input(turn + 2 * at)],
            })
            .collect();
        Case { of, args }
    }

    /// A function that prints the result of each lane.
    fn source(&self, at: usize) -> String {
        let (mut lets, mut args) = (String::new(), Vec::new());
        let last = self.args.len() - 1;
        for (i, ((s, array), v)) in self.of.params.iter().zip(&self.args).enumerate() {
            let v: Vec<String> = v.iter().map(|v| s.spelled(*v)).collect();
            if *array {
                lets += &format!("    let a{i}: Array<{}> = [{}]\n", s.name, v.join(", "));
                args.push(format!("a{i}"));
            } else if i == last {
                lets += &format!("    let first = {}\n", v[0]);
                args.push(format!("first + {}(i)", s.name));
            } else {
                args.push(v[0].clone());
            }
        }
        format!(
            "fn case{at}() {{\n{lets}    let mut i = 0\n    while i < {LANES} {{\n        \
             print(\"\\{{{}({})}}\")\n        i = i + 1\n    }}\n}}\n",
            self.of.name,
            args.join(", ")
        )
    }

    /// The buffers the module's host contract asks for.
    fn buffers(&self) -> Vec<Vec<u8>> {
        let size = LANES.next_multiple_of(vyrn_codegen::spirv::GROUP as usize);
        let results = vec![UNWRITTEN; size * self.of.result.bits as usize / 8];
        let (mut slots, mut out) = (Vec::new(), vec![Vec::new(), results]);
        for ((s, array), v) in self.of.params.iter().zip(&self.args) {
            let slot = match array {
                true => {
                    out.push(v.iter().flat_map(|v| s.bytes(*v)).collect());
                    v.len() as i128
                }
                false => v[0],
            };
            slots.extend(&slot.to_le_bytes()[..8]);
        }
        slots.extend((LANES as u64).to_le_bytes());
        out[0] = slots;
        out
    }
}

/// Builds `src` as SPIR-V and returns the file and what the build printed.
fn build(dir: &Path, src: &str) -> (PathBuf, std::process::Output) {
    let (file, spv) = (dir.join("kernels.vyrn"), dir.join("kernels.spv"));
    std::fs::write(&file, src).unwrap();
    let out = (vyrn().args(["build", "--target", "spirv", "-o"]))
        .args([&spv, &file])
        .output()
        .expect("vyrn build");
    (spv, out)
}

#[test]
#[ignore = "needs spirv-val and a Vulkan driver (scripts/ci/spirv.sh)"]
fn each_kernel_gives_on_every_device_what_the_cpu_gives() {
    let dir = scratch("spirv-kernels");
    let signatures = || KERNELS.lines().filter_map(signature);
    let laned = |s: &Signature| !s.params.last().unwrap().1;
    let mut cases = Vec::new();
    for turn in 0..6 {
        cases.extend(signatures().filter(laned).map(|s| Case::new(s, turn)));
    }
    let mut src = format!("import {{ print }} from \"std/io\"\n{KERNELS}");
    for (at, c) in cases.iter().enumerate() {
        src += &c.source(at);
    }
    let calls: String = (0..cases.len())
        .map(|i| format!("    case{i}()\n"))
        .collect();
    src += &format!("fn main() -> Int64 {{\n{calls}    return 0\n}}\n");

    let (spv, out) = build(&dir, &src);
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let names: Vec<String> = signatures().filter(laned).map(|s| s.name).collect();
    assert_eq!(said.split_once(".spv: ").unwrap().1, names.join(", "));

    let val = Command::new("spirv-val")
        .args(["--target-env", "vulkan1.2"])
        .arg(&spv)
        .output();
    match val {
        Ok(v) => assert!(v.status.success(), "{}", String::from_utf8_lossy(&v.stdout)),
        Err(_) => _ = require_tools("spirv-val", "PATH", None),
    }

    let run = vyrn()
        .arg("run")
        .arg(dir.join("kernels.vyrn"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let printed = String::from_utf8(run.stdout).unwrap();
    let cpu: Vec<&str> = printed.lines().collect();
    assert_eq!(cpu.len(), cases.len() * LANES);

    let words: Vec<u32> = (std::fs::read(&spv).unwrap().chunks_exact(4))
        .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
        .collect();
    let vulkan = vulkan::Vulkan::load().expect("a Vulkan loader");
    let mut ran = 0;
    for gpu in vulkan.devices() {
        let gpu = match gpu {
            Ok(g) => g,
            Err(lacks) => {
                println!("skipped {lacks}");
                continue;
            }
        };
        for (c, cpu) in cases.iter().zip(cpu.chunks(LANES)) {
            let mut buffers = c.buffers();
            let groups = (LANES as u32).div_ceil(vyrn_codegen::spirv::GROUP);
            gpu.dispatch(&words, &c.of.name, &mut buffers, groups);
            let s = c.of.result;
            let size = s.bits as usize / 8;
            let (stored, rest) = buffers[1].split_at(LANES * size);
            for (lane, (got, want)) in stored.chunks(size).zip(cpu).enumerate() {
                let mut bytes = [0; 16];
                bytes[..size].copy_from_slice(got);
                assert_eq!(
                    s.wrap(i128::from_le_bytes(bytes)),
                    s.parse(want),
                    "{}: `{}` at lane {lane} of {:?}",
                    gpu.name,
                    c.of.name,
                    c.args,
                );
            }
            assert!(
                rest.iter().all(|b| *b == UNWRITTEN),
                "{}: a lane past the last",
                c.of.name
            );
        }
        println!("{}: {} results equal the CPU's", gpu.name, cpu.len());
        ran += 1;
    }
    assert!(ran > 0, "no Vulkan device ran the kernels");
}

/// A host passes any value, so a kernel that assumes one of its arguments is only a callee.
#[test]
fn a_kernel_with_a_precondition_has_no_entry_point() {
    let src = "type Small = Int64 where value >= 0 && value < 4

fn typed(xs: read Array<Int64>, i: Small) -> Int64 {
    return if xs.length == 4 { xs[i] } else { 0 }
}

fn held(xs: read Array<Small>, i: Int64) -> Int64 {
    return i + xs.length
}

fn clause(xs: read Array<Int64>, i: Int64 where value >= 0 && value < xs.length) -> Int64 {
    return xs[i]
}

fn shown(xs: read Array<Int64>, i: Int64) -> Int64 {
    return xs[i]
}

fn caller(xs: read Array<Int64>, i: Int64) -> Int64 {
    return if i >= 0 && i < xs.length { shown(xs, i) + clause(xs, i) } else { 0 }
}

fn main() -> Int64 {
    return caller([1], 0) + typed([1], 0) + held([1], 0)
}
";
    let (_, out) = build(&scratch("spirv-precondition"), src);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let small = "a host does not check the `where` clause of `Small`, which";
    for note in [
        format!("`typed` has no entry point: {small} `i` holds"),
        format!("`held` has no entry point: {small} `xs` holds"),
        "`clause` has no entry point: a host does not check the `where` clause of `i`".into(),
        "`shown` has no entry point: it relies on what each of its callers proves".into(),
    ] {
        assert!(
            err.contains(&format!("note: kernel {note}")),
            "{note}: {err}"
        );
    }
    let said = err.to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(said.trim_end().ends_with(": caller"), "{said}");
}

#[test]
fn a_kernel_with_no_lane_is_named_and_a_file_with_none_is_refused() {
    let dir = scratch("spirv-refused");
    let main = "fn main() -> Int64 {\n    return 0\n}\n";
    let (spv, out) = build(&dir, &format!("{KERNELS}{main}"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && spv.exists(), "{err}");
    let why = "has no entry point: its last parameter, the lane, is not an integer";
    assert!(
        err.contains(&format!("note: kernel `noLane` {why}")),
        "{err}"
    );

    std::fs::remove_file(&spv).unwrap();
    let (spv, out) = build(&dir, main);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && !spv.exists(), "{err}");
    assert!(err.contains("has no kernel to write"), "{err}");
}
