kind: pr
head: feat-callee-needs-vcgen
base: main
title: A proof's calls prove the callee's parameter needs

A body with a `proof` block proves, at each call, every opaque atom the callee's parameter clauses require, as a `pre` goal the logic kernel checks.

## What changed

- `Body::requires` holds each callee's required opaque atoms; the model checks each one at the call as a `pre` goal (`Raises::Clause`), beside the fact judgment's check, and the kernel checks it.
- A callee with requirements and no result clause is modeled with an empty post, where before its caller's body fell outside the model.
- decisions.md states the rule.
- Witness `a_call_in_a_proof_proves_its_callees_need` and its refused twin `a_call_in_a_proof_after_a_push_lacks_its_callees_need`.

## Numbers

| | before | after |
|---|---|---|
| lines | | +161 / -8 over 8 files |
| refusals lost / gained | | none / none |
| corpus | | unchanged, 2 new roots |
| allocs | | +0.000% on every root |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2049/2049)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
