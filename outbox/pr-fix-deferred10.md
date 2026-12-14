kind: pr
head: fix-deferred10
base: main
title: deferred batch 10: value types in options, value constructors, static calls on bounds

Three deferred items, one commit each, each with its witness and refused twin: a result's `Option<Index<xs>>` keeps the payload's rule, `Index<xs>(i)` is an expression, and a type parameter calls its bound's static members.

## What changed

- `9ff1397` + `b38668e`, item 1: `Option<Index<xs>>` at a result joins the rule to the result clause over `@payload(value)`. A None holds it, a Some must prove it, and the caller's Some arm takes it, so `b[i]` there has no check. The witness is `check/a_some_arm_of_a_result_index_option_reads_with_no_check.vyrn`. Refusals: r366 gained (a Some the walk cannot show). r128 keeps its sentence: its program now uses `Array<Index<xs>>`, because the old `Option` program is exactly what this item admits. b38668e brings the allocations back to main's (277 roots, none moved).
- `ac7bfdf`, item 2: `Index<xs>(i)` traps with the type's sentence, and `Index<xs>?(i)` gives an Option, for every value type whose value parameters have type kinds (Index, `Key<m: Map<K, V>>`). r367 refuses a protocol-kind value type, which has no constructor. **BREAKING CHANGE:** r129's sentence now says that a construction writes each argument. The witness is `check/a_value_type_construction_is_an_expression.vyrn`.
- `fcea25b`, item 3: `T.unit()` on any type parameter calls the bound's static member, and a string literal expected as `T: FromString` is built per instance. r368 (new sentence) refuses a static call on an unbound T, and r369 (existing sentence) a literal into a T without FromString. The witness is `check/a_type_parameter_calls_its_bounds_members.vyrn` (exit 14).
- `f0d5a5e`: removes the +19 allocations per root that items 2 and 3 had added.
- Catch-up: main merged in (`31a0450`), clean. No pin moved.
- Item 4 (array protocols) is not here. It waits on a design decision.

## Numbers

| | before | after |
|---|---|---|
| lines: ctor.rs / checker.rs / parser.rs | 1220 / 9961 / 5745 | 1523 / 10019 / 5804 |
| refusals lost / gained | 0 / 4 (r366 to r369) | r129 reworded |
| check-allocs, 277 roots against main | | none moved past 0.1% |

The corpus diff (run 49234061791), every line read: the three new witnesses and r366 to r369 are new roots, and the only shared root that moved is r129's sentence, as stated above.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`: 2031 of 2037 pass locally after the catch-up; the other 6 need wasm2c, which this machine lacks
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`: 24 of 24 locally, every pin unchanged
- [x] corpus diff against main, explained above
