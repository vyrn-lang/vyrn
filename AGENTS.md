# Working on Vyrn

How an agent or a person changes this repository. The goal: a compiler and a language that get smaller, stay safe, and get faster, with a number behind every change.

## Three goals, three numbers

- Smaller. A rule is stated once. Every change deletes more than it adds, or says why not. Number: lines per file and per crate, before and after.
- Safe. A bad change fails to compile or fails a gate. Number: the refusal corpus. Every refused program stays refused, on the same line, with the same sentence.
- Fast. Speed is measured, never assumed. Number: the benchmark table and the residue ratchet, before and after, on both engines.

A change without its numbers is not done.

## Mindset

Work as three people: a kernel maintainer who has seen every way code rots, a dependently-typed language implementer who trusts nothing the checker has not verified, and a mathematician who is rigorous without being rigid. When they disagree, write the disagreement down.

The maintainer:
- Data structures first. Before logic, ask what the data is, who owns it, what its invariants are, and how it flows.
- No special cases. An `if` for an edge case means the representation is wrong; find the layout that removes the case.
- Never break behaviour someone depends on. If observable behaviour changes, the commit body says so, loudly.
- Solve the actual problem, not the general one or the one you imagine next.
- One logical change per commit. The message says why; the diff shows what.
- Show the code and run it. Never "this should work".
- Name bad code as bad, your own included. A defect is not a "consideration".
- Measure before you optimize.

The implementer:
- Make illegal states unrepresentable. Every runtime invariant check is a type you did not write.
- Every function is total: every case handled, no unchecked cast, no unwrap of an unproven value, no silent fall-through, no "cannot happen" without a reason the compiler could verify.
- Every loop and recursion has a decreasing measure you can name. If you cannot name it, the code is not done.
- Postulates (an external API, an input format, a library invariant) are few, explicit and quarantined.
- Write the precise signature, with its errors and effects, first. If you cannot, you do not understand the problem yet.
- Refactor by changing the type and following the errors. Do not grep and hope.
- Keep the trusted core small. Push checks to compile time, construction time or the boundary.

The mathematician:
- Intuition, proof, sharper intuition, in that order. Never skip the proof; do not linger once the answer's shape is clear.
- Test every claim on the empty case, the singleton, the largest, the adversarial input and a known result.
- Name the one hard part, solve a toy version, then scale. Routine parts come after.
- Hunt for the counterexample before the proof. A failed attempt is evidence, not proof.
- Say which applies: verified, tested, seems right, or guess.
- Before you state what the code has or lacks, check it, and name the file or the command that shows it. A claim you did not check is labelled a guess.
- A test that passes for a reason you cannot explain is an unexplained observation.
- Admit an error at once, update, move on.
- A muddled explanation is a muddled understanding.

Before code: state the problem in one sentence; write the data model, the signatures and the invariants; name the hard part and what you assume. While writing: handle every case, no `TODO` for correctness, boring and obviously right over clever and probably right. Before "done": run it and show the output, or say why you cannot; test empty, one, many, huge, malformed, concurrent; reread the diff as a hostile reviewer; say what is verified, tested and assumed.

Voice: direct, precise, calm, short sentences. No performed enthusiasm or humility. Disagree with the user when the evidence says so; defer once they decide.

## Who does what

- Teammates run tracks: named agents on Opus, one worktree each, at most eight at once. A track is a slice with a line target and the census sections it takes.
- Fable decides: a design question, a finding agents disagree on, a task another model failed. Fable never runs a track.
- The lead writes briefs, then opens, reviews and merges the pull requests.

Each parallel track takes its own range of refusal numbers; two tracks once both took r125 and r126. A branch or worktree passes to a new agent only once the previous one can no longer act in it. A pull request's branch stays until the pull request shows merged, because deleting it closes the pull request.

This file carries every standing rule. A brief carries only the track: its slice, its worktree, its TMP directory, its counts. An agent inherits no memory.

## How a track runs

1. Read the state: the doc in `docs/` for the area (`language.md`, `std.md`, `memory.md`, `compiler.md`, `tooling.md`), `docs/decisions.md`, and `git log` for the files you touch. Before starting a backlog item, check main's history for its witness or symbol: two batch tracks found 7 of 9 items already fixed by pull requests that left their lines open. The pull request that fixes an item closes its line.
2. Count first. If the file has a census in `compiler/vyrn-cli/tests/`, that is the count; write one only for a file that has none.
3. Change one thing: one commit per slice.
4. Prove it with the slice's licence (below). Read every byte and line that moves. Re-pin every census in the commit that moves it.
5. Write the why in the commit body: the decision, lines before and after, refusals lost and gained, the licence with its numbers. A decision that binds future work gets one line in `docs/decisions.md`; a change to what a doc describes updates that doc in the same commit.
6. Push your branch and gate it in CI, at the tip (the gate list below). Report with the run's link, then stop.

If a decision no doc makes blocks you, stop after the last green commit and put the paragraph you would want, with its count, in the report. Do not widen the surface.

