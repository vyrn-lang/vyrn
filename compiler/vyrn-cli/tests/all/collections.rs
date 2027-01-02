//! The modules of std that hold many values, seen from a program: what its own types print,
//! and what a call that cannot be answered says.

use crate::common;
use common::{norm, scratch, vyrn};

/// What `vyrn run` of `src` prints. It has to end well.
fn prints(src: &str) -> String {
    let dir = scratch("collections");
    std::fs::write(dir.join("main.vyrn"), src).expect("write the program");
    let out = vyrn().args(["run", "main.vyrn"]).current_dir(&dir).output();
    let out = out.expect("run vyrn");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    norm(&out.stdout)
}

/// A private type of a std module renames a program's type of that name where the program
/// prints it, so a type of a std test has a name no program takes.
#[test]
fn a_programs_type_prints_under_its_own_name() {
    let said = prints(
        r#"import { print } from "std/io"
import { Heap } from "std/collections/heap"
import { Set } from "std/collections/set"
import { Asc, sort } from "std/sorting"
import { fromArray, merge } from "std/stream"

type Job = { day: Int64 }
type Cell = { day: Int64 }
type Tagged = { day: Int64 }
type Row = { day: Int64 }

impl Ord for Job {
    fn less(self, other: Job) -> Bool {
        return self.day < other.day
    }
}

fn main() -> Int64 {
    print("\{Heap.of([Job { day: 1 }]).peek()}")
    print("\{Set.of([Cell { day: 2 }])}")
    print("\{sort<Asc<Tagged, day>>([Tagged { day: 3 }])}")
    for r in merge(fromArray([Row { day: 4 }]), fromArray([Row { day: 5 }])) {
        print("\{r}")
    }
    return 0
}
"#,
    );
    assert_eq!(
        said,
        "Some { value: Job { day: 1 } }\n{Cell { day: 2 }}\n[Tagged { day: 3 }]\nRow { day: 4 }\nRow { day: 5 }\n"
    );
}

/// Holds `src` to print `before` and then end with an error that says `says`.
fn ends(src: &str, says: &str) {
    let dir = scratch("collections");
    std::fs::write(dir.join("main.vyrn"), src).expect("write the program");
    common::ends(&dir, says);
}

/// The memory of an ended stream goes to the next one, which may be another client's.
#[test]
fn a_copy_of_an_ended_stream_reads_no_other_stream() {
    ends(
        r#"import { print } from "std/io"
import { fromArray, keep, keptEnd, keptNext } from "std/stream"

fn main() -> Int64 {
    let mine = keep(fromArray(["a", "b"]))
    let copied = mine.copy()
    keptEnd(mine)
    let other = keep(fromArray(["secret"]))
    print("before")
    print(keptNext(copied) ?? "nothing")
    keptEnd(other)
    return 0
}
"#,
        "handle is not alive",
    );
}

#[test]
fn a_kept_stream_is_ended_once() {
    ends(
        r#"import { print } from "std/io"
import { fromArray, keep, keptEnd } from "std/stream"

fn main() -> Int64 {
    let mine = keep(fromArray(["a", "b"]))
    let copied = mine.copy()
    keptEnd(mine)
    print("before")
    keptEnd(copied)
    return 0
}
"#,
        "handle is not alive",
    );
}

/// What `vyrn check` says against `src`.
fn refused(src: &str) -> String {
    let dir = scratch("collections");
    std::fs::write(dir.join("main.vyrn"), src).expect("write the program");
    let out = vyrn()
        .args(["check", "main.vyrn"])
        .current_dir(&dir)
        .output();
    let out = out.expect("run vyrn");
    assert!(!out.status.success(), "{}", norm(&out.stdout));
    norm(&out.stderr)
}

/// `vals` and `dense` keep one order, and a push into one alone makes `get` answer another
/// element than the handle names.
#[test]
fn a_slab_is_changed_by_its_members_alone() {
    let said = refused(
        r#"import { Slots } from "std/collections/slots"

fn main() -> Int64 {
    let mut s: Slots<Int64> = Slots.new()
    s.vals.push(5)
    let h = s.insert(7)
    return s.get(h) ?? 0
}
"#,
    );
    assert!(said.contains("field `vals` is private"), "{said}");
}

/// Such a number took 2 GiB and a second before the program stopped.
#[test]
fn a_bit_set_refuses_a_number_no_array_has_room_for() {
    ends(
        r#"import { print } from "std/io"
import { BitSet } from "std/collections/bit-set"

fn main() -> Int64 {
    let mut s: BitSet = [1]
    print("before")
    let _ = s.add(1 << 45)
    return 0
}
"#,
        "a BitSet holds numbers below 17179869056, and 35184372088832 is not one",
    );
}

/// A record with the field `capacity` hid the argument of that name in the code `@columns`
/// wrote.
#[test]
fn a_record_has_columns_whatever_its_fields_are_called() {
    let said = prints(
        r#"import { print } from "std/io"
import { columns } from "std/collections/columns"

@columns
type Tank = { capacity: Int64, out: String, c: Int64, v: Int64, i: Int64 }

fn main() -> Int64 {
    let mut tanks = tankColumns(2)
    pushTank(tanks, Tank { capacity: 1, out: "a", c: 2, v: 3, i: 4 })
    print("\{tankAt(tanks, 0)}")
    return 0
}
"#,
    );
    assert_eq!(said, "Tank { capacity: 1, out: a, c: 2, v: 3, i: 4 }\n");
}

#[test]
fn columns_says_in_one_sentence_what_it_cannot_lay_out() {
    for (row, why) in [
        ("type Row = {}", "which has no field"),
        ("type Row<T> = { a: T, b: Int64 }", "which is generic"),
        ("type Row = Int64", "which is no record type"),
        (
            "type row = { a: Int64 }",
            "a type name that begins with a capital",
        ),
    ] {
        let said = refused(&format!(
            "import {{ columns }} from \"std/collections/columns\"\n\n@columns\n{row}\n\n\
             fn main() -> Int64 {{\n    return 0\n}}\n"
        ));
        assert!(said.contains(why), "{row}:\n{said}");
        assert_eq!(said.lines().count(), 1, "{row}:\n{said}");
        assert!(said.starts_with("main.vyrn:3:"), "{row}:\n{said}");
    }
}
