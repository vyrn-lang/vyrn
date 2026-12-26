kind: pr
head: docs-servers-and-speed
title: docs(site): servers, speed, tooling, how-tos and three projects

The parts of Vyrn that had no page get one, and a new section shows how to do one job at a time. It holds PR 558 and lands after it.

## What changed

- Guide, new: find what is slow, work on every CPU, the GPU, SIMD, dates and random numbers. Records also covers a field worked out on demand.
- Web, new: pages and routes, translations, APIs (typed calls, REST, GraphQL, OpenAPI), live updates. Rewritten: views, styling, a web server.
- Tooling, rewritten: commands, projects, tests.
- How-to, a new section. Six short pages: text, encodings, sorting and grouping, graphs, a directory walk, requests. Three projects built from small modules with tests: a calculator, a to-do list, a guest book. A last page picks the programs of `examples/` worth reading.
- The site matched a program to a std function by the bare member name. It now matches `Gpu.open(` by its type, so two types may share a member name.

## Numbers

| | before (PR 558) | after |
|---|---|---|
| guide, web, tooling, how-to pages | 28, 3, 3, 0 | 33, 7, 3, 10 |
| programs shown | 66 | 101 |
| search index, gzipped | 20,838 bytes, ceiling 21,200 | 24,774 bytes, ceiling 25,400 |
| compiler and std source | | unchanged |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`: 2,253 passed
- [x] ignored suites: 107 pin tests and wasmhash; the pins were rewritten, and no wasm row moved
- [x] LSP suite: 190 passed
- [x] the site's own tests, its export and the node tests: 99 passed, with every runnable program compiled by the playground
