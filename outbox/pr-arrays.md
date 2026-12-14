kind: pr
head: feat-model-arrays
base: main
title: feat(logic): typed model states, and arrays of every integer element

Proof model widening, track 2 of 5: arrays of any element type. It follows #479 (merged); main differs from the branch only by #479's merge commit.

## What changed

- **Typed model states.** `Vyrn.Typing` gives the bounds of each slot and of each array's elements.
- **What std/logic proves:**
  - `Stmt.typed` checks that every set, store and push writes a value whose `Ex.winT` lies within its target's bounds.
  - `Stmt.run_typed` proves that a run keeps a typed state typed.
  - `wp_sound` and `toy_sound` hold from every typed state.
  - `Toy.check` gives each goal the bounds of the atoms it reads (`Typing.facts`) as premises.
  - `Toy.refute` starts from `Env.ofArgs` of arguments that lie within their bounds.
- **How vcgen uses it:**
  - It builds the typing from the body's types.
  - It drops a target's bounds wherever a write may leave them.
  - It leaves the typing facts out of a refusal's printed goal.
  - It doesn't add a fact for a local that a binder binds, so binders keep naming their values by the local.
- **What joins the model:** arrays of every integer width and of `Bool`, which covers String's bytes as `Array<UInt8>`. A store or push reads its literal in the element's window. A signed name keeps its Int64 ceiling, which is the review point raised on #479.
- **Docs:** language.md, compiler.md and decisions.md (the decision and the alternatives it rejects).

Not yet covered: arrays of records, strings or arrays, which need nested arrays in `Vyrn.Env`. The records/sums track and a follow-up handle those.

## Numbers

- **Witness:** `examples/bytesfit.vyrn` proves that a byte widened to Int64 lies in 0..=255, and that a sum of bytes stays within 255 times the count.
- **Twin:** `core/bytebad.vyrn` is refused at the goal `xs[i] <= 254`.
- **Size:** toy.image keeps its theorems as statements alone (toy_sound, Toy.refute, Env.zero): 1,872,275 to 120,865 bytes.
- **Cost:** a body first tries its proof with the empty typing and no facts; only a body that fails builds the typing and tries again with every fact. The empty typing skips the typing walk in `Toy.check` (`Typing.keeps`, proved by `Stmt.typed_nil`). CI's allocations job (run 49361540474), head against main, threshold 0.1%:

| Root | Base | Head | Change |
|---|---|---|---|
| build site/export | 3,926,341 | 3,926,280 | -0.002% |
| check site/export | 1,068,514 | 1,068,506 | -0.001% |
| countbelow | 1,033,898 | 1,030,759 | -0.304% |
| countcases | 487,651 | 483,016 | -0.950% |
| countinv | 483,363 | 477,697 | -1.172% |
| fill | 920,308 | 916,280 | -0.438% |
| maxof | 1,056,457 | 1,053,079 | -0.320% |
| narrowfits | 295,472 | 291,021 | -1.506% |
| options | 1,327,973 | 1,326,767 | -0.091% |
| search | 2,827,715 | 2,824,242 | -0.123% |
| span | 1,393,902 | 1,390,862 | -0.218% |
| squarefits | 618,877 | 613,215 | -0.915% |
| sumoddloop | 1,070,995 | 1,066,865 | -0.386% |

No Allocs-Budget trailer is needed. Locally the placer also allocates about half the bytes per body (options' cells: 110.2 MB to 61.6 MB).

## Gates

| Gate | Result |
|---|---|
| export tests, `std_logic_is_the_export_of_its_source` | pass |
| verdicts, fnverdicts, whyproofs, given | pass, no existing row moves |
| modelgate (both tests) | pass |
| census and refusal tests | pass, no refusal text moves |
| wasm manifest | only the new root |
| allocations | every root below main, no budget |
| CI | run 49361540474 on 8af793e, all jobs green |
