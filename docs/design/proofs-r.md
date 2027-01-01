# PF2: proofs are ordinary code, and every proof is visible

Design only. Nothing here is built. Read from main at 800308a54 (the tree
C:/t/b9/main2 and its release binary). It replaces design-proofs.md for the
user's decisions of 2026-11-24 and 2026-11-25:

1. No fact keyword and no `prove` block. Ghost lets, Unit lemmas as proof
   code and the erasure rule for proof code leave the design.
2. Proofs are visible: `vyrn why --proofs` prints each removed check with
   its goal and each premise with its source.
3. The logic stays linear integer arithmetic; a product of two values stays
   out.
4. The locality rule stays: a refusal reads only declared clauses.

Every claim is marked: verified (read in code or doc), tested (run with the
main release binary on a scratch file outside the repository), seems right,
or guess. Scratch files are in C:/t/pfr/s; the census is in C:/t/pfr/cost
and C:/t/pfr/rows.tsv, written by C:/t/pfr/scripts/census.py.

## 0. What Vyrn has

### 0.1 The logic

Unchanged from design-proofs.md 0.1, re-read at 800308a54. Verified.

1. One domain: conjunctions of exact linear facts `Lin >= 0`, disequalities
   `Lin != 0` and definitions `term = Lin` (`facts::State`).
2. One prover: a nonnegative sum of at most two premises, three for a
   check's goal (`Prover::ge0_deep`), plus length axioms, plus a goal
   divided by the gcd of its coefficients (`Cert::Scaled`). Every answer is
   a `Cert` that `Cert::verify` re-checks in i128.
3. Loops: Houdini at the head (`elide::Walk::settle`).
4. Facts of order (`sorted<O>`) are a separate judgment.

### 0.2 Where a premise comes from

A fact enters a `State` only through `State::assume`, `State::differ` and
`State::define` (facts.rs), and is rewritten only by `State::join`,
`State::eliminate`, `State::shift`, `State::restate` and `State::tighten`.
In elide.rs the walk calls `assume` 17 times, `define` 20 times and
`differ` 2 times; every clause atom goes through one funnel, `Walk::holds`,
which parameter clauses (`Walk::entry` over `Body::assumes`), result clauses
(`Walk::ensured`) and passed clause checks call. A check is removed at one
place: `Walk::stmt` on `St::Check`, where `ge0_deep` answers a `Cert` and
`verify` accepts it, and `c.verdict = Verdict::Proved`; and `Walk::dead`,
which marks every check of a row no live path reaches. A `Cert::Sum` holds
its premises as normalized `Lin`s and nothing about where they came from.
Verified.

### 0.3 The locality rule

A refusal reads the demanded walk (`elide::demanded`): the body, its
clauses, refinement types and the declared result clauses of its callees
(`Summaries::declared`). The emitting walk also reads inferred summaries,
entry facts and `frames`. Verified.

### 0.4 What a clause may say

A parameter or result clause compares `value`, an earlier `read` parameter,
or the `.length`, `.byteLength` or integer field of one, with integer
literals, joined by `&&`. No arithmetic, and no part of a part
(`value.shape.length`). Verified (language.md, `check::Operand`).

### 0.5 Erasure

`verdict::erased` removes a call row for its effect whose callee has an
empty effect set, takes every parameter by `read`, is trap-free, is in no
call-graph cycle, runs only counter loops (`elide::counter_loop`) and calls
only such functions. A lemma is a function `-> Unit where c` over its
parameters; a call proves its parameter clauses for the callee and assumes
`c` after. Verified.

### 0.6 Census at 800308a54

`vyrn why --cost` over the 335 roots `examples/*.vyrn` and `std/*.vyrn`:
304 roots report, 31 are refused examples. 605 checks kept in 575 rows,
2515 proved. 243 of the kept checks are in loops. No root keeps a lemma call
(`call kept` appears nowhere). Tested. The approved design counted 430 kept
over 334 roots at 502584a56; `std/vyx.vyrn` alone keeps 55 at 800308a54.

By the reason `why --cost` gives (a row may hold several checks):

| Reason | Rows | Checks |
|---|---|---|
| operand read from a field, an element or module state | 233 | 252 |
| a callee's result "whose signature does not state it" | 121 | 123 |
| a parameter the function cannot know | 112 | 113 |
| "the loop moves `x` without a test of that" | 63 | 63 |
| other: record rules other than equal lengths, "cannot show that here", a call may resize | 44 | 52 |
| a guard with no linear form: both are a union's `||` rule (`examples/unions.vyrn` 21, `examples/unions_fail.vyrn` 7), not a product | 2 | 2 |

Of the 113 parameter checks, 48 come with a fix the clause grammar states
today (`add where value >= 1 to x`); 15 need a part of a part
(`t.shape.length >= 1`), and 9 are of a `modify` parameter, which takes no
clause. Of the 123 callee checks, 45 need the result's length, and 26
are in callers of the generic `newSlots`, whose need is the length of a
record field of the result. Of the 63 loop checks, 24 are
`examples/simdbench.vyrn`. Tested (the counts); the grouping is by the
sentence, so each group is as exact as the sentence.

## 1. What changes, and what falls away

### 1.1 The forms of a proof

A proof is code the program already has:

1. A parameter clause: the body assumes it, each call proves it or checks it.
2. A result clause: each return proves it or checks it, each direct caller
   assumes it.
3. A refinement type: its rule is a premise wherever its value is read.
4. A `let` clause: a promise each write keeps.
5. A helper function: a function whose result clause states one step of a
   chain longer than the search, so the caller's proof is short.
