kind: pr
head: fix-returned-if-frees-moved-value
base: main
title: fix(lower): a returned `if` releases a value only where it was not moved

This is a memory-safety fix: `return if c { Some(s) } else { None }` freed `s` in the branch that returned it, so the caller read freed memory.

## What changed

- The lowering ends each branch of a returned `if` or `match` with a return. Those returns shared the statement's key, so a release one branch owed also ran in the branch that had moved the value. Each branch's return is now an exit of its own, keyed by the branch's value.
- `Kernel::name_end` had a special case that filed such a release per arm. It covered a `match`, not an `if`, and it left out temporaries and records with a moved field. It is deleted.
- A `return` row names its statement beside its exit, so a refusal keeps its column.

## Numbers

| | before | after |
|---|---|---|
| free audit of the new test's program | double or foreign free | clean, no leak |
| example programs whose wasm holds other instructions | | 0 |
| example hashes that move, for the order of two instructions | | 155 |
| refusals lost / gained | | 0 / 0 |

The test covers a returned `if`, `else if` and `match`, one inside the other, a binding, an assignment, a `?`, a loop turn, a `consume` parameter, and a record with moved fields.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release`, except seven tests that need `wasm2c`, which this machine lacks; the new test's engine half passes here
- [x] ignored suites: the censuses, the parser, the verdicts, provenance and the wasm hashes, written and read
- [ ] corpus diff against main, empty or explained: left to CI
