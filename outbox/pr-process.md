kind: pr
head: docs-process-fix
base: main
title: The proof plan joins the repo, and a stage closes only on evidence

The proof design and its stages enter the repo as a checklist checked against main, and AGENTS.md makes a thread show evidence for what it claims and for what it marks done.

## What changed

- `docs/proofs.md`: every stage of the proof design with its exit criteria as a checklist, each done item with the PR that did it and the file or command that shows it, each open item with what shows it open. Checked against main at 3d47f35: 28 done, 19 open.
- `docs/design/proofs.md`: the design of 2026-12-11, copied unchanged, so threads read it instead of summaries.
- AGENTS.md, Mindset: before stating what the code has or lacks, check it and name the file or command; an unchecked claim is labelled a guess.
- AGENTS.md, How a track runs: a stage or plan item closes only when each exit criterion is shown met by a command and its output, or a file, never by a PR title. After a stage merges, an agent that wrote none of it audits it against `docs/proofs.md` and files each gap as a new item.
- AGENTS.md, Rules for the code: a temporary exception or an "until X" rule is a check that fails when X lands or the exception grows, never prose. The Lean ASCII exemption now points at `compiler/vyrn-logic/tests/ratchet.rs`.

Open items the audit found in stage 3, which was marked done: `Int` and the rest of std/logic (`Int64`, `Run`, `Lin`, `Cert`) are still Lean in `Logic.lean` (5,119 lines); decision 48 and the 2026-11-25 rule are not rewritten; decisions.md line 632 still says std/logic is Lean "until stage 3". Elsewhere: `calc` and `auto` do not exist, B4, B6 and the array form of B3 have no witness, `perm`, the Map model and `sameKeys` are absent, and the erasure pin was never written.

This PR depends on `compiler/vyrn-logic/tests/ratchet.rs` (branch proofs-vyrn-foundation): queue it after that test lands.

## Numbers

| | before | after |
|---|---|---|
| lines | | AGENTS.md +5 / -1; docs/proofs.md +98; docs/design/proofs.md +580 |
| refusals lost / gained | | none / none |

## Gates

- [x] `cargo fmt --all --check` (no code changed)
- [x] `cargo build --release -p vyrn-cli`, 0 warnings (no code changed)
- [ ] `cargo nextest run --release --workspace` (CI)
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check` (CI)
- [x] corpus diff against main, empty or explained (no code changed)
