//! Kernels on the Vulkan devices of this machine: the programs of `tests/gpu/` print what they
//! print on the CPU, `kernels` with the shared kernels of `std/gpu/kernel-tests` among them, and
//! each module `std/gpu/spirv` writes is valid. A device that promises less of `Float32` runs only what
//! a program asks for by `--set std/gpu/spirv.nativeFloat=true`.
//!
//! What needs `spirv-val` or a driver is ignored: run it with
//! `cargo test --release -p vyrn-cli --test gpu -- --ignored --nocapture`. Mesa's `lavapipe`
//! is a driver that needs no GPU (`scripts/ci/gpu.sh`).

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use vyrn_cli as _;

/// What a device promises of a float of one width (`struct vyrn_gpu_floats`): that it keeps subnormals,
/// rounds to nearest even, and keeps signed zeros, infinities and NaN.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Floats {
    subnormals: u32,
    round_to_even: u32,
    signed_zero_inf_nan: u32,
}

/// The rest of `std/c/gpu.h`, which `vyrn` holds.
mod gpu {
    use super::Floats;
    use std::ffi::{c_char, c_int, CStr};

    extern "C" {
        fn vyrn_gpu_device(device: u32, floats: *mut [Floats; 2]) -> *const c_char;
        fn vyrn_gpu_adapt(code: *mut u32, words: *mut usize, floats: *const [Floats; 2]) -> c_int;
    }

    /// Each device that runs every kernel, by name, with what it promises of `Float32` and `Float16`. The C takes one thread
    /// at a time.
    pub fn devices() -> &'static [(String, [Floats; 2])] {
        static ALL: std::sync::OnceLock<Vec<(String, [Floats; 2])>> = std::sync::OnceLock::new();
        ALL.get_or_init(ask)
    }

    fn ask() -> Vec<(String, [Floats; 2])> {
        let mut out = Vec::new();
        loop {
            let mut floats = <[Floats; 2]>::default();
            // SAFETY: the library writes `floats` and answers NULL or a string it never frees.
            let name = unsafe {
                let name = vyrn_gpu_device(out.len() as u32, &mut floats);
                if name.is_null() {
                    return out;
                }
                CStr::from_ptr(name)
            };
            out.push((name.to_string_lossy().into_owned(), floats));
        }
    }

    /// `module` as a device that promises `floats` takes it, or `None` where it was built strict
    /// and the device promises less than it asks.
    pub fn adapt(module: &[u32], floats: [Floats; 2]) -> Option<Vec<u32>> {
        let (mut out, mut words) = (module.to_vec(), module.len());
        // SAFETY: the library writes at most the `words` words `out` holds.
        let runs = unsafe { vyrn_gpu_adapt(out.as_mut_ptr(), &mut words, &floats) };
        out.truncate(words);
        (runs != 0).then_some(out)
    }
}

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

