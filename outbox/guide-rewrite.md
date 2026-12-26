kind: pr
head: docs-rewrite-guide
title: docs(site): rewrite the old guide chapters and add six

The twelve oldest guide chapters are written again, and six new ones cover parts of the language that had no page.

## What changed

- Rewritten: getting started, coming from another language, values, records, ownership, collections, protocols, functions, modules, errors, command-line programs, generators.
- New: conditions and loops, unions and match, streams, operators on your own types, generics, JSON and validation.
- Text that still named the deleted `enum` form is corrected, in the chapters, the editors page and docs/language.md. docs/language.md also said that two modules' exports of one name cannot both be imported; with `as` they can.
- Writing the chapters found two compiler faults, each fixed in its own commit. `impl Eq for T {}` in an imported module was refused where T has a private field. `impl<T> Show for Box<T>` was accepted, and then `print` of a Box failed with an internal error.
- `site/guide/hello.vyrn` is deleted; `first.vyrn` takes its place.

## Numbers

| | before | after |
|---|---|---|
| guide chapters | 22 | 28 |
| guide programs | 38 | 66 |
| search index, gzipped | under 17,400 bytes | 19,903 bytes, ceiling 20,300 |
| refusals lost / gained | | 0 / 0; two wrong failures gone |
| allocations of a check | | no root over 0.1% more, except `examples/genericshow.vyrn` (9,002 to 10,636), which main cannot build |

The commit of the second fix carries `Allocs-Budget: 19%` for that one new program.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`: 2,249 of 2,250 passed; the last was a stale count in forms.tsv, corrected and passing since
- [x] ignored suites: the pins were rewritten and read against main
- [x] corpus diff against main: one new row in wasm-sha256.tsv, no existing module moved
- [x] the site's own tests, its export and the node tests: 98 passed
