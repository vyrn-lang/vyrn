kind: pr
head: fix-hidden-type-variant-clash
base: main
title: fix(frontend): a type no module sees beside a variant of its name links apart

A program is no longer refused because one of its enum variants shares a name with a type that no import of it names.

## What changed

- `resolve_aliases` renames a type apart when another module's enum declares a variant of that name and no module sees both. A module sees a type it declares or imports by name, and a variant whose enum it declares or imports. The rule names no type and no module.
- The case that showed it: `items().map(..)` links `std/map`, which imports `Key` from `std/keys`, so a module that imports `std/html` was refused for the variant `Key` of `Attr`.
- A module that sees both names is refused as before, with the same sentence. `a_variant_named_like_an_imported_type_is_refused` witnesses it.

## Numbers

| | before | after |
|---|---|---|
| lines of `loader.rs` (census) | 7602 | 7639 |
| refusals lost / gained | | 1 / 0 |

The lost refusal is `variant_named_like_a_std_type`: it imports `compile` alone from `std/regex` and never sees the type `Match`. It now runs and prints `compiled`.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo nextest run --release -p vyrn-frontend -p vyrn-cli`: 1,926 of 1,928 passed, and the two census pins are rewritten here
- [x] `given`, `canon`, `syntaxgate`, `fnverdicts`, `leanexport`
- [ ] corpus diff against main: one moved root, named in `Corpus-Moves`
- [ ] CI on this pull request
