//! `vyrn build --target spirv`: the module validates, and each kernel of
//! `tests/spirv/kernels.vyrn` gives on every Vulkan device of this machine what `vyrn run` gives.
//!
//! The inputs come from each kernel's signature: arrays of 0, 1 and 100 elements, and scalars and
//! first lanes at the edges of their type, so the lanes also wrap. A `Float32` is compared by its
//! bits, a NaN as a NaN. A device that does not promise subnormals may instead give what the CPU
//! gives with each subnormal as a zero, and the count of such lanes is printed. A new kernel in
//! the file is tested with no line here. Ignored, because it needs `spirv-val` and a Vulkan driver: run it with
//! `cargo test --release -p vyrn-cli --test spirv -- --ignored --nocapture`. Mesa's `lavapipe`
//! is a driver that needs no GPU (`scripts/ci/spirv.sh`).

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use vyrn_cli::gpu::{self, Floats};
use vyrn_codegen::spirv::GROUP;

const KERNELS: &str = include_str!("spirv/kernels.vyrn");

const IMPORTS: &str = "import { print } from \"std/io\"\n\
    import { float32Bits, float32FromBits } from \"std/num\"\n";

/// The functions of the file that are no kernel with a lane.
const LANELESS: &[&str] = &["ratio", "noLane"];

/// Not a multiple of the group size, so the last group has lanes that store nothing.
const LANES: usize = 130;

/// What a lane that stores nothing leaves.
const UNWRITTEN: u8 = 0xAA;

/// A scalar type: its name, its bits in an array and its sign. A value of it is an integer, for
/// `Float32` its bits.
#[derive(Clone, Copy)]
struct Scalar {
    name: &'static str,
    bits: u32,
    signed: bool,
}

