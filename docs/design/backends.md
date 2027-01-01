# Backends: the boundary, a second target, and what to take from Goose, blaze and ra-jit

Checked against main at cbe254f on 2026-12-17. The work this design leaves open is in `docs/backlog.md`, section "Backends", with the file or command that shows each item open. The text below is the design as written; its counts and line numbers are those of its own date.

Survey of 2026-12-09. No file under N:/lang changed.
Tags: [V] verified by reading code or git, with the path; [M] a measurement
already recorded in the repo; [G] a guess or an estimate. Nothing here was
tested by running it.

## 1. The target-neutral boundary is the decided core body

A second backend consumes the named core, as the emitter does: one body per
instance, fetched with World::body_of, statements core::St, with check rows,
placed St::Drop releases and structured control flow. [V] direct.rs
lower_body reads only World::body_of; pins/emitter-reads.tsv records 0 lines
that read the source where the core has no row. vyrn-lower holds one mention
of wasm, a comment in check.rs. [V] The wasm form is not a usable IR for a
second backend: it is already 32-bit, sandboxed and stripped of the kernel's
facts.

What sits above the emitter and still assumes wasm32:

- Address arithmetic in the core. core.rs part_at lowers load32At and
  store64At to base plus an offset typed IntN { bits: 32 }. [V]
- std/runtime/memory.vyrn: every address is Int32, with the comment "An address is an
  Int32 because the route is wasm32"; memorySize and grow count 64 KiB pages;
  the host imports are WASI preview1 with i32 pointers. [V]
- std/runtime.vyrn (1,896 lines): malloc traps past 2^31 and past 2^32-1;
  the allocator state sits at fixed offsets from heapBase() (class heads 0 to
  463, bump at 464, arena 468 to 476, first block at 8768); free ignores any
  pointer below heapBase(), which assumes statics sit below the heap. [V]
- The awaiting region's arena is one Int64 word, chunk in the low half and
  next byte in the high (runtime.vyrn arena notes, arenaSwap): two 32-bit
  pointers in one word. [V]
- Header layouts: intrinsic type String { len: UInt32, cap: UInt32 },
  Array { data: Int32, .. }, Map { keys: Int32, .. }. [V]
- vyrn_frontend::trap: LENGTH_LIMIT = i32::MAX is the check-elision length
  postulate (facts.rs LEN_MAX, elide.rs), so it moves proof verdicts;
  FRAME_LIMIT (8 KiB of shadow stack) sets ARRAY_LIT_LIMIT, which the checker
  refuses on; WASM_STACK_BYTES sets wasmtime's stack. [V]
- Trap semantics: a trap is trapAt, the wording table laid out as data,
  then proc_exit(1); a resident instance survives a trap because the engine
  unwinds and the host restores the shadow stack pointer and region nesting
  (decisions.md). Out-of-bounds raw access traps only because linear memory
  is bounded. [V]

Below the core, inside vyrn-codegen, a second backend redoes or shares:
layout (layout.rs, shape_of and coerce_plan in lib.rs: Leaf::Ptr is 4
bytes), the call ABI (Ret::Out, Ret::Words, flat aggregates), the memory map
(wasm.rs: shadow stack 126 pages, DATA_BASE, STATICS_LIMIT 16 MiB, HEAP_BASE),
the data pool and Module::sweep, waiting bodies (Frame::save_locals,
resume_dispatch, heap frames), dispatchers and task blocks (lower_dispatcher,
core_task), arena routing (Fn_::arena_route), the map value paths map_set,
map_tally and map_at, which stay in direct.rs for speed, and the vyrn:sites
custom section that the profile and the check oracle count into. [V] Fuel is
not the emitter's: it is wasmtime's meter, read by tests/fuel.rs. [V]

## 2. A second backend

Shared by every option: the front end, the lowering, the kernel, the elision
and the verdicts (about 40,000 lines in vyrn-lower and vyrn-frontend), std
above std/runtime, examples/expected as the oracle, and the passes the gates
pin above the emitter (verdicts, fnverdicts, given, canon, whyproofs). [V for
the line counts, G for the claim that each pin stays target-free]

To redo per backend: the content of direct.rs (17,285 lines), wasm.rs (1,767)
and layout.rs (191). A backend from the core is a second emitter of that
size, less what the target does for it. [V for the sizes]

Cranelift from the core (JIT and AOT). cranelift-frontend accepts an
arbitrary CFG, so structured control flow maps directly; traps are trap
codes; JIT through cranelift-jit, AOT through cranelift-object. Size
10,000 to 14,000 lines [G]. Code quality is the problem. On 2026-09-02 the
same wasm under wasmtime's Cranelift ran nbody 1.98 s, spectral-norm 2.83 s
and fannkuch 3.58 s against 0.88, 0.98 and 2.0 s native C; wasm2c and clang
ran 1.30, 1.90 and 3.64 s. [M, git 5e74305c5] A core-level Cranelift loses
the sandbox's base-relative addressing but gains nothing Cranelift can use
from the kernel's facts: it has no alias analysis that reads noalias. The
expected gain over wasmtime is small [G]. It buys lazy per-function
compilation and native live patching (section 4), not speed.