/// Builds `src` as a command and returns each SPIR-V module its data holds. A module for a page
/// holds WGSL in their place.
fn modules(dir: &Path, src: &Path, flags: &[&str]) -> Vec<Vec<u32>> {
    let built = dir.join("kernels.exe");
    let out = (vyrn().args(["build", "--quick"]).args(flags))
        .arg("-o")
        .args([&built, src])
        .output()
        .expect("vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    held(&built, 3)
}

/// Each SPIR-V module of version 1.`minor` that the file `built` holds.
fn held(built: &Path, minor: u32) -> Vec<Vec<u32>> {
    let bytes = std::fs::read(built).unwrap();
    let mut head = 0x0723_0203u32.to_le_bytes().to_vec();
    head.extend((1u32 << 16 | minor << 8).to_le_bytes());
    let starts = (0..bytes.len()).filter(|&i| bytes[i..].starts_with(&head));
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
    let host = include_str!("../../../std/c/gpu.h");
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
        "elements.vyrn",
        "balls.vyrn",
        "math.vyrn",
        "wide.vyrn",
        "narrow.vyrn",
        "half.vyrn",
        "halfsubnormals.vyrn",
        "both.vyrn",
        "matrices.vyrn",
        "groups.vyrn",
    ] {
        for words in modules(
            &dir,
            &program(src),
            &["--set", "std/gpu/spirv.nativeFloat=true"],
        ) {
            validate(&dir, &words);
            validate(&dir, &gpu::adapt(&words, <[Floats; 2]>::default()).unwrap());
            assert_eq!(local_size(&words), Some([group, 1, 1]), "{src}");
            count += 1;
        }
    }
    println!("{count} modules");
    assert!(count > 120, "{count} modules");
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
/// ran on the CPU in silence fails here. `Gpu.open<Float32>()` is `None` where the device does not
/// promise the CPU's results, and `--set std/gpu/spirv.nativeFloat=true` opens it there.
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
        let ran = gpu
            .iter()
            .filter(|l| l.contains(" ran ") || l.contains(" started "))
            .count();
        let printed = (norm(&out.stdout), said.join("\n"), out.status.code());
        (printed, ran, tried)
    };
    let devices = gpu::devices();
    assert!(!devices.is_empty(), "no Vulkan device");
    // Each with the kernels it runs on a `Gpu` and on a `Gpu`, the one that opens the
    // device among them, and the check its last kernel fails.
    let programs = [
        ("fills.vyrn", 7, 0, ""),
        ("floats.vyrn", 0, 3, ""),
        ("arrays.vyrn", 4, 0, ""),
        ("sums.vyrn", 0, 5, ""),
        ("kernels.vyrn", 148, 73, ""),
        ("subnormals.vyrn", 0, 17, ""),
        ("records.vyrn", 5, 0, "error: array index 5 out of bounds"),
        (
            "elements.vyrn",
            16,
            0,
            "error: validation failed: `Range` violates its `where` clause",
        ),
        ("balls.vyrn", 0, 3, ""),
        ("math.vyrn", 0, 3, ""),
        ("shrinks.vyrn", 226, 0, ""),
        ("bytes.vyrn", 2, 0, ""),
        ("kept.vyrn", 55, 0, "error: division by zero"),
        ("loops.vyrn", 13, 0, ""),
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
        ("stays.vyrn", 33, 0, "error: division by zero"),
        ("given.vyrn", 5, 0, ""),
        ("boards.vyrn", 9, 0, ""),
        ("cases.vyrn", 0, 10, ""),
        ("groups.vyrn", 9, 0, "error: array index 60 out of bounds"),
        ("reduced.vyrn", 42, 0, ""),
        ("rearranged.vyrn", 217, 0, "error: division by zero"),
        ("started.vyrn", 8, 0, ""),
        ("waits.vyrn", 12, 0, "error: division by zero"),
        ("joined.vyrn", 5, 0, ""),
        ("rules.vyrn", 3, 0, "error: validation failed for `Small`"),
        ("wide.vyrn", 5, 3, ""),
        ("narrow.vyrn", 3, 6, ""),
        ("half.vyrn", 0, 3, ""),
        ("halfsubnormals.vyrn", 0, 2, ""),
        ("both.vyrn", 0, 3, ""),
        (
            "matrices.vyrn",
            34,
            0,
            "error: `matmul` of 6 and 6 elements",
        ),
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
        let (exe, any) = (
            built(&[]),
            built(&["--set", "std/gpu/spirv.nativeFloat=true"]),
        );
        let (cpu, ran, tried) = run(vyrn().arg("run").arg(&src), "off");
        let opened = |n: usize| usize::from(n > 0);
        assert_eq!((ran, tried), (0, 0), "{name}");
        assert!(cpu.1.starts_with(says), "{name}: {}", cpu.1);
        assert_eq!(cpu.1.is_empty(), says.is_empty(), "{name}: {}", cpu.1);
        for (gpu, promises) in devices {
            let all = (cpu.clone(), ints + floats, ints + floats);
            // What `Float32` needs, or for these programs `Float16` too or alone.
            let exact = match name {
                "half.vyrn" | "halfsubnormals.vyrn" => promises[1] == ALL,
                "both.vyrn" => *promises == [ALL; 2],
                _ => promises[0] == ALL,
            };
            let want = match exact {
                true => all.clone(),
                false => {
                    let named = devices.iter().filter(|d| d.0.contains(gpu.as_str()));
                    (cpu.clone(), ints, ints + opened(floats) * named.count())
                }
            };
            assert_eq!(
                run(vyrn().arg("run").arg(&src), gpu),
                want,
                "{name} on {gpu}"
            );
            assert_eq!(run(&mut Command::new(&exe), gpu), want, "{name} on {gpu}");
            // A device that takes a subnormal as a zero gives something else for one.
            let keeps = match name {
                "subnormals.vyrn" => promises[0].subnormals == 1,
                "halfsubnormals.vyrn" => promises[1].subnormals == 1,
                _ => true,
            };
            if keeps {
                assert_eq!(run(&mut Command::new(&any), gpu), all, "{name} on {gpu}");
            }
        }
    }
}

/// A task cancelled while the device works on its arrays frees none of them early and leaks none,
/// with memory shared with the device and with copies.
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn a_cancelled_task_keeps_what_it_lent_until_the_device_is_done() {
    let dir = scratch("gpu-cancels");
    let (exe, src) = (dir.join("cancels"), program("cancels.vyrn"));
    let out = (vyrn().env("VYRN_LEAK_CHECK", "1").arg("build").arg("-o"))
        .args([&exe, &src])
        .output()
        .expect("vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let run = |gpu: &str, share: &str| {
        let out = (Command::new(&exe).env("VYRN_GPU", gpu))
            .env("VYRN_GPU_SHARE", share)
            .env("VYRN_LEAK_CHECK", "1")
            .output()
            .expect("the program runs");
        (norm(&out.stdout), norm(&out.stderr), out.status.code())
    };
    let cpu = run("off", "0");
    assert_eq!((cpu.1.as_str(), cpu.2), ("", Some(0)));
    assert_eq!(cpu.0.matches("true").count(), 4, "{}", cpu.0);
    for (gpu, _) in gpu::devices() {
        for share in ["0", "1"] {
            assert_eq!(run(gpu, share), cpu, "{gpu}, sharing {share}");
        }
    }
}

