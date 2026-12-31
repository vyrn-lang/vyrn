//! std's own code checks with addresses of 64 bits too.
//!
//! `std/mem` states the width of an address in two lines, `Addr` and `UAddr`. A
//! module that counts bytes or holds an address in a number of a stated width still
//! compiles today, because both are 32 bits; with the two lines at 64 it does not.

use crate::common::{scratch, vyrn};
use std::path::Path;

/// The modules `std/mem` and `std/runtime` are open to, and the runtime itself.
const MODULES: [&str; 5] = ["runtime", "places", "par", "turns", "task"];

/// What `vyrn check` says of each of [`MODULES`] in the std at `std`.
fn refusals(std: &Path) -> Vec<String> {
    let told = |m: &&str| {
        let out = vyrn()
            .env("VYRN_STD", std)
            .arg("check")
            .arg(std.join(format!("{m}.vyrn")))
            .output()
            .expect("vyrn runs");
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        (!out.status.success()).then(|| text.into_owned())
    };
    MODULES.iter().filter_map(told).collect()
}

fn replaced(file: &Path, from: &str, to: &str) {
    let src = std::fs::read_to_string(file).expect("a std module");
    assert_eq!(src.matches(from).count(), 1, "`{from}` in {file:?}");
    std::fs::write(file, src.replace(from, to)).expect("a copy of std is written");
}

#[test]
fn std_checks_with_addresses_of_64_bits() {
    let dir = scratch("addresses");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
    for entry in std::fs::read_dir(&from).expect("the std tree") {
        let path = entry.expect("a std entry").path();
        if path.is_file() {
            std::fs::copy(&path, dir.join(path.file_name().unwrap())).expect("std is copied");
        }
    }
    let mem = dir.join("mem.vyrn");
    replaced(&mem, "type Addr = Int32\n", "type Addr = Int64\n");
    replaced(&mem, "type UAddr = UInt32\n", "type UAddr = UInt64\n");
    assert_eq!(refusals(&dir), Vec::<String>::new());

    // The check sees an address cut to 32 bits.
    let cut = "    let h = heapBase() + (Addr(cls)";
    replaced(
        &dir.join("runtime.vyrn"),
        &format!("{cut} << addrShift())\n    storeAddr(p,"),
        "    let h = Int32(heapBase())\n    storeAddr(p,",
    );
    let told = refusals(&dir).join("\n");
    assert!(told.contains("found Int32"), "{told}");
}
