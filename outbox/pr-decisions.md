kind: pr
head: docs-backlog-decisions
base: main
title: The backlog records the decisions on protocol requirements, map keys, SIMD and SmallArray

Four generalize-audit items in `docs/backlog.md` gain the decisions of 2026-12-17, so the tracks that take them start from the decided design.

## What changed

- Protocol implication (`CHAIN` in `prelude::grants`): neither kept nor dropped. Protocol requirements become a general feature: `protocol Ord: Eq` and `protocol Num: Ord` declared in std, the checker derives what a bound grants from the declarations for any protocol, a user's included (witness: a user protocol requiring `Show`), and the hardcoded chain is deleted. `T: Num` keeps working with no extra bounds.
- Map keys hash through their `Hashable` impl for every key type; String keeps its speed through its own impl.
- The five SIMD intrinsics become one `Simd<T, N>` over const generics.
- `SmallArray` becomes a std type over const generics and inline arrays.
- Each of the last three rewrites shows fuel, allocations and wasm size equal to or better than main, or states a budget with its reason.

Stacked on #490: queue after it merges; until then the diff shows #490's commits too.

## Numbers

| | before | after |
|---|---|---|
| lines | | docs/backlog.md +6 / -5 |
| refusals lost / gained | | none / none |

## Gates

- [x] `cargo fmt --all --check` (no code changed)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no code changed)
- [ ] `cargo nextest run --release --workspace` (CI)
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check` (CI)
- [x] corpus diff against main, empty or explained (no code changed)