/// The first of two devices of one name, which the name of the second begins with.
fn pair() -> &'static str {
    let names = || gpu::devices().iter().map(|d| &d.0);
    names()
        .find(|n| names().filter(|m| m.contains(n.as_str())).count() > 1)
        .expect("two devices of one name")
}

/// The program `name` in `dir`, with a group of every device where it opens one.
fn on_a_group(dir: &Path, name: &str) -> PathBuf {
    let mut src = std::fs::read_to_string(program(name)).unwrap();
    for of in ["<Float32>", "<Float16>", "<(Float32, Float16)>", ""] {
        let group = format!("DeviceGroup.of(Gpu.all{of}())");
        src = (src.replace(&format!("Gpu.open{of}() ?? Cpu.threads()"), &group))
            .replace(&format!(" Gpu.open{of}()"), &format!(" Some({group})"));
        for (ty, end) in [("Gpu", ","), ("Device", ","), ("Device", ")")] {
            src = src.replace(
                &format!(": {ty}{of}{end}"),
                &format!(": DeviceGroup<Gpu{of}>{end}"),
            );
        }
    }
    src = src.replace(
        " } from \"std/gpu/kernels\"",
        ", DeviceGroup } from \"std/gpu/kernels\"",
    );
    let file = dir.join(name);
    std::fs::write(&file, src).unwrap();
    file
}

/// Each program that opens a group of every device instead of one prints the same there. The
/// lanes of a kernel are shared, so the log has a line for each device that ran some.
#[test]
#[ignore = "needs two Vulkan devices and clang (scripts/ci/gpu.sh)"]
fn a_program_prints_on_a_group_of_gpus_what_it_prints_on_the_cpu() {
    let dir = scratch("gpu-group");
    let run = |cmd: &mut Command, gpu: &str| {
        let out = (cmd.env("VYRN_GPU", gpu).env("VYRN_GPU_LOG", "1"))
            .output()
            .expect("the program runs");
        let log = norm(&out.stderr);
        let (gpu, said): (Vec<&str>, Vec<&str>) = log.lines().partition(|l| l.starts_with("gpu: "));
        let ran: Vec<String> = (gpu.iter())
            .filter_map(|l| Some(l["gpu: ".len()..].split_once(" ran ")?.0.to_owned()))
            .collect();
        assert!(!log.contains(" did not "), "{log}");
        let printed = (norm(&out.stdout), said.join("\n"), out.status.code());
        (printed, ran)
    };
    let pair = pair();
    let wasm2c = vyrn_codegen::toolchain::wasm2c_from(&program(""));
    let wasm2c = wasm2c.unwrap().expect("wasm2c");
    let (simde, _) = vyrn_codegen::toolchain::simde_from(&program("")).expect("simde");
    let mut shared = 0;
    for entry in std::fs::read_dir(program("")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // One measures time, two ask what a device does with a subnormal, and a group multiplies
        // no matrices.
        let alone = [
            "speed.vyrn",
            "subnormals.vyrn",
            "halfsubnormals.vyrn",
            "matrices.vyrn",
        ];
        if alone.contains(&name.as_str()) {
            continue;
        }
        let (file, exe) = (on_a_group(&dir, &name), dir.join(format!("{name}-exe")));
        // The compiler looks for its tools from the program's directory, which is no project here.
        let out = (vyrn().args(["build", "--set", "std/gpu/spirv.nativeFloat=true", "-o"]))
            .args([&exe, &file])
            .env("VYRN_WASM2C", &wasm2c.exe)
            .env("VYRN_SIMDE", &simde)
            .output()
            .expect("vyrn build");
        assert!(out.status.success(), "{name}: {}", norm(&out.stderr));
        let (cpu, none) = run(vyrn().arg("run").arg(&path), "off");
        assert_eq!(none.len(), 0, "{name}");
        let (group, ran) = run(&mut Command::new(&exe), pair);
        assert_eq!(group, cpu, "{name}");
        let first = ran.first().unwrap_or_else(|| panic!("{name} ran nowhere"));
        shared += ran.iter().filter(|d| *d != first).count();
    }
    assert!(shared > 100, "the second device ran {shared} kernels");
}

/// Builds `src`, a Vulkan loader over the machine's, in `dir`, and answers where the machine's is.
#[cfg(target_os = "linux")]
fn loader(dir: &Path, src: &str) -> String {
    // It loads the machine's loader.
    assert!(!gpu::devices().is_empty(), "no Vulkan device");
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let real = (maps.lines())
        .filter_map(|l| l.split_whitespace().last())
        .find(|f| f.contains("/libvulkan.so"))
        .expect("the Vulkan loader");
    let clang = vyrn_codegen::toolchain::find_clang().expect("clang");
    let made = (Command::new(clang).args(["-shared", "-fPIC", "-o"]))
        .arg(dir.join("libvulkan.so.1"))
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(src),
        )
        .output()
        .expect("clang runs");
    assert!(made.status.success(), "{}", norm(&made.stderr));
    real.to_owned()
}

