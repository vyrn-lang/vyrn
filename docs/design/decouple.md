# Decouple: the compiler is an engine, the language is declarations

Checked against main at cbe254f on 2026-12-17. The work this design leaves open is in `docs/backlog.md`, section "Decouple", with the file or command that shows each item open. The text below is the design as written; its counts and line numbers are those of its own date.

Decided direction (user, 2026-11-28): decouple, and move as much as possible to Vyrn.
Rules means proofs.

## Principle

Rust holds engines (grammar, declarations, proof, emission), one table of machine
operations, and policy. Every fact about std, and every proof fact about a std
operation, is a declaration in the file of its subject. A Rust literal that names
a std identifier is a defect, counted by a census that only shrinks.

## Proofs in Vyrn

The language already has the proof forms:
- a parameter clause (requires), a result clause `-> T where ...` (ensures, every
  caller assumes it), `-> Unit where ...` lemmas, loop invariants, `decreases`.

So the prover's per-builtin knowledge becomes clauses on std declarations:
- fact_flow's @push/@copy/@pop rows, elide's length rules (x6), provenance's
  length-of-field rule, the prelude ShapeMap, core/check's sorted/strict words,
  order.rs Known, the "value"/"length"/"byteLength" name keys:
  each is a clause or a declared predicate in std.
- The prover keeps: integer arithmetic over the clause grammar, substitution of
  arguments for parameters, the frame rule (what a call can change), and the
  measure rule. Nothing keyed on a std name.

Two things the clause grammar lacks today:
1. A postcondition about a modified parameter's previous value
   (push: the new length is the old length plus one). Needs a surface form.
2. A measure or predicate over a type that is not Array (length of any type with
   a Length capability). Comes with capability protocols.

Trust: a clause on a Vyrn body is proved by the engine like any user clause. A
clause on an `intrinsic fn` or `extern fn` cannot be proved: it is a postulate.
Postulates carry one marker, are listed by a command, and are counted by a census
that grows only by hand with a reason (as the residue ratchet).

## Everything else (same principle)

| Fact | Home |
|---|---|
| syntax | .syntax (done) |
| refusal sentences | *.errors/en.json beside grammar or module |
| signature, doc, effects, module of a std function | its std declaration, effects clause |
| machine operations | `intrinsic fn` in std/runtime/memory or std/runtime, one emitter table |
| what a type can do (length, index, iterate, literal, keyed store, ==, <, hash, release, copy) | protocols in std; built-in containers implement them in std |
| Option, Result | real std files |
| runtime layout | Vyrn records in std/runtime; emitter reads offsets |
| WASI and host imports | extern fn declarations; hosts generated or held to them |
| editor companions | a declared protocol, not name prefixes |
| limits | named constant beside its measurement, or a better algorithm |
| tool answers | one frontend function the LSP, CLI and playground call |

## Hard part

Built-in containers as std types over intrinsics without losing speed. Toy first:
Array length and indexing through protocols plus one intrinsic, and push's
postcondition as a std clause, measured (fuel, bench, allocs equal).

## Order

1. Census of std names in Rust, and of postulates. The baseline number.
2. Declarations carry effects; `intrinsic fn`; export index drives import hints.
   Deletes prelude signature columns, RUNTIME_ATOMS, HOST_EXTERNS, FROM_STD, HOMES,
   MOVED_TO_STD.
3. Proof facts of std operations as clauses (needs the old-value form). Deletes the
   per-builtin rows in fact_flow, elide, provenance, ShapeMap.
4. Capability protocols; Option and Result as std files. Deletes the "length" and
   "Some" matches.
5. Runtime layout from records; emitter arms become Vyrn bodies over intrinsics.
6. Tools call the one engine.

