kind: pr
number: 479
title: feat(lower): the proof model reads every integer width

Proof model widening, track 1 of 5: integer widths. The model reads every integer width with one mechanism over bit width and signedness. Stage 7 steps 2 and 3 need this.

## What changed

- `Vyrn.Ex.fit lo m e` wraps a value into its type's window (`lo`, `m` values). It is written for an operation whose result is not `Int64`, and for every conversion. Its `fits` goal holds the operand inside the window.
- A model slot is now a `Vyrn.Word`, an integer in `[-2^63, 2^64)`. That range covers every width's window, so `UInt64` is one more window, `(0, 2^64)`, and needs no rule of its own. A conversion to `Int64` is a fit into `Int64`'s window.
- A literal is read in the window of its type. The type comes from the slot it is set into, the name it is compared with, the result's type, or the clause atom's type. A negative literal whose type nothing names is refused.
- vcgen's sampled run and `Poly::eval` use i128, so a refuted call prints the unsigned value the wasm returns.
- Parameters state their window as a precondition.
- std/logic is regenerated: `logic.ndjson`, `toy.ndjson` and `toy.image`.
- Docs: language.md, compiler.md and decisions.md.

Known limit: a fit's operand and a literal still have to lie in `Int64` for `fits`. A `UInt64` sum that goes past 2^63 runs correctly in the model, but it has no proof yet.

- `da821ac`: a set's binder ranges over its expression's `Ex.win`, which `Ex.eval_win` proves for any locals. Arithmetic, negation and quotients of arithmetic keep Int64's bounds, and a fit keeps its window. Only a bare name, an element read or a quotient of a name keeps Word's [-2^63, 2^64). So r317's goal reads `-mid + 9223372036854775807` again. Its one remaining 2^64 - 1 atom is `t / 2` of a let-bound name, whose fits facts give the Int64 ceiling inside the proof. Giving bare names their type's window as a slot invariant moves to the arrays track.

## Numbers

- **Witness:** `examples/narrowfits.vyrn` proves `next` (UInt8), `countTo` (Int32), `half` (UInt64, n / 2 <= n) and `high` (a UInt64 clause above Int64's range).
- **Twins:**
  - `core/narrowbad.vyrn` is refuted at `next(255)`, which returns 0.
  - `core/unsignedbad.vyrn` is refuted at `dec(0)`, which returns 18446744073709551615.
- **Allocations:** `examples/search.vyrn`'s check allocates 2.6% more, because its midpoint's divQ goals carry the Word bound. Every other root moves by less than 0.1%, and `build site/export` moves by -0.002%. The commit carries `Allocs-Budget: 2.6%`.
- **Corpus:** `r317`'s refused goal now states the bound `2^64 - 1` for let-bound values. Its commit names that root in a `Corpus-Moves` trailer. narrowfits, narrowbad and unsignedbad are new roots.

## Gates

| Gate | Result |
|---|---|
| verdicts, fnverdicts, whyproofs, given | pass |
| modelgate (both tests) | pass |
| wasm manifest | only narrowfits moves |
| export tests, `std_logic_is_the_export_of_its_source` | pass |
| census and refusal tests | pass |
| CI runs 49287783750, 49294340689 | every test job and allocations green; corpus red only on r317 (its trailer names it; the trailer check lands with PR 477) |