/// A GPU with no integers of 64 bits, no floats of 16 and no arrays of 16 or 8 runs each kernel in its last form,
/// and prints what the CPU does.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn a_gpu_with_no_64_bit_integers_prints_what_the_cpu_does() {
    let dir = scratch("gpu-plain");
    let real = loader(&dir, "plain_gpu.c");
    let mut ran = 0;
    for entry in std::fs::read_dir(program("")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // One measures time, and one asks what a device does with a subnormal.
        if ["speed.vyrn", "subnormals.vyrn"].contains(&name.as_str()) {
            continue;
        }
        let exe = dir.join(format!("{name}-exe"));
        let out = (vyrn().args(["build", "--set", "std/gpu/spirv.nativeFloat=true", "-o"]))
            .args([&exe, &path])
            .output()
            .expect("vyrn build");
        assert!(out.status.success(), "{name}: {}", norm(&out.stderr));
        let run = |gpu: &str| {
            let out = (Command::new(&exe).env("LD_LIBRARY_PATH", &dir))
                .envs([("VYRN_GPU", gpu), ("VYRN_GPU_LOG", "1")])
                .env("REAL_VULKAN", &real)
                .output()
                .expect("the program runs");
            let log = norm(&out.stderr);
            let (gpu, said): (Vec<&str>, Vec<&str>) =
                log.lines().partition(|l| l.starts_with("gpu: "));
            assert!(!log.contains(" did not "), "{name}: {log}");
            let lanes = gpu.iter().filter(|l| l.contains(" lanes")).count();
            let printed = (norm(&out.stdout), said.join("\n"), out.status.code());
            (printed, lanes)
        };
        let (cpu, none) = run("off");
        assert_eq!(none, 0, "{name}");
        let (plain, lanes) = run(&gpu::devices()[0].0);
        assert_eq!(plain, cpu, "{name}");
        assert!(lanes > 0, "{name} ran nowhere");
        ran += lanes;
    }
    println!("{ran} kernels");
}

/// A C library opens the memory of a kernel's array with a Vulkan device of its own, and each of
/// the two sees what the other wrote.
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn another_user_of_the_gpu_reads_and_writes_a_shared_array() {
    let dir = scratch("gpu-outside");
    let exe = dir.join("outside");
    let src = program("../outside/main.vyrn");
    let out = (vyrn().args(["build", "-o"]).args([&exe, &src]).output()).expect("vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    for (gpu, _) in gpu::devices() {
        let out = (Command::new(&exe).env("VYRN_GPU", &gpu).output()).expect("the program runs");
        assert_eq!(
            (&*norm(&out.stdout), out.status.code()),
            (
                "no GPU holds the array\nmade 299995\nadded 10 1299995\n\
                 doubled, added 1 2699990\nlast 29\n",
                Some(0)
            ),
            "{gpu}: {}",
            norm(&out.stderr)
        );
    }
}

/// Each program of `tests/scene` draws and reads its pixels, on a device with mesh shaders and
/// integers of 64 bits and
/// on one with neither. If the driver opens no device that draws, a kernel still runs.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn a_drawn_picture_has_the_pixels_its_program_asks_for() {
    let dir = scratch("gpu-scene");
    let real = loader(&dir, "plain_gpu.c");
    let plain = [
        ("LD_LIBRARY_PATH", dir.to_str().unwrap()),
        ("REAL_VULKAN", &real),
    ];
    for (name, says) in [
        ("shapes", "10 frames as they should be\n"),
        ("kernels", "40 frames as they should be\n"),
        ("layers", "0 pixels are wrong\n"),
        ("handed", "0 pixels are wrong\nthe ship of Rocks is drawn\n"),
        (
            "sparse",
            "1: 0 pixels are wrong\n4096: 0 pixels are wrong\n4000: 0 pixels are wrong\n\
             4096: 0 pixels are wrong\n5000000: 0 pixels are wrong\n",
        ),
        (
            "pictures",
            "a picture whose last row is short\n3 frames as they should be\n",
        ),
        (
            "many",
            "400 pictures, 0 parts of a color are wrong\n\
             one of another renderer is 0, and what lies behind is 16777215\n\
             1023: a renderer on this GPU has at most 1023 pictures\n",
        ),
        (
            "limits",
            "4294967297 by 8: true\n8 by 4294967304: true\n1000000 by 1: true\n\
             64 of 64 pixels are white\n",
        ),
        (
            "patches",
            "1: 0 of 4096 pixels are wrong\n2: 0 of 4096 pixels are wrong\n\
             8: 0 of 4096 pixels are wrong\n64: 0 of 4096 pixels are wrong\n\
             400: 0 pixels are bare\n",
        ),
    ] {
        let src = program(&format!("../scene/{name}.vyrn"));
        let exe = dir.join(format!("{name}-exe"));
        let out = (vyrn().args(["build", "-o"]).args([&exe, &src]).output()).expect("vyrn build");
        assert!(out.status.success(), "{}", norm(&out.stderr));
        let run = |env: &[(&str, &str)]| {
            let out = (Command::new(&exe).env("VYRN_GPU", &gpu::devices()[0].0))
                .envs(env.iter().copied())
                .output()
                .expect("the program runs");
            let why = match name {
                "patches" => "a check of `corner` failed in a shader",
                "sparse" => "a check of `size` failed in a shader",
                "layers" => "the pipeline has 4 layers, and the pictures to draw into are 1",
                _ => "",
            };
            let said = norm(&out.stderr);
            assert!(
                said.contains(why) && said.is_empty() == why.is_empty(),
                "{said}"
            );
            norm(&out.stdout)
        };
        assert_eq!(run(&[]), says);
        assert_eq!(run(&plain), says);
        if name == "shapes" {
            let refused = run(&[plain[0], plain[1], ("REFUSES_DRAWING", "1")]);
            assert!(refused.contains("driver cannot draw"), "{refused}");
            assert!(refused.ends_with("a kernel still runs\n"), "{refused}");
        }
        // Mesh shaders are of version 1.4. The validator refuses each of them, for a rule that the
        // Khronos validation layer does not find broken.
        let shaders = held(&exe, 3);
        assert!(!shaders.is_empty(), "{name}");
        for words in shaders {
            validate(&dir, &words);
        }
    }
}

