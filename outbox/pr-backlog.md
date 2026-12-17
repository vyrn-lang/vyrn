kind: pr
head: docs-backlog
base: main
title: The backlog and the designs with open work join the repo, each item checked against main

The working notes that lived on one machine (backlog.md, audit-generalize.md, optimizations.md and the design files) become `docs/backlog.md` and `docs/design/`, keeping only what a file or command on main shows open.

## What changed

- `docs/backlog.md`: 95 open items in 20 areas, each naming the file, symbol, refusal or command that shows it open; checked against main at cbe254f. An item leaves the file with the pull request that closes it.
- `docs/design/`: hkt, decouple, backends, layout, builtins, types-ns, regex and proofs-r, copied unchanged because work on each remains; each has its section in the backlog.
- ROADMAP.md drops the std/regex line: anchors, lazy repeats, `{m,n}` and captures are all in `std/regex` (its module doc and `captures`).

## Open versus done, per file

| Source | Open (items in docs/backlog.md) | Done or left out |
|---|---|---|
| backlog.md (455 lines, about 280 entries) | 41, under Language, Safety and effects, Checker and diagnostics, Prover, Lowering, One home, Standard library, Tooling, CI, Repository size, Parked | every other entry: merged, fixed by a later PR, or with no file on main that shows it open |
| audit-generalize.md | 15 | closed: String as a refinement of `std/strings` (#454); `sorted`/`strict` read by shape (#482); `?` through `Fallible` for every type; the `plays_role` cut as a role list (`prelude::UNSPELLED`); Option, Result and Map keep their impls in their homes |
| optimizations.md | 4 | closed: row 7 (#424), row 15 (`fn byteClasses`), rows 1b, 1c and 8a, the declined generator-output rows; left out with no file on main showing them open, each needing a measurement before it returns: rows 2, 2b, 3b, 4, 8 to 13 |
| design-hkt.md | 3 | slices 1 to 5, 7, 8, 11 and 12 landed |
| design-decouple.md, design-backends.md, design-layout.md | 3, 4, 4 | the rest landed (see each backlog section) |
| design-deptypes.md | 0 | done, or carried by hkt and `docs/proofs.md`; not copied |
| design-builtins.md, design-types-ns.md, design-regex.md | 11, 2, 4 | the rest landed |
| design-proofs-r.md | 4 (slices 7, 9, 10, 12) | slices 1 to 6, 8 and 11 landed; the stage 3 theorems reversed its no-`prove`-block rule (`docs/proofs.md`) |
| design-annotations.md, design-fork.md, design-islands.md, design-recordfacts.md | 0 | landed whole; not copied |
| briefs, PR bodies, logs, scripts | | history, left behind |

## Numbers

| | before | after |
|---|---|---|
| lines | | docs/backlog.md +186; docs/design/ 8 files; ROADMAP.md -1 |
| refusals lost / gained | | none / none |

The `forms` census counts every `vyrn` fence under `docs/`, so the design files may move its pin; if CI says so, the `pins` artifact is applied as its own commit. PR 489 adds `docs/design/proofs.md` and may move the same pin.

## Gates

- [x] `cargo fmt --all --check` (no code changed)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no code changed)
- [ ] `cargo nextest run --release --workspace` (CI)
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check` (CI)
- [x] corpus diff against main, empty or explained (no code changed)
