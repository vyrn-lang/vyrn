kind: pr
head: array-resizable-protocols
base: fix-deferred10
title: deferred batch 10, item 4: one protocol states each array clause that was copied

Two constructor protocols in the new fenced module std/arrayprotocols: Resizable { push, pop, swapRemove } and Store { replace }. Their clauses replace the five copies std/arrays held, and nothing generated moves. The coordinator approved the shape, after Max left it to them. Stacked on #475; retarget to main once #475 merges.

## What changed

- `a133a1b`: std/arrayprotocols declares the two protocols, with intrinsic impls for `Array<_>`, `SmallArray<_, N>` and `Array<_, N>` (Store only). The five copied clauses are deleted from std/arrays. prelude::methods reads each impl member as its owner's method and carries the protocol's clause. So the methods and resizes tables, laws.lock and docs/api/std/arrays.md keep the same rows in a new order, and `xs.push` stays the builtin row `@push`.
- `d179a0d`: the std-names paths pin grows by hand from 58 to 60, for the new module's path in the fence and in include_str, and canon goes from 497 to 498 roots.
- The protocols sit in their own module, because putting them in std/arrays or std/builtins made every linking program parse them (+3% allocations on mapkeys). They are not yet bounds a program can name, which would need generic dispatch to builtin rows.

## Numbers

| | before | after |
|---|---|---|
| postulated clauses | 17 | 12 |
| std-names paths pin | 58 | 60 (grown by hand, reason above) |
| canon roots | 497 | 498 |
| refusals lost / gained | 0 / 0 | |

Witness: the elide test `each_array_takes_its_protocols_clauses`. There, push proves the last-slot read on both SmallArray and Array, and the twin, a read past the end after pop, keeps its check.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (CI run 49290529896, both shards)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`: wasm bytes, compiled run and allocations pass
- [x] corpus diff: this slice moves no root. The only line is r129, which #475's Corpus-Moves trailer covers
