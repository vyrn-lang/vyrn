kind: pr
head: feat-variant-premises-any-enum
base: main
title: Variant premises read any variant of any enum

A result clause's premise `value == C(y1, .., yn)` or `value == N` names any variant of any enum, and the fact walk keeps a call's facts per variant.

## What changed

- Each `y` in `value == C(y1, .., yn)` reads as the value at its position (`Term::Payload(o, i)`); fact_flow keeps a call's facts per variant by name, and a match arm holds them where its tag names that variant, or where `_` leaves one variant.
- BREAKING CHANGE: `Head::Is` carries the variant's arity; `Implied::variant` answers the variant's name.
- language.md and decisions.md state the wider premise.
- New witness `a_variant_of_three_with_two_values_carries_their_facts` and its refused twin `a_variant_with_two_values_shows_each`.

Limits kept: an integer comparison of a payload goes to the integer prover only for an enum of one one-value and one no-value variant; a match arm's binders (`Some(x)`, `Span(a, b)`) get no payload facts yet. Both are the next follow-ups.

## Numbers

| | before | after |
|---|---|---|
| lines | | +186 / -132 over 8 files |
| refusals lost / gained | | none / none |
| corpus | 1917 roots | 1917 unchanged, 2 new |
| allocs (281 roots vs 7677186) | | every row +0.000% |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (2049/2049)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`
- [x] corpus diff against main, empty or explained
