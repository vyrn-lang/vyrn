//! What a natively built program that sends requests links beside its host:
//! rustls-ffi's static library and header, and the Mozilla roots of
//! `webpki-root-certs` as one PEM bundle. `vyrn` embeds the three
//! (`nativec::Native::net`) and writes them into `~/.vyrn/cache/native`, so
//! `vyrn build` needs no cargo.
//!
//! The library comes from a cargo of its own, run on this workspace with its
//! Cargo.lock into a target directory under `OUT_DIR`, so its path is known.
//! `cargo rustc --crate-type staticlib` builds it alone: cargo applies LTO to a
//! staticlib only when the crate has no other crate type, and rustls-ffi also
//! declares `lib`. Fat LTO keeps only the code its C functions reach, std's
//! included. rustls-ffi catches panics at its C boundary, so it unwinds.

use std::path::{Path, PathBuf};
use std::process::Command;

include!("src/syslibs.rs");

/// The oldest macOS a native binary runs on. The library's prebuilt
/// `compiler_builtins` objects are built for rustc's minimum, 11.0 on
/// aarch64-apple-darwin and 10.12 on x86_64, so a lower value would link
/// objects built for a newer macOS than the binary states.
const MACOS_MIN: &str = "11.0";

fn main() {
    user32_loaded_when_used();
    shared_hosts();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest.join("../Cargo.toml");
    let lock = manifest.join("../Cargo.lock");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", lock.display());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let target = out.join("rustls-ffi");
    let cargo = std::env::var_os("CARGO").expect("cargo sets CARGO");
    println!("cargo:rustc-env=VYRN_MACOS_MIN={MACOS_MIN}");
    // A jobserver or rustflags of the outer build are not this build's: the
    // first could starve one build of the other's tokens, the second could
    // change what the library holds.
    let mut inner = Command::new(cargo);
    // ring's C and assembly and the Rust objects are built for the native
    // route's macOS, which clang's `-mmacosx-version-min` states (main.rs).
    if cfg!(target_os = "macos") {
        inner.env("MACOSX_DEPLOYMENT_TARGET", MACOS_MIN);
    }
    let built = inner
        .args([
            "rustc",
            "--release",
            "--locked",
            "-p",
            "rustls-ffi",
            "--lib",
        ])
        .args(["--crate-type", "staticlib", "--manifest-path"])
        .arg(&workspace)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_PROFILE_RELEASE_LTO", "fat")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
        .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "3")
        .env("CARGO_PROFILE_RELEASE_PANIC", "unwind")
        .env("CARGO_PROFILE_RELEASE_INCREMENTAL", "false")
        .env_remove("CARGO_MAKEFLAGS")
        .env_remove("MAKEFLAGS")
        .env_remove("MFLAGS")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .status()
        .expect("run cargo for rustls-ffi");
    assert!(built.success(), "cargo could not build rustls-ffi");
    let name = if cfg!(windows) {
        "rustls_ffi.lib"
    } else {
        "librustls_ffi.a"
    };
    let lib = out.join(name);
    std::fs::write(&lib, with_own_names(&target.join("release").join(name))).expect("write TLS");
    // rustls-ffi's build script names its include directory (`links`).
    let include = std::env::var_os("DEP_RUSTLS_FFI_INCLUDE").expect("rustls-ffi names its headers");
    let header = Path::new(&include).join("rustls.h");
    let pem = out.join("roots.pem");
    std::fs::write(&pem, bundle()).expect("write the PEM bundle");
    let mut key = 0xcbf2_9ce4_8422_2325u64;
    for (name, path) in [
        ("VYRN_TLS_LIB", &lib),
        ("VYRN_TLS_H", &header),
        ("VYRN_TLS_ROOTS", &pem),
    ] {
        println!("cargo:rustc-env={name}={}", path.display());
        for b in std::fs::read(path).expect("read a TLS input") {
            key = (key ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
    }
    // Names the cache entries, so a changed library, header or bundle names other ones.
    println!("cargo:rustc-env=VYRN_TLS_KEY={key:016x}");
    ready_hosts(&lib, Path::new(&include), &pem);
}

/// The library at `path` with names of its own for what its Rust code shares with every other
/// Rust library: LTO leaves `rust_eh_personality` and two values of Rust's std beside its C
/// functions, and a program that also holds a Rust library of its own would have them twice.
///
/// The last letter of each name changes, wherever the file says it, so nothing moves and the
/// order of the names stays.
fn with_own_names(path: &Path) -> Vec<u8> {
    use object::read::{archive::ArchiveFile, File, Object, ObjectSymbol};
    let mut lib = std::fs::read(path).expect("read TLS");
    let archive = ArchiveFile::parse(&*lib).expect("TLS is an archive");
    let mut shared: Vec<Vec<u8>> = Vec::new();
    for member in archive.members() {
        let member = member.expect("a member of TLS");
        // The Rust code is one object. The others hold C, and assembly that Rust names.
        if !member.name().starts_with(b"rustls_ffi-") {
            continue;
        }
        let data = member.data(&*lib).expect("a member of TLS");
        let object = File::parse(data).expect("an object of TLS");
        for s in object.symbols() {
            let name = s.name_bytes().expect("a name");
            let own = name.strip_prefix(b"_").unwrap_or(name);
            let shown = own.to_ascii_lowercase().starts_with(b"rustls_");
            if s.is_definition() && s.is_global() && !s.is_weak() && !shown {
                shared.push([name, b"\0"].concat());
            }
        }
    }
    for name in shared {
        let last = name.len() - 2;
        let mut from = 0;
        while let Some(at) = find(&lib[from..], &name) {
            lib[from + at + last] ^= 1;
            from += at + name.len();
        }
    }
    lib
}

fn find(of: &[u8], name: &[u8]) -> Option<usize> {
    of.windows(name.len()).position(|w| w == name)
}

/// Windows loads every library an executable names before its first instruction, and USER32 took
/// 1.2 ms of each run. `vyrn repl` alone calls it, for the clipboard, so the linker's `/DELAYLOAD`
/// loads it at the first call.
///
/// Only a library that one crate names may stand here. Where two spell it apart, as `WS2_32.dll`
/// of the system's import library and `ws2_32.dll` of `windows-sys`, link.exe builds one table,
/// and a call through the second name ends the process (rust-lang/rust issue 166996).
fn user32_loaded_when_used() {
    let target = |of: &str| std::env::var(format!("CARGO_CFG_TARGET_{of}")).unwrap_or_default();
    if target("OS") == "windows" && target("ENV") == "msvc" {
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:user32.dll");
    }
}

/// Compiles the C that `vyrn run` uses too, each from the text a native program's build
/// compiles: the library of `std/gpu`, and `toolchain::WASI_PROCESS_C` without its end, which
/// ties it to the native host's operations.
fn shared_hosts() {
    built_in_library();
    shared_host("process", &["wasi_ops.h", "process.h", "process.c"]);
    if cfg!(target_os = "linux") {
        println!("cargo:rustc-link-lib=dl");
    }
}

/// The C library of `std/gpu`, which `foreign::BUILT_IN` calls, so a program under `vyrn run` needs
/// no C compiler for it.
fn built_in_library() {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std/c");
    for part in ["gpu.h", "gpu_vk.h", "gpu.c"] {
        println!("cargo:rerun-if-changed={}", from.join(part).display());
    }
    cc::Build::new()
        .file(from.join("gpu.c"))
        .compile("vyrn_gpu");
}

/// Builds the host that `vyrn build` puts a program behind (`vyrn_x64::program`), from the
/// texts a native program's build compiles by clang. A second host also holds what few
/// programs use and is large: TLS, with the library
/// `tls`, its header in `include` and the roots `pem`, and the library of `std/gpu`. On a
/// machine `vyrn-x64` writes no program for, the files are empty.
fn ready_hosts(tls: &Path, include: &Path, pem: &Path) {
    let host = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vyrn-codegen/src");
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vyrn-x64/src");
    let read = |from: &Path, part: &str| {
        let part = from.join(part);
        println!("cargo:rerun-if-changed={}", part.display());
        std::fs::read_to_string(&part).expect("read a part of the host")
    };
    let mark = "/* @VYRN_W2C_HEADER@ */";
    let main = read(&host, "wasi_host.c");
    assert!(
        main.contains(mark),
        "wasi_host.c has no place for a program"
    );
    let main = main.replace(mark, &read(&own.join("host"), "program.h"));
    let target = |of: &str| std::env::var(format!("CARGO_CFG_TARGET_{of}")).unwrap_or_default();
    let names = read(&own.join("host"), "names.h");
    let libraries = read(&own.join("host"), "libraries.h");
    let ops = read(&host, "wasi_ops.h");
    let process = ["process.h", "process.c", "wasi_process.c"].map(|p| read(&host, p));
    let texts = [
        // A Windows executable names none of its functions, so a table names them.
        (
            "host",
            if target("OS") == "windows" {
                main + &libraries + &names
            } else {
                main + &libraries
            },
        ),
        ("ops", ops.clone() + &read(&host, "wasi_ops.c")),
        ("tls", ops.clone() + &read(&host, "wasi_tls.c")),
        ("foreign", ops.clone() + &read(&host, "wasi_foreign.c")),
        ("socket", ops.clone() + &read(&host, "wasi_socket.c")),
        ("process", ops + &process.concat()),
        ("memory", read(&own, "memory.c")),
        ("runtime", read(&own.join("host"), "runtime.c")),
    ];
    for part in ["wasm-rt.h", "wasm-rt-impl.h"] {
        read(&own.join("host"), part);
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    const LOWEST: &str = concat!("-mmacosx-version-min=", "11.0");
    let compiler = match (target("OS").as_str(), target("ARCH").as_str()) {
        ("linux", "x86_64" | "aarch64") => {
            let cc = cc::Build::new().opt_level(2).debug(false).get_compiler();
            Some((
                cc.to_command(),
                &["-fPIE", "-pie", "-pthread", "-Wl,--strip-debug"][..],
            ))
        }
        // The names of its functions stay, since a program behind it calls them by these.
        ("macos", "x86_64" | "aarch64") => {
            let cc = cc::Build::new().opt_level(2).debug(false).get_compiler();
            Some((cc.to_command(), &["-pthread", LOWEST][..]))
        }
        // The texts are written for clang, and `cc` finds Microsoft's compiler.
        ("windows", "x86_64" | "aarch64") => {
            let clang = clang();
            if clang.is_none() {
                println!("cargo:warning=found no clang, so `vyrn build --quick` will need one");
            }
            clang.map(|exe| {
                let mut c = Command::new(exe);
                c.arg("-O2");
                (c, &["-lbcrypt", "-lws2_32", "-Wl,/Brepro"][..])
            })
        }
        _ => None,
    };
    for (name, text) in &texts {
        std::fs::write(out.join(format!("ready-{name}.c")), text).expect("write a part");
    }
    let roots = out.join("ready-roots.c");
    std::fs::write(
        &roots,
        roots_c(&std::fs::read(pem).expect("read the roots")),
    )
    .expect("write the roots");
    let gpu = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std/c");
    let part = |name: &str| out.join(format!("ready-{name}.c"));
    // TLS's library is built for the machine that builds.
    let here = std::env::var("HOST") == std::env::var("TARGET");
    let run = |first: &Command, full: bool, args: &[&std::ffi::OsStr]| {
        let mut c = Command::new(first.get_program());
        // A native program's addresses have 64 bits.
        c.args(first.get_args()).arg("-DVYRN_WIDE");
        c.envs(first.get_envs().filter_map(|(k, v)| Some((k, v?))));
        c.arg("-I").arg(own.join("host"));
        if full {
            c.arg("-DVYRN_FULL").arg("-I").arg(include);
            c.arg("-I").arg(&gpu);
        }
        let done = c.args(args).status();
        done.expect("run the C compiler").success()
    };
    for full in [false, true] {
        let name = if full { "full" } else { "host" };
        let to = out.join(format!("ready-{name}.exe"));
        println!(
            "cargo:rustc-env=VYRN_READY_{}={}",
            name.to_uppercase(),
            to.display()
        );
        let Some((first, flags)) = compiler.as_ref().filter(|_| !full || here) else {
            std::fs::write(&to, "").expect("write no host");
            continue;
        };
        let mut files: Vec<PathBuf> = (texts.iter())
            .filter(|(name, _)| full || !["tls", "foreign"].contains(name))
            .map(|(name, _)| part(name))
            .collect();
        let mut args: Vec<&std::ffi::OsStr> = Vec::new();
        if full {
            files.extend([gpu.join("gpu.c"), roots.clone(), tls.to_path_buf()]);
            args.extend(TLS_SYSTEM_LIBS.iter().map(std::ffi::OsStr::new));
        }
        args.splice(0..0, files.iter().map(|f| f.as_os_str()));
        args.extend(flags.iter().map(std::ffi::OsStr::new));
        args.extend(["-o".as_ref(), to.as_os_str()]);
        let built = run(first, full, &args);
        if full && !built {
            // clang then builds the programs that need this host.
            println!("cargo:warning=could not build the host with TLS and the GPU library");
            std::fs::write(&to, "").expect("write no host");
            continue;
        }
        assert!(built, "the C compiler could not build the host");
    }

    // The same as objects, for a program that a linker joins with libraries of its own: those
    // of every such program, of one without TLS and the GPU, and of one with them.
    let mut rows = String::new();
    let mut object = |set: &str, name: &str, from: &Path, full: bool, more: &[&str]| {
        let to = out.join(format!("part-{set}-{name}.o"));
        let Some((first, _)) = compiler.as_ref().filter(|_| !full || here) else {
            return;
        };
        let mut args: Vec<&std::ffi::OsStr> = more.iter().map(std::ffi::OsStr::new).collect();
        args.extend([
            "-c".as_ref(),
            from.as_os_str(),
            "-o".as_ref(),
            to.as_os_str(),
        ]);
        if target("OS") == "linux" {
            args.push("-fPIE".as_ref());
        }
        if target("OS") == "macos" {
            args.push(LOWEST.as_ref());
        }
        assert!(
            run(first, full, &args),
            "could not build {}",
            from.display()
        );
        rows += &format!("({set:?}, {name:?}, include_bytes!({:?})),\n", to);
    };
    for name in ["ops", "foreign", "socket", "process", "memory", "runtime"] {
        object("all", name, &part(name), false, &[]);
    }
    object("plain", "host", &part("host"), false, &["-DVYRN_LIBS"]);
    object("full", "host", &part("host"), true, &[]);
    object("full", "tls", &part("tls"), true, &[]);
    object("full", "gpu", &gpu.join("gpu.c"), true, &[]);
    object("full", "roots", &roots, true, &[]);
    std::fs::write(out.join("host-parts.rs"), format!("&[\n{rows}]\n"))
        .expect("write the list of parts");
}

/// The roots as C, by the names `wasi_tls.c` reads.
fn roots_c(pem: &[u8]) -> String {
    let bytes: Vec<String> = pem.iter().map(u8::to_string).collect();
    format!(
        "#include <stddef.h>\nconst size_t vyrn_roots_pem_len = {};\n\
         const unsigned char vyrn_roots_pem[] = {{{}}};\n",
        pem.len(),
        bytes.join(",")
    )
}

/// The clang of a Windows machine, looked for where `vyrn build` looks for it.
fn clang() -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed=CLANG");
    let named = std::env::var_os("CLANG").map(PathBuf::from);
    let installed = PathBuf::from(r"C:\Program Files\LLVM\bin\clang.exe");
    named
        .into_iter()
        .chain([PathBuf::from("clang"), installed])
        .find(|exe| Command::new(exe).arg("--version").output().is_ok())
}

fn shared_host(name: &str, parts: &[&str]) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vyrn-codegen/src");
    let mut text = String::new();
    for part in parts {
        let part = from.join(part);
        println!("cargo:rerun-if-changed={}", part.display());
        text += &std::fs::read_to_string(&part).expect("read a part of the host");
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let whole = out.join(format!("{name}.c"));
    std::fs::write(&whole, text).expect("write a part of the host");
    cc::Build::new()
        .file(&whole)
        .compile(&format!("vyrn_{name}"));
}

/// Every root of `webpki-root-certs`, PEM-encoded, one after another.
fn bundle() -> String {
    let mut out = String::new();
    for der in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
        out.push_str("-----BEGIN CERTIFICATE-----\n");
        let b64 = base64(der);
        for line in b64.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(line).expect("base64 is ASCII"));
            out.push('\n');
        }
        out.push_str("-----END CERTIFICATE-----\n");
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(A[(n >> (18 - 6 * k)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
