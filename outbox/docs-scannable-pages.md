kind: pr
head: docs-scannable-pages
title: docs(site): pages that can be scanned, with notes on lines and diagrams

The docs pages state facts about a line beside that line, and read Markdown and colour code with std.

## What changed

- An ordered list after a program becomes numbered notes on its lines when each item quotes the program. A quote that the program lacks stops the build. Vyx examples take notes too.
- A link to `b.vyrn#a` marks the lines that `b` adds to `a`, found with `std/textdiff`.
- `site/pictures.von` holds 16 diagrams as data. `site/app/pictures.vyrn` draws them in the page's colours, light and dark, and writes them as text in the Markdown copies.
- All pages of the guide, how-to, web, Vyx and tooling areas are rewritten in that form. The editors page is a Markdown page, and `site/editors.von` with its component and its types is deleted.
- Inline code is no longer copied on a click. The sidebar is wider and shows its scrollbar.
- The site's own Markdown reader and highlighter are deleted. It uses `std/markdown` and `std/highlight` (branch `docs-use-std-markdown`).
- `std/highlight` colours the program of a shell command, and reads an address with `#` as one word.
- A test refuses a paragraph with more than 45 words or more than two pieces of code. AGENTS.md states the rules.

## Numbers

Base: 4c77e6fcb, the head of #595.

| | before | after |
|---|---|---|
| dense paragraphs | 202 of 665 | 0 |
| corpus roots | 2,630 | 2,631 |
| roots that answer differently | | 0 |
| allocations, build of the site | 10,228,742 | 10,233,273 (+0.044%) |
| ceiling of style.css, raw | 100,000 | 102,000 |

Roots gone: `site/app/{editors,fencecode,fences,languages}.vyrn`. New: `site/app/{density,marks,pictures}.vyrn`, `site/guide/{gpumap,webredirect}.vyrn`.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`: 2,343 passed
- [x] ignored suites and the wasm manifest: 141 passed, pins and manifest written on this tree
- [x] corpus diff against the base, explained above
- [x] site: every `vyrn test`, and 304 node tests
- [ ] Windows and macOS: not run here
