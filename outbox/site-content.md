kind: pr
head: site-content-as-data
base: feat-static-export
title: feat(site): chapters are Markdown files, and the lists are one data file

The guide's chapters are Markdown files with a typed header, and the site's areas, groups, icons, menu, page titles and moved addresses are one data file. It is built on #517.

## What changed

- `std/content` is new. `from von("./site.von")` loads a VON document as a value of the record type its header names. `from content(dir, module, header)` loads each Markdown file under a directory with a header of a record type. The compiler checks the files' own text, so a wrong field or a value a `where` clause refuses is an error at its line of that file.
- `site/content/<area>/<page>.md` holds the 19 chapters, and `site/site.von` holds the lists. An area is a directory, so no header repeats it. The programs a chapter shows stay `.vyrn` files the chapter links to.
- One `[area]/[page]` template replaces three copies. `docs/tooling.md` says how to add a page.
- `lex()` answers one error token for text that does not lex, where it answered nothing. A generator may import one that takes an integer.

## Numbers

| | before | after |
|---|---|---|
| lines in `site/app` and `site/export.vyrn` | | 686 fewer |
| exported pages | 121 | 122 |
| exported files equal, of 502 | | 386 |
| equal but for the new sidebar row and quotes written plain | | 77 |
| that differ | | 39 |

The 39: the area index pages key their list by address, and the Tooling index says the Editors page's own description. The generators chapter shows `schemaOf<T>()`, whose `<T>` was lost as a tag. The ownership chapter writes one code span correctly. The sitemap, search index, graph and reference list the new module, and the page data carries the new shape.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`, except six tests that need `wasm2c`, which this machine lacks
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check`: the pins that move are rewritten, the rest in CI
- [ ] corpus diff against main, empty or explained: left to CI
