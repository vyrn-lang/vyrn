// Read by `main.rs` and by `build.rs`, which links the same library.

/// The system libraries rustls-ffi's static library needs, as rustls-ffi's
/// `tests/static_libs.rs` lists them per platform, and the sockets of `wasi_socket.c`.
/// Each entry is one argument, so [`native_link_flags`] can drop a repeat.
/// On Windows the library asks for the DLL C runtime; a native binary links the static
/// one, so it runs without the Visual C++ redistributable, fetching or not. On macOS
/// clang links libSystem into every program, so the list leaves out `-lSystem`.
#[cfg(windows)]
const TLS_SYSTEM_LIBS: &[&str] = &[
    "-lws2_32",
    "-ladvapi32",
    "-lbcrypt",
    "-lcrypt32",
    "-lcryptnet",
    "-lkernel32",
    "-lncrypt",
    "-llegacy_stdio_definitions",
    "-lntdll",
    "-luserenv",
    "-lsynchronization",
    "-Wl,/NODEFAULTLIB:msvcrt.lib",
];
#[cfg(target_os = "macos")]
const TLS_SYSTEM_LIBS: &[&str] = &[
    "-Wl,-framework,Security",
    "-Wl,-framework,CoreFoundation",
    "-liconv",
    "-lc",
    "-lm",
];
#[cfg(not(any(windows, target_os = "macos")))]
const TLS_SYSTEM_LIBS: &[&str] = &[
    "-lgcc_s",
    "-lutil",
    "-lrt",
    "-lpthread",
    "-lm",
    "-ldl",
    "-lc",
];
