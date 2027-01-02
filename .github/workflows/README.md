# The five workflows, and what to do with them

This file is for someone who has just arrived. The workflow files themselves
carry long comments explaining why each step exists; this one explains what the
five are for, when they run, and how to do the jobs people actually need to do.

## The five

| workflow | what it proves | when it runs |
| --- | --- | --- |
| `ci.yml` | the compiler builds, the tests pass, and the wasm and native runs agree | every pull request, every push to `main` that changes more than Markdown or `editor/`, and on demand |
| `site.yml` | the site builds and every route answers | on a pull request, on a push to `main`, when a release is published or edited, daily, and on demand |
| `release.yml` | a tagged commit becomes a published release with binaries | when a tag starting with `v` is pushed |
| `fuzzing.yml` | random programs end no compiler, and a valid one runs the same on the engine and as a native program | every night, and on demand |
| `outbox.yml` | no claim: it delivers the pull requests, issues and comments queued on the `outbox` branch | every push to `outbox` |

`site.yml` runs on a pull request **before** a merge, not only after. That is
deliberate: `ci.yml` never touches `site/`, so without the pull request trigger a
broken site would only be found once it was already on `main`.

`ci.yml` can also be started by hand. That exists for one case: `release.yml`
refuses to publish a tag whose commit has no successful CI run, and a docs-only
commit does not trigger CI at all. Start CI by hand against the tagged commit
and the release goes through.

## What to do when a night fails

The log of `fuzzing.yml` says what differed, and the artifact `fuzzing-<host>` holds the program,
without the lines it fails without. Run that program by hand. To run the night again, start the
workflow by hand with the seed its log names. The same seed gives the same programs, and how far
a night gets depends on the machine.

## How to set up the outbox

`outbox.yml` writes with the repository secret `OUTBOX_TOKEN`, so its pull
requests, issues and comments carry that token owner's name. Create a
fine-grained personal access token with the repository as its only resource,
and grant it: Pull requests read and write, Issues read and write, Contents
read and write, and Merge queues read and write where the token page lists
it. A `kind: queue` file adds a pull request to the merge queue, which needs
write access to contents. Store it under Settings, Secrets and variables,
Actions. Without the secret every delivery fails and every file stays queued.

The `outbox` branch holds queued files and the workflow file alone. Never
merge it, and never open a pull request from it.

## How to update the benchmarks

The `benchmarks` job runs on a push to `main` only. It builds the commit the
push replaced and the pushed commit, times both on the same runner, and fails
when a bench's minimum grows past `BENCH_THRESHOLD` over the base's. A bench
named in `bench/ungated.txt` is timed and reported, never failed.

`bench/baseline.json` is the recorded trend. Each run compares against it and
prints the result, and that comparison never fails the job. To reseed it:

1. Push to `main`; a run started by hand skips this job. The `benchmarks` job
   runs and uploads an artifact called `bench-json`.
2. Download it. It contains a seedable baseline assembled from that run.
3. Replace `bench/baseline.json` with it and commit.

The comparison runs per example, not over the whole corpus, so every example's
run reports the other examples' entries as `missing-from-run`. That verdict is
deliberately not counted as a regression. The side effect is that **a deleted benchmark is
invisible**, and no threshold or setting fixes that. Making the comparison
whole-corpus is the change that would.

Benchmark numbers are only comparable against the hardware line they were taken
from. A baseline seeded on one runner does not describe another.

## How long a run takes, and why

Two results from timing real runs are worth knowing before anyone tries to
speed things up.

**One minute per job is not reachable.** The floor is not the workflow. It is
Vyrn executing test corpora — the site's own test blocks in one case, forty
route programs in another. No change to a YAML file reaches it.

**What the site's test step is made of is one command away.**
`VYRN_BUILD_PROFILE=1 vyrn test site/export.vyrn` prints the time of each compile
phase of the step, and `vyrn test --profile` counts what the tests executed.

**There are two bench gates and they check different things.**
`Bench --check`, in the `checks` job, runs every bench body once, compiled. It
never loads the bench harness at all, so nothing it does
exercises the native timing path. The `benchmarks` job below does run that path.
Knowing which is which matters: a defect lived in the harness merge for a long
time and neither gate saw it, because the corpus is the project's own files and
the defect was triggered by a name a user picks. `The native bench harness` step
in the `route` job is the one that tests that, and it picks the names on
purpose.

## If a run fails and you did not expect it

Check these first, in this order. Each is cheap and each has caught a real
failure here.

1. **The formatting gate.** It runs first because it takes seconds and its fix
   is mechanical. Three manifests are checked, not one: two crates are excluded
   from the workspace and `cargo fmt` at the root never reaches them.
2. **The docs drift gate.** The committed standard library documentation under
   `docs/api/` must match what `vyrn doc` generates. Change a `///` comment in
   `std/` and you regenerate it in the same commit.
3. **Path separators.** This project is developed on Windows and the CI runs on
   Linux, macOS and Windows. A backslash written into a test path passes locally
   and fails on the other two. That has happened.

## What is not here

Nothing in these workflows deploys the compiler, publishes a package, or writes
to any service other than this repository and its GitHub Pages site.
