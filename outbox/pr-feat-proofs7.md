kind: pr
head: feat-proofs7
base: main
title: proofs stage 7 step 1: a removed check's certificate is a kernel-checked term

A check the emitter drops on a linear certificate now rests on a proof term the logic kernel checks, `Vyrn.check_sound c g rfl`, instead of a Rust evaluation of `Cert.check`.

## What changed

- `vyrn_logic::image::statements` writes the constants a set of roots reaches, each theorem kept as its statement alone, which loads as an axiom. A check needs no proof's value (proof irrelevance), and the export test checks every proof before it writes the image. `cert.image` uses it.
- `facts::Cert::verify` has the kernel check `Vyrn.check_sound c g rfl` against `Vyrn.Valid c.hyps g` for every certificate the prover writes, with `Cert::Scaled`'s division as `Vyrn.Cert.scaled` inside the term (it was Rust). `cert.ndjson` is exported from `Vyrn.check_sound`.
- A literal divisor's check is the constant goal "its magnitude less one", so it carries a term too instead of being dropped "as written".
- A unit test holds the kernel's half of a `Cert::Scaled`: no corpus root asks one.
- `docs/compiler.md` and the `logicmodel` line of `docs/decisions.md` say what the kernel now checks and what stays in Rust: premises, `State::norm`'s rewrite, `Cert::Dead`, a divisor's disequality.

## Numbers

| | before | after |
|---|---|---|
| proved rows carrying a kernel-checked term (332 examples' builds) | 0 | 25,643 (22,025 sums, 3,618 literal divisors) |
| certificates the kernel rejected | n/a | 0 of 18,215 distinct questions |
| rows still without a term | n/a | 1,805 divisor rows on a disequality; 2 product rows on the body's proof |
| `cert.image` | 39,755 B | 20,727 B |
| `logic: load` (bsearch.vyrn) | 629 us | ~475 us |
| allocations, site/export.vyrn | 3,900,052 | 3,926,085 (+0.668%, all in `logic: ask`); every other root under 0.1% |
| build time, best of 11 interleaved (bsearch, columns, bitcount) | 323 / 588 / 423 ms | 324 / 570 / 408 ms, within noise |
| `vyrn check` | unaffected: it asks the kernel nothing | |
| lines: facts.rs / elide.rs / image.rs | 2049 / 8213 / 495 | 2078 / 8216 / 542 (facts.rs +20 of them a test) |
| refusals lost / gained | 0 / 0 | 0 / 0 |

`Allocs-Budget: 0.7%` is declared in the commit body: the cost of type-checking the term rather than evaluating the Bool.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace` (CI)
- [x] ignored suites with `VYRN_WASM_MANIFEST=check`: wasm manifest, verdicts, fnverdicts, whyproofs and given unchanged
- [x] corpus diff against main: empty (CI `vyrn check over the corpus`)
- [x] export tests with `VYRN_PIN=write`, `std_logic_is_the_export_of_its_source`, `init_rechecks` (Lean 4.36.0)