/// A draw the GPU cannot take stops the program with the reason: one past the largest count, one into
/// a picture of another renderer, one of an array longer than the GPU reads, and one the GPU has no
/// room for. Who reads the picture of a frame the GPU did not take gets none, and does not wait.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn a_draw_that_fails_stops_the_program_with_its_reason() {
    let dir = scratch("gpu-draws");
    let real = loader(&dir, "full_gpu.c");
    let exe = dir.join("limits-exe");
    let out = (vyrn().args(["build", "-o"]))
        .args([&exe, &program("../scene/limits.vyrn")])
        .output()
        .expect("vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let full = [
        ("LD_LIBRARY_PATH", dir.to_str().unwrap()),
        ("REAL_VULKAN", &real),
        ("ALL_FULL", "1"),
        ("FULL_AFTER", "20"),
    ];
    for (how, env, why) in [
        (
            "count",
            &full[..0],
            "a draw of 5000000000, and 4294967295 is the most",
        ),
        ("picture", &full[..0], "a picture of another renderer"),
        ("array", &full[..0], "a draw failed: an array takes "),
        (
            "",
            &full[..],
            "a draw failed: the GPU has no memory left (vkAllocateDescriptorSets)",
        ),
    ] {
        let out = (Command::new(&exe).arg(how))
            .env("VYRN_GPU", &gpu::devices()[0].0)
            .envs(env.iter().copied())
            .output()
            .expect("the program runs");
        let said = norm(&out.stderr);
        assert!(!out.status.success() && said.contains(why), "{how}: {said}");
    }
    let out = (Command::new(&exe).arg("read"))
        .env("VYRN_GPU", &gpu::devices()[0].0)
        .envs(full[..2].iter().copied())
        .env("SUBMITS", "3")
        .output()
        .expect("the program runs");
    let said = norm(&out.stdout);
    let why = "the GPU has no memory left (vkQueueSubmit)\n";
    assert!(out.status.success() && said.ends_with(why), "{said}");
}

/// The first device of a group takes all lanes, and gives every total, where the second has no
/// room for the kernel. The program stops where the second runs out of room halfway, as where a
/// GPU by itself does not run a kernel. `Gpu.all()` runs one kernel on each device.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs two Vulkan devices and clang (scripts/ci/gpu.sh)"]
fn a_group_with_a_full_gpu_loses_nothing_in_silence() {
    let (dir, pair) = (scratch("gpu-full"), pair());
    let real = loader(&dir, "full_gpu.c");
    let file = on_a_group(&dir, "joined.vyrn");
    let run = |gpu: &str, room: &str| {
        let out = (vyrn().arg("run").arg(&file))
            .envs([("VYRN_GPU", gpu), ("VYRN_GPU_LOG", "1")])
            .envs([("FULL_AFTER", room), ("REAL_VULKAN", &real)])
            .env("LD_LIBRARY_PATH", &dir)
            .output()
            .expect("vyrn run");
        (norm(&out.stdout), norm(&out.stderr))
    };
    let cpu = (vyrn().arg("run").arg(program("joined.vyrn")))
        .env("VYRN_GPU", "off")
        .output()
        .expect("vyrn run");
    let cpu = norm(&cpu.stdout);
    let (alone, log) = run(pair, "1");
    assert_eq!(alone, cpu, "{log}");
    assert_eq!(log.matches(" ran 100000 lanes").count(), 4, "{log}");
    assert!(!log.contains(" did not "), "{log}");
    let (halfway, log) = run(pair, "2");
    assert_eq!(halfway, "", "{log}");
    let stops = format!("error: the GPU did not run a kernel: {pair} (2) has no memory left");
    assert!(log.lines().any(|l| l.starts_with(&stops)), "{log}");
}

