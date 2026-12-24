kind: pr
head: html-spec-data
base: main
title: feat(std): check HTML nesting and ids across vyx components

HTML's elements, attributes and content models become one data file, and `std/vyx-hints` uses it to report an element or an id that is wrong only once two components are put together.

## What changed

- `std/htmlspec.json` holds the facts, `std/htmlspec` types them, and `std/embed` is a generator that links any file's text as a constant. 15 functions of comparisons leave `std/vyx-hints`.
- `std/vyx-hints` replaces each component call by its template and each `<slot/>` by the caller's children. `html/content-model` is a new error, for example a `<button>` from `<Btn>` inside an `<a>`. `a11y/dup-id` covers an id a page renders twice. The hand-written `<tbody>` rule is gone, because the data states it.
- The playground bundles every file of `std/` but the locks. It lacked the error catalogues of `std/graphql` and `std/regex`.
- `docs/design/components.md` is the design of the component library this starts.
- BREAKING CHANGE: the code `html/prefer-tbody` is gone; `html/content-model` reports what it did.

## Numbers

| | before | after |
|---|---|---|
| `std/vyx-hints.vyrn` lines | 2078 | 1412 |
| `std/htmlspec.json` lines | 0 | 642 |
| verdicts that differ after the move to data, of 43,338 lines | | 0 |
| new reports on the 29 components of `site/` and the 20 of `examples/` | | 0 |
| `vyrn check site/markup.vyrn` after one page is edited, median of 9 | 115 ms | 145 ms |

## Gates

- [x] `vyrn test std/vyx-hints.vyrn`: 36 passed
- [x] `cargo nextest run --release -p vyrn-frontend`: 766 passed once `std/laws.lock` was written again
- [ ] `cargo nextest run --release -p vyrn-cli`: 6 of 1162 fail on a machine with no `wasm2c`, so CI decides them
- [ ] CI