6. A theorem: an ordinary function, often `-> Unit where c`. Its call proves
   the parameter clauses and assumes `c`; it is erased where
   `verdict::erased` holds.
7. A loop clause, `while c where I && decreases(m)` (section 4).
8. Measured recursion, `decreases(m)` in a result clause (section 5): a
   recursive call assumes the callee's clause, which is induction.

No form is new syntax except 7, and no form is erased code: a theorem call
is running code that the emitter removes because removing it changes
nothing a run can see.

### 1.2 What leaves design-proofs.md

| Section | Fate |
|---|---|
| 2 `prove` block, ghost `let`, lemma calls in proof code, the `proof` token modifier | Leaves. `prove(c)` of `std/proof` is deleted too (rule 2.1). |
| 3 `const` | Stays approved as written, minus 3.4 (closed goals), which had no home without a `prove` block. It is no longer a step of this plan (question 6). |
| 4 loop invariants and measures | Stays, as section 4, with no ghost name in a clause. |
| 5 `old` | Stays as a later slice; it removes no corpus check (section 7). |
| 6.1-6.2 `every` in clauses | Replaced by `every` in a type's rule, later (section 8). |
| 6.3 clause functions | Leaves: no corpus check needs one, and it existed to give lemmas terms. Question 4. |
| 7 lemmas by induction | Stays as measured recursion, with ordinary calls in place of proof-code calls (section 5). |
| 8 wider arithmetic | Stays, linear only (section 6). |

### 1.3 The approved section-10 recommendations

| # | Recommendation | Fate |
|---|---|---|
| 1 | lemma calls outside a `prove` block stay | Falls away: every call is ordinary code. |
| 2 | no ghost `let` of an array | Falls away: no ghost `let`. |
| 3 | a closed goal flows out as a fact | Falls away: no goal statement. |
| 4 | invariant as grammar, `while c where I` | Stays (4.1). |
| 5 | an unproved invariant is refused, not checked | Stays (4.2.6). |
| 6 | no lexicographic measure yet | Stays (5.4). |
| 7 | `old` saves integer parts, not a whole array | Stays (7). |
| 8 | `every` in a type's rule, later, its own design | Stays, as the only `every` (8). |
| 9 | clause functions read their clause, never their body | Falls away with clause functions. |
| 10a | delete `counter_loop`, judge counters by an inferred measure | Stays, in slice 7. |
| 10b | keep `consteval` until `const` is measured | Stays with `const`, outside this plan. |

## 2. Comparison

| Feature | Others | Lesson for Vyrn |
|---|---|---|
| proof as a function | Liquid Haskell: a proof is a Haskell function returning `()` with a refined result; F* `Lemma`; Dafny `lemma` | A proof that is a function needs no second language and no erasure rule of its own; Vyrn's `verdict::erased` is the erasure rule. |
| splitting a chain | Dafny `assert` steps and `calc`; Lean `have` | Vyrn's search is bounded on purpose, so a step is a helper's result clause: named, reusable, and checked at its own returns. |
| invariant, measure | Dafny `invariant`, `decreases`; SPARK `Loop_Invariant`, `Loop_Variant`; Verus | On the loop head, proved and never run. |
| visible proofs | SPARK `gnatprove --report=all` lists each proved check; Why3 shows each goal and its hypotheses; Lean's `#print axioms` lists what a theorem rests on | Print the premises a certificate used and the source of each, and the reverse index from a clause to the checks that rest on it (`--uses`). |
| products | Dafny and Verus send them to Z3 (`nonlinear_arith`); Lean `nlinarith` is a heuristic | Stays out; section 6.5 names the nearest extension. |

## 3. Proofs are ordinary code

### 3.1 Rules

1. `std/proof`'s `prove(c)` is deleted, with `Program::prove`, the checker
   rules that read it and the call form of `Raises::Prove`. A program that
   imports it is refused by the import rule as any missing name is:
   ``` `std/proof` exports no `prove` ```. `Raises::Prove` goes if no row
   kind is left for it (it is the row kind of a `prove` goal only;
   verified, `core.rs` and `check.rs`).
2. A theorem is a function. Nothing marks it. Its call is erased where
   `verdict::erased` holds (0.5), with "ends" in place of "is in no cycle
   and runs only counter loops" once slices 7 and 9 land (4.3, 5.2).
3. A theorem's clause rests on its body's proof, and its call is erased
   only where the body ends and cannot trap. So an erased theorem call is
   sound: the program without it prints the same, and the clause holds on
   every path where the call would have returned.
4. The locality rule is unchanged: a refusal reads only declared clauses.
   A theorem used in a `proved` module states its result clause; its
   inferred summary does not count.
5. The search limit is the contract: two premises, three for a check's
   goal. A chain longer than that is split by a helper function whose
   result clause states the middle step. No rule of the prover changes.

### 3.2 `examples/bsearch.vyrn` without `prove`