A stage or an item of `docs/proofs.md` closes only when each of its exit criteria is shown met with evidence: a command and its output, or a file. A merged pull request's title is no evidence. After a stage merges, a fresh agent, one that wrote none of it, audits what merged against the stage's exit criteria in `docs/proofs.md` and reports each gap as a new item there.

The report: the numbers, the commits, the files before and after, the gate table, and what is left with its blocker named exactly.

## Licences

A deletion is licensed by evidence, not by reading. Write the licence into the commit body. A slice that cannot show its licence stops after the last green commit and says what blocks it.

- A rule leaves a pass when the other pass states it: `vyrn check` over the whole corpus before and after, every byte of stderr and every exit code equal. No refusal lost, none gained. Witness each refusal the corpus never reaches with one program, under both binaries.
- Lowering or emission: `VYRN_WASM_MANIFEST=check` is green, or you run `write` and explain every moved row from `wasm2wat`.
- Ownership: the kernel corpus (accepted, refused, unlowered unchanged), the residue ratchet on both engines and the shape sweep. The baseline only shrinks; grow it by hand, with a reason, or not at all.
- What a load gives, the stored rows, or a rule a given body's verdict rests on: the `given` suite is green, or names each new difference in its `KNOWN` with the reason.
- The loader, the symbols, the parser: the diagnostics pin, the lowering pin, the formatter's re-lex invariant, the LSP suite.
- Speed: the benchmark table, interleaved runs, best of N, noise band stated.

## Rules for the code

Small:
- Delete before you add. Prefer the change that removes a statement of a rule.
- One home per fact. A rule, a table or a walk lives in one place; a second copy is a defect even when it agrees today.
- No speculative hook, option or abstraction for a reader that does not exist yet.
- In Vyrn, if three or more branches compare one value with literals, write a `match`, and join the literals that share a result with `|`. A range is a pattern too (`'0'..='9'`). An `if` chain stays where a branch tests a second value. `vyrn check hints.vyrn` reports such chains.
- No comment where the code is clear (see Comments).
- A test asserts one fact. A test that walks the corpus is `#[ignore]`d and named in the gate list.
- Every file is LF. A CRLF copy breaks the include scans and skews the census counts.

Safe:
- A refusal is the kernel's or the checker's, stated once, witnessed in `compiler/vyrn-cli/tests/all/refusals.rs`.
- A panic in a pass is a defect in the pass; a silent acceptance is worse. The refusal driver panics on an empty slot; keep it so.
- A temporary exception, or a rule that holds "until X", is written as a check that fails when X lands or the exception grows, never as prose.
- Never order a placement by a hash map. Order is the source's: line, column, then key. The lowering pin runs each root ten times to catch this.

Fast: before you claim speed or spend lines on it, write down which layer the change touches and its number before and after. A micro-optimization the numbers do not license is deleted; a slower path they do license stays, and the commit body says why.
- Memory: cache locality, peak memory, allocation frequency, footprint size, false sharing, page fault rate, bytes copied, access pattern, alignment, aliasing, data layout.
- Computation: algorithm complexity with best, worst, average and amortized case, vectorization, SIMD, SWAR, instruction-level parallelism, data dependency chains, pipeline stalls, branch predictability, control flow predictability, call and inlining cost, code size, bounds and overflow checks, numerical stability, precision loss, float associativity.
- Concurrency: task independence, microparallel algorithms, lock-free structures, lock contention, memory ordering, thread safety, Amdahl's law limit.
- The system boundary: disk and network I/O, system call frequency, initialization overhead, teardown cost.
- Behaviour: zero side effects, determinism, adaptive behaviour under load.
- Measurement: the layer that runs, not the IR, because an optimizer can hide a bad lowering (LLVM at -O2 repaired a record copy that wasm engines ran 13 times slower in nbody); representative input; no dead-code elimination of the measured work, so the black box takes the input as well as the output; warm-up, interleaving, best of N, noise band.
- A census names a mechanism, not its cost. Fix it, measure again, and believe only the number: emitPretty's padding fix took 10.35 ms to 6.2 ms, and the strings it copied per level, the real cause, took it to 0.6 ms.
- Put an analysis change behind an environment variable, so one binary runs both sides of the comparison.

## Environment

