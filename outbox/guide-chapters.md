kind: pr
head: proof-and-task-pages
title: docs(site): chapters on proofs, tasks, files, patterns and logging

The guide gains ten chapters for features that work today and had none.

## What changed

- A group "Proofs" of six chapters: rules the compiler proves, helping the prover, a first theorem, induction and cases, laws, and a proved module with what a proof means and what it leaves out.
- Four chapters under "Programs": waiting and tasks, files, regular expressions, logging.
- The `pagesays` test runs each `$ vyrn ..` line of a code block under `site/content/` and holds the block to what the command prints. `site/refused/` holds the two programs a page shows being refused.
- `vyrn why --goals` and the editor's goals no longer place the steps of a proof that a protocol gives (a derived `LawfulEq`) at lines of the impl's file, with empty tactic names and raw kernel terms. The report says the protocol's tactics prove it.

Visible on pages that exist today: the guide's sidebar lists the new chapters, and "Chapter N of 12" becomes "of 22". The two new CSS rules match only the new chapters; I counted their matches over all 152 exported pages.

## Numbers

| | before | after |
|---|---|---|
| guide chapters | 12 | 22 |
| refusals lost / gained | | 0 / 0 |
| search index, gzipped (ceiling) | (13,000) | 14,368 (14,700) |
| search index, raw bytes (ceiling) | (90,000) | 94,463 (96,000) |

`scripts/check-allocs.sh` against 9fb0fd6a passes at 0.1% on 323 roots.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`
- [ ] `cargo nextest run --release --workspace`: 2,203 of 2,221 pass on this machine. The other 18 stop at "could not find `wasm2c`", which it lacks, so CI decides them.
- [ ] Ignored suites: the censuses, canon, syntaxgate, fnverdicts, refusaldoc, tacticdoc, logicimages and wasmhash pass, and so does the LSP suite. The others were not run here.
- [ ] Corpus diff: not run here. The change adds roots and is meant to move no existing one.
- [ ] The site's node tests: those that load `play.wasm` were not run here, because it was not built.