/// A GPU says what it is, and why it does not run a kernel: here an array of one element more
/// than it allows, that a `fill` makes and a loop changes, on it alone and in a group.
#[test]
#[ignore = "needs a Vulkan driver (scripts/ci/gpu.sh)"]
fn a_gpu_tells_its_limits_and_names_the_one_a_kernel_passes() {
    let dir = scratch("gpu-limits");
    let file = dir.join("limits.vyrn");
    let run = |work: &str| {
        let src = format!(
            "import {{ print }} from \"std/io\"\nimport {{ Gpu }} from \"std/gpu\"\n\
             import {{ Cpu, DeviceGroup, Kernels }} from \"std/gpu/kernels\"\n\n\
             fn main() -> Int64 {{\n    let Some(gpu) = Gpu.open() else {{ return 9 }}\n    \
             let info = gpu.info()\n    let n = info.largestArray / 8 + 1\n    {work}\n    \
             return 0\n}}\n"
        );
        std::fs::write(&file, src).unwrap();
        let out = (vyrn().arg("run").arg(&file))
            .env("VYRN_GPU", &gpu::devices()[0].0)
            .env_remove("VYRN_GPU_LOG")
            .output()
            .expect("vyrn run");
        (norm(&out.stdout), norm(&out.stderr))
    };
    let told = "print(\"\\{info.name}\\n\\{info.kind}\\n\\{info.largestArray}\\n\\{info.memory ?? 0}\")\n    \
                print(\"\\{info.driver ?? \"\"}\\n\\{(info.id ?? \"\").byteLength}\")";
    let (said, errors) = run(told);
    assert_eq!(errors, "");
    let said: Vec<&str> = said.lines().collect();
    let [name, kind, largest, memory, driver, id] = said[..] else {
        panic!("{said:?}")
    };
    assert_eq!(name, gpu::devices()[0].0);
    assert!(["discrete", "integrated", "virtual", "software", "other"].contains(&kind));
    let largest: u64 = largest.parse().unwrap();
    // What Vulkan asks of every device.
    assert!(largest >= 1 << 27, "{largest}");
    assert!(memory.parse::<u64>().unwrap() > 0);
    assert!(!driver.is_empty());
    assert_eq!(id, "32");
    if largest > 1 << 30 {
        return;
    }
    let takes = largest / 8 * 8 + 8;
    for work in [
        "print(\"\\{(await gpu.fill(n, i -> i)).length}\")",
        "let mut xs = await Cpu.threads().fill(n, i -> i)\n    await parallel i in gpu.lanes(n) { xs[i] += i }\n    print(\"\\{xs[1]}\")",
        "let mut xs = await Cpu.threads().fill(n, i -> i)\n    let all = DeviceGroup.of([gpu])\n    \
         await parallel i in all.lanes(n) { xs[i] += i }\n    print(\"\\{xs[1]}\")",
    ] {
        let (printed, errors) = run(work);
        assert_eq!(printed, "", "{work}");
        let says = format!(
            "error: the GPU did not run a kernel: an array takes {takes} bytes, and {name} allows {largest} in one array"
        );
        assert!(errors.starts_with(&says), "{work}: {errors}");
    }
}

/// A program prints the same whether a device reads the program's memory where it is or a copy,
/// and only the first takes fewer bytes.
#[test]
#[ignore = "needs a Vulkan driver (scripts/ci/gpu.sh)"]
fn a_device_that_shares_memory_gives_what_one_with_copies_gives() {
    let run = |name: &str, share: &str| {
        let out = (vyrn().arg("run").arg(program(name)))
            .envs([
                ("VYRN_GPU", gpu::devices()[0].0.as_str()),
                ("VYRN_GPU_LOG", "1"),
            ])
            .env("VYRN_GPU_SHARE", share)
            .output()
            .expect("vyrn run");
        let log = norm(&out.stderr);
        let words: Vec<&str> = log.split(|c| c == ' ' || c == '\n').collect();
        let bytes = words
            .windows(3)
            .filter(|w| w[0] == "copied" && w[2] == "bytes");
        let copied: u64 = bytes.map(|w| w[1].parse::<u64>().unwrap()).sum();
        let said: Vec<&str> = log.lines().filter(|l| !l.starts_with("gpu: ")).collect();
        (
            (norm(&out.stdout), said.join("\n"), out.status.code()),
            copied,
        )
    };
    for name in [
        "waits.vyrn",
        "arrays.vyrn",
        "shrinks.vyrn",
        "kept.vyrn",
        "reduced.vyrn",
        "started.vyrn",
    ] {
        let (copies, all) = run(name, "0");
        let (shares, few) = run(name, "1");
        assert_eq!(shares, copies, "{name}");
        assert!(few <= all, "{name}: {few} of {all} bytes");
    }
}