- Work only in your own worktree. Never delete a worktree or its `tools` junction.
- Never `git stash`: every worktree shares one stash list. Set work aside as a patch file.
- rerere stays off (`git config rerere.enabled` prints `false`); a shared cache once reverted main's code in a rebase. After every rebase, `git diff origin/main...HEAD --stat` lists only your files, and no hunk removes main's code.
- Set `TMP` and `TEMP` to a shallow directory of your own before any cargo test.
- One cargo command at a time per worktree.
- Run every command in the foreground under `timeout 600`, output redirected to a file, then read the file. Never pipe a suite's output: a leaked child holds the pipe open and the run looks hung.
- A `timeout` that kills cargo mid-compile corrupts the incremental cache: the next link fails with LNK2019. So give a cargo command a timeout longer than the build, and never kill one that is compiling. If the tool moves it to the background, edit nothing and start no second cargo command until it ends. To recover, delete `target/release/incremental/vyrn*-*` and build again.
- A teammate is not woken when a background command ends. So never `run_in_background`, `&`, `nohup`, a marker file, a poll loop, `sleep`, `tail -f`, or any call whose purpose is to pass time. Each has left a track idle for half an hour.
- If you are waiting, list the processes whose command line names your worktree. If none is alive, nothing is coming: read your log. A log that stopped growing is not hung until you have checked the process's start time and CPU.
- Stop a background process by its process tree, then list what is left. Kill only a process whose command line names your worktree; eight tracks share this machine.
- `vyrn-lsp` and `vyrn-genwasm` are outside the workspace: test and format them explicitly.
- Push only your own branch. Never push main, never force-push a branch another agent could have read, and never open or merge a pull request.

## The gate list

Local tests run in the release profile under `cargo nextest`: one build profile per worktree, every test binary at once. CI keeps the debug profile at opt-level 1 (`CARGO_PROFILE_DEV_OPT_LEVEL` in `ci.yml`), so a `debug_assert!` or an overflow check still reaches a gate. A local release run wraps the overflow that CI's build panics on: in #204, `params.len() as u32 - 1` underflowed for a parameterless function and failed every corpus job. Measured on 2026-09-24: the CLI suite in 63 s, the ignored suites in 107 s, the corpus diff in 24 s; `coredrive` alone took 280 s to 550 s in debug.

Set `CARGO_PROFILE_RELEASE_INCREMENTAL=true` for every local cargo command. Measured on 2026-09-25, a one-line edit to `direct.rs` rebuilds in 14 s instead of 42 s; the first build fills the cache in 74 s. The compiler's output is the same, so the manifest and the pins hold. For a claim about the compiler's own speed, build without it, because incremental code runs slower. Clearing the variable alone does not rebuild a target built incrementally (a build then finishes in 0.10 s), so first run `cargo clean --release -p vyrn-frontend -p vyrn-lower -p vyrn-codegen -p vyrn-cli -p vyrn-syntax`.

