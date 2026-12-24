kind: pr
head: docs-match-the-language
title: `vyrn help`, and docs that match the language

- `vyrn help [command]`, `vyrn --help` and `vyrn <command> --help` print the usage screen or one command's part, on stdout with exit 0. `help` is a row of `COMMANDS`, so the text has one home. `vyrn run` still hands `--help` to the program.
- README and `docs/decisions.md` no longer say that higher-kinded types and proof blocks stay out. `docs/language.md` quotes the `ClauseProduct` refusal as `vyrn check` prints it. Two items of `docs/proofs.md` close.

Checked locally: the CLI suite, with 6 tests failing only because this machine has no `wasm2c`; the CLI, census and doc drift tests pass after the last edit; `cargo fmt --check`. The CLI census is re-pinned.
