kind: pr
head: playground-language-tools
base: main
title: feat(site): the playground formats, tests, renames and shows proofs

The playground's editor does what `vyrn fmt`, `vyrn test`, `vyrn why` and the editor extension do, from the same functions. Its base, #525, is on main.

## What changed

- `vyrn-lsp`'s rename and the CLI's test bodies moved to `vyrn-frontend`, so `play.wasm` calls them instead of copying them.
- Format, Run tests, Go to definition and Rename have keys, and `COMMANDS` in `play-edit.js` is the one list the keys, the buttons and the help read. A `std/` definition opens in a read-only tab.
- A Tests pane shows each `test` block with its state. A Proof and cost pane shows each cost and check row, the proof of a removed check, and a theorem's goal at the cursor.
- Two new templates, `tests` and `proof`.
- A rename to a keyword is refused, in the editor too. It wrote a program that did not parse.
- The pane leaves out the inferred contracts, which are proved over every linked body: with them the answer took 13 s in a browser, without them 0.25 s.

## Numbers

| | before | after |
|---|---|---|
| lines of `vyrn-lsp/src/rename.rs` | 936 | 144 |
| the CLI's walks of a program's declarations | 38 | 33 |
| `play.wasm` | 9.28 MB | 9.48 MB |
| corpus roots | 525 | 527 |
| std names in `vyrn-play` | 3 | 3 |

Pins: the two new roots' rows and the CLI census, and nothing else.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo nextest run --release` on `vyrn-cli`, `vyrn-frontend` and `vyrn-lower`: 1,993 of 2,000 passed. The other seven need `wasm2c`, which this machine lacks
- [x] The ignored corpus judgments: 35 passed
- [x] `cargo test --release` in `compiler/vyrn-play` (30) and `compiler/vyrn-lsp` (189)
- [x] `node --test` over `site/test` and `web/test`: 118 passed
- [x] Every command in Chromium
- [ ] CI, with the seven `wasm2c` tests
