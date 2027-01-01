//! Stands in the place of `vyrn` for `quick.sh` on Windows, where no script can: runs
//! `vyrn.real.exe` and adds `--quick` to each build of a native program.

use std::process::{exit, Command};

fn main() {
    let real = std::env::current_exe().expect("a path").with_file_name("vyrn.real.exe");
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "build") && !args.iter().any(|a| a == "--target") {
        args.insert(1, "--quick".into());
    }
    let status = Command::new(real).args(args).status().expect("vyrn.real.exe");
    exit(status.code().unwrap_or(1));
}
