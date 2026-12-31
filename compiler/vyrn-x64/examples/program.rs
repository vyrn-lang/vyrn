//! Writes the finished program of a module: `program HOST MODULE OUT`. A trial of
//! `vyrn_x64::program` on its own; `vyrn build --quick` is what users run.

use std::os::unix::fs::PermissionsExt;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, host, module, out] = &args[..] else {
        panic!("program HOST MODULE OUT");
    };
    let read = |p: &str| std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
    let from = std::time::Instant::now();
    let missing = |n: &str| format!("error: extern `{n}` is not available on this target\n");
    let program =
        vyrn_x64::program::finish([[&read(host); 2]; 2], &read(module), 4, 17 << 20, missing);
    let program = program.unwrap_or_else(|e| panic!("{module}: {e}"));
    std::fs::write(out, program).expect("write the program");
    std::fs::set_permissions(out, PermissionsExt::from_mode(0o755)).expect("make it run");
    eprintln!("{:.1} ms", from.elapsed().as_secs_f64() * 1e3);
}
