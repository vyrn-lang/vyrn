kind: pr
head: site-lighter-main-page
base: main
title: feat(site): the main page is a page that scrolls, without the 3D scene

The main page is a plain scrolling page instead of a full-screen WebGL scene, because the scene made the page lag and took over the wheel and touch.

## What changed

- `site/home.von` holds the page: a program the compiler refuses, five points with a program each, run times against C, Rust and node, 15 links to other features and three to the docs.
- The refused programs are `tests/check/main_page_*.vyrn`. The page reads the recorded `.stderr`, which the test `check` compares with a run.
- `vortex.js` and `14-vortex.css` are deleted.
- Install, Explore, Benchmarks and the other pages that were always dark follow the reader's theme, and they show the theme button.

## Numbers

Chromium with software rendering, 5 seconds, no input. The phone size runs with the CPU slowed 4 times.

| | before | after |
|---|---|---|
| frames a second, desktop / phone size | 7.6 / 11.6 | 60 / 60 |
| main thread busy, desktop / phone size | 5.54 s / 5.24 s | 0.06 s / 0.11 s |
| lines, whole pull request | | +491 -1320 |
| refusals lost / gained | | 0 / 0, three new witnesses |

The times after were measured before the GPU section and the feature list were added; both are static HTML.

## Gates

- [ ] `cargo fmt --all --check`: no Rust changed
- [x] `cargo build --release -p vyrn-cli`, 0 new warnings
- [x] `cargo nextest run --release` for `vyrn-cli` and `vyrn-frontend`: 2,177 passed; the other crates run in CI
- [x] ignored suites that read the site (`fnverdicts`, `canon`, `syntaxgate`, `refusaldoc`, `wasmhash`), pins written and read; the wasm manifest did not move
- [x] the site's 117 node tests, its Vyrn tests and the markup rules
- [ ] corpus diff against main: runs in CI
