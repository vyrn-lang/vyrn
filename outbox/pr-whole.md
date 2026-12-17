kind: pr
head: feat-whole-body-vcgen
base: main
title: The proof model reads every type, and the kernel proves whole bodies' removed checks

The proof model covers every type (strings as bytes, arrays and records of anything, words and lengths exact), and `vyrn why --cost` names each function whose removed checks the logic kernel proves for the whole body.

## What changed

- The model reads arrays of records, strings as their bytes, arrays of strings and of arrays, records and sums of strings and arrays, records in records, and every other type abstractly with words and lengths exact; a row whose value it does not hold leaves any value there, and a store into a place no slot holds changes nothing it reads. An alias of an array or string reads as what it names; a loop keeps a length a row before it set.
- Soundness fix (1382472): a builtin's or rule's check the model cannot state leaves the body outside the model, so a proof block over it is refused and the check stays (it had removed `bs[0].xs[7]` past a three-element array). Witness added. An operator on arrays is outside the model.
- vcgen bounds its cost: a formula past 2^16 nodes or a goal split past 2^22 premises leaves the body unproved, at a cost no input can raise (some std bodies took over 12 GB before). No proof in the corpus reaches either cap.
- `vyrn why --cost` prints "trap-free: yes, the logic kernel proves its N removed checks" where `vcgen::removed` closes the whole body under the kernel (computed on demand, not in builds); docs/tooling.md states it. The model gate runs only the models that read every row.

## Numbers

| | before | after |
|---|---|---|
| lines | | +2,560 / -156 over 62 files |
| refusals lost / gained | | none / none |
| corpus | | no root output moves; new check witnesses |
| bodies with removed checks proved whole | 0 | 345 of 882 (544 of 2,098 rows), 12 min of vcgen over the corpus |
| allocs | | Allocs-Budget 0.2% (search.vyrn); check-allocs within 0.1% |

Pins moved: tests/cost (6 rows, plus the new whole.txt), cli census and commands, parse diagnostics.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2049/2049)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
