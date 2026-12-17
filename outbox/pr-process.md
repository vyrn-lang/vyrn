kind: pr
number: 489
title: The proof plan and the lead's lessons join the repo, and a stage closes only on evidence

The proof design and its stages enter the repo as a checklist checked against main, and AGENTS.md makes a thread show evidence for what it claims and for what it marks done.

## What changed

- `docs/proofs.md`: every stage of the proof design with its exit criteria as a checklist, each done item with the PR that did it and the file or command that shows it, each open item with what shows it open. Checked against main at 3d47f35: 28 done, 19 open.
- `docs/design/proofs.md`: the design of 2026-12-11, copied unchanged, so threads read it instead of summaries.
- AGENTS.md, Mindset: before stating what the code has or lacks, check it and name the file or command; an unchecked claim is labelled a guess.
- AGENTS.md, How a track runs: a stage or plan item closes only when each exit criterion is shown met by a command and its output, or a file, never by a PR title. After a stage merges, an agent that wrote none of it audits it against `docs/proofs.md` and files each gap as a new item.
- AGENTS.md, Rules for the code: a temporary exception or an "until X" rule is a check that fails when X lands or the exception grows, never prose. The Lean ASCII exemption now points at `compiler/vyrn-logic/tests/ratchet.rs`.

Open items the audit found in stage 3, which was marked done: `Int` and the rest of std/logic (`Int64`, `Run`, `Lin`, `Cert`) are still Lean in `Logic.lean` (5,119 lines); decision 48 and the 2026-11-25 rule are not rewritten; decisions.md line 632 still says std/logic is Lean "until stage 3". Elsewhere: `calc` and `auto` do not exist, B4, B6 and the array form of B3 have no witness, `perm`, the Map model and `sameKeys` are absent, and the erasure pin was never written.

This PR depends on `compiler/vyrn-logic/tests/ratchet.rs` (branch proofs-vyrn-foundation): queue it after that test lands.

## Lessons from lessons-for-repo.md

Each of the 32 lessons was checked against main; 25 went into a doc, 7 did not.

- AGENTS.md, Fast: 1 (the layer that runs; LLVM hid a 13x lowering), 2 (the black box takes the input), 3 (a census names a mechanism, not its cost), 5 (an analysis change behind an environment variable).
- AGENTS.md, the gate list: 7 (git archive trees reuse one binary), 20 (the debug overflow, #204), 21 (wasmhash unset checks nothing), 22 (autosquash drops pin fixups; the re-pin line that advised autosquash is replaced), 23 and 24 (GitHub ignores the pin driver; a PR run tests the merge), 25 (check-allocs reads main at gate time), 26 (a dead runner), 27 (the `vyrn-genwasm` fmt line the short list missed).
- AGENTS.md, Who does what and How a track runs: 28 (refusal number ranges), 29 (branch handover), 30 (a deleted branch closes its PR), 31 (check main before a backlog item; the fixing PR closes its line).
- docs/compiler.md, Where a change goes: 13 (a seeded row is the builtin's meaning), 15 and 16 (binders shadow parameters; a record fact follows the value), 17 (std is judged by checking its own file).
- docs/tooling.md: 8, 9 and 11 (measure the server on its own path, pin Unix paths, the trace setting and `vscode-languageclient` 11, both checked in `editor/vscode`), 18 and 19 (show browser behaviour in a browser; `std/html` escapes text but `TrustedMarkup`).
- Not added: 4 (the Licences rule already sweeps the whole corpus), 6 (check-cost percentages with no date or source to re-measure), 10 (the `vyrn-lsp` comment on `file:///n%3A/` states it), 12 (`direct.rs`'s module doc states it), 13's claim that a row returning `Array<K>` never solves `K` (not verified), 14 (names no walk to check it against), 32 (this PR's evidence rule).

## Numbers

| | before | after |
|---|---|---|
| lines | | AGENTS.md +17 / -6; docs/compiler.md +10; docs/tooling.md +17 / -1; docs/proofs.md +90; docs/design/proofs.md +580 |
| refusals lost / gained | | none / none |

## Gates

- [x] `cargo fmt --all --check` (no code changed)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no code changed)
- [ ] `cargo nextest run --release --workspace` (CI)
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check` (CI)
- [x] corpus diff against main, empty or explained (no code changed)