/// A kernel that fails a check after `start` returned stops the program where it asks for the
/// elements.
#[test]
#[ignore = "needs a Vulkan driver (scripts/ci/gpu.sh)"]
fn a_started_kernel_that_fails_a_check_stops_at_finish() {
    let dir = scratch("gpu-started");
    let file = dir.join("late.vyrn");
    let src = "import { print } from \"std/io\"\nimport { Gpu } from \"std/gpu\"\n\
               import { Kernels } from \"std/gpu/kernels\"\n\nfn main() -> Int64 {\n    \
               let Some(dev) = Gpu.open() else { return 9 }\n    let xs = [5, 2, 0]\n    \
               let last = dev.start(3, i -> 10 / xs[i])\n    print(\"started\")\n    \
               return (await last.finish())[0]\n}\n";
    std::fs::write(&file, src).unwrap();
    let out = (vyrn().arg("run").arg(&file))
        .env("VYRN_GPU", &gpu::devices()[0].0)
        .env_remove("VYRN_GPU_LOG")
        .output()
        .expect("vyrn run");
    assert_eq!(norm(&out.stdout), "started\n");
    assert_eq!(out.status.code(), Some(1));
    let said = norm(&out.stderr);
    assert!(said.starts_with("error: division by zero"), "{said}");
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
    let main = |open: &str, given: &str, of: &str| {
        let src = format!(
            "import {{ {open} }} from \"std/gpu\"\nimport {{ Kernels }} from \"std/gpu/kernels\"\n\
             fn main() -> Int64 {{\n    let Some(dev) = {open}.open{given}() else {{ return 1 }}\n    \
             return (await dev.fill(9, i -> {of}(i) + {of}(i))).length\n}}\n"
        );
        let file = dir.join("twice.vyrn");
        std::fs::write(&file, src).unwrap();
        file
    };
    for (open, given, of, flags, runs) in [
        ("Gpu", "<Float32>", "Float32", &[][..], false),
        (
            "Gpu",
            "<Float32>",
            "Float32",
            &["--set", "std/gpu/spirv.nativeFloat=true"],
            true,
        ),
        // A module with no `Float32` asks for no control.
        ("Gpu", "", "Int32", &[], true),
    ] {
        let built = modules(&dir, &main(open, given, of), flags);
        assert_eq!(
            built.len(),
            4,
            "two forms of the kernel that opens the device, and of the fill"
        );
        for words in built {
            assert_eq!(gpu::adapt(&words, [ALL; 2]).as_ref(), Some(&words));
            for offers in lacks {
                let fitted = gpu::adapt(&words, [offers, Floats::default()]);
                assert_eq!(fitted.is_some(), runs, "{offers:?}");
                assert_eq!(
                    fitted.is_some_and(|f| f.len() < words.len()),
                    runs && of == "Float32"
                );
            }
        }
    }
    // A device exact for `Float16` alone takes the two forms of each kernel that compute it by
    // the device's instructions, and no other.
    let file = dir.join("half.vyrn");
    std::fs::write(
        &file,
        "import { Gpu } from \"std/gpu\"\nimport { Kernels } from \"std/gpu/kernels\"\n\
         import { toFloat16 } from \"std/narrow-numbers\"\nfn main() -> Int64 {\n    \
         let Some(dev) = Gpu.open<Float16>() else { return 1 }\n    \
         return (await dev.fill(9, i -> toFloat16(0.5) + toFloat16(0.25))).length\n}\n",
    )
    .unwrap();
    let taken: Vec<bool> = (modules(&dir, &file, &[]).iter())
        .map(|words| gpu::adapt(words, [Floats::default(), ALL]).as_ref() == Some(words))
        .collect();
    assert_eq!(taken, [true, true, false, false].repeat(2));
}

