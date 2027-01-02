//! `region in a { .. }` takes its memory from an allocator the program writes (`std/allocators`). The
//! programs under `tests/allocators/` run on every host under the free audit, and each wrong
//! allocator below ends with a message before its block reaches the program.

use super::waits::on_every_host;
use crate::common::*;
use std::path::{Path, PathBuf};

fn program(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/allocators")
        .join(name)
}

/// Runs `file` under the free audit: its exit code, output and errors.
fn run(file: &Path) -> (Option<i32>, String, String) {
    let out = vyrn()
        .arg("run")
        .arg(file)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    (out.status.code(), norm(&out.stdout), norm(&out.stderr))
}

#[test]
fn a_value_keeps_its_memory_after_its_region() {
    let want = "page of 10 row 9-0-1-2-3 9\npage of 2 row 1-0-1-2-3\npage of 5! none\nrow 4-0-1-2-3\n8 277\n";
    let got = run(&program("ways_out.vyrn"));
    assert_eq!(got, (Some(0), want.to_string(), String::new()));
    let hosts = on_every_host(&program(""), "ways_out.vyrn");
    assert_eq!(hosts, format!("exit Some(0)\n{want}"));
}

/// A full region runs its `else` with every outside name as it was, on each host. A region
/// inside another, a loop of regions and a function the region calls each give up in turn.
#[test]
fn a_full_region_runs_its_else() {
    let want = "100 6 6 r6 2 2 first\n\
                8 5 9 xy 1 1 ab\n\
                122 6 6 r6 2 2 first\n\
                8 52036\n\
                16 44136\n\
                100 100.\n\
                10 100.\n\
                outer full.\n\
                outer full.\n\
                text small, text big and full\n\
                208 -1 248\n\
                122 <li>0</li>\n\
                -2 <li>0</li>\n\
                0 none\n";
    let got = run(&program("other.vyrn"));
    assert_eq!(got, (Some(0), want.to_string(), String::new()));
    let hosts = on_every_host(&program(""), "other.vyrn");
    assert_eq!(hosts, format!("exit Some(0)\n{want}"));
}

/// No job of such a region is left running, and none of its arrays stays on a device.
#[test]
fn a_full_region_leaves_no_job_running() {
    let want = "332 139 139\n2004020\n2004020\n440 -1\n";
    let got = run(&program("other_threads.vyrn"));
    assert_eq!(got, (Some(0), want.to_string(), String::new()));
    let hosts = on_every_host(&program(""), "other_threads.vyrn");
    assert_eq!(hosts, format!("exit Some(0)\n{want}"));
}

/// A region of a task gives up while other tasks wait, and 2,000 regions in a row give up 100
/// calls deep.
#[test]
fn a_full_region_leaves_each_function_it_called() {
    let rows = (0..20).map(|i| format!(" {i}")).collect::<String>();
    let want = format!("beforerow{rows}\nbefore full\n0\n0\n0\n0\n0\n3480\n2000\n");
    let got = run(&program("other_tasks.vyrn"));
    assert_eq!(got, (Some(0), want.clone(), String::new()));
    let hosts = on_every_host(&program(""), "other_tasks.vyrn");
    assert_eq!(hosts, format!("exit Some(0)\n{want}"));
}

/// No row reads the allocator after its region opens, and the region still holds its slot.
#[test]
fn a_region_holds_the_slot_of_its_allocator() {
    let got = run(&program("down.vyrn"));
    assert_eq!(got, (Some(0), "Ada and Grace\n".to_string(), String::new()));
}

#[test]
fn an_allocator_places_the_arrays_of_a_device() {
    let got = run(&program("kernels.vyrn"));
    assert_eq!(got, (Some(0), "4399946\n".to_string(), String::new()));
}

/// The host restores the region word around each test, so a trap in a region leaves it.
#[test]
fn a_trap_in_a_region_leaves_it() {
    let out = vyrn()
        .arg("test")
        .arg(program("a_trap_leaves_a_region.vyrn"))
        .output()
        .expect("vyrn test");
    let said = norm(&out.stdout) + &norm(&out.stderr);
    for want in [
        "\"a trap leaves a region open\" ... FAILED: left inside",
        "\"no room\" ... FAILED: a region's allocator has no room for a block",
        "\"the next test allocates from the heap\" ... ok",
    ] {
        assert!(said.contains(want), "{want}\n{said}");
    }
}

const IN_USE: &str = "a region's allocator placed a block over memory in use";
const OUTSIDE: &str = "a region's allocator placed a block outside its room";
const FULL: &str = "a region's allocator has no room for a block";
const ROOM: &str = "a region's allocator has between 0 and 134217727 units of room";

/// What `place` answers on call `self.n`, the room, and the message; empty where the allocator
/// is right.
const PLACES: &[(&str, &str, &str)] = &[
    ("Some(0)", "3000", IN_USE),
    // Each block starts inside the one before it.
    ("Some(self.n - 1)", "3000", IN_USE),
    ("Some(0 - 7)", "3000", OUTSIDE),
    ("Some(3000)", "3000", OUTSIDE),
    ("Some(2999)", "3000", OUTSIDE),
    ("Some(9223372036854775807)", "3000", OUTSIDE),
    ("Some(0 - 9223372036854775807)", "3000", OUTSIDE),
    ("None", "3000", FULL),
    ("Some(0)", "0 - 1", ROOM),
    ("Some(0)", "2147483648", ROOM),
    // From the end down, with units left between the blocks.
    ("Some(3000 - self.n * 300)", "3000", ""),
];

#[test]
fn a_wrong_allocator_ends_the_program() {
    let dir = scratch("wrong-allocators");
    let file = dir.join("s.vyrn");
    for (place, room, want) in PLACES {
        let source = format!(
            r#"import {{ print }} from "std/io"
import {{ Places }} from "std/allocators"

type Mine = {{ n: Int64 }}

impl Places for Mine {{
    fn room(self) -> Int64 {{ return {room} }}
    fn place(modify self, units: Int64) -> Option<Int64> {{
        self.n = self.n + 1
        return {place}
    }}
    fn free(modify self, at: Int64, units: Int64) {{}}
    fn reset(modify self) {{ self.n = 0 }}
}}

fn text(n: Int64) -> String {{ return "t\{{n}}" }}

fn main() -> Int64 {{
    let mut a = Mine {{ n: 0 }}
    region in a {{
        let x = text(1)
        let y = text(2)
        print(x + y)
    }}
    return 0
}}
"#
        );
        std::fs::write(&file, source).unwrap();
        let (code, out, err) = run(&file);
        match *want {
            "" => assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "t1t2\n", "")),
            want => assert!(
                code != Some(0) && out.is_empty() && err.contains(want),
                "{place} of {room}: {code:?} {out} {err}"
            ),
        }
    }
}

/// What the compiler calls to open, fill and end a region takes bare addresses, so no program
/// can import it.
#[test]
fn the_functions_over_addresses_are_closed_to_programs() {
    let dir = scratch("allocator-doors");
    for name in ["open", "abandon", "close", "allocate", "release"] {
        let file = dir.join("door.vyrn");
        let src = format!(
            "import {{ {name} }} from \"std/allocators\"\nfn main() -> Int64 {{ return 0 }}\n"
        );
        std::fs::write(&file, src).expect("write the program");
        let (code, _, says) = run(&file);
        assert_eq!(code, Some(1), "{name}: {says}");
        assert!(says.contains(&format!("`{name}`")), "{name}: {says}");
    }
}