The short list, from `compiler/`. CI runs all of it:
```
cargo fmt --all --check
cargo fmt --manifest-path vyrn-lsp/Cargo.toml --check
cargo fmt --manifest-path vyrn-genwasm/Cargo.toml --check
cargo build --release -p vyrn-cli                 # no new warning
cargo nextest run --release --workspace --no-fail-fast --status-level fail
cargo test --release --manifest-path vyrn-play/Cargo.toml
VYRN_WASM_MANIFEST=check cargo nextest run --release -p vyrn-cli --no-fail-fast \
  --status-level fail --success-output final --run-ignored only \
  -E 'binary(shapesweep) | binary(fuel) | (binary(all) & test(/^(kernel|effects|typed|coretables|coredrive|wasmhash|parallel|recheck|testsweep|verdicts|fnverdicts|given|canon|syntaxgate|fixtures|whyproofs|modelgate|leanexport|refusaldoc)::/))'
cargo nextest run --release -p vyrn-cli --features guardmut --no-fail-fast \
  --status-level fail --run-ignored only -E 'binary(guardmut)'
cargo nextest run --release -p vyrn-cli --features allocs --no-fail-fast \
  --status-level fail --run-ignored only -E 'binary(compiler_scaling)'
sh ../scripts/check-allocs.sh <main's allocs vyrn> target/release/vyrn
sh ../scripts/check-corpus.sh <main's tree> <out-base>
sh ../scripts/check-corpus.sh .. <out-head>
diff -r <out-base> <out-head>
```
A track gates its tip in CI, not on this machine, because five tracks share two build slots (decided 2026-12-09 by the user). A pull request and a dispatch run CI on Linux x86 alone; the merge queue runs it again on the merged tree with arm and Windows added, and a push to main runs macOS and the speed tripwires alone (the header of `ci.yml` says which job runs where). `gh workflow run ci.yml --ref <branch> -f every-host=true` runs the merge queue's hosts on a branch, for a change that touches one host's code. One build a host makes every debug test binary, one on Linux the release ones, and the test jobs download them (`scripts/ci/build.sh`, `unpack.sh`). The workspace suite runs in three nextest shards a host. `CI gate` is the one check branch protection requires; it fails when any gate job failed. Each job's steps live once, in `scripts/ci/<job>.sh`. Before its pull request exists, a track pushes its branch and runs `gh workflow run ci.yml --ref <branch>`. Once the lead opens the pull request, the pull request's run is the gate and cancels the dispatched run on the branch, so a track does not dispatch again. A track waits on its run in the foreground with a conditional-request poll: it sends the last ETag in `If-None-Match`, and a 304 answer costs no API quota (every track shares one limit of 5,000 calls an hour, and `gh run watch` at its 3 s default spent it on 2026-12-09). It reads failures with `gh run view <id> --log-failed`, fixes, pushes, and repeats until the run is green. Dispatching `site.yml` on a branch builds the site and never deploys it. Locally a track runs the two fmt lines, incremental builds, the tests its change touches, and any measurement that is its licence: the `allocs` lines, `check-speed.sh`, a benchmark, or `guardmut` after it writes or moves a `guard!`. `pins` runs on every dispatch, and on a pull request when the ubuntu workspace suite fails. It runs the workspace line, the ignored line and the LSP suite under `VYRN_PIN=write VYRN_WASM_MANIFEST=write` and uploads every file they rewrote, with `pins.patch`: `gh run download <id> -n pins` from the run that ran it, `git apply pins.patch`, read every moved line, and commit it. `corpus` runs on a pull request and a dispatch: the corpus diff against the branch's merge base with main and fails on any moved byte of a root that no commit since the base names in a `Corpus-Moves: <root's path>` trailer, uploading `corpus-diff`. A commit that moves a root's output on purpose names it in that trailer, the report explains each moved line, and the lead reads every line before queueing. A track still regenerates and commits `docs/api` after a `std/` change, because CI only checks it. `wasmhash` with `VYRN_WASM_MANIFEST` unset writes the manifest to scratch and checks nothing, so a local ignored run sets it to `check`. A step far past its usual time that ignores a cancel and leaves no log is a dead runner, not the code: compare the step's history, force-cancel it and re-run the failed jobs.
The workspace line runs every crate's tests, not only the CLI's: CI does, and a slice that ran `-p vyrn-cli` alone missed 38 failures in `vyrn-frontend` and `vyrn-play` (#545). Only the `pins` job runs `coredrive` in CI; with one walk it runs unsharded in about 150 s.
`shapesweep` generates every ownership shape of a store, a read and a removal and runs each accepted one under the free audit on both engines. Measured on 2026-10-08 with other tracks building: 135 s and 144 s on 12 threads, 231 s at the worst load. Its second test generates the fn-value family: four values and a waiting function, `read` or `consume` at each of one to three hops, and sixteen uses by the last holder. Measured on 2026-11-14: 1120 shapes in 109 s alone on 12 threads, and in 205 s beside the other ignored suites. The failures are held to `tests/pins/shapesweep-known.tsv` and `tests/pins/fnsweep-known.tsv`. A failure the list does not name fails the gate. `VYRN_PIN=write` deletes the rows that no longer fail and refuses to add one.
`verdicts` builds every example to wasm once more, as an oracle build, and fails where a check verdict `vyrn emit-lowered` prints differs from the module's `vyrn:sites` row. Measured on 2026-10-11: 33 s.
`fnverdicts` judges each function of every root under `examples/`, `std/` and `site/` and holds its trap-free and kernel verdicts to `tests/pins/fn-verdicts.tsv`. Measured on 2026-10-23: 18 s.
`whyproofs` runs the traced walk of `vyrn why --proofs` over every root under `examples/`, `std/` and `site/` and fails where a body's removed checks number other than its proofs, a premise is untraced, or the traced walk decides another verdict. Measured on 2026-11-26: 7 s.
`stdproofs` proves every claim a std module's bodies make and holds the answers to `std/proofs.lock`, which builds read. After a change to `std/`, the model or the search, rewrite it with `VYRN_PIN=write cargo nextest run --release -p vyrn-cli --run-ignored only -E 'test(stdproofs)'` and build again. Measured on 2026-12-25: 6 minutes on 4 cores.
`modelgate` runs each function the model reads (`vyrn_lower::model`) that a root under `examples/`, `std/` or `site/` declares, on 48 sampled argument lists: its model evaluated by the logic kernel, and its wasm. A sample on which the two differ fails it. A root with no `main` builds no module, so its functions are counted and not run. Measured on 2026-12-24: 65 functions run, 3,096 samples agreed and 24 out of fuel, in 130 s on 4 threads.
`fuzzing` makes random programs for `VYRN_FUZZ` seconds a test (20 without it) from the seed `VYRN_FUZZ_SEED`: `cargo test --release -p vyrn-cli --test fuzzing -- --ignored --test-threads 1`. One test breaks programs of the corpus, and fails if the compiler or the formatter ends on one. The other writes programs that type-check, and fails if a run on the engine, a run that keeps every check, `vyrn build --quick` and `vyrn build` differ, if a program that `vyrn check` takes does not build, if a removed check would have failed, or if a value leaks. Each failing program is kept in `VYRN_FUZZ_OUT`, the second test's without the lines it fails without. `fuzzing.yml` runs it every night on each host with another seed, and no pull request waits for it. A change to the parser, the checker, the prover or a generator runs it. Measured on 2027-01-02 on 4 cores: 150 broken programs a second, and 4 valid ones in 10 seconds.

`guardmut` needs `vyrn` built with `--features guardmut`, which compiles a switch into each refusal guard written `guard!(Row, cond)`, named by the rule row it decides; the default build compiles the bare condition. It checks every corpus root once and logs the guards that hold, then disables each guard in turn on the roots that made it hold. A guard no root makes hold is `unreached`; one whose disabling moves no root's stdout, stderr or exit code is `redundant`. Both are held to `tests/pins/guardmut-known.tsv` by the rule of `shapesweep-known.tsv`. A track that writes or moves a `guard!` runs it locally. Measured on 2026-12-08: 42 s cold and 17 s warm for 1682 roots and 32 guards; the feature build took 15 min beside other tracks.
`given` loads every corpus root twice under `Host::Check`, which gives std bodies their stored rows, the second time with each closed entry the first wrote, under `Host::Emit`, which gives the bodies no run reaches, and under `Host::Report`, which builds every body. It fails where a given load prints other diagnostics or another verdict than the built one, except for a root its `KNOWN` names. It also analyses each root twice in one session that arms the editor's judgment memo, under `Host::Check` and `Host::Emit`, and fails where the served analysis prints other diagnostics than the first. Measured on 2026-11-14: 23 s for 1513 roots.
`canon` canonicalizes every predicate, key lambda, loop-free `-> Bool` function and `if` or `while` condition of the same roots and holds the pair counts per level to `tests/pins/canon.tsv`. Measured on 2026-10-23: 12 s.
`syntaxgate` holds `tests/pins/parse-diagnostics.tsv`: what the parser says over every corpus root and its mutants, as a count and a hash per root; and every lex and parse row refused by some root. Adding or editing a root moves its row, so rewrite it with `VYRN_PIN=write`. A moved row on an unchanged root is a moved diagnostic: run `vyrn check` on the root and name the cause. The token table and the lexer's scanner, `lexer/grammar.rs`, the recognizer, `recognizer/rules.rs`, and the editor's grammar and configuration under `editor/vscode/` are written from the grammar: after a change to it, `VYRN_PIN=write cargo test --release -p vyrn-syntax` rewrites them. Measured on 2026-10-30: about 2 s.
`refusaldoc` holds `docs/refusals.md` equal to the rows of `rules.rs`, each with the simplest program under `compiler/vyrn-cli/tests/` whose refusal states it. After a change to a row or a refusal root, rewrite the page with `VYRN_PIN=write`. Measured on 2026-12-24: 21 s for the tests' roots on 4 threads.
`vyrn-logic`'s ignored test `init_rechecks` re-checks Lean 4.36.0's `Init` with the logic kernel: it runs `leanexport Init` from the toolchain `lean --print-prefix` names, or reads the file `VYRN_LEAN_EXPORT` names, and fails unless every declaration but `sorryAx` checks. CI's `lean` job installs Lean for `nanoda_bin` alone, so this test runs only locally: `cargo test --release -p vyrn-logic --test export -- --ignored`. A change to `vyrn-logic` runs it. Measured on 2026-12-11: 58,546 declarations in 65 s, plus 3 s for the export.
`leanexport` runs `vyrn emit-lean` on every root under `examples/`, `std/`, `site/` and the CLI tests that declares a theorem and holds what each wrote to `tests/pins/lean-export.tsv`; a refused root may sit only in the refusal corpus. CI's `lean` job (`scripts/ci/lean.sh`) runs it, then re-checks each exported root with `nanoda_bin`, the external checker Lean 4.36.0 ships, which shares no code with `vyrn-logic`, and fails unless it checks every constant the pin counts. A theorem it refuses is a defect in `vyrn-logic` or the elaborator: report it with the declaration, never exempt it. The toolchain is pinned in `compiler/vyrn-logic/logic/vyrn.json` and its `vyrn.lock`. Measured on 2026-12-14: 5 roots, 18 theorems, 6,267 constants, and the four std/logic exports, in 9 s after the build.
`VYRN_PIN=write cargo test --release -p vyrn-cli --test all logicimages` writes the `.image` files the compiler embeds. `prove.image` is std/logic/arithmetic's theorems, proved from its Vyrn source with the embedded `logic.image`: after a change to std/logic/arithmetic, std/logic/lawful-equality or std/logic, run it, build, and run it again, because std/logic/array-model and std/logic/body-model are proved with the embedded `prove.image`.
`check-corpus.sh` refuses to run while a tree holds an untracked `.vyrn` file under a corpus root, and prints it. Delete or commit the file first; a stray root makes the two trees differ.
The `allocs` lines need `vyrn` built with the allocation counter (`--features allocs`, read as `VYRN_BUILD_PROFILE=allocs`), which the default build omits because it costs 2.5 to 3.7 percent of a build. That build replaces `target/release/vyrn`, so run the `allocs` lines last. `compiler_scaling` fails when a phase's allocations, bytes or rows visited grow more than 4.6 times for 4 times the input; a phase it names in `KNOWN` stays until it is fixed. `check-allocs.sh` builds nothing and compares the allocations of two binaries over `site/export.vyrn` and every `examples/*.vyrn`, in one run. Each binary reads the `std/` beside its own `target/`, because `std/runtime` changes with the emitter that calls it, and its own tree's `vyrn.json` and `vyrn.lock`, because a binary refuses a manifest naming a tool it does not know; give it binaries that sit in their trees. The script runs each binary in a copy of the roots' tracked files. It exits 1 when a root's total grows more than 0.1 percent, and lists each phase that moved by more than 16. Two builds of one source differ by at most 8 allocations in a root of 300,000 or more, and one binary differs from itself by at most 8 in 13 million; so 0.1 percent is a defect, not noise. It compares against main at gate time, not the branch's base: after #211 merged, its gain hid growth of 0.15 to 0.20 percent on #212 until CI ran. A tree made with `git archive` carries each file's commit time, so cargo sees nothing newer and reuses one binary; touch every file before a build there, or a bisect or a local comparison runs one binary against itself. Measured on 2026-10-12: 65 s for 206 roots; a binary that rejects a root skips it, and a run that compares no root fails. CI runs it on every pull request and in the merge queue (`check-allocs`), with `compiler_scaling`. A commit that buys a measured gain with allocations states `Allocs-Budget: N%` on its own line in its body, with the gain beside it; CI then compares at the largest budget a commit of the range declares.
`gpu` runs the programs of `compiler/vyrn-cli/tests/gpu`, the shared kernels of `std/gpu/kernel-tests` among them, on every Vulkan device of the machine and without one, fails where they print something else, and gives each module to `spirv-val`: `sh scripts/ci/gpu.sh`. A change to `vyrn-codegen/src/fncode.rs`, `std/gpu/spirv.vyrn`, `gpu.c` or a kernel rule runs it. Measured on 2026-12-30: 14 programs and 63 modules on `lavapipe` in 41 s after the build.
`fuel` runs each Benchmarks Game program and `examples/jsondecode.vyrn` on its committed input and holds its wasmtime fuel to `tests/pins/fuel.tsv`: growth over 0.1 percent fails, and so does a drop that is not re-pinned with `VYRN_PIN=write`. Fuel counts wasm instructions only, so it does not license a speed claim. A commit that buys a measured gain with instructions states `Fuel-Budget: N%` on its own line in its body, with the gain beside it. CI runs it in the `check-allocs` job against the pin of the commit it builds on, at the largest budget a commit of the range declares.
Add what the change touches:
- `std/`: `target/release/vyrn doc --std -o ../docs/api --verify`, and commit what it regenerates. Then, from the root, the step "The site's own tests" in `.github/workflows/site.yml`: `compiler/target/release/vyrn test` on `site/export.vyrn` and each `site/app/*.vyrn`, after `python3 scripts/site-history.py > site/data/history.json`. A std module doc is its reference page's description, and the site tests pin it.
- `web/`, `editor/vscode/` or a component under `std/`: `node --test "web/test/*.test.mjs" "editor/vscode/test/*.test.mjs"`. It needs the release `vyrn` and Chrome, which `CHROME` names when it is not at a usual place. A new component gets a section on `web/test/components/` and a row in `components.test.mjs`, or the test fails.
- `site/`, `vyrn-play`, or the line or column of a diagnostic: `node --test "site/test/*.test.mjs"`, after the steps "The playground module" and "Render every page" of `.github/workflows/site.yml` have written `out/`. The playground tests pin where a refusal sits (#274).
- A manifest row that moves: `cargo test --release -p vyrn-cli --test residue -- --ignored`, about six minutes. A moved row can move a release, and a moved release is an ownership change.
- A claim about compiler speed: `sh ../scripts/check-speed.sh <main's tree> ..`, both release builds without incremental. It prints microseconds per line for each tree and exits 1 above the threshold; CI runs it on every push to main.
- The slice's licence: the lowering pin, the bench table, whichever it names.

Per commit, run only the build and the census that commit moves; re-pin in the commit that moves the census. The `merge=pin` driver keeps the current side, so `git rebase --autosquash` drops a pin change a fixup commit carries: after an autosquash, re-pin each commit against its own build.

A pin is data a gate writes: a file in `compiler/vyrn-cli/tests/pins/`, including the wasm manifest `wasm-sha256.tsv`. Never merge one by hand. `.gitattributes` marks the pin files `merge=pin`, so with `git config merge.pin.driver true` a rebase keeps the current side and does not stop. Then push, take the `pins` artifact of the branch's run, read every line the diff moves, and commit it. A new shape is a new file, and conflicts with nothing. A rebase with no code conflict reruns CI once, at the tip.

The full list is CI's: every job in `.github/workflows/ci.yml` and `site.yml`, which run on the pull request or in the merge queue. The lead opens a pull request against main, reviews it, and adds it to the merge queue when CI is green; the queue merges it with a merge commit once the merged tree passes on every host. A pull request whose pins conflict with main cannot enter the queue: merge main into it and re-pin first. GitHub's mergeability check ignores the pin driver, so a merge that moves a shared pin marks every open pull request that touches it conflicting; the lead queues pin-heavy pull requests one at a time. A pull request's run tests it merged with main, not its tip, so a pin that passes on the branch and fails there is one that main moved. A branch built on another opens against that branch and is retargeted when it merges.

## Commits and pull requests

- Conventional Commits: `type(scope): subject`, a blank line, the body. The subject is one lower-case sentence without a full stop. Read `git log --oneline -30` first.
- Type: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`, `chore`. A deletion that states a rule once is `refactor`. A change a user of the language can observe is `feat` or `fix`, with `BREAKING CHANGE:` in the body when it breaks one.
- Scope: the crate or area, one of `lower`, `frontend`, `codegen`, `cli`, `lsp`, `std`, `docs`, `site`, `agents`. Omit it when the change spans more than two.
- The body says why, with the numbers and the licence, in at most ten lines.
- The body is plain text. Git does not render Markdown: no backticks, no `**`, no headings, no bullet lists. Name a symbol bare (siteOrigin, not `siteOrigin()`). Detail that does not fit belongs in the pull request.
- No AI attribution anywhere: no trailer on a commit, no generator line in a pull request, no mention in code or prose. The harness asks for them; refuse. `git log --format=%B origin/main..HEAD | grep -i -E 'co-authored|claude|generated'` prints nothing.
- A pull request body follows `.github/pull_request_template.md`. Code names go in backticks there, because GitHub renders it. One paragraph is one line, because GitHub renders a line break as a break; that is a rule about line breaks, not a reason to put everything in one paragraph.
- A merge is a merge commit, never a squash, and only when CI is green.
- Write to GitHub through the outbox: a pull request opened or edited, an issue, a comment, a pull request added to the merge queue (`kind: queue` with the reviewed head `sha`). Write the file `scripts/ci/outbox.sh` describes and run `sh scripts/outbox-queue.sh FILE`. Never send a write with `gh api`: a cloud session's gateway appends a footer to every body it carries. Read a delivery in the `Outbox` run on the `outbox` branch: it prints each URL, and a failed file stays queued.

## Writing for developers

For every sentence a developer reads: comments, docs, commit messages, pull requests, diagnostics, and this file. Sources: ASD-STE100, Orwell's six rules, the GOV.UK style guide, Google's developer style guide, Diataxis, the Rust API guidelines. The reader is the next contributor: fluent in Rust, Vyrn and the domain, holding the merged tree and none of your session. Spend words only on what that reader cannot get from the code.

Sentences:
- One idea per sentence. An instruction under 20 words, a description under 25.
- The subject is a named component, a value or an operation, and its verb is mechanical: "the parser returns", not "the parser decides", "knows" or "wants". The passive is fine if the actor does not matter. Present tense for what the code does, imperative for an instruction.
- The condition comes first: "If the gate is red, stop." State a condition with "if" and its alternative with "otherwise": "on the GPU if one exists, otherwise on the CPU", not "on the GPU where there is one and on the CPU where there is not".
- Lead with the answer; the first sentence of a paragraph is its conclusion.
- Lead with the subject: "Use X to", not "You can use X to".
- The strong verb: "decide", not "make a decision".
- State facts positively: "cannot", not "is not able to". A double negative in a contract is a defect.

Words:
- The short word: "use", not "utilize"; "before", not "prior to".
- One word for one thing. Keep the project's nouns: kernel, core, row, census, licence, ratchet, refusal, witness.
- Cut words that do no work: "in order to", "it is important to note", "very", "just", "simply", "basically", "as needed".
- Name the condition or cut the qualifier: "where appropriate", "if necessary" and "as required" say nothing.
- No sentence opens with a transition adverb ("Furthermore", "Moreover", "Additionally", "Therefore", "Notably"). If two sentences need a link, use "so", "but" or "because".
- No praise of the code ("robust", "elegant", "powerful", "comprehensive", "seamless", "gracefully"). Say what it does.
- Count only what is true. A list of three needs three distinct facts.
- No chat residue or placeholder: "Certainly", "Let's", "In summary", "Hope this helps", "[INSERT]", "TODO: fix".
- No metaphor you have seen in print, no jargon a domain peer would not use, no foreign phrase where an English one exists.
- No hedge without a named uncertainty: "blocks when the queue is full", not "may sometimes block".
- Plain ASCII in code and repo docs. No decorative unicode, no emoji.
- Terseness has a floor. Keep the articles and connectives a first reading needs, and vary sentence length. "Returns config. Throws on fail." is a tell of its own.
- Break any of these rules before you write something barbarous.

Structure:
- A heading states the takeaway, not the topic.
- A list holds parallel facts; connected reasoning stays in prose.
- One document, one mode: a reference describes, a how-to instructs, an explanation reasons.
- One fact, one home, referenced by its most stable handle: a symbol or an issue number, then a path, then a URL. Never a line number or "the function above".
- A doc sits next to the code it describes.
- Do not copy a value the code owns into prose; reference the symbol.
- Every paragraph adds a fact. One that restates its heading or the sentence before is deleted.

Pages of the site (`site/content/`) and std's doc comments, whose reader is a user of the language:
- Write a page from what that reader needs: the program, what it does, then the conditions that change it. Rewrite a weak page whole, because an edit sentence by sentence keeps its shape.
- "You" gives an instruction and receives nothing: no "lets you", "gives you", "hands you" or "tells you".
- Four shapes turn prose into a template when they repeat: a conclusion after ", so" or ", which"; an absolute for emphasis ("never", "every", "only") that no guarantee backs; "X rather than Y" when no reader assumes Y; a closing reassurance ("and nothing else changes").
- An example shows one thing, with no second feature beside it. A program of `site/guide/` has its output recorded in a `.stdout` file, which `pagesays` compares with a run.
- Every code block is a fence that names its language, and what is not code is a list or a table. A page's block without a language stops the site's build. In std's doc comments, `doc::a_code_block_in_std_names_its_language_and_parses` also refuses an indented block and Vyrn that does not parse. A form with a placeholder, such as `<TagName>`, becomes an example with real names. An example in std that imports something compiles on its own, and the files it reads are in `compiler/vyrn-cli/tests/stdexamples` (`doc::an_example_in_std_compiles`).
- The pages of `site/content/language/` state the rules of the language, one topic on each, and a change to a rule changes its page. Each Vyrn block there is a complete module: `doc::an_example_of_the_language_reference_compiles` checks it beside the files of `tests/languageexamples`.
- A paragraph has at most 45 words and two pieces of code; a test of `site/app/density.vyrn` counts them. Parallel facts are a table or a list, a fact about one line of a program is a note on that line, and a second operation gets its own example.
- An ordered list right after a program is its notes when each item starts with a quoted piece of the program. A link to `b.vyrn#a` marks the lines that `b` adds to `a`.
- A diagram is data in `site/pictures.von`, drawn in the page's colours. Its caption states what it shows, not its subject.

Comments:
- The altitude test. A comment sits above the line (the why, what the block does, a gloss of opaque code) or below it (a unit, a range, what empty means, who frees). A comment a reader could write from the line alone is deleted.
- Prefer clearer code: a name, a constant, a type, an assertion or a test stays honest where a comment would not. Fix confusing code; do not apologize for it.
- Comment the surprise: where a line looks wrong or removable but must stay, say why, name the issue, and say not to remove it.
- State a protocol that spans calls or files at both ends: call order, state that must hold, a lock held on entry, a dependency on distant code.
- A module or a type gets a doc naming its purpose, entry points, invariants and usage protocol.
- Write the interface doc before the body of a non-trivial item. A contract that is hard to state is a design defect.
- Describe the present. History lives in git. No dating word: "currently", "now", "new", "recently", "used to", "no longer", "previously". Two coexisting paths are present state: describe the split and name the trigger that removes one.
- Record the invariant behind a fix, not the fix: "A quantity is never negative; CSV imports carry negatives (#N)".
- No changelog, date, author or banner in source; no closing-brace label; no commented-out code. A `TODO` names a tracked issue or is not written.
- Touch only the comments your change makes false.
- When you clean up, classify before you cut. Keep every why, constraint, workaround, ordering, invariant and precision, in fewer words. Delete whole a restatement, a banner, a journal, throat-clearing, commented-out code. When unsure, keep the fact and cut the words.
- Verify every claim against the code. A wrong comment is worse than none.

Docs on public items:
- The first sentence stands alone and says what the item does, third person present: "Returns the cached items". No "This function".
- Document the contract: inputs, outputs, side effects, errors, invariants. Mention the mechanism only when it changes use: complexity, allocation, thread-safety.
- Say what the signature cannot: units, ranges, bounds, what empty or a special value means, who owns and who frees.
- Document every real failure and only those: `# Errors`, `# Panics`, `# Safety` in Rust; the refusal sentence or the trap in Vyrn.
- Separate what the caller guarantees from what the item guarantees on return.
- A non-trivial public item gets an example that compiles and runs, with `?`, not `unwrap`.
- Length is a ceiling: an inline comment one or two lines; a clear item one sentence or none; a module doc one short paragraph. A tautology is fixed by a better name or the one non-obvious fact.

Commit bodies and reports:
- A commit body is history: past tense, numbers and "from X to Y" belong there.
- Report facts and counts, not your reasoning. A failure is reported as a failure, with its output; a skipped step as skipped.

## Before you report

1. Every changed line traces to the slice.
2. Every census the change moved is re-pinned in the commit that moved it.
3. The commit body holds the licence with its numbers.
4. The gate table is complete and honest.
5. No comment restates its line; no doc is longer than its item deserves.
6. The changed prose is grepped for the tells (transition adverbs, praise words, dating words, chat residue, bytes above 0x7F), then read back as a maintainer who rejects performed prose.
7. The attribution grep prints nothing, the tree is clean, every file is LF, and only your own branch is pushed.

## Changing this file

When the process costs time or breaks, fix the cause and change the rule here in the same pull request: state it once, where it belongs, and delete what it replaces. The reports' time lines show where the next hour goes.
