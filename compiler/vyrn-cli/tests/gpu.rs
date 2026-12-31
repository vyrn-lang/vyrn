//! Kernels on the Vulkan devices of this machine: the programs of `tests/gpu/` print what they
//! print on the CPU, `kernels` with the shared kernels of `std/kerneltests` among them, and
//! each module `std/spirv` writes is valid. A device that promises less of `Float32` runs only what
//! a program asks for by `--set native-float`.
//!
//! What needs `spirv-val` or a driver is ignored: run it with
//! `cargo test --release -p vyrn-cli --test gpu -- --ignored --nocapture`. Mesa's `lavapipe`
//! is a driver that needs no GPU (`scripts/ci/gpu.sh`).

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use vyrn_cli::gpu::{self, Floats};

const ALL: Floats = Floats {
    subnormals: 1,
    round_to_even: 1,
    signed_zero_inf_nan: 1,
};

/// The program `src` of `tests/gpu`.
fn program(src: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/gpu")
        .join(src)
}

/// Builds `src` as wasm and returns each SPIR-V module its data holds.
fn modules(dir: &Path, src: &Path, flags: &[&str]) -> Vec<Vec<u32>> {
    let wasm = dir.join("kernels.wasm");
    let out = (vyrn().args(["build", "--target", "wasm"]).args(flags))
        .arg("-o")
        .args([&wasm, src])
        .output()
        .expect("vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let bytes = std::fs::read(&wasm).unwrap();
    let magic = 0x0723_0203u32.to_le_bytes();
    let starts = (0..bytes.len()).filter(|&i| bytes[i..].starts_with(&magic));
    starts.map(|i| module(&bytes[i..])).collect()
}

/// The module `bytes` start with: its header, then instructions up to the end of its last
/// function.
fn module(bytes: &[u8]) -> Vec<u32> {
    const FUNCTION: u32 = 54;
    const FUNCTION_END: u32 = 1 << 16 | 56;
    let word = |i: usize| {
        let b = bytes.get(4 * i..4 * i + 4)?;
        Some(u32::from_le_bytes(b.try_into().unwrap()))
    };
    let mut at = 5;
    loop {
        let op = word(at).expect("a module that ends");
        at += (op >> 16) as usize;
        let more = || word(at).is_some_and(|w| w & 0xffff == FUNCTION && w >> 16 == 5);
        if op == FUNCTION_END && !more() {
            return (0..at).map_while(word).collect();
        }
    }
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

/// `gpu.h` counts groups of as many lanes as each module's one execution mode for its size says.
#[test]
#[ignore = "needs spirv-val (scripts/ci/gpu.sh)"]
fn each_module_is_valid_and_has_groups_of_the_size_the_host_counts() {
    let dir = scratch("gpu-modules");
    let host = include_str!("../../vyrn-codegen/src/gpu.h");
    let group = (host.lines())
        .find_map(|l| l.strip_prefix("#define VYRN_GROUP ")?.strip_suffix('u'))
        .and_then(|n| n.parse().ok())
        .expect("the size of a group");
    let mut count = 0;
    for src in [
        "kernels.vyrn",
        "arrays.vyrn",
        "lanes.vyrn",
        "totals.vyrn",
        "records.vyrn",
    ] {
        for words in modules(&dir, &program(src), &["--set", "native-float"]) {
            validate(&dir, &words);
            validate(&dir, &gpu::adapt(&words, Floats::default()).unwrap());
            assert_eq!(local_size(&words), Some([group, 1, 1]), "{src}");
            count += 1;
        }
    }
    println!("{count} modules");
    assert!(count > 60, "{count} modules");
}

fn local_size(words: &[u32]) -> Option<[u32; 3]> {
    const EXECUTION_MODE: u32 = 6 << 16 | 16;
    const LOCAL_SIZE: u32 = 17;
    let mut rest = &words[5..];
    while let [op, ..] = rest {
        if let [EXECUTION_MODE, _, LOCAL_SIZE, x, y, z, ..] = *rest {
            return Some([x, y, z]);
        }
        rest = &rest[(op >> 16) as usize..];
    }
    None
}

/// Each program under `tests/gpu/` prints the same on every device, natively and under `vyrn run`,
/// as with no GPU. The log names the kernel that opens the device, then each fill, so a fill that
/// ran on the CPU in silence fails here. `FloatGpu.open()` is `None` where the device does not
/// promise the CPU's results, and `--set native-float` opens it there.
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn a_program_prints_on_a_gpu_what_it_prints_on_the_cpu() {
    let dir = scratch("gpu-programs");
    let run = |cmd: &mut Command, gpu: &str| {
        let out = (cmd.env("VYRN_GPU", gpu).env("VYRN_GPU_LOG", "1"))
            .output()
            .expect("the program runs");
        let log = norm(&out.stderr);
        let (gpu, said): (Vec<&str>, Vec<&str>) = log.lines().partition(|l| l.starts_with("gpu: "));
        // An array that crosses by itself has a line of its own.
        let tried = gpu.iter().filter(|l| l.contains(" lanes, ")).count();
        let ran = gpu.iter().filter(|l| l.contains(" ran ")).count();
        let printed = (norm(&out.stdout), said.join("\n"), out.status.code());
        (printed, ran, tried)
    };
    let devices = gpu::devices();
    assert!(!devices.is_empty(), "no Vulkan device");
    // Each with the kernels it runs on a `Gpu` and on a `FloatGpu`, the one that opens the
    // device among them, and the check its last kernel fails.
    let programs = [
        ("fills.vyrn", 7, 0, ""),
        ("floats.vyrn", 0, 3, ""),
        ("arrays.vyrn", 4, 0, ""),
        ("sums.vyrn", 0, 5, ""),
        ("kernels.vyrn", 135, 64, ""),
        ("subnormals.vyrn", 0, 17, ""),
        ("records.vyrn", 4, 0, "error: array index 5 out of bounds"),
        ("shrinks.vyrn", 232, 0, ""),
        ("bytes.vyrn", 2, 0, ""),
        ("kept.vyrn", 57, 0, "error: division by zero"),
        ("lanes.vyrn", 44, 0, "error: division by zero"),
        ("totals.vyrn", 50, 0, "error: array index 9 out of bounds"),
        (
            "claims.vyrn",
            11,
            0,
            "error: 2 of 4 writes went to an element that was written before",
        ),
        ("maps.vyrn", 17, 0, "error: division by zero"),
        ("checks.vyrn", 3, 0, "error: "),
        ("rules.vyrn", 3, 0, "error: validation failed for `Small`"),
    ];
    for (name, ints, floats, says) in programs {
        let src = program(name);
        let built = |flags: &[&str]| {
            let exe = dir.join(format!("{name}-{}", flags.len()));
            let out = (vyrn().arg("build").args(flags).arg("-o"))
                .args([&exe, &src])
                .output()
                .expect("vyrn build");
            assert!(out.status.success(), "{}", norm(&out.stderr));
            exe
        };
        let (exe, any) = (built(&[]), built(&["--set", "native-float"]));
        let (cpu, ran, tried) = run(vyrn().arg("run").arg(&src), "off");
        let opened = |n: usize| usize::from(n > 0);
        assert_eq!((ran, tried), (0, opened(ints) + opened(floats)), "{name}");
        assert!(cpu.1.starts_with(says), "{name}: {}", cpu.1);
        assert_eq!(cpu.1.is_empty(), says.is_empty(), "{name}: {}", cpu.1);
        for (gpu, promises) in &devices {
            let all = (cpu.clone(), ints + floats, ints + floats);
            let want = match *promises == ALL {
                true => all.clone(),
                false => (cpu.clone(), ints, ints + opened(floats)),
            };
            assert_eq!(
                run(vyrn().arg("run").arg(&src), gpu),
                want,
                "{name} on {gpu}"
            );
            assert_eq!(run(&mut Command::new(&exe), gpu), want, "{name} on {gpu}");
            // A device that takes a subnormal as a zero gives something else for one.
            if name != "subnormals.vyrn" || promises.subnormals == 1 {
                assert_eq!(run(&mut Command::new(&any), gpu), all, "{name} on {gpu}");
            }
        }
    }
}

#[test]
fn a_setting_no_translator_reads_is_refused() {
    let dir = scratch("gpu-settings");
    let out = dir.join("fills.wasm");
    for (set, says) in [
        ("native-float", ""),
        (
            "native-float,native-flot",
            "error: the program's translators read no setting `native-flot`, only `native-float`\n",
        ),
    ] {
        let _ = std::fs::remove_file(&out);
        let built = (vyrn().args(["build", "--target", "wasm", "--set", set, "-o"]))
            .args([&out, &program("fills.vyrn")])
            .output()
            .expect("vyrn build");
        assert_eq!(norm(&built.stderr), says, "{set}");
        assert_eq!(out.exists(), says.is_empty(), "{set}");
    }
}

#[test]
fn only_a_native_module_takes_a_device_that_lacks_a_float_control() {
    let dir = scratch("gpu-native");
    let lacks = [
        Floats {
            subnormals: 0,
            ..ALL
        },
        Floats {
            round_to_even: 0,
            ..ALL
        },
        Floats {
            signed_zero_inf_nan: 0,
            ..ALL
        },
    ];
    let main = |open: &str, of: &str| {
        let src = format!(
            "import {{ {open} }} from \"std/gpu\"\nimport {{ Kernels }} from \"std/kernels\"\n\
             fn main() -> Int64 {{\n    let Some(dev) = {open}.open() else {{ return 1 }}\n    \
             return dev.fill(9, i -> {of}(i) + {of}(i)).length\n}}\n"
        );
        let file = dir.join("twice.vyrn");
        std::fs::write(&file, src).unwrap();
        file
    };
    for (open, of, flags, runs) in [
        ("FloatGpu", "Float32", &[][..], false),
        ("FloatGpu", "Float32", &["--set", "native-float"], true),
        // A module with no `Float32` asks for no control.
        ("Gpu", "Int32", &[], true),
    ] {
        let built = modules(&dir, &main(open, of), flags);
        assert_eq!(
            built.len(),
            2,
            "the kernel that opens the device, and the fill"
        );
        for words in built {
            assert_eq!(gpu::adapt(&words, ALL).as_ref(), Some(&words));
            for offers in lacks {
                let fitted = gpu::adapt(&words, offers);
                assert_eq!(fitted.is_some(), runs, "{offers:?}");
                assert_eq!(
                    fitted.is_some_and(|f| f.len() < words.len()),
                    runs && of == "Float32"
                );
            }
        }
    }
}
