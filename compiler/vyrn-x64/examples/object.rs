//! `object MODULE OUT`: writes `OUT.o` for a finished module and `OUT.c`, its host.

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        return Err("usage: object MODULE OUT".into());
    };
    let wasm = std::fs::read(&from).map_err(|e| format!("{from}: {e}"))?;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let made = vyrn_x64::object::compile(vyrn_x64::target::Arch::X64, &wasm, threads)?;
    let host = vyrn_codegen::toolchain::wasi_host_c(&made.header, &[]);
    for (end, bytes) in [("o", made.elf.as_slice()), ("c", host.as_bytes())] {
        std::fs::write(format!("{to}.{end}"), bytes).map_err(|e| format!("{to}.{end}: {e}"))?;
    }
    Ok(())
}
