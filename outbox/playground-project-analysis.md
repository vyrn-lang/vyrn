kind: pr
head: playground-project-analysis
title: fix(site): the playground's editor answers from every tab of the project

Completion, hover and signature help in the playground see the project's other tabs, as checking and running already did.

## What changed

- `play_complete`, `play_hover` and `play_signature` take the project after the text, read by the same `with_project` as `play_compile`.
- `play-intel.js` passes the project of the tab its editor shows.

## Numbers

| | before | after |
|---|---|---|
| members offered on a type another tab declares (two fields) | 0 | 2 |
| refusals lost / gained | 0 | 0 |

## Gates

- [x] `cargo test --release` in `compiler/vyrn-play`: 24 passed
- [x] `node --test site/test/play*.test.mjs`: 34 passed, with `play.wasm` built from this branch
- [x] The two-tab completion, shown in Chromium
- [ ] CI