Tested: C:/t/pfr/s/bs3.vyrn. `why --cost` keeps 0 checks and proves 9
(today's file: 0 and 8), and `vyrn run` prints 3, 2, 0, as today.

```
// A binary search whose index reads the compiler proves. `half` bounds half
// a positive width by the width and by the array's length, and `mid` states
// that its `lo` is in range, so `lo + q` is an exact sum the prover reads.

fn half(d: Int64 where value >= 1, n: Int64 where value >= d) -> Int64 where value >= 0 && value < d && value < n {
    return d / 2
}

fn mid(xs: Array<Int64>, lo: Int64 where value >= 0 && value < xs.length, hi: Int64 where value > lo && value <= xs.length) -> Int64 where value >= lo && value < hi && value < xs.length {
    let q = half(hi - lo, xs.length)
    return lo + q
}

export fn bsearch(xs: Array<Int64>, v: Int64) -> Int64 {
    let mut lo = 0
    let mut hi = xs.length
    while lo < hi {
        let m = mid(xs, lo, hi)
        if xs[m] < v {
            lo = m + 1
        } else {
            hi = m
        }
    }
    return lo
}
```

`main` is unchanged. Each step and the search it needs (the premises are
read from the certificate's shape, seems right; acceptance is tested):

| Step | Goal | Premises | Fits |
|---|---|---|---|
| `half`'s clause on `d` at the call | `hi - lo - 1 >= 0` | `hi > lo` (clause of `hi`) | 1 of 3 |
| `half`'s clause on `n` at the call | `xs.length - (hi - lo) >= 0` | `hi <= xs.length`, `lo >= 0` | 2 of 3 |
| `half`'s result clause, in `half` | `d / 2 >= 0`, `< d`, `< n` | the facts of `d / 2` (`facts::divided`), `d >= 1`, `n >= d` | 2 of 3 |
| `lo + q` is exact | `lo + q` within `-2^62..=2^62` | lower: `lo >= 0`, `q >= 0`; upper: `lo < xs.length`, `q < xs.length`, the length axiom | the reason for the clause on `lo`; accepted, tested |
| `mid`'s result `value >= lo` | `q >= 0` | `half`'s clause | 1 of 3 |
| `mid`'s result `value < hi` | `hi - lo - q - 1 >= 0` | `q < d` with `d = hi - lo` | 1 of 3 |
| `mid`'s result `value < xs.length` | `xs.length - lo - q - 1 >= 0` | `q < d`, `hi <= xs.length` | 2 of 3 |
| `mid`'s clause on `lo` in `bsearch` | `xs.length - lo - 1 >= 0` | the guard `lo < hi`, `hi <= xs.length` (Houdini) | 2 of 3 |
| `xs[m]`, both sides | `m >= 0`, `m < xs.length` | `m >= lo` and `lo >= 0`; `mid`'s clause | 2 of 3 |

The obvious rewrite, `let q = half(hi - lo)` with `half`'s clause
`value >= 0 && value < d` and no clause on `lo < xs.length`, keeps one check
(tested, bs1.vyrn and bs2.vyrn): the result check of `mid` needs
`lo <= lo + q`, and `lo + q` is not shown exact (seems right: bs3 adds
exactly the two facts that make it exact, and is accepted). Its upper bound
needs `lo < hi`, `hi <= xs.length`, `q < hi - lo` and the length axiom, a
chain of four. The old file made the same two facts with `prove(lo < xs.length)` and
`prove(q < xs.length)`; bs3 states them in the two signatures. The report
`why --cost` gives for bs1 names the wrong cause (`q` is "the result of
`half(..)`, whose signature does not state it", while the signature states
`value >= 0`): the sentence is chosen by the origin of `q`, not by the
failed exactness. Section 3.4 names it.

A theorem form also works (tested, bs4.vyrn: 0 kept, 13 proved):
`fn below(a: Int64, b: Int64 where value > a, n: Int64 where value >= b) -> Unit where a < n { return }`,
called as `below(lo, hi, xs.length)` and `below(q, hi - lo, xs.length)`.
Both calls are erased. But the erased call blocks `mid`'s kernel verdict
(``it calls `below` at line 13, which is not a kernel``), while bs3's `mid`
is a kernel. Recommend bs3 for the example, and the kernel fix in 3.4.

### 3.3 What it drops

`prove(c)` users: `examples/bsearch.vyrn` (0 kept before and after,
tested) and four `tests/check/a_prove_*` roots, whose refusals are of
`prove` itself and go with it (the fifth, `a_prove_is_no_function_value`,
too). No corpus check needs an inline fact that a helper or a clause
cannot give, so the user's condition for `fact` to return is not met at
800308a54 (tested for bsearch, seems right for the rest: no other root
calls `prove`).

### 3.4 Three defects the tests found

1. An erased call blocks the caller's kernel verdict (bs4). The kernel rule
   should skip a row `Erased::erases` removes, as the emitter does. Seems
   right that this is the one cause; one test witnesses it. About 10 lines
   in `verdict`.
2. The `why --cost` sentence for a sum that is not shown exact names the
   callee whose result is one addend (bs1), not the sum. `Why::Wraps`
   exists for this case; the walk picks `Why::Callee` first because
   `Walk::why` reads the origin before the exactness. Seems right from
   reading `Walk::why`; not tested further.
3. A caller ignores the result clause of a function that takes a function
   value. Tested, lenres.vyrn: `copyAll(xs) -> Array<Int64> where value.length == xs.length`
   removes the caller's `a[2]` check, and the same clause on
   `applyAll(xs, f)` is proved at its return but keeps the caller's `b[2]`
   check, with the sentence that the signature does not state it. Seems
   right that the instance specialized on the function value carries no
   `ensures` (elide.rs builds a bare `Summary` with `ensures: None`); not
   traced to the line. It blocks at least 17 of the 45 result-length
   checks: their callees state no clause today, and once one is written the
   callers still keep the checks (`examples/capturefn.vyrn` 8,
   `examples/closures2.vyrn` 6, `examples/fnvalarg.vyrn` 2,
   `examples/record_width_slots.vyrn` 1), each a callee that takes a
   function value; seems right, by the callee's signature.

## 4. Loop clauses

The approved section 4 stands, with these changes:

1. A loop clause names the loop's names in scope; there are no ghost names
   to name.
2. `decreases(m)` is a fact word of `std/proof`, known by its declaration as
   `sorted` is. It is no keyword.
3. The clause grammar is the sum grammar of section 6, so slice 5 precedes
   slice 6.

Syntax, rules 4.2.1 to 4.2.8, prover, interaction: as approved, including
the refusal sentences
``the invariant of the loop on line 7, `j == 2 * i`, does not hold where the loop starts: it needs `j - 2 * i == 0` ``
and
``the measure of the loop on line 7, `h - i`, may not fall on a turn that ends on line 11``.

### 4.1 What it drops

1. Kept checks the loop's own clause can remove, from the 63 loop rows:
   - 24 in `examples/simdbench.vyrn` need a parameter clause on `n` first and
     a step-2 or step-4 invariant (`i % 2 == 0`): sections 4 and 6
     together. Seems right.
   - Of the other 39, at least 3 need no invariant. `std/html.vyrn` line 615
     and `std/web/rpc.vyrn` line 873 index a second array by the first's
     counter and need a parameter clause of equal lengths
     (`used: Array<Bool> where value.length == oldKids.length`), and
     `examples/vlog.vyrn` line 203 needs `start >= 0` through a join, which a
     `let` clause states. Tested, see 4.2.
   - The rest I did not classify one by one. Guess: half need an
     invariant, half a clause the grammar has today.
2. The csrcount rows the approved design counted (4.3.1 there) report at 800308a54
   "read from a field, an element or module state" (tested: lines 16, 42,
   69 to 72). The reason sentence changed since 502584a56; the need did
   not, and the count of four stays seems right.
3. A measure removes no check. It moves verdicts: for 10 corpus functions
   the first kernel rule they fail is "the loop at line N is no counter loop"
   (`bsearch`, `iterationsFor`, `firstMultiple`, `sumTo`, `pow5`,
   `syntaxEntry`, `stringFault`, `colAtV`, `colOffset`, `vyxScanQuote`), all
   trap-free. Each passes that rule once it states a measure the walk
   proves, and is a kernel if it passes the later rules. Tested (the list);
   how many become kernels is a guess.

### 4.2 Tests of clauses written today

Each on a scratch copy of the root with one clause added, `why --cost`
before and after. Tested.

| Root, line | Clause added | Kept before, after | What moved |
|---|---|---|---|
| `std/web/rpc.vyrn` 873 | `names: Array<String> where value.length == mods.length` on `rpcHasPair` | 3, 2 | the loop's index check is removed; each caller proves the clause |
| `std/html.vyrn` 615 | `used: Array<Bool> where value.length == oldKids.length` on `findOld` | 5, 5 (4, 3 in loops) | the index check leaves the loop; a clause check stays at the call on line 606, once per call instead of once per turn |
| `examples/vlog.vyrn` 203 | `let start: Int64 where value >= 0 = ..` | 1, 1 (1, 0 in loops) | the check leaves the loop; the `let` keeps a clause check, because `recs.length - n` is not shown exact for a parameter `n` of any value. `n: Int64 where value >= 0` is the clause that removes it (seems right). |
| `examples/closures2.vyrn` 80 | `-> Array<Int64> where value.length == xs.length` on `apply` | 8, 8 (proved 4, 5) | the clause is proved at `apply`'s return, but the caller's three checks stay, also with a pushed argument (clo2.vyrn): a defect, 3.4.3 |

So a clause the grammar has today removes or hoists a loop row where the
need is a relation between two parameters, with no loop clause. An
invariant is for a relation the loop itself makes.

### 4.3 "Ends", one predicate

`verdict::erased` and the kernel rule read one predicate,
`ends(body)`: every loop is a counter loop or has a measure the demanded
walk proves, and every call-graph cycle through the body is measured
(section 5). The approved recommendation 10a deletes `counter_loop` as a
second statement of "this loop ends": a counter loop gets the inferred
measure `bound - counter` through the same row as a declared one. The slice
holds `fn-verdicts.tsv` and the corpus diff unchanged, or is not taken.

## 5. Measured recursion

### 5.1 Syntax

```
import { decreases } from "std/proof"

fn depthOk(n: Int64 where value >= 0, d: Int64 where value >= 0 && value <= n) -> Unit where d <= n && decreases(d) {
    if d > 0 {
        depthOk(n, d - 1)
    }
    return
}
```

`decreases(m)` is a conjunct of a result clause over the `read` parameters.
No new grammar. The example is trivial on purpose: with no function term
and no element fact in a clause, a recursive theorem states only linear
facts over its parameters, which the search mostly reaches without
induction. Measured recursion earns more with `every` in types (section 8),
where a recursive walk over an array can state a fact of its elements.

### 5.2 Rules

1. Hypothesis: a recursive call assumes the callee's result clause, as
   today. This is induction on the measure.
2. Measure: at each call to a function of the same call-graph cycle, the
   walk proves the callee's measure, with the arguments in place, at least
   zero and below the caller's measure at entry. Refused otherwise:
   ``the call of `depthOk` on line 5 may not lower its measure `d` ``.
3. Every function of a cycle declares a measure, or none counts as ending:
   ``the cycle of `even` and `odd` ends only if each of them declares `decreases` ``.
4. A function whose cycles are measured ends. A theorem that ends, has an
   empty effect set, reads every parameter and is trap-free is erased.
5. A measure is checked by the demanded walk, so it holds in every program
   that links the module.

### 5.3 What it drops

No check: the corpus keeps no theorem call, and a recursive function called
for its value is not erased whatever its measure. 17 verdict rows of the
census name recursion, but WGSL has no recursion, so a measure moves none
of them. Tested (the counts); the zero is verified by the rule.
So measured recursion is for new proofs only. Question 3 asks whether it
should wait for a program that needs it.

### 5.4 Interaction

As approved 7.5: one `Int64` measure, no lexicographic measure; a call
through a value is no edge of a cycle, so a recursion through a value does
not end; a waiting function is never erased.

## 6. Linear clause arithmetic

### 6.1 Syntax and rules

As approved 8.1 and 8.2: a clause side is a sum of literals, names and parts,
literal multiples, and a term `/`, `%`, `&`, `>>` or `<<` a literal. A clause
is a statement over mathematical integers; its run-time check is evaluated
with `Guard::NoOverflow`, and an overflow fails the clause. Split in two
slices: sums and literal multiples first (slice 5), then `/`, `%`, masks
and shifts with premise rounding (slice 10).

### 6.2 Refusal

``a `where` clause multiplies `a` by `b`, and only a literal factor keeps the comparison linear``.

### 6.3 What it drops

1. Parameter checks whose need is a sum (`i + 1 < b.length`,
   `16 * i + j < acc.length`): 5 checks by the sentence, plus the 2 of
   `std/gpu/matrix-tiles.vyrn`. Each also needs the parameter to be the one the sum
   reads; in `std/encoding.vyrn` the sum is over a local, so a clause on the
   parameter does not state it. Guess: 3 to 7.
2. `examples/simdbench.vyrn`: 24, with section 4. Seems right.
3. Loop invariants that relate two counters (`j == 2 * i`) need it; the
   approved scratch witnesses (`pairs`, `evens`) are the cases. Seems right.

### 6.4 Prover

No new decision procedure. `%` and masks by a literal become a fresh
quotient and remainder with their definition; one step more, the gcd
rounding on a premise (`State::tighten`). As approved 8.3 and 8.4.

### 6.5 The nearest extension, later only

A product of two values `a * b` could enter as one opaque term,
`Term::Mul(x, y)` keyed by its two normalized operands, with axioms that
`std/proof` states and the walk instantiates at each occurrence, one level
deep: the sign rules (`a >= 0 && b >= 0` gives `a * b >= 0`), monotonicity
in one factor (`0 <= a <= c` and `b >= 0` give `a * b <= c * b`, itself a
product term), and the literal case. It stays linear: the search sees
products as terms. No corpus row needs it at 800308a54: no kept check
reports a product (tested, by the sentence). It is not in this plan:
each axiom is a trigger, and triggers are where proofs turn brittle.

## 7. `old(x)`, later

As approved section 5. It removes no corpus check (the approved census
found none, and none of the 605 rows names a `modify` argument's length after
a call; seems right). Its use is a `proved` module that keeps a length
across a helper that writes an array, because the demanded walk has no
`frames`. Question 5 asks whether to keep it in the plan.

## 8. `every` in a type's rule, later

The user's "later every in types". `type Graph = { offsets: Array<Int64>, targets: Array<Int64> } where every(targets, w => w >= 0 && w < offsets.length - 1)`.
The rule is checked in O(n) at a boundary (construction, `fromJson`) and is
a fact inside: an element template (`State::elems`) of the field, which
every element read instantiates. An element store keeps it where the stored
value meets it, or is refused as a group's rule is. Its own design, after
slice 10. It is the only feature here that reaches the 252 checks read from
fields and elements. csrcount lines 71 and 72 are two of them (seems
right). Guess: tens of the 252, because most are element reads of arrays a
loop builds, whose bound is a fact of the builder, not of a type.

## 9. Visibility: `vyrn why --proofs`

### 9.1 What it prints

`vyrn why --proofs <file>`: per function, per removed check in source order
(line, column, then the check's order in the row), the check, its goal, and
each premise with its source. bs3.vyrn would print (the format is the
design; nothing prints it yet):

```
C:/t/pfr/s/bs3.vyrn
fn mid(xs: Array<Int64>, lo: Int64, hi: Int64) -> Int64
   10  clause check of `half` parameter `n`: xs.length >= hi - lo
         hi <= xs.length        parameter clause of `hi`, line 9
         lo >= 0                parameter clause of `lo`, line 9
   11  result clause of `mid`: lo + q < xs.length
         q < hi - lo            result clause of `half`, line 5, at the call on line 10
         hi <= xs.length        parameter clause of `hi`, line 9
         q = half(..)           let, line 10
fn bsearch(xs: Array<Int64>, v: Int64) -> Int64
   19  index check of `xs[m]`: m >= 0
         m >= lo                result clause of `mid`, line 9, at the call on line 18
         lo >= 0                invariant the loop head on line 17 inferred
   19  index check of `xs[m]`: m < xs.length
         m < xs.length          result clause of `mid`, line 9, at the call on line 18
summary: 9 checks removed, 0 resting on an inferred summary
```

1. A goal and a premise print in source form, by the one renderer the
   `why --cost` sentences use (`Walk::goal`).
2. A source is one of:
   - a parameter clause, with the parameter and the clause's line;
   - a callee's result clause, with the callee, its line and the call's line;
   - a branch test or a loop guard, with its line and the side taken;
   - a check that stays and passed before this one, with its line;
   - an invariant: declared on the loop's line, or inferred by the loop head
     (Houdini);
   - a `let` definition, with the name and its line;
   - a refinement type's rule, with the type;
   - a built-in fact by name: the length axioms (`length >= 0`,
     ``length <= `LENGTH_LIMIT` ``), and what a builtin's row states of its
     receiver (`push adds one to the length`);
   - an element bound, with the array and the read's line;
   - inferred: a callee's inferred summary, an entry fact every caller
     proves, or a callee's frame, each with the callee. Printed with
     `inferred`, because only the emitting walk reads it and a change to
     that body can bring the check back. The summary line counts them.
3. A premise that is no source but a step prints its parents beneath it,
   indented: a join (``on both paths into line 12``), a sum that eliminated
   a written name, a bound raised by a disequality, a fact moved by a length
   change. A node printed once is referred to as `(above)` after. The tree
   ends: a node's parents have smaller ids (9.3.4).
4. A check in a row no live path reaches (`Walk::dead`), or one whose
   certificate is `Cert::Dead`, prints ``no path reaches it``, with the
   facts that contradict, each with its source, where a contradiction
   killed the state; a row after a `return` or a trap prints that row's
   line.

`vyrn why --proofs --uses <fn> <file>` prints each removed check, over the
program the file roots, whose tree has a leaf in `fn`'s result clause or
parameter clauses, with the check's file, line and function, and the clause
atom it rests on. A leaf of `fn`'s inferred summary is listed under its own
heading, `inferred`, so a reader sees which removals a clause pays for and
which a body change can undo.

The refusal of an unknown `fn`: ``` `--uses` names `fnd`, and the program declares no function `fnd` ```.
A file that does not check prints its diagnostics and exits 1, as
`why --cost` does. Every other run exits 0: the report accepts and refuses
nothing.

### 9.2 The editor

The compact-hint batch (backlog, 2026-11-24) puts a proof glyph on an
erased call. Its hover shows what the call's clause states, the premises
that proved its parameter clauses at the call (the tree of 9.1 for each
clause check), and the removed checks that rest on that call (the `--uses`
rows restricted to that call row). A hover asks for one function's proofs,
so the LSP runs the traced walk of one body per hover, never per edit.

### 9.3 Data

1. `facts::Src`, a `Copy` enum of the sources of 9.1.2, each with its line
   and the name, callee or type it needs, as indexes (`Name`, `FnId`, a row
   line): about 16 bytes.
2. `facts::Tags`, a field of `State`:
   `Tags(Option<Box<Traced>>)`, `Traced { of: Shared<BTreeMap<Lin, u32>>, defs: Shared<BTreeMap<Term, u32>>, arena: Rc<RefCell<Vec<Node>>> }`.
   `Node { src: Src, parents: SmallVec<[u32; 2]> }`. `None` in every walk
   but the traced one. `Tags` is equal to every `Tags` and hashes as
   nothing, so no tag can split a memo key, a Houdini round or a join, and
   no tag decides a verdict.
3. Every fact insert names its source: `State::assume`, `differ` and
   `define` take a `Src`, and each of their 39 call sites in elide.rs and
   each `Walk::holds` caller passes one. This is the refactor by type: the
   compiler lists every site that must say where its fact comes from, and
   no fact enters untagged.
4. Each rewriting operation maps tags: `restate` and `shift` keep the
   fact's tag (the same fact, renamed or moved; `shift` adds a node naming
   the move); `eliminate` adds a node with the two facts it summed;
   `tighten` a node with the disequality and the bound; `join` a node whose
   parents are, per live branch, the branch's tag of the fact where the
   branch holds it, or the tags of the uses of the certificate the branch's
   prover gives (one more `ge0` per kept fact per branch, traced walks
   only); the loop head gives each kept candidate a leaf `Invariant`
   (inferred) or `Invariant` (declared); an `assume` that kills the state
   keeps the node of the fact that did, as the dead state's one tag. Each
   new node's parents exist
   already, so ids order the tree and printing ends.
5. A premise of a `Cert::Sum` is looked up by its `Lin` in the state's
   `Tags`; a length axiom is recognized by its shape (`Prem::Axiom`); a
   definition used by the goal's normalization is a `let` leaf, from
   `Traced::defs`. A use found in none of them is a defect in the traced
   walk: the walk panics in a debug build and prints `untraced` in a
   release build, and the `whyproofs` test (9.5) fails on it.

### 9.4 Entry point

`elide::proofs(body: &Body, decls, sums: &Summaries) -> Vec<Proof>`, with
`Proof { site: Site, goal: Arc<str>, tree: Vec<Line> }`. It walks a copy of
one body with `Tags` on, the same walk `decide` runs, and writes no verdict.
It then compares its verdicts with the body's: a difference is a defect and
panics (the tags changed a verdict). `why --proofs` calls it for each body
the World serves for the file's module, after the ordinary pipeline;
`--uses` calls it for every body of the program. The emitting walk's
summaries are its input, so an inferred premise is visible and marked.

### 9.5 What it costs

Under `vyrn check`, `Tags` is `None`: no allocation, 8 bytes more per
`State`, one branch per insert. Measured with a prototype of exactly that
(C:/t/pfr/scripts/tags_patch.py on a copy of 800308a54, both release
builds without incremental, `check-speed.sh` best of 3 over 243 roots
and 1,038,814 lines): base 4.394 us/line, prototype 4.370 us/line, ratio
0.995; the five worst roots 1.22 to 1.36. The same base binary against a
copy of itself, same script: 1.001, the five worst roots 1.20 to 1.27 (the
machine ran other tracks' gates). So the noise band of the total is at
least 0.5 percent and of one root about 30 percent, and the field costs
nothing the total can see. Tested. The `Src` argument the full
design passes is a stack value; the prototype does not pass it, so its cost
is not in the number (seems right that it is below the noise band).
Allocations: unchanged by construction, because `None` allocates nothing
and no code path builds a `Traced` outside `elide::proofs` (verified by
reading the prototype; `check-allocs.sh` is the slice's gate and was not
run here, because it needs two `--features allocs` builds).

Under `why --proofs`, the traced walk of one body costs about one more walk
plus a tag map per state that writes: guess, two to three times the body's
walk. It runs once per body for the report and once per hover in the
editor.

The slice's gates: `check-allocs.sh` against main (no root moves),
`check-speed.sh` (within the threshold), and a test `whyproofs` that runs
`why --proofs` over every corpus root, holds the count of removed checks
equal to `why --cost`'s `checks proved` per root, and finds no `untraced`.

### 9.6 Parts and size

1. facts.rs: `Src`, `Tags`, `Traced`, `Node`, the tag maps in the five
   rewriting operations: about 120 lines.
2. elide.rs: a `Src` at each of 39 insert sites and the `holds` callers,
   `proofs`, the certificate lookup and the tree: about 140.
3. CLI: `--proofs`, `--uses`, the renderer: about 90.
4. Tests: `whyproofs` (ignored, in the gate list), one per source kind
   (eleven), the `--uses` refusal: about 120.
Net about +350 lines in the compiler, +120 in tests. Hard part: `join`,
because a fact the join keeps is often not a fact of one branch but a sum
that branch's prover finds, so its tag needs a certificate the ordinary
walk never builds.

## 10. Slices

| # | Slice | Section | Lines, about | Removes, kept checks | Moves |
|---|---|---|---|---|---|
| 1 | Delete `prove(c)`; bsearch as bs3; docs | 3 | +20, -90 | 0 (tested) | bsearch pins, five `a_prove_*` roots, decisions.md |
| 2 | `vyrn why --proofs` and `--uses` | 9 | +350, +120 tests | 0 | nothing in `vyrn check`; the gate list gains `whyproofs` |
| 3 | A caller assumes the result clause of a function that takes a function value; clauses on the length-keeping `std/arrays` functions | 3.4.3 | 30, and a clause per std function | up to 17 (seems right) | `docs/api`, the corpus diff of the callers |
| 4 | The kernel skips erased calls | 3.4.1 | 10 | 0 | `fn-verdicts.tsv` rows of callers of erased calls |
| 5 | Clause sums and literal multiples | 6.1 | 80 | 0 until a clause is written; then 3 to 7 (guess) | refusal witnesses |
| 6 | Loop invariants | 4 | 150 | about 20 of 63 loop rows (guess), 24 more with slice 10 | `syntaxgate`, the editor grammar |
| 7 | Loop measures; "ends" in the erasure and kernel rules; `counter_loop` deleted | 4.3 | +60, -40 | 0; up to 10 kernel verdicts | `fn-verdicts.tsv` only for roots that add a measure |
| 8 | The proof glyph's hover | 9.2 | 80 | 0 | LSP suite; after the compact-hint batch |
| 9 | Function measures and the cycle rule | 5 | 85 | 0 (verified) | none in the corpus; question 3 |
| 10 | `/`, `%`, masks, shifts in clauses; premise rounding | 6.1 | 60 | 24 in simdbench with slice 6 (seems right) | refusal witnesses |
| 11 | `old` | 7 | 140 | 0 (seems right) | none in the corpus; question 5 |
| 12 | `every` in a type's rule | 8 | own design | tens of 252 (guess) | |

About 1,050 lines added and 130 deleted over eleven slices, without slice
12 and without the part-of-part slice of question 7 (about 60 lines, 41
checks by the sentence). Slice 2 comes early because every later slice is
debugged by reading its proofs; slice 3 early because it is the largest
removal for the fewest lines. A count of 0 for slices 5 and 6 until a
clause is written is the rule, not a defect: no feature here removes a
check by itself; each lets a programmer state the fact that removes it.
Each slice: one commit, its refusal witnesses in `tests/refusals.rs`, the
`given` suite, the corpus diff (no refusal lost or gained on an unchanged
root), the manifest check green.

## 11. Questions only the user can answer

1. Delete `prove(c)` now, or keep it until a program needs an inline fact
   no clause can state? Recommend delete in slice 1: its only user is
   bsearch, which bs3 rewrites with no kept check, and keeping it is a
   second way to state a fact.
2. In `examples/bsearch.vyrn`, the helper form (bs3: `half` with the length
   bound, a clause on `lo`) or the theorem form (bs4: `below`, called
   twice)? Recommend bs3: no extra call, `mid` stays a kernel, and each
   clause is a fact about the function's own inputs.
3. Measured recursion (slice 9) removes no corpus check and, without
   `every` in types, proves little the search cannot (5.1). Build it in
   this plan or with `every`? Recommend with `every` (slice 12's design):
   that is where a recursive theorem first states something new. Keep
   slice 7's loop measures now: they can move up to ten kernel verdicts.
4. Clause functions (`tri(n)` in a clause) leave with the `prove` block.
   Confirm? Recommend yes: no corpus check needs one, and without proof
   code a theorem about a function's result is a result clause of that
   function.
5. `old` (slice 11) removes no corpus check. Keep it in the plan?
   Recommend keep, last, for `proved` modules; drop it if no module in
   `proved` needs a length across a writing helper by then.
6. `const` stays approved but leaves this plan. Schedule it as its own
   track? Recommend yes, after slice 6: nothing here depends on it.
7. A clause that names a part of a part (`value.shape.length >= 1`) would
   answer 15 parameter checks and the 26 `newSlots` callers by the
   sentence. It is not in the user's list. Add it as a slice after slice 3?
   Recommend yes, as its own slice of about 60 lines: it is the largest
   group a clause can reach, and it needs no new logic, only a `Term::Col`
   or `Term::Field` path in `check::Operand`, terms the walk has. Seems
   right; the 41 is by the sentence, not tested.
8. Should `why --proofs` print the demanded walk's verdict beside each
   removal (removed here, and would be refused in a `proved` module)?
   Recommend no: the `inferred` mark says the same with one walk, and a
   second walk doubles the report's cost.

## 12. Appendix: the kept rows by group

From C:/t/pfr/rows.tsv, by the sentence `why --cost` gives at 800308a54;
each entry is a root and the lines of its kept checks (`x2`: two checks on
one row). Tested.

```
A. Parameter clause the grammar states today (48 checks, 48 rows):
  examples/closures2.vyrn: 104, 104
  examples/enumarray.vyrn: 23, 24, 25, 25
  examples/fasta.vyrn: 35
  examples/membench.vyrn: 67, 210, 221
  examples/show.vyrn: 18
  examples/validate.vyrn: 7
  examples/validate_fail.vyrn: 6
  std/test/benchmark.vyrn: 11, 26
  std/web/graphql.vyrn: 123
  std/generator/hint-levels.vyrn: 301
  std/html.vyrn: 664
  std/i18n.vyrn: 1074, 1074, 1091, 1097, 1111, 1201, 1202, 1264, 1269
  std/json.vyrn: 468
  std/json/decoder.vyrn: 494, 520, 803, 947
  std/narrow-numbers.vyrn: 331, 346, 414
  std/regex.vyrn: 311, 441, 641
  std/types/float64-sum.vyrn: 30, 33
  std/web/utility-css.vyrn: 531
  std/web/pages.vyrn: 1458
  std/vyx.editor.vyrn: 110
  std/vyx.vyrn: 980, 1005, 1016, 1756, 2485

B. A part of a part (15), or a modify parameter (9) (24 checks, 24 rows):
  examples/columns.vyrn: 72, 85
  examples/nbody.vyrn: 95
  examples/nbodycols.vyrn: 85
  std/cli.vyrn: 343
  std/web/graphql.vyrn: 79, 223, 292, 302, 318
  std/web/routes.vyrn: 1288
  std/i18n.vyrn: 696
  std/json.vyrn: 474, 501, 506, 512, 516
  std/regex.vyrn: 369
  std/types/float64-sum.vyrn: 42, 44, 46, 64, 135
  std/vyx.vyrn: 2316

C. A callee result: its length (45 checks, 45 rows):
  examples/appendreserve.vyrn: 29, 29
  examples/capturefn.vyrn: 44, 45, 48, 49, 52, 53, 56, 57
  examples/closures2.vyrn: 80, 80, 80, 96, 96, 96
  examples/container.vyrn: 105
  examples/copy.vyrn: 159, 159, 161, 161
  examples/encoding.vyrn: 21
  examples/enumarray.vyrn: 55
  examples/fnvalarg.vyrn: 99, 100
  examples/lazy_chains.vyrn: 26
  examples/lazyfield.vyrn: 33
  examples/matchown.vyrn: 181, 183
  examples/record_width_slots.vyrn: 61
  examples/strings.vyrn: 40, 41
  std/web/graphql.vyrn: 695
  std/web/routes.vyrn: 1154
  std/i18n.vyrn: 558, 666, 670
  std/icons.vyrn: 771
  std/json.vyrn: 235, 236
  std/regex.vyrn: 408
  std/von.vyrn: 784, 785
  std/vyx.vyrn: 1262, 1385

D. A callee result: a newSlots record field (26 checks, 25 rows):
  examples/autorelease.vyrn: 12, 12, 13
  examples/genref.vyrn: 21, 30, 30, 31, 35, 37, 44, 45, 45, 46
  examples/membench.vyrn: 180, 181x2
  examples/slots.vyrn: 23, 24, 25, 39, 48, 49, 50, 57
  examples/tryplace.vyrn: 47, 50

E. Loop rows (63 checks, 63 rows):
  examples/enumcodec.vyrn: 17
  examples/jsoncodec.vyrn: 14
  examples/show.vyrn: 24
  examples/simdbench.vyrn: 242, 253, 264, 275, 286, 297, 308, 319, 330, 341, 352, 363, 374, 385, 396, 407, 418, 429, 440, 451, 463, 476, 489, 502
  examples/templates.vyrn: 21
  examples/vlog.vyrn: 203
  std/fetch.vyrn: 60
  std/generator/hint-levels.vyrn: 217, 279
  std/html.vyrn: 522, 615
  std/i18n.vyrn: 1080, 1080, 1127, 1213, 1213, 1273, 1273
  std/json.vyrn: 179
  std/json/decoder.vyrn: 282, 295
  std/regex.vyrn: 183
  std/web/rpc.vyrn: 786, 873
  std/types/float64-sum.vyrn: 130, 197
  std/web/pages.vyrn: 301, 445, 537, 1783
  std/vyx.editor.vyrn: 57, 293
  std/vyx.vyrn: 145, 212, 226, 892, 1114, 1617, 2039, 2544

F. A sum in a parameter need (7 checks, 7 rows):
  std/encoding.vyrn: 78, 160, 161
  std/types/float64-sum.vyrn: 31, 34
  std/gpu/matrix-tiles.vyrn: 17, 20

G. No linear form: a union rule, not a product (2 checks, 2 rows):
  examples/unions.vyrn: 21
  examples/unions_fail.vyrn: 7
```