/// A module for a page asks the page for its GPU, and runs on the CPU where it has none: node has
/// none, and `web/vyrn-gpu.js` need not be there. A page that calls a C library it does not give is
/// refused, a GPU beside it or not.
#[test]
fn a_page_with_no_gpu_runs_a_gpu_program_on_the_cpu() {
    let dir = scratch("gpu-page");
    let wasm = dir.join("fills.wasm");
    let built = (vyrn().args(["build", "--target", "wasm", "-o"]))
        .args([&wasm, &program("fills.vyrn")])
        .output()
        .expect("vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let bytes = std::fs::read(&wasm).unwrap();
    assert!(bytes.windows(13).any(|w| w == b"vyrn_gpu_work"));

    let cpu = (vyrn().arg("run").arg(program("fills.vyrn")))
        .env("VYRN_GPU", "off")
        .output()
        .expect("vyrn run");
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
    let run = "import { readFileSync } from \"node:fs\";\n\
               import { runVyrn } from \"./wasi-min.js\";\n\
               const out = (s) => process.stdout.write(s);\n\
               await runVyrn(readFileSync(\"fills.wasm\"), { onStdout: out });\n";
    std::fs::write(dir.join("run.mjs"), run).unwrap();
    std::fs::write(dir.join("package.json"), "{\"type\":\"module\"}").unwrap();
    for file in ["wasi-min.js", "vyrn-gpu.js"] {
        std::fs::copy(web.join(file), dir.join(file)).unwrap();
        let Ok(page) = Command::new("node")
            .arg("run.mjs")
            .current_dir(&dir)
            .output()
        else {
            eprintln!("NOTE: no node, so a page's run is unverified on this machine");
            break;
        };
        assert!(page.status.success(), "{file}: {}", norm(&page.stderr));
        assert_eq!(norm(&page.stdout), norm(&cpu.stdout), "{file}");
    }

    let page = |name: &str, import: &str, more: &str| {
        let src = format!(
            "import {{ Gpu }} from \"std/gpu\"\nimport {{ Kernels }} from \"std/gpu/kernels\"\n\
             {import}\nexport extern fn go() -> Int64 {{\n    \
             let Some(dev) = Gpu.open() else {{ return 7 }}\n{more}    \
             return (await dev.fill(9, i -> i))[8]\n}}\n"
        );
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        let map = format!(
            r#"import type {{ Project }} from "std/project"
Project {{ artifacts: ["p": Artifact {{ entry: "{name}", target: "browser" }}] }}
"#
        );
        std::fs::write(dir.join("vyrn.von"), map).unwrap();
        let out = vyrn().arg("check").arg(&file).output().expect("vyrn check");
        (out.status.success(), norm(&out.stderr))
    };
    let (ok, said) = page("gpu.vyrn", "", "");
    assert!(ok, "{said}");
    let (ok, said) = page(
        "both.vyrn",
        "import { Sqlite } from \"std/database/sqlite\"\n",
        "    match Sqlite.open(\"x\") { Ok(_) => { return 1 }, Err(_) => {} }\n",
    );
    assert!(!ok);
    assert!(
        said.contains("it calls a library of another language"),
        "{said}"
    );
    assert!(said.contains("std/database/sqlite.vyrn"), "{said}");
}

/// A project's own `std/narrow-numbers.vyrn` is not std's: its `Float16` adds as it says, in a kernel too,
/// and needs no GPU that computes a `Float16`.
#[test]
fn a_file_of_a_project_with_the_name_of_one_of_std_keeps_its_own_operators() {
    let dir = own_narrow();
    let out = (vyrn().args(["run", "main.vyrn"]).current_dir(&dir))
        .env("VYRN_STD", std_dir())
        .env("VYRN_GPU", "off")
        .output()
        .expect("vyrn run");
    assert_eq!(norm(&out.stderr), "");
    assert_eq!(norm(&out.stdout), "[15, 16, 17] [15, 16, 17]\n");
}

/// The same on a GPU opened for std's `Float16`, where std's operators are instructions.
#[test]
#[ignore = "needs a Vulkan driver and clang (scripts/ci/gpu.sh)"]
fn a_gpu_keeps_the_operators_of_a_file_with_the_name_of_one_of_std() {
    let dir = own_narrow();
    let wasm2c = vyrn_codegen::toolchain::wasm2c_from(&program(""));
    let (simde, _) = vyrn_codegen::toolchain::simde_from(&program("")).expect("simde");
    let out = (vyrn().args(["build", "--set", "std/gpu/spirv.nativeFloat=true"]))
        .args(["main.vyrn", "-o", "own"])
        .current_dir(&dir)
        .env("VYRN_STD", std_dir())
        .env("VYRN_WASM2C", &wasm2c.unwrap().expect("wasm2c").exe)
        .env("VYRN_SIMDE", &simde)
        .output()
        .expect("vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let out = (Command::new(dir.join("own")).env("VYRN_GPU_LOG", "1"))
        .env("VYRN_GPU", &gpu::devices()[0].0)
        .output()
        .expect("the program runs");
    let log = norm(&out.stderr);
    assert_eq!(log.matches(" started 3 lanes").count(), 2, "{log}");
    assert_eq!(norm(&out.stdout), "[15, 16, 17] [15, 16, 17]\n");
}

fn std_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join("std")
}

/// A project with a `std/narrow-numbers.vyrn`, whose `main.vyrn` adds by it in two kernels.
fn own_narrow() -> Scratch {
    let dir = scratch("gpu-own-std");
    std::fs::create_dir_all(dir.join("std")).unwrap();
    std::fs::write(
        dir.join("std/narrow-numbers.vyrn"),
        "export type Float16 = { export v: UInt32 }\n\nimpl Add for Float16 {\n    \
         fn add(self, o: Float16) -> Float16 {\n        \
         return Float16 { v: self.v + o.v * 3 }\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.vyrn"),
        "import { print } from \"std/io\"\n\
         import { Float16 } from \"./std/narrow-numbers\"\n\
         import { Float16 as Half } from \"std/narrow-numbers\"\n\
         import { Gpu } from \"std/gpu\"\n\
         import { Cpu, Kernels } from \"std/gpu/kernels\"\n\n\
         fn tripled(i: Int64) -> UInt32 {\n    \
         return (Float16 { v: UInt32(i) } + Float16 { v: 5 }).v\n}\n\n\
         fn main() -> Int64 {\n    \
         let half = Gpu.open<Half>() ?? Cpu.threads()\n    \
         let whole = Gpu.open() ?? Cpu.threads()\n    \
         let halves = await half.fill(3, tripled)\n    \
         let plain = await whole.fill(3, tripled)\n    \
         print(\"\\{halves} \\{plain}\")\n    return 0\n}\n",
    )
    .unwrap();
    dir
}

/// `vyrn run` holds the C of `std/gpu`, so a program that uses a GPU needs no C compiler.
#[test]
fn a_gpu_program_runs_with_no_c_compiler() {
    let out = (vyrn().arg("run").arg(program("fills.vyrn")))
        .env("CLANG", "/no/such/clang")
        .env("PATH", "")
        .env("VYRN_GPU", "off")
        .output()
        .expect("vyrn run");
    assert!(out.status.success(), "{}", norm(&out.stderr));
}