Audit: C:/vyrnrun/audit/*.md

## Decisions (lead, 2026-11-28, on the user's direction "real generalisation, none hardcoded if possible, like syntaxes")
- A postcondition names a modified parameter's value before the call as old(e), a word only inside a clause, like decreases(m).
- A std function the machine supplies is `intrinsic fn` with no body in std, carrying its signature, doc and effects. The emitter's one table keys on the intrinsic's declaration, never on a name string in a pass.
- Tracks: decl (wt-h1) = census + intrinsic fn + declared effects + export index; proof (wt-h2) = old(e) + std clauses replace the per-builtin proof rows.
- (after proof round 1, PR #336) A clause is any pure, total Bool expression over the parameters, result and old(e): ||, !, an index term xs[i], and a call to a declared pure -> Bool function (sorted<O>, before<O>) are allowed. The prover decides the integer fragment it knows and carries every other atom as an opaque fact, by substitution, from callee to caller. An Option payload is named by a declared predicate, not new syntax.
- A postulate is a clause on a bodyless declaration (intrinsic fn or extern fn); the missing body is the marker. vyrn why --postulates lists them; tests/pins/postulates.tsv refuses to grow under VYRN_PIN=write.
- Proof round 2 starts after decl merges: push, pop, copy, swapRemove get Vyrn bodies in std over the memory intrinsics, so their clauses are proved, not postulated; the emitter keeps only the bottom intrinsics. Fall back to intrinsic fn only where fuel or the bench table show a loss that inlining cannot remove; fact_flow @push/@copy/@pop and pop exactness go. Witnesses w1, w2 in C:/t/proof/witness/ must stay accepted.
- (after decl round 1) A user extern fn cannot claim a std effect (clock, random): an effects clause on an extern is std-only, and programs that declare hostNowMillis themselves import std/time instead. This licenses deleting trap::HOST_EXTERNS (round 2 of decl).
- prelude::HOMES goes with no new keyword: a built-in type gets a declaration in std (intrinsic type, at the protocols step), and its home is the module that declares it. Until then HOMES stays.
- intrinsic fn costs lines first (+269 in round 1, grammar and readers); later families must pay it back by deleting prelude rows. Census std-names and postulates are the numbers.
- (after proof2 round 1, 2026-11-29) Correction: a Vyrn body over load64/store64 cannot prove xs.length == old(xs.length) + 1, because the prover has no model of memory. So push, pop, copy and swapRemove are intrinsic fn in their type's home module (std/arrays), stated over the compiled call shape, with result clauses that are postulates. The builtin row reads that declaration from the std copy built into the compiler, so every program sees it; the link never offers it as an import. The intrinsic grammar takes a result clause; vyrn why --postulates and postulates.tsv land in the same commit. Proving these needs a memory model (a separate, later decision).
- Sortedness (push keeps sorted, copy keeps every fact) waits on a store of opaque facts carried callee to caller by substitution; that store is the next proof item after the length clauses.
- (after decl2, 2026-11-29) A built-in function that becomes a std declaration is imported like any std function, as print was in #335. The corpus is rewritten with the imports; the break is stated in the commit body. No compatibility shim.
- An intrinsic's result is fresh unless its type is one of a parameter's type parameters (movecheck's rule for seeded rows); the emission row lives in intrinsic_ops. This unblocks the task family.
- ModuleResolver gains a bytes read; genRead mode 1 is served from it; then GEN_ATOM_OVERRIDES goes.
- The rule "an extern without an effects clause is a host import" gets one home (a Function method) before more families move.
- (after decl3 round 1, 2026-11-29) A family moved to std costs no allocations: a bodyless intrinsic binds and indexes for one name and one row; no Allocs-Budget pays for decoupling. Files become an intrinsic family whose intrinsic_ops row carries both the run and the generator route; the std/runtime fence stays. The extern effects grammar goes once no std extern uses it.
- (after proof3 round 1, 2026-11-29) Facts are std/sorting functions with Vyrn bodies (sorted, strict), so they run; a program imports them like print (break accepted, corpus rewritten). The store requires an opaque predicate to be pure, checked by the effect judgment's row for the callee.
- A clause may state P ==> Q, where P and Q are conjunctions of atoms (opaque atoms allowed); the store applies Q at a call where P shows. A type parameter a declaration's arguments do not fix ranges over every instance the facts at the call name. So push states: where sorted<O>(xs) && !before<O>(v, xs[xs.length - 1]) ==> sorted<O>(value). No lemma-for keyword.
- The order implications (a finer order implies a coarser one, strict implies sorted, length <= 1 implies every fact) become std lemmas in std/sorting: -> Unit where declarations generic over O, proved where they have a body, else postulates. Known keeps only the type constructors until the protocols step.
- pop's payload and copy keeps every fact wait on the protocols step (Option as a std file, copy as a capability).
- (2026-11-29, user asked how std/types/int64 attaches to Int64) prelude::HOMES goes before the protocols step: each built-in type's home module declares it (export intrinsic type Int64 in std/types/int64); the loader finds the home through the std export index. Next decl item after the per-declaration allocation fix.
- (after proof5, 2026-11-30) The fact store binds the payload of a call's Option result to the binder of a match on it; std/option names that payload with a declared predicate. A user enum with exactly Option's or Result's variants is refused as a reserved name (the parser records an enum body; declared_variants drops the shape test).
- (after proof6, 2026-12-01) Order for pop's row: first sorted and strict become std/sorting functions (opaque atoms), then a clause may condition on the variant a call returns (isNone(value) ==> xs.length == 0, variant predicates declared in std/option), then a builtin's opaque clauses reach fact_flow; only then is @pop deleted. Measured loss if deleted early: 8 accepted roots, sort's proof 15 times, insertSorted's 3.
- (capability protocols, 2026-12-01) Every protocol the compiler gives a meaning (Copy, Index, Iterate, Length, Eq, Ord, Num, Hashable, Show, Owned, MustUse, Fallible) is declared once in Vyrn (prelude.vyrn's protocol section; std/hash and std/fallible stop restating). The checker reads a protocol by its declared role, as sums are read by role; KNOWN_PROTOCOLS, the name constants and language_defines go. A built-in container implements them by impl declarations in its home module (impl Iterate for Array<T> in std/arrays), intrinsic where the machine supplies the body; the emitter's fast path keys on that impl's declaration. One conformance path for all impls. Eq and Ord are protocols a user type implements, and == and < on it dispatch to the impl. A Length fact's subject is any type that implements Length. Order: protocols declared + one conformance path (deletes KNOWN_PROTOCOLS, language_defines; fixes for-in vs Map/ArrayN/SmallArray); Length and its facts; Eq/Ord for user types; Hashable keys; literals and keyed stores last. Speed: fuel, wasm manifest and the bench table equal for built-ins.
- (after proof6 step 1, 2026-12-01) order::Known keeps Sorted and Strict by declaration (not spelling) until push and pop state order clauses. std/option is a real loadable module; isSome/isNone have Vyrn bodies. ==> may carry an integer comparison on its right everywhere: on a user body the return checks it like any result clause (proved or kept as a check), on an intrinsic it is a counted postulate.
- (after decl6, 2026-12-01) D1: a protocol member naming an associated type also binds it. D2: no optional members; Index splits into Index { at } and IndexStore { atSet }. An impl in std may hold intrinsic fn members; SmallArray's home is std/arrays, Map's is a new std/map; built-in impls reach the compiler as a test-written table. for over a Map yields its keys in the map's order (the user's 2026-11-27 decision says the language iterates Map; the refusal was the defect).
- (after proof7 step a, 2026-12-02) pop's order fact: a clause may put an element equality on the right of ==> (old(xs)[i] a term), e.g. isSome(value) ==> payload == old(xs)[old(xs.length) - 1]; fact_flow derives order atoms from element equalities and held facts by one general rule over sorted arrays (a std/sorting lemma where it can be). push states the counterpart. Then @pop and @push go.
- (2026-12-02) Clauses take slice terms and array equalities (xs == old(xs)[..xs.length]); payload is a clause-only intrinsic in std/option. fact_flow keeps three general rules as the meaning of Sorted/Strict (prefix of sorted is sorted; append not-before-last keeps sorted; neighbours ordered); none names pop or push.
- (2026-12-02, revises the 12-01 ==> rule) No slice syntax: prefix(xs, n) is a clause-only intrinsic beside payload. On a user body the right side of ==> is proved by fact_flow or refused; no new run-time check form. On an intrinsic it is a counted postulate.
- (2026-12-02) Prelude protocols reach the compiler as a test-written static table from prelude.vyrn (precedent HASHED, resizes, sums); no compile parses them; a ProtocolDecl is built lazily only where a program names the protocol. No Allocs-Budget for declaring.
- (proof9, 2026-12-03) Clause terms drop(xs, n) and update(xs, i, v) join prefix as clause-only intrinsics in std/option, so append, replace and swapRemove state their shapes; ShapeMap keeps only copy and bytes. copy's provenance row waits on an equality clause over any T on the Copy protocol.
- (decl8, 2026-12-03) Built-in impls live in std/types/builtins, a fenced module no program links (homes cost up to +1.3% allocs). Length { fn length(self) -> Int64 }: u.length reads the impl only where the type has no field of that name; both is refused. A user impl of a prelude protocol for a built-in type is refused (std/types/builtins owns them).
- (proof11, 2026-12-03) A clause may state value == x for any T: over Int64 and arrays it keeps its meaning; over another T it is an opaque equality the fact store substitutes. Copy's member states -> Self where value == self; the @copy rows go. The tail term is suffix (drop is a keyword).
- (decl11, 2026-12-04) Literals keep their Rust typing: no protocol carries a literal's meaning for built-ins without moving fuel and the manifest. A FromElements protocol for user types only, if user containers ever need literals. Keyed reads and stores read prelude::KEYED by role.
- (layout, 2026-12-04) Stage 5 design C:/vyrnrun/design-layout.md accepted except D8: intrinsic type carries an ordered field list (not a record: the record rule reorders); prelude/layouts.rs written by a test, named indexes; std/runtime reads headers through typed parameters; std/runtime/memory gains sizeOf, loadAt, storeAt, releaseAt, copyAt fenced to std/runtime; an op stays an intrinsic fn declaration routed to a std/runtime body by a std-declared route; sums, records, ArrayN, fn values, tasks, Stream stay compiler rules. Baseline 320 layout facts (223 Rust, 97 runtime). D8 (inliner) decided after the S3 push experiment.
- USER DECISION 2026-12-04 (attach): a type's own functions live in an impl T { } block in the module that declares T; T.f and x.f() reach only those (plus protocol members), never a plain module function. Corrects decisions.md line 77 ("No impl block declares one" was the implementing agent's choice, not the user's). Built-in methods become intrinsic fn members of impl Array<T>, impl Map<K, V> etc. in their homes; std/methods.vyrn and the prelude signature columns go. x.f() order: impl T functions, then members of protocols T implements; x::P.f() names the protocol. A view x::P sees only P's members. Protocol members stay callable directly on the value and through bounds; a view is optional.
- LEAD DECISION 2026-12-04 (impl placement, shown to user): impl P for T lives in the module that declares P or the one that declares T (orphan rule), generalizing the Copy/Owned/MustUse rule; adapting a foreign T to a foreign P takes a wrapper record. Track counts corpus impls that move first.
- LEAD DECISION 2026-12-04 (proof12): the length of a value is a prover primitive. Term::Len and a clause's x.length mean the same thing and no clause states it; provenance keeps its length arm. Follow-up refactor: one frontend function is_length(ty, field) that the clause reader, elide and provenance call (absorbs elide's 7 LENGTH/byteLength pairs). Stage 3 is complete with #362.
- LEAD 2026-12-04 (revises impl placement): impl P for T lives in the PACKAGE that declares P or T (std is one package, so std/types/builtins holds); impl T { } blocks stay per module. Move rules: self-first functions become methods; constructors become static (String.fromBytesOr, Int64.parse); joinWith -> String.join(parts, sep); includes -> generic xs.includes(x) with T: Eq; toHex stays a plain function; a function no type owns stays plain.
- LEAD 2026-12-04 (dependency safety, shown to user): x.f() reaches a protocol member only when the protocol is visible in the calling module (declared, imported, prelude, or a bound). No precedence: an impl T function and a visible protocol member with one name make x.f() refused; x::T.f() and x::P.f() name each. A dependency added or upgraded never silently changes which function a call runs; at worst a compile error naming the fix. UFCS goes.
- 2026-12-04 layout S1 (5d007c470): parse +18..22 allocs/root from header field tokens; no Allocs-Budget for decoupling. Lexer interning goes first on feat-layout. Header fields are unexported (std-only); layout-facts counts readers per module; no loader flag. String's -8 header: signed offsets in core_addr/field_of.
- 2026-12-04 PR 363 (layout S1 + lexer interning + exports_any comment fix): allocs -1.3% total, no budget. S2: header field lists are layout data, never fields; runtime uses std/runtime/memory loadAt/storeAt fenced to std/runtime by loader::is_fenced; no field visibility added.
- 2026-12-04 PR 365 merged (std/runtime/memory -6 intrinsics, load64At by part name, non-generic widths; fieldAt = address form). S3 commit 2 (push via generic std/runtime pushV, general BODY_ROUTES route) kept as C:/t/layout/s3c2-pushV.patch: revcomp wasm2c +22..29%, wasmtime +13..15%, fuel +0.5%, allocs +9.8% median (generic std instances lowered per program, no stored rows). D8 pending: diagnose why wasm2c (clang can inline) still lost; candidate fixes emitter inlining / arrPush fast path / pushV body; stored rows for generic instances.
- 2026-12-04 D8 decided: NO emitter inliner. revcomp loss = pushV not inlined by clang (cost 310 > 225 threshold at -O2) because arrPush's growth path was inlined into it. Fix: arrPush fast path + out-of-line grow keeps hot bodies under threshold. Generic std instances: 157 lowered in 27 of 250 roots today; stored rows keyed by type args is the next compile-cost slice before pushV lands.
- 2026-12-05 built-in methods (impl item 3): linking a home on a method call costs +1.4% median (247/251 roots fail); parsing declarations per process costs ~723 allocs per 9 decls. Decided: intrinsic fn members in std impl blocks, a test writes prelude/methods.rs (types, params, docs as &'static str), intrinsic members never link a home; Spec derived from the declaration (total, verified equal to the old 25 rows); compiler and LSP both read the table.
- 2026-12-05 PR 368 arrPush fast path (+arrGrow): revcomp wasm2c -9%, fuel -11.9%, Allocs-Budget 0.7% (+63/root for one runtime fn). Parked: pushV (clang inlines only single-caller or cost<225; wasmtime inlines nothing), stored rows for generic instances (~300 lines, saving unproven), S4-S6 (call per op on wasmtime). Next: why each std/runtime fn costs every root ~63 load allocations.
- 2026-12-05 runtime rows for builds: modules already sweep unused runtime fns (no size win). Name-superset rejected (cannot be proved complete; a miss panics). Reload fallback rejected (untested second path). Next: phase split of the 30.4% and option D (rooted runtime bodies take stored rows under Emit; no prediction needed).
- 2026-12-05 build saving split: placer 41%, codegen 29.7%, load 10.6%, check 8.5%. D (stored judgments for runtime under Emit) saves <1%: emitter needs placed core Body, rows hold judgments only. D' (store placed core Body) ~11% build allocs, needs Body serialization (800+ lines) - parked. Go: C lazy emission from exports (~80 lines, ~5.3% build allocs), licence = no refusal lost in vyrn build over corpus.
- 2026-12-05 C (lazy emission) parked: liveness treats every $-name as entry; skipping mid bodies shifts data addresses (output moves); ~250 lines for ~5% build allocs. Finding: emitter refusals have ZERO corpus witnesses (363 accepted-but-unbuildable roots all "no main"). Next layout slice: census + witness every codegen/lowering refusal; unreachable ones become typed internal errors.
- 2026-12-05 user: Show's member is toString(self) -> String (rename from show; BREAKING). Lead rulings for impl item 3 B: copy/toString are Copy/Show members; structural Copy for user types stays one checker rule; every compiler-supplied type gets one home (std/types/int32,uint32,uint64,float32,float64, std/simd, std/log, Stream in std/stream, SmallArray exported in std/arrays); intrinsic method spellings never count as home mentions; has/remove plain k: K (stop if corpus refuses); lane const via LaneIndex.
- 2026-12-09 (user): laws are the clauses already on a declaration; vyrn.lock pins the clauses of proved modules and only lets them strengthen; weakening needs `vyrn laws accept`. No separate laws file.
- 2026-12-09 (user): const generics over literal integers yes; HKT now; value-indexed types no; native backend = LLVM textual IR via clang, replacing wasm2c when it wins. Not yet: no LLVM work now (user, same day).
- 2026-12-09 (user): value-dependent types allowed; SmallArray capacity is N: UInt32 with no bound clause, oversize caught by the frame limit in vyrn check.