LLVM (AOT). Emit textual IR and hand it to clang, which the native route
already needs and records unpinned; inkwell would pin an LLVM build into the
workspace, against the decision that the workspace builds with no LLVM.
Size about the same as Cranelift's emitter plus a runtime port [G]. It
gains what neither wasm2c nor Cranelift has: the kernel's exclusivity is
noalias on read and modify parameters, a proved check row is llvm.assume, a
flat aggregate is an SSA value, and 64-bit pointers lift LENGTH_LIMIT's
reason. The wasm2c gap without wasm-rt's stack counter was 1.2x and 1.3x on
nbody and spectral-norm [M]; fannkuch stayed 1.8x on every route [M], so
part of the gap is the emitter's code, which no route repairs.

A custom backend. Instruction selection, register allocation and object
writing for two ISAs: tens of thousands of lines [G], and the 2 to 3x of
Cranelift is the measured price of a fast, simple code generator. Only a
template tier for a lazy JIT (blaze's cold selector) justifies one, and that
is a later question.

What the gates become:

- The wasm manifest stays as it is. A core backend adds its own manifest of
  emitted text (SHA-256 of the .ll per example). It pins Vyrn's output, not
  clang's. [G]
- Fuel stays wasm-only; it never licensed a speed claim. The bench table
  gains a column per route.
- The residue ratchet and shapesweep run "both engines" today: wasmtime and
  wasm2c. They become one leg per route. The free audit lives in std/runtime,
  so it ports with the runtime.
- examples/expected is the differential oracle across routes; a route that
  prints other bytes fails.

Recommendation: LLVM textual IR, AOT, first, and only after the section 5
tracks. It is the one route that can beat wasm2c, because it can read the
kernel's facts, and it adds no workspace dependency. When it beats wasm2c on
the bench table, wasm2c is deleted under "a replaced path is deleted". No
Cranelift-from-core until a lazy JIT is wanted for its own sake; wasmtime
already gives vyrn run Cranelift code.

## 3. The Goose memory model

Goose has no heap: N data stacks, each a bump pointer in a large reservation
with a guard gap, nested lifetimes, at most one growing value per stack and
always on top, so growth is a bump and nothing moves (goose_spec 1.2, 1.3,
C.1, C.4). On wasm it falls back to fixed partitions with growth checks, or
relocating stacks with handles at 1.1 to 1.5x (design/wasm.md, estimated
there). Vyrn keeps a heap whatever it takes from this: module state, Map
values, tasks and serve requests outlive any scope.

Possible only on a 64-bit native target:

- Address reservation and guard pages: one reservation per compiler-assigned
  arena, committed on touch, a gap behind it. A runaway growth faults instead
  of being checked.
- Growth without moving: an Array that tops its arena grows by a bump, so
  arrGrow copies nothing and an address into it stays valid.
- The shadow stack becomes the native stack; stack overflow needs a guard
  page and a handler, which wasm2c's stack counter stands in for today.

Mapping onto the kernel. The placer already knows, per owned name, the exit
where its release stands (kernel::placement, MissingKind). A name released
at its own block's exit, never taken by a consume, stored outward or
returned, is LIFO: it can live in that block's arena, and its St::Drop
becomes nothing. A consume into a callee is fine when the callee's arena is
deeper. A value that leaves (returned, stored into module state) is built on
the destination's arena, passed as a hidden argument, as Goose passes the
destination stack and as Ret::Out already passes a destination address.

Useful on wasm32 now:

- Compiler-assigned scope arenas for non-escaping values: the bump and the
  scope-exit reset work in linear memory, with a capacity check. Same shape
  as region, chosen by the placer instead of the user.
- Growth in place at an arena's top: one compare (end == arena next) before
  arrGrow copies.
- Callee resize summaries: elide::frames already keeps lower bounds of a
  length a callee only appends to; #12 (builtin rows state length effects)
  is the missing half. The same summary (grows, shrinks, neither, per
  parameter) decides whether an arena-top array may be passed.
- Index types: elide::element_scan already infers Goose's u32 in a for
  integer array fields of a record. A declared form waits for a kept check
  that inference cannot prove.
- Exact-size enums: a one-byte tag where a sum has under 256 variants [G on
  the gain; measure on the residue and the allocs before].

Staged plan, one track each:

1. #12 length effects for builtin rows. Licence: check oracle, fn-verdicts.
2. Arena-top growth in std/runtime. Licence: allocs, fuel, bench.
3. Placer-assigned scope arenas on wasm32, behind the free audit.
   Licence: residue ratchet both engines, shapesweep, allocs, bench.
4. Destination arenas for returned values. Same licence.
5. On the native route only: reservations and guard pages replace the arena
   chunk chains and the capacity checks.

## 4. Lazy JIT and live patching

From the backend, a lazy JIT needs one indirect slot per function, a stub
that compiles on first call, and a code store keyed by content (blaze 5;
ra-jit tiers.md). From the language it needs a stable function identity:
Vyrn's FnId and Program::source_id are positional (decisions.md), so an edit
renumbers every later function. A stable key is the module path, the name
and vyrn_lower::spell of the type arguments. [V for positional ids]

Live patching needs, per ra-jit live.md: new code beside the old, a jump over
the old entry, old code never freed because a frame may still run it,
statics written in place when no larger, and Restart when a visible type
changes. ra-jit's wasm splice instead writes the module again with the same
function indices. Vyrn's indices come from the merge in source order and the
sweep, so they move on an edit; a whole new instance avoids needing them.

Possible on wasm now: build the new module, give it the old instance's
memory as an import, and keep the heap and module state, when a layout
fingerprint is unchanged. The fingerprint covers the shapes of every
module-state type and every type reachable from it, the runtime header
layouts, the stored-closure tags, and every data address the heap may hold.
That last one is the hard part: a heap String can point at a literal in the
data segment, and the pool deduplicates and packs, so a rebuild moves
literals. Live reload needs data addresses that only grow: a content-keyed
ledger appended across builds, and a fixed heap base. A parked task resumes
into resume-point numbers of the old code, so a reload with parked tasks
still answers 503, as vyrn dev does today (decisions.md: "data addresses and
layouts move between builds"). [V for today's rule, G for the design]

Needs a native JIT: per-function lazy compile, tier-up of hot functions, and
patching a function in place under a running frame.

Where it serves users:

- vyrn dev: keeps server state across an edit, the one place a user sees a
  restart today. Worth the most.
- The playground: a rebuild and rerun is already the interaction; live
  patching only helps a program that animates.
- The LSP runs no user program; it runs generators, whose compiled modules
  persist across processes already (git 91f76e587).
- vyrn test and vyrn run: lazy compilation would cut the 45 to 52 ms
  translation floor [M, decisions.md]. Wasmtime's baseline compiler, Winch,
  may cut it without any backend of ours [G: its coverage of SIMD and
  multi-value is unchecked].

Profiles: the profile build's vyrn:sites counters add, so profiles from many
runs merge by sum (commutative and associative, not idempotent as blaze's
lattice is). They are the branch weights an LLVM route would take, as ra-jit
level 3 takes !prof.

## 5. Preparation that shrinks the wasm surface, one track each

1. A pointer-width address type in std/runtime/memory and std/runtime: an Addr name
   for the Int32 addresses, the header fields, and part_at's IntN 32. Moves
   the width to one fact; deletes the "because the route is wasm32" comment.
   Licence: wasm manifest byte-identical, corpus diff. On wasm it changes
   nothing, so it fails the rule against speculative abstraction until the
   user decides a native route is coming (question 1).
2. The awaiting arena as two words, not two halves of an Int64. Removes the
   one 32-bit packing. Licence: manifest rows explained, residue, fuel.
3. free tells a literal by its header (cap all ones, already stated for
   literals) and SmallArray's null by zero, not by address order against
   heapBase(). Removes "statics below the heap". Licence: residue, allocs,
   fuel.
4. Layout (Shape, Leaf, shape_of, coerce_plan, prelude::layouts) out of
   vyrn-codegen into one home a second emitter reads, with the pointer size
   as one constant. Licence: manifest byte-identical, layout-facts pin.
5. #12 builtin length effects (also section 3, stage 1).
6. A fixed heap base at STATICS_LIMIT and append-only data addresses, the
   precondition of live reload. Licence: manifest rows explained, allocs,
   fuel; state the page cost.
7. A Winch measurement for vyrn run and vyrn test: the 28 site test runs and
   the translation floor, interleaved, best of 6. A measurement, no code,
   unless it licenses a switch.

## 6. Open questions, with recommended answers

1. Is a native backend from the core coming? Recommend yes, LLVM text, after
   tracks 2 to 5; then track 1 has a reader.
2. Does LENGTH_LIMIT stay 2^31-1 on a 64-bit target? Yes. Make it a language
   limit, as Goose's 2^48 is ("may impose a smaller limit, may not raise"),
   so verdicts and the fn-verdicts pin are equal on every route.
3. Does a native release build keep the sandbox? No for user programs: the
   kernel admits no raw memory access outside std/runtime. Generators stay on
   wasm, which is their sandbox.
4. Is wasm2c deleted when the LLVM route beats it? Yes, under the
   replaced-path rule; until then both legs run.
5. Does FRAME_LIMIT stay a checker refusal on native? Yes, for the same
   reason as question 2; a route never changes what vyrn check accepts.
6. Cranelift or a custom JIT? Neither now. Measure Winch first (track 7).
7. Live reload for vyrn dev? Yes, on wasm, after track 6; parked tasks keep
   the 503.
8. Does the WGSL kernel route count as a backend under this boundary? Yes: it
   reads the same core bodies, so it is the second reader that justifies
   track 4 even before native.
