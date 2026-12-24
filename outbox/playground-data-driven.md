kind: pr
head: playground-data-driven
base: playground-compiler-worker
title: refactor(site): the playground's templates and file kinds are data

The playground's templates are files every gate compiles, and the compiler says what each tab is. Built on `playground-compiler-worker` (#522), with `playground-template-imports` (#510) merged in.

## What changed

- `site/play/templates.json` lists the templates, and each has a folder of real files. A template of several files opens as a folder: the modules one now has two.
- `play_files` answers each tab's kind, language name and icon from the nearest `vyrn.json` and from `editor/vscode/package.json`.
- The page's own copies of those rules are deleted: `play-langs.js`, its test, the extension list and the unused template picker.

## Numbers

| | before | after |
|---|---|---|
| lines of `site/app/play.vyrn` | 145 | 65 |
| corpus roots | 510 | 518 |
| std names in `vyrn-play` | 4 | 3 |
| refusals lost / gained | 0 | 0 |

Pins: the eight new roots and `site/app/play.vyrn`'s own rows moved, and nothing else.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo test --release` in `compiler/vyrn-play` (26) and `compiler/vyrn-lsp` (201)
- [x] `node --test "site/test/*.test.mjs"`: 88 passed
- [x] Templates, a project language's icon, and `.syntax`, `.von` and plain tabs, in Chromium
- [ ] CI, with the six workspace tests that need `wasm2c`