const SCALARS: &[Scalar] = &[
    scalar("Bool", 8, false),
    scalar("Float32", 32, false),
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

    fn is_float(self) -> bool {
        self.name == "Float32"
    }

    /// Whether a device's `got` is the CPU's `want`: a NaN's payload is open.
    fn same(self, got: i128, want: i128) -> bool {
        let nan = |v: i128| self.is_float() && f32::from_bits(v as u32).is_nan();
        got == want || nan(got) && nan(want)
    }

    /// `v` with a subnormal as the zero of its sign.
    fn flushed(self, v: i128) -> i128 {
        match self.is_float() && f32::from_bits(v as u32).is_subnormal() {
            true => v & 0x8000_0000,
            false => v,
        }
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
        if self.is_float() {
            let edges = [
                0.1f32.to_bits(),
                0x3F7F_FFFF,
                1,
                0x7F_FFFF,
                0x80_0000,
                0x8000_0000,
                0x7F80_0000,
                0x7FC0_0000,
                0x7F7F_FFFF,
                0xBF80_0001,
                0x80_0001,
                0x4B7F_FFFF,
            ];
            // Exponents about 1.0, where a sum rounds.
            let near = (i as u32).wrapping_mul(0x9E37_79B9) & 0x81FF_FFFF | 0x3E00_0000;
            return edges.get(i).copied().unwrap_or(near).into();
        }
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
        if self.is_float() {
            return format!("float32FromBits({v})");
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
#[derive(Clone)]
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

    /// This case with each subnormal as a zero, where it has one.
    fn flushed(&self) -> Option<Case> {
        let args: Vec<Vec<i128>> = (self.of.params.iter().zip(&self.args))
            .map(|((s, _), v)| v.iter().map(|v| s.flushed(*v)).collect())
            .collect();
        (args != self.args).then(|| Case {
            of: self.of.clone(),
            args,
        })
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
        let call = format!("{}({})", self.of.name, args.join(", "));
        let call = match self.of.result.is_float() {
            true => format!("float32Bits({call})"),
            false => call,
        };
        format!(
            "fn case{at}() {{\n{lets}    let mut i = 0\n    while i < {LANES} {{\n        \
             print(\"\\{{{call}}}\")\n        i = i + 1\n    }}\n}}\n"
        )
    }

    /// The buffers the module's host contract asks for.
    fn buffers(&self) -> Vec<Vec<u8>> {
        let size = LANES.next_multiple_of(GROUP as usize);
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
fn build(dir: &Path, src: &str, flags: &[&str]) -> (PathBuf, std::process::Output) {
    let (file, spv) = (dir.join("kernels.vyrn"), dir.join("kernels.spv"));
    std::fs::write(&file, src).unwrap();
    let out = (vyrn().args(["build", "--target", "spirv"]))
        .args(flags)
        .arg("-o")
        .args([&spv, &file])
        .output()
        .expect("vyrn build");
    (spv, out)
}

fn module(spv: &Path) -> Vec<u32> {
    (std::fs::read(spv).unwrap().chunks_exact(4))
        .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
        .collect()
}

/// Asserts that `spirv-val` accepts `words`, where it is installed.
fn validate(dir: &Path, words: &[u32]) {
    let file = dir.join("validated.spv");
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(&file, bytes).unwrap();
    let val = Command::new("spirv-val")
        .args(["--target-env", "vulkan1.2"])
        .arg(&file)
        .output();
    match val {
        Ok(v) => assert!(v.status.success(), "{}", String::from_utf8_lossy(&v.stderr)),
        Err(_) => _ = require_tools("spirv-val", "PATH", None),
    }
}

#[test]
#[ignore = "needs spirv-val and a Vulkan driver (scripts/ci/spirv.sh)"]
fn each_kernel_gives_on_every_device_what_the_cpu_gives() {
    let dir = scratch("spirv-kernels");
    let signatures = || KERNELS.lines().filter_map(signature);
    let laned = |s: &Signature| !LANELESS.contains(&s.name.as_str());
    let mut cases = Vec::new();
    for turn in 0..6 {
        cases.extend(signatures().filter(laned).map(|s| Case::new(s, turn)));
    }
    let count = cases.len();
    let mut twins = vec![None; count];
    for at in 0..count {
        if let Some(c) = cases[at].flushed() {
            twins[at] = Some(cases.len());
            cases.push(c);
        }
    }
    let mut src = format!("{IMPORTS}{KERNELS}");
    for (at, c) in cases.iter().enumerate() {
        src += &c.source(at);
    }
    let calls: String = (0..cases.len())
        .map(|i| format!("    case{i}()\n"))
        .collect();
    src += &format!("fn main() -> Int64 {{\n{calls}    return 0\n}}\n");

    let (spv, out) = build(&dir, &src, &["--native-float"]);
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let names: Vec<String> = signatures().filter(laned).map(|s| s.name).collect();
    assert_eq!(said.split_once(".spv: ").unwrap().1, names.join(", "));

    let words = module(&spv);
    validate(&dir, &words);
    validate(&dir, &gpu::adapt(&words, Floats::default()).unwrap());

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
    let cpu: Vec<&[&str]> = cpu.chunks(LANES).collect();

    let code = std::fs::read(&spv).unwrap();
    let mut wrong = Vec::new();
    let devices = gpu::devices();
    for (device, (gpu, floats)) in devices.iter().enumerate() {
        let mut flushed = 0;
        for (at, c) in cases[..count].iter().enumerate() {
            let mut buffers = c.buffers();
            let groups = (LANES as u32).div_ceil(GROUP);
            assert!(
                gpu::run_on(device, &c.of.name, &code, &mut buffers, groups),
                "{gpu} did not run `{}`",
                c.of.name
            );
            let s = c.of.result;
            let size = s.bits as usize / 8;
            let (stored, rest) = buffers[1].split_at(LANES * size);
            let twin = twins[at].filter(|_| floats.subnormals == 0);
            for (lane, (got, want)) in stored.chunks(size).zip(cpu[at]).enumerate() {
                let mut bytes = [0; 16];
                bytes[..size].copy_from_slice(got);
                let (got, want) = (s.wrap(i128::from_le_bytes(bytes)), s.parse(want));
                if s.same(got, want) {
                    continue;
                }
                let zeros = twin.map(|t| s.flushed(s.parse(cpu[t][lane])));
                match zeros.is_some_and(|z| s.same(s.flushed(got), z)) {
                    true => flushed += 1,
                    false => wrong.push(format!(
                        "{}: `{}` at lane {lane} of turn {}: {got}, not {want}",
                        gpu,
                        c.of.name,
                        at / names.len(),
                    )),
                }
            }
            assert!(
                rest.iter().all(|b| *b == UNWRITTEN),
                "{}: a lane past the last",
                c.of.name
            );
        }
        println!(
            "{}: {} results, {flushed} with a subnormal as a zero; {:?}",
            gpu,
            count * LANES,
            floats
        );
    }
    assert!(!devices.is_empty(), "no Vulkan device ran the kernels");
    let first = &wrong[..wrong.len().min(20)];
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        first.join("\n")
    );
}

/// Each program under `tests/gpu/` prints the same on every device, natively and under `vyrn run`,
/// as with no GPU. The log names the kernel that opens the device, then each fill, so a fill that
/// ran on the CPU in silence fails here. `FloatGpu.open()` is `None` where the device does not
/// promise the CPU's results, and `--native-float` opens it there.
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/spirv.sh)"]
fn a_program_prints_on_a_gpu_what_it_prints_on_the_cpu() {
    let dir = scratch("gpu-programs");
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gpu");
    let run = |cmd: &mut Command, gpu: &str| {
        let out = (cmd.env("VYRN_GPU", gpu).env("VYRN_GPU_LOG", "1"))
            .output()
            .expect("the program runs");
        let log = norm(&out.stderr);
        let (gpu, said): (Vec<&str>, Vec<&str>) = log.lines().partition(|l| l.starts_with("gpu: "));
        // An array that crosses by itself has a line of its own.
        let tried = gpu.iter().filter(|l| l.contains(" groups")).count();
        let ran = gpu.iter().filter(|l| l.contains(" ran ")).count();
        let printed = (norm(&out.stdout), said.join("\n"), out.status.code());
        (printed, ran, tried)
    };
    let devices = gpu::devices();
    assert!(!devices.is_empty(), "no Vulkan device");
    // Each with its fills. `records`, `kept`, `checks`, `lanes`, `totals`, `maps` and `rules` end at the check their last kernel fails.
    let programs = [
        ("fills.vyrn", 6, false, ""),
        ("floats.vyrn", 2, true, ""),
        ("arrays.vyrn", 3, false, ""),
        ("sums.vyrn", 4, true, ""),
        (
            "records.vyrn",
            3,
            false,
            "error: array index 5 out of bounds",
        ),
        ("shrinks.vyrn", 231, false, ""),
        ("kept.vyrn", 56, false, "error: division by zero"),
        ("lanes.vyrn", 43, false, "error: division by zero"),
        (
            "totals.vyrn",
            49,
            false,
            "error: array index 9 out of bounds",
        ),
        (
            "claims.vyrn",
            10,
            false,
            "error: 2 of 4 writes went to an element that was written before",
        ),
        ("maps.vyrn", 16, false, "error: division by zero"),
        ("checks.vyrn", 2, false, "error: "),
        (
            "rules.vyrn",
            2,
            false,
            "error: validation failed for `Small`",
        ),
    ];
    for (name, fills, floats, says) in programs {
        let src = tests.join(name);
        let built = |flags: &[&str]| {
            let exe = dir.join(format!("{name}-{}", flags.len()));
            let out = (vyrn().arg("build").args(flags).arg("-o"))
                .args([&exe, &src])
                .output()
                .expect("vyrn build");
            assert!(out.status.success(), "{}", norm(&out.stderr));
            exe
        };
        let (exe, any) = (built(&[]), built(&["--native-float"]));
        let (cpu, ran, tried) = run(vyrn().arg("run").arg(&src), "off");
        assert_eq!((ran, tried), (0, 1), "{name}");
        assert!(cpu.1.starts_with(says), "{name}: {}", cpu.1);
        assert_eq!(cpu.1.is_empty(), says.is_empty(), "{name}: {}", cpu.1);
        for (gpu, promises) in &devices {
            let exact = *promises
                == Floats {
                    subnormals: 1,
                    round_to_even: 1,
                    signed_zero_inf_nan: 1,
                };
            let all = (cpu.clone(), 1 + fills, 1 + fills);
            let want = match floats && !exact {
                true => (cpu.clone(), 0, 1),
                false => all.clone(),
            };
            assert_eq!(
                run(vyrn().arg("run").arg(&src), gpu),
                want,
                "{name} on {gpu}"
            );
            assert_eq!(run(&mut Command::new(&exe), gpu), want, "{name} on {gpu}");
            assert_eq!(run(&mut Command::new(&any), gpu), all, "{name} on {gpu}");
        }
    }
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
    let (_, out) = build(&scratch("spirv-precondition"), src, &[]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let small = "a `where` clause on `Small`, the type of";
    for note in [
        format!("`typed` has no entry point: {small} `i`"),
        format!("`held` has no entry point: {small} `xs`"),
        "`clause` has no entry point: a `where` clause on `i`, which nothing checks".into(),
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
    let (spv, out) = build(&dir, &format!("{KERNELS}{main}"), &[]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && spv.exists(), "{err}");
    let why = "has no entry point: its last parameter, the lane, is not an integer";
    assert!(
        err.contains(&format!("note: kernel `noLane` {why}")),
        "{err}"
    );

    std::fs::remove_file(&spv).unwrap();
    let (spv, out) = build(&dir, main, &[]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && !spv.exists(), "{err}");
    assert!(err.contains("has no kernel to write"), "{err}");
}

#[test]
fn only_a_native_module_takes_a_device_that_lacks_a_float_control() {
    let dir = scratch("spirv-native");
    let all = Floats {
        subnormals: 1,
        round_to_even: 1,
        signed_zero_inf_nan: 1,
    };
    let lacks = [
        Floats {
            subnormals: 0,
            ..all
        },
        Floats {
            round_to_even: 0,
            ..all
        },
        Floats {
            signed_zero_inf_nan: 0,
            ..all
        },
    ];
    let main = "fn main() -> Int64 {\n    return 0\n}\n";
    let floats = "fn twice(a: Float32, i: Int64) -> Float32 {\n    return a + a\n}\n";
    let ints = "fn twice(a: Int32, i: Int64) -> Int32 {\n    return a + a\n}\n";
    for (src, flags, runs) in [
        (floats, &[][..], false),
        (floats, &["--native-float"], true),
        // A module with no `Float32` asks for no control.
        (ints, &[], true),
    ] {
        let (spv, out) = build(&dir, &format!("{src}{main}"), flags);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let words = module(&spv);
        assert_eq!(gpu::adapt(&words, all).as_ref(), Some(&words));
        for offers in lacks {
            let fitted = gpu::adapt(&words, offers);
            assert_eq!(fitted.is_some(), runs, "{offers:?}");
            assert_eq!(
                fitted.is_some_and(|f| f.len() < words.len()),
                runs && src == floats
            );
        }
    }
}
