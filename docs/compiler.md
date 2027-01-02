# How the compiler works

The compiler reads Vyrn source and writes one WebAssembly module. Every way a
program runs starts from that module. A rule is stated in one place: a desugar
into a small named core, a judgment a kernel makes over that core, or a table
the runtime reads. The emitter reads the core and writes wasm.

This page is for a person who changes the compiler. `docs/memory.md` describes
the ownership model the kernel enforces. `AGENTS.md` holds the process and the
exact gate commands.

## The pipeline

```
source
  -> lexer, recognizer, tree builder  vyrn-frontend  lexer.rs, recognizer.rs, parser.rs
  -> loader: imports, generators,     vyrn-frontend  loader.rs, gen.rs
     link into one Program                            (+ vyrn-genwasm)
  -> checker: types, predicates       vyrn-frontend  checker.rs
  -> synthesis: `where` constructors  vyrn-frontend  ctor.rs
  -> lowering: instances, named core  vyrn-lower     lib.rs, core.rs
  -> kernel: linear, effect and       vyrn-lower     kernel.rs, effects.rs,
     typed judgments; the placer                      typed.rs
  -> floor: what the target reaches   vyrn-frontend  floor.rs
  -> emitter: one wasm module         vyrn-codegen   direct.rs, wasm.rs
  -> run: wasmtime in process, a      vyrn-cli       wasmrun.rs, main.rs
     .wasm file, wasm2c + clang,
     or a browser
```

Everything up to the floor runs on every command that loads a program:
`check`, `run`, `build`, `test`, `bench`, `serve`, the language server and the
playground. `vyrn check` stops there, after one more question the emitter
would otherwise answer late: `vyrn_codegen::check_instantiations` refuses a
polymorphic recursion that has no finite set of instances.

## The crates

The workspace members build and test with no LLVM, no clang and no wasi
sysroot. A crate is judged on what it costs, not on a rule against crates.

| Crate | Owns | Depends on |
|---|---|---|
| `vyrn-frontend` | lexer, parser, AST, loader, checker, the ownership vocabulary, the core's data types (`core`), the editor queries, the formatter, the manifest and lock reader | nothing |
| `vyrn-lower` | the lowered form, the builder of the named core, the placer, the three judgments, the model of the toy fragment | `vyrn-frontend`, `vyrn-logic` |
| `vyrn-codegen` | the wasm emitter, the SPIR-V emitter, layout, the module encoder, the toolchain finder, the WASI host in C for the native route | `vyrn-frontend`, `vyrn-lower`, `wasm-encoder`, `wasmprinter` |
| `vyrn-cli` | the `vyrn` driver and the in-process WASI host | all of the above, `vyrn-genwasm`, `wasmtime` |
| `vyrn-genwasm` | runs a `gen fn` as compiled wasm inside a load; without its `host` feature, builds the module a host runs (`run_pure`) | `vyrn-frontend`, `vyrn-codegen`, `wasmtime` (feature `host`) |
| `vyrn-lsp` | the language server, an adapter over `vyrn-frontend` | `vyrn-frontend`, `vyrn-lower`, `vyrn-genwasm` |
| `vyrn-play` | the playground: the front end and the emitter compiled to `wasm32-unknown-unknown` | `vyrn-frontend`, `vyrn-codegen`, `vyrn-lower`, `vyrn-genwasm` without `host` |
| `vyrn-syntax` | `vyrn.syntax` (Vyrn's grammar) and `std/generator/syntax.syntax` (the file format), `lexer` and `recognizer`, which write the lexer's scanner and the recognizer from a grammar, `parser`, which writes a grammar as a Vyrn module for `std/generator/syntax`, `bytes`, which writes a grammar with no tokens as a Rust parser (`std/regex.syntax` for `=~`), and `textmate`, which writes a grammar's editor files; `vyrn-frontend` serves `syntaxParser` with it | nothing |
| `vyrn-logic` | the logic kernel: checks declarations of Lean 4's type theory, and reads Lean's export format | `num-bigint` |
| `vyrn-prove` | the tactics: build proof terms the logic kernel checks | `vyrn-logic` |
| `vyrn-x64` | the native generator of `vyrn build`: turns a finished module into x86-64 or AArch64 code, and puts it behind a host built once with the compiler, or linked with the program's libraries (`program`) | |

`vyrn-lsp`, `vyrn-genwasm` and `vyrn-play` are excluded from the workspace.
Test and format the first two with `--manifest-path`. Build `vyrn-play` from
its own directory, so its `.cargo/config.toml` sets the linker stack size.

The dependency edge from `vyrn-lower` down to `vyrn-frontend` is one way. The
front end cannot call the lowering. A host enters through `vyrn-lower`
(`load`, `check_and_synthesize`, `analyze`), which calls the front end and
then its own judgments. The editor passes the pipeline after the load into
`symbols::analyze_judged` as a value (`vyrn_lower::JUDGE`). A host passes the
generation engine the same way, beside the resolver of each load and check.
`vyrn_genwasm::engine` is the wasmtime engine; the playground builds its own,
which runs the module in the page. Both wrap their run in
`vyrn_lower::gen_engine`, which judges the generator's own program first. The
engine rides in `gen::GenInputs`, so a generator's own loads and `toJson`
and `fromJson` sites run on it too. A load with no engine fails each of them
and every generator import.

## The front end

`lexer::scan` reads the source once into the formatter's items; `lexer::lex`
runs the same scan into the parser's tokens, with no item copied. `lexer/grammar.rs` is `vyrn.syntax` written as Rust by `vyrn_syntax::lexer`.
`Tok`, its lookups and `KEYWORDS` come from the `keyword` and `token` lines, and
the variants with no spelling from one list in the generator. `CONTEXTUAL` holds
the words of syntactic rules that no `keyword` line reserves. The scanner is one
method per lexical rule, which calls a hook of `lexer.rs` once it matches. The
hooks build the items and decode each literal's value. The file is committed, and `the_lexer_is_fresh` fails when it
differs from a fresh run; `VYRN_PIN=write` rewrites it.

`compiler/vyrn-syntax/vyrn.syntax` is the grammar of the lexer and the parser: a
PEG whose upper-case rules commit as recursive descent does, so a failure after
a commit is the refusal at that token. It names every lex and parse row: a
`^Row` where the grammar states the mistake, and a `row` line for each row
raised from a token's value or a check over its tree. A change to what parses,
or to where it refuses, is a change to the grammar.

`recognizer/rules.rs` is the grammar's syntactic rules written as Rust by
`vyrn_syntax::recognizer`, one method per rule, and `recognizer.rs` is the
cursor it runs on. It reads the lexer's tokens and records what the rules
matched in one event buffer. `Recognizer::closed` raises each `row` line's
refusal as the rule that holds it closes, and `Recognizer::many_recovering`
recovers past a bad statement or top-level declaration, so one file reports
every parse error. `classify::code_runs` reads the recognizer to colour source
for the playground and the `codeRuns` builtin. `recognizer::layout` returns every
list, item and operator the rules matched, and `fmt` breaks its lines there. A
`group` line of the grammar names a list for the `mostPerLine` of a project.

`parser::parse` runs the recognizer and reads the finished run's events into the
tree. The builder, `parser.rs`, raises no refusal and panics on an event the
grammar cannot produce. It takes each token's payload instead of cloning it, so
a read token holds nothing afterwards. A module that declares a method-form
builtin's name runs the recognizer twice, because a `recv.m(..)` before the
declaration reads differently. The builder performs the pure syntax desugars:
`??` into a `match` over `Pattern::Success` and `Pattern::Failure`, a refutable
`let` into a `match` with `Pattern::Other`, `if let` and `while let` into a
statement `match` with `Pattern::Other` (`Expr::as_if_let`), interpolation into
one `@concat` of its pieces. Source cannot spell these patterns or `@` names.

`loader::load_with_origins` builds one `ast::Program` from a root file. All
I/O goes through a `ModuleResolver`, so the editor serves unsaved buffers and
the playground serves an embedded `std/`. The loader:

- resolves every `import` transitively, from disk, `std/`, the lock and cache
  (`manifest.rs`), or a generator call;
- runs each generator call (`run_generator`) through the load's engine,
  caches its output under its recorded inputs, and maps generated lines back
  to their origin (`origin.rs`). A generated module in a generator's closure
  is described by the inputs its own generation recorded, so that generator
  has a cache entry and an artifact key;
- links the modules (`link`), so no later pass sees a module boundary, and
  refuses cycles, missing or unexported names, duplicates and two impls of
  one pair;
- takes an imported `std/` module as its interface: the load lexes and parses
  the module's interface entry (`loader::interface_parse`), its text with each
  top-level function that has a body and each `test` and `bench` block cut
  out to its newlines, a row per cut
  function (its name, flags, type parameters and places) and per protocol
  impl member, whose declaration stays for its impl to conform by and whose
  body the parse skims (`loader::parse_reached` reaches it by the member's
  name, and a method call on a local whose type the syntax names reaches
  only that type's impl, `loader::Keys`; an impl of a protocol the language calls unspelled
  (`prelude::plays_role`), or one that binds an associated type, is read
  whole), the method-form
  names the module answers to and the names a given body spells, keyed by the
  module's key and its text hash, in the build's directory of the generator
  cache. Under `vyrn
  check` (`loader::std_given`) each non-generic function's body is
  `ast::Body::Given`, unparsed and untyped, and its module's stored row stands
  for it (below). So is a generic function's that only given bodies reach. A body that names its module's mutable state is given only
  where its module's closed entry lists it (`loader::read_closed`): the own
  load's effect judgment found that none of its calls opens, so no callback a
  program supplies can decide where a call ends a borrow of that state. Else
  it is parsed where reached and judged in each program, and the load marks
  its module (`Program::unclosed`) so the lowering's own load writes the
  entry. Under a host that emits a module (`movecheck::Host::Emit`)
  each non-generic function that only gen fn bodies reach is given the same
  way, because no run enters it, unless `VYRN_NO_GEN_CACHE` leaves no rows
  entry to keep; a runtime module's functions stay written. The load lexes and
  parses a cut function's declaration, and its body unless it is given, from
  the module's text only where a root can reach it by spelling
  (`parse_reached`), in source order, so a function no spelling reaches is
  never lexed, nor a gen fn no import line names, and it drops each
  function, test and bench of such a module that no root reaches by name
  (`drop_unreached`), following a given body's stored names, so an importer
  pays to read the module's interface and to parse and check what it calls. A
  load that writes a std module's rows parses every body of that module. A gen
  fn that only an import line or a `toJson` or `fromJson` site names is not
  reached, because it runs only in its own load. An injected runtime module's
  other functions are roots, because the emitter and the desugars call them by
  name, except `std/runtime`'s: its roots include, in a load that emits, every
  function the emitter calls by name (`loader::RUNTIME_CALLS`, the one table
  both read) and every
  function a reached builtin routes to. A generator's own load also roots each
  builtin its engine calls in what it adds after the load (`loader::GEN_HOST`,
  which `vyrn-genwasm` spells its calls by), and links `std/types/int64`, whose
  `parse` reads an `Int64` argument;
  A top-level theorem of the module is cut the same way, and parsed only where
  a proof the load reads spells its name (`loader::cite`).
- runs each generator annotation of a module after its imports load
  (`annotate`), on a `TypeCode` and a `ModuleInterface` the module's written
  declarations and its loaded imports give (`schema_reflect::annotated_lit`),
  and visits the output as a module that joins it (`Module::joins`): the link
  registers the output's declarations under the module's key, and the output
  holds a copy of the module's imports;
- loads a generator's module as its own root, for an import line's generator,
  an annotation's and a `toJson` generator alike (`checked_generator`), and links only what its
  gen fn reaches, or for a std module what every gen fn it exports reaches
  (`keep_reached`). A load checks the program of each gen fn its import lines
  call once, a std module's once for all its gen fns, and each of those lines
  runs that program;
- leaves out of the program a std module imported only for generators its
  importer spells on import lines (`unlinked_import`). The decision reads each
  exported gen fn's signature and `export to` paths: from the cache entry of
  the import's generation when it is fresh, which records them from the bytes
  it vouches for, else from a parse of that module alone. Both read the same
  bytes, so a hit and a miss load the same modules.
  A user's module links, and so does every module under a floor or an audience;
- links `std/runtime` into every program, each declaration renamed with the
  `runtime$` prefix, `std/task` with the `task$` prefix into a program that
  imports it, and `std/json` and similar modules when a builtin that lives in
  one is mentioned;
- refuses an import that the module's own `export module to` or `export to` leaves out
  (`loader::admits`). `std/runtime/memory`, `std/runtime` and `std/runtime/foreign` each name their importers this
  way; `foreign::expand` writes the import of `std/runtime/foreign`, at no line, and it is not judged.
  The audience (`audience.rs`) and the floor (`floor.rs`) fence the rest.

A thread's later loads reuse what one text alone decides: a module's parse and
the names it references, keyed by its text, and each generator cache entry the
load read, validated against its inputs again. So an editor keystroke parses
only the edited text. The interface entries of std's modules also lie together
in one file (`pack.rs`), because a small program spends more time on opening
the files than on reading them. A host that is told of every file change keeps, in its
`session::Session`, each file's text, each directory's listing and each
canonical path under the directories it watches (`Session::watch`), until
`Session::changed` names the path. Any other host reads every module on every
load. It stats each generator input whose entry holds a settled stamp
(`manifest::settled_stamp`), and reads and hashes the rest. Every load links
the whole program again.

`vyrn_lower::check_and_synthesize` then runs, in order, the frontend's
`check_and_synthesize` (steps 1 and 2) and the judgments in `vyrn-lower`:

1. `checker::check_accum_with_sites`: names, types, calls, `mut`,
   all-paths return, and each `where` predicate against constant arguments
   (`consteval.rs`). The checker records every expression's type in
   `checker::Recorded`, keyed by node address. Every later pass reads types
   from this record and derives none of its own. The bodies a `toJson` site or the
   synthesis appends add their types to it (`Recorded::extend`), so the
   judgments read the one record this check made.
   If the program calls `toJson(x)` or `fromJson<T>(s)`, `gen::derive` runs
   `std/json`'s `jsonEncoders` or `std/json/decoder`'s `jsonDecoders` once over a
   `TypeArg` of the types its sites need, through the load that linked the
   program and the generator cache import lines use (`loader::generation`).
   The functions it writes join the program with the type declarations it
   writes and the `where` constructors. `checker::check_appended` types their
   bodies against the joined program's declarations, and a whole check runs
   only in the case its doc names.
2. Synthesis, only for a program that type-checks: `ctor::constructors`
   generates one constructor per `where` type the generated join did not add.
   These are ordinary functions, so every backend compiles one body.
3. `vyrn_lower::refusals`: `vyrn_lower::analyze`, which runs the placer and
   the judgments, then one list of ownership refusals in source order.
   `analyze` returns the World (`vyrn_lower::World`): the `Ownership` with
   the checker's record, the function table, the call relation
   (`World::callees` and `World::callers`), the read relation
   (`World::readers`: the declarations and misses each source body's name
   lookups read, when the host armed `checker::record_reads`), the core's bodies and facts,
   and both refusal lists. The plan's rows, the bodies and the effect
   judgment's state rows are keyed by `FnId`; a frame carries its row
   (`Body::id`), which the placer's serial merge gives a lambda frame. A
   reader turns a name into an id once, with `World::fn_id`. The
   emitter reads the same World: `vyrn_lower::load_warned` returns it with
   the program, and a host that changes the program analyses it again.
4. `floor::decide`: whether each artifact's target provides what its code
   reaches.

For a program that does not type-check, `lower_typed` still builds every
function the type errors do not reach and adds the typed judgment's refusals,
so one run reports both kinds. A statement the checker refuses does not reach
its body: the checker traps it (`checker::Recorded::trapped`), the core builds
it as `St::Trap` and types the name it binds `Err`, and a statement that reads
an `Err` name and cannot be built is a trap with no sentence. The bodies built
there leave `lower_typed` only as its typed refusals. A generator's own program gets steps 1 and 2.
The judgments run in its engine's compile (`direct::compile_gen_host`), which
refuses the program the typed judgment refused, or else the program with a
kernel must-use row, before it emits. The engine (`vyrn_lower::gen_engine`)
refuses a program the run declines with its must-use rows, so the program is
refused whether or not the engine serves it. The kernel's other refusals are
not printed. A refused compile yields no module, so no cache holds one, and a
warm cache reports the same refusals.

The editor runs the same pipeline. `symbols::analyze_judged` loads the
document as `vyrn_lower::load` does, an untitled buffer as `untitled.vyrn` in
the working directory, and hands the linked program and the load's pending
floor decision to the `Judge` it is given (`vyrn_lower::JUDGE`: the steps
above). Around it the editor keeps what only it needs: the parser's recovery,
so a partial program is still indexed; in the `session::Session` its server
owns, the per-body judgment memo, the per-body recheck (`checker::recheck`),
which types a body again only when its text or one of its reads' answers
changed, and the lowering's walk of each body the recheck holds, which the
placer's worklist reuses; the diagnostics' columns; and the memory rows the `Judge` copies off the World. `symbols::analyze` and `analyze_linked` run the checker alone. Each
returns diagnostics with columns, the symbol index and the tokens. `vyrn-lsp`
serves hover, definition, completion, references and rename from that
`Analysis`, and holds no rule of its own.

## The lowered form and the named core

`vyrn_lower::lower` and `lower_with` build a `Lowered`: one `Instance` per
instantiation, with no type parameter left, keyed by its type arguments
(`vyrn_lower::spell` gives `map<Int64, String>`). `NodeTypes` holds the
checker's type for each expression, substituted through the instance. The
walk expands what every engine must see the same way: a projection inlined at
its access site (`project::site`), an optional projection under `if let`,
`a[i] = v`, and a `for` over a user container. The worklist runs in waves:
each wave walks every body the last one found, on every thread, and follows
their calls in queue order, so the instances and the unresolved calls come out
as on one thread. The walks read the expansions typing made and make none;
they run under `Expansions::seal`.

`core::build` lowers each instance into the named core. Every intermediate
value has a name, every access is a place, and control flow stays
structured. The statements (`core::St`) are `Let`, `Store`, `Drop`, `Row`,
`If`, `Loop`, `Block`, `Break`, `Continue`, `Return`, `Switch`, `Do`,
`Trap` and `Check`. A `Check` row (`vyrn_lower::check`) states one runtime
check of the row after it: its trap rule, what it compares, and its line and
ordinal. `core::checked` adds them to the bodies the emitter reads, and the
emitter runs a check only from its row. `check::mode` reads `VYRN_CHECKS`:
`keep` keeps every row, and a file path is the oracle, which counts each row's
runs into that file and fails a run where a proved row would have trapped. The
count is in the module: each row is a counter row of the site table
(`vyrn:sites`), as the profile's sites are, so `vyrn_check.fail` is the oracle's
only host import.
`scripts/check-elision.sh` runs the examples, the benchmarks and the site
export in all three modes. `elide::decide` marks a row proved when linear
facts over one body's own names (`facts`) show it cannot fail, with a
certificate `facts::Cert::verify` checks again, or, for a divisor, a
disequality `d != 0` the state holds. A fact may name the length of
a record name's array field, and a `where` rule's `a.length == b.length` makes
one term of both (`facts::Term::Col`), except inside a group of stores into
the record's fields, where each field has its own term until the row that
checks the rule (`check::Guard::Rule`). A name of an integer refinement type
carries its rule's comparisons (`elide::Walk::premises`), and a construction of
one from a name is a check row (`check::Guard::Scalar`). A record fact
(`elide::RecordFacts`) is a linear fact over the fields of every record
value with those fields: two array fields equally long, an integer field at
least zero, an indexed array or String field at least as long as an integer
field's value or longer, or at least a constant long where a check needs it.
A walk that proves a record's facts takes a callee's constant result length from a solve
that assumes no record fact. `elide::invariants` keeps a fact only when each body that
builds such a record or writes one of its fields proves it wherever the
value leaves the name, and a walk assumes it of every record name it did not
build. An element fact bounds every element of an integer array field: at
least zero, and below the length of a field of the record by one, or by the
reach of a column a check adds to the element (`elide::reach`: `s + x`, `x`
a narrow unsigned value or a mask). It holds
when each store into an element and each push onto the field proves the
bound where it runs, a record literal's field is empty or a copy of another
record's with a bounding field at least as long, no row shortens the
bounding field, and no row changes the elements where no walk sees it
(`elide::element_scan`); a read of an element assumes it. A fact may name the value of a
record name's integer field (`facts::Term::Field`): by the kernel's
exclusivity judgment only a row that names the record writes the field, so
each read between two such rows is one value, and a store defines it. A
check on a global's array field reads the length of a borrow of the global
while the state holds the borrow fresh (`facts::State::fresh`); a row the
effect judgment says may write the global ends that (`elide::Walk::stale`).
`World::body_of` decides a body
when an emitter first reads it. A direct call's result takes the facts every
return of its callee proves (`elide::summaries`, keyed by `FnId`, solved once
per World by `fixpoint::descend` over the bodies the emitted module may run,
`World::runs`: those an entry reaches over the World's calls, the only
ones the emitter lowers); a call through a value, a method, a
projection or a generic instance takes none. A result exactly as long as a
`consume` parameter takes the argument's length as it was before the call
(`elide::Walk::same_length`). For an `Option` of an integer
the facts are its payload's, and for an `Option` of a record its payload's
integer fields' (`elide::payload_fields`), over every `Some` return (a `None`
proves them all), and the binder of a `Some` arm takes them
(`elide::some_binder`). A private function that only
direct call rows of bodies that may run enter starts with the facts every such row proves of its
arguments (`World::summaries` lists the candidates, `elide::entered` drops a
function any row spells by name). A refusal reads the demanded walk
(`elide::demanded`): the same walk over the body, its parameters' clauses, its
names' refinement types and the declared result clauses of its direct callees
(`elide::Summaries::declared`), and no inferred summary or entry fact, which
the judgment memo does not key. The typed judgment states and walks its own
copy of a body with a group by it. `typed::groups` refuses
a group whose rule check the facts prove false at its first store. In
a module the manifest's `proved` key names (`Program::proved`, from
`manifest::Proved`) every kept row is refused, and `World::body_at` decides
the module's bodies by the same walk, so the emitter and `vyrn why --cost`
read the verdicts the refusal read. A right-hand side (`core::Rhs`) is a value, a `Read` or `Take` of a
place, a `Call`, a `Prim` (one row of the primitive table), a `Make` of a
record, array or variant, or a function name. A place (`core::Place`) is a
name, a global, a field, an element or a map key. Evaluation order is left
to right, and the naming fixes it. An operand that is a `mut` name keeps that
name in the row, which reads it after every operand's rows. So where the rows of
a later operand hand the name to a `modify` parameter, `Builder::in_order` binds
the operand to a temporary before them; nowhere else does it add a row.

`core::build_module_state` lowers the module-state initializers
and `core::build_outside` a `test` or `bench` body. A module-state initializer or a
`where` predicate is also built for the typed judgment alone. `core::builtin_rows` collects the
`prelude::Builtin` rows the core states as calls, `Prim` rows or rebuilds (`core::Spec`).

A construct `core::build` cannot state returns a `Gap`. The instance is then
unlowered: the kernel reports "internal error: the core cannot state ..." and
the emitter refuses the body. A gap is a compiler defect.

`vyrn emit-lowered <file>` prints the core of the root module: the bodies the
emitter reads (`World::emitted_of`), never a second build. Its format carries a
version line (`vyrn_lower::VERSION`) and promises no stability;
`tests/all/lowered_dump.rs` pins a few snapshots. `tests/all/verdicts.rs` holds its
check verdicts equal to those of every example's oracle build.

### Theorems that replace code

A proved theorem `where slow(xs) == fast(xs)` lets a build run the cheaper side where the
source has the other. It needs no mark. `vyrn_lower::swaps` takes the theorems of every
module the program loads, if the claim is an equality of two values that can run, with no
premise. It writes each side as a function over the theorem's parameters, named after the
theorem with `@left` and `@right`, so the checker, the lowering and the ownership kernel
treat a side as any other function. If one of them refuses a side, the theorem is not used.
For a generic theorem, the lowering makes both sides at the types with which some body
calls all that one side calls.

A side replaces the other if no count of it is higher and it has fewer loops or fewer
arrays. The counts are of loops, arrays and calls, each by how many loops it stands in, and
they include what the called functions do. Calls alone never decide. So each replacement
lowers a count, and no set of theorems can go in a circle. One body takes at most 64.
Where several theorems fit, the cheapest side wins, and then the module's path and the line
decide. Nothing is timed, so two builds of one source are the same.

`vyrn_lower::join::swapped` runs on a decided body before the loops are joined. It looks for
the rows of the dearer side, and leaves the code as written if

- one of the two sides, with the functions given to it, prints, writes, reads what others
  write, may fail or may not end,
- another row reads what the replaced rows make,
- a row between them changes what they read,
- a function given to the call is not known, as a parameter of the caller.

A theorem of an imported module is proved in the build of the program that may use it, once
for all its uses. A proof takes some laws for granted: that `==` of a `K: Eq` is equality,
and the theorems of a protocol. So a theorem with such a bound is used only for a type that
is proved to keep those laws. An `intrinsic` theorem has no proof, and is never used.

The logic kernel checks the theorem, and the ownership kernel checks the new body. No proof
covers the step between them: that the rows found are the theorem's side.

`vyrn why --cost` names each theorem that replaces code, with what the code then has fewer
of, and says why one that fits is not used. `examples/provedswaps.vyrn` shows both.
`vyrn debug` runs the code as written. Not covered yet: a theorem of std that the program
does not cite, and a dearer side that holds a lambda.

### Joined loops

`vyrn_lower::join` runs one loop where the source has a loop that pushes to an
array and a loop that reads it. Each push runs one turn of the reader, and the
array is gone. The law is `keepsWhatIsRead`, a theorem in
`compiler/vyrn-cli/tests/check/code_that_pushes_holds_what_is_read_of_the_array.vyrn`:
if each push changes what is read by one step, the code that pushes may hold what
is read in place of the array. The theorem is about a small language written in
Vyrn. The pass checks that the rows of a body meet its premises, and no proof covers
that check. The ownership kernel judges each joined body, and a body it refuses is
built as written.

The pass joins two loops if

- only the pushes, the reader and the array's release name the array,
- neither loop reads a name that the other writes,
- no push stands in a `region`, whose memory the reader's values would outlive,
- no release of an item runs a function that the program declares, because each item goes
  as its turn ends and not with the array (`examples/joinedreleases.vyrn`),
- at most one of them prints, writes or calls what the compiler does not know, and
  then the other always ends and cannot fail.

A function that a loop calls counts with everything its body does, checks that can
fail included.

A reader that stops early joins too. A `break` sets a flag, and no turn of the reader
runs once it is set. If the loop that makes the items shows nothing, cannot fail and
always ends, it stops with the reader. Otherwise it runs to its end, because a line it
prints or a failure must stay. A `return` leaves both loops in the first case. In the
second its answer waits in locals until the maker has ended. So the answer must be made
of numbers and `Bool`s there: a path that keeps no answer would have no value to release.
The two loops stay if the answer is a text, for example. They also stay if the `return`
stands in a loop inside the turn, or if the reader takes its items with `consume`.

A body that only asks an array's `length` needs no array either. The pass reads the
question as a loop that adds one for each item, so `xs.filter(p).length` counts in the
loop that would push. Each row that asks gets that one count. The array stays if the code
that makes it asks the length too, or if a row reads an item. A call also stays if its
body has more than 32 rows from the array on, as `split` has: a count would save the
array alone, and a copy of the body costs more code than that is worth.

If both loops may fail, the program still fails, but the message may be the
other loop's.

A call that makes the array, or that only loops over it, has its body placed at the
call first, if every parameter is `read` and each function argument is a lambda or a
declared function. A chain such as `xs.map(f).filter(p).fold(0, g)` runs as one loop. A
row between the two loops that the reader needs, such as the first value of a sum, moves
before both if it needs no check and has no effect. The rows of a call that is not joined
stay a call. A body grows by at most 512 placed rows, and the copies of one turn, one
for each push after the first, add at most 256. These counts and the rows are all the
pass reads, so two builds of one source are the same.

The pass runs after the checks are decided and the releases are placed. `emit-lowered`
prints its result, `vyrn why` and the proofs read the body before it, and
`vyrn debug` runs without it. `examples/joinedloops.vyrn`, `examples/joinedcalls.vyrn`,
`examples/joinedmaps.vyrn`, `examples/joinedexits.vyrn` and
`examples/joinedcounts.vyrn` say of each function what stays.

### Copies read in place

`vyrn_lower::join::copies` runs before the loops are joined, and again after. Where a
body only reads a copy, the copy is not made: its name becomes a borrow of the original,
and its releases go. Two clauses in std say that a builtin's answer is such a copy:

- `value == self`, as `Copy.copy` states it: the answer is the argument.
- `value.length == self.length && all(i in 0..value.length, value[i] == self.nth(i))`,
  as `Map.keys` states it: the answer holds the items that a walk of the argument meets.
  A read of item `i` of the copy is then a read of item `i` of the original.

The pass reads the clause and names no type. It leaves a copy as written if

- a row hands the copy on, stores it, returns it, changes it or captures it,
- a row before the last read of the copy may change or release the original, or waits,
- the original is module state,
- the copy or its release runs a function that the program declares,
- the clause has a bound, as `where K: LawfulHash`, that the types do not meet. Among the
  keys std has, the integers of each size and `String` meet it, and `Bool` does not.

No row moves, so a loop that ends early, prints or fails does the same as before. `for k
in m` over a map takes its keys as `m.keys()` does, so a loop that stores into `m` keeps
its copy and any other walks the map. `examples/readinplace.vyrn` says of each function
what stays.

A map from which a key was removed has a hole at that key's place, and a read of its item
`i` finds the item past the holes. The emitter asks before the loop whether the map has
any (`Fn_::core_loops`). If the loop only moves and computes values of one wasm local, it
is written twice, and the one for a map without holes asks nothing in its turns, so clang
can vectorize it. A loop that calls a function, holds a loop, runs a check or releases a
value is written once and asks at each turn. `examples/holedwalks.vyrn` runs both forms.

## The kernel: three judgments over the core

The kernel knows no surface syntax. It judges core bodies.

- Linear (`kernel.rs`). Every owned name is consumed exactly once on every
  path from its binding. `kernel::placement` walks a body in placement mode
  and reports the releases it is missing; `core::augment` turns them into
  release rows and rebuilds the body with a `St::Drop` at each. What no
  placement repairs (a second consume, a use after a release, an escaping
  borrow, a write under an alias) is a refusal. `docs/memory.md` states the
  rules.
- Effect (`vyrn_lower::effects`). A body's effect set is the join of its own
  atoms and its callees' sets, taken to a fixpoint by `fixpoint::solve`,
  callees first. The lattice is `vyrn_frontend::effects::Effect`, twenty-three
  effects: `alloc`, the I/O effects, `extern`, `foreign`, `socket`, `process`, module state, `trap`,
  generation-only, `waits`, `net`, `device`, `lane` and `unbounded`, which no atom has: a loop
  that may not end (`verdict::unbounded_loop`) or a cycle of calls gives it. An atom of `net`, `socket` or `process` also waits
  (`Effect::set`). A parameter whose clause names `lane` answers for it, so neither
  its function nor the one that builds the lambda has it (`effects::lanes`), and an
  entry with it is refused (`Judged::outside_rule`). The floor asks it what an artifact reaches
  (`effects::reaches`), and the kernel asks it which globals a call may
  write (`effects::writes_state`), because such a call ends every borrow of
  those globals, its own arguments' too. A frame whose own atoms wait may
  write every global declared `mut`, so each waiting call ends every borrow of
  one and every fact about it. The judgment states the waiting rules
  (`effects::Judged::wait_rules`) over every frame, served ones and each
  module-state initializer, which no call enters, included: a waiting call
  is marked `await`, a marked call waits, and an initializer waits nowhere.
  The builder refuses a mark on a call it states as no call row
  (`core::Builder::awaits_nothing`). An awaited call row carries its
  cancellation edge (`core::Cancel`): the releases the placer puts at
  `own::Exit::Cancel`, which the kernel judges like a `return`.
- Typed (`typed.rs`). The `vyrn check` rules over the core rows: a store
  into a place not declared `mut`, a store group that leaves a `where` rule
  unchecked, an exit outside a loop, a `drop` that releases nothing, and the
  rules the builder met at its construct. A value of a refinement type is
  produced only by that type's constructor, a name already of that type, or
  a literal the checker proved; the census `tests/all/typed.rs` walks each store
  into a place of a refinement type and judges its producer.
  `vyrn_frontend::validate` says which types carry a rule; a sized integer is
  judged by width and signedness.

The fact judgment (`vyrn_lower::fact_flow`) follows the three. It judges
which arrays are sorted, and by which order, and writes only refusals into
the kernel's list. `core::augment` builds one `fact_flow::Facts` from the
program's `std/sorting` names and its functions' fact clauses
(`core::check::requirements`, `core::check::guarantees`) and the
`effects::Ran` only the effect judgment returns, so it runs after that
judgment. It calls `Facts::judge` on each body it built, before the judgment
memo takes the body's verdict: the memo's declaration fingerprint holds every
clause a fact verdict reads, so a served body keeps its fact refusals. A program
that links no `std/sorting`, and a body that calls no function with a fact
clause, no `before` and no opaque atom, cost no allocation. The walk reads a body's rows:
an empty array literal, a move or store, `@push` (its obligation), `@pop`
and its `Option` switch, `@copy`, a `before` call and the `if` on its
answer, and calls with their requirements and guarantees or summaries. Any other write
drops the facts of the array it writes. A `let`'s promise
(`core::check::Promise`, in `Body::promises`) is judged at each row that
writes its binding, and its comparisons are clause rows after each such
write (`vyrn_lower::check`). Before the loop, `Facts::of` solves the
summary of each private function that returns an array and states no
result fact: its candidates are both facts of every order its walk and its
callees' walks meet, a least fixpoint by `fixpoint::solve`; each body starts
holding them all, and `fixpoint::descend` walks it under its callees'
summaries and drops each candidate a return does not show. A call reads the
summary of the instance it names, by function and type arguments. The memo
keeps each body's summary (`movecheck::Judgment::summary`), so a body built
again reads the summary of a callee the memo served. A loop's head is the greatest state
that holds at entry and after every turn, within `fact_flow::ROUNDS` rounds.
The same walk carries the opaque atoms of clauses (`core::check::Opaque`,
from `core::check::opaques`, `Promise::opaque` and `Invariant::opaque`): a
state holds a list of them over the body's names, gains one from a callee's
result clause with the arguments in place of the parameters, from a
parameter's clause at entry, from the `if` on a call of a function that
answers `Bool`, and from a store `xs[i] = v`, and drops each one a write of a
name it reads. A program without `std/sorting` is judged only where some
clause states an opaque atom.
The walk is search, not trust: its last pass over a body records each row,
join and loop head with the state before and after it (`factcert::Step`),
and `factcert::Certifier` proves each order fact a step derives from the
facts before it and the row's own givens (a push, a pop, a `before` answer,
a copy), with the theorems of std/logic/array-model (`seq.image`). The
logic kernel checks every term; a step no term proves is refused
(`FactUnproved`), so the walk's states are an inductive invariant. An atom
about the last element of an array that may be empty is vacuous, so a chain
of atoms passes only through arrays the state knows nonempty
(`State::full`).
No later pass reads a fact, and the check prover takes none as a premise.

`movecheck.rs` states no rule. It orders refusals by source
(`movecheck::in_source_order`) and memoizes per-body judgments for the editor (`movecheck::Judgments`), so a
keystroke re-judges only the bodies whose key changed. The memo keeps each root
theorem's refusal and goals too, by its key (`movecheck::proof_keys`): its statement
and tactics under its own first line, the root functions they unfold, the keys of the
theorems it cites and every module hash. `theorem::check` loads the logic only for a
theorem the memo does not serve, and judges again every theorem one of those cites.

A load reads a stored row for each given std function
(`vyrn_lower::stdrows`), written by its module's own load into the generator
cache's directory. That load emits nothing under any host
(`movecheck::emitting_nothing`), and expands projections and names its sites
as an importer's does (`loader::rows_writer`), so a row judges the body an
importer runs. A row holds the judgment the memo keeps of a body, the calls the
worklist follows out of it, and what the generation fence reads of it
(`checker::Fenced`); each module adds the function values its bodies store and
pass. It also adds a row for each instance of a generic function that its rows
reach by their calls, from any std module, so `listDir` brings its `sortBy`. A
body of the program that reaches the generic takes it written, for every
instance. `stdrows::Given::read` reads them before the check: it indexes each
entry's rows and decodes only the row of a function the program links, once.
It names each declaration by its written name and module, so a program that
renames one apart reads it under the program's name. The fence reads `Program::fenced`,
the effect judgment the stored sources in the record, the worklist roots a
given function and follows its stored calls, and the placer serves its row as
it serves a memo entry and never builds it. A written impl method has a row
too, which only a host that emits nothing is served, because an emitter walks
the body the placer states. A module whose rows a load is
writing, or whose generator import wrote the root, is written in that load
(`loader::rows_writer`), so the runtime modules that inject each other write
no cycle.

## The logic kernel checks Lean 4's type theory

`vyrn-logic` is the logic kernel, kept apart from "the kernel" above, which
judges ownership. It checks terms of Lean 4's type theory: universes,
dependent functions, `let`, inductive families (mutual and nested) with the
recursors it derives, projections and structure eta, proof irrelevance, and
`Nat` literals with std/logic's arithmetic on them.

Its trusted base is the crate: the term store (`expr.rs`), the level order
(`level.rs`), inference and definitional equality (`tc.rs`), and inductive
types (`inductive.rs`). Vyrn's one axiom is std/logic's
`extensional`, an `intrinsic theorem`: two claims that give each other are
equal. `Env::add` takes it with that statement alone, over an `Equal` whose one
rule is `Equal(a, a)`, and refuses any other.
The literal arithmetic trusts no name: a definition computes on literals only
once it satisfies its operation's equations.

`Env::add` checks one declaration and adds it, or adds nothing.
`export::check` reads Lean's NDJSON export (format 3.1.0, `leanexport` of
Lean 4.36.0) and adds each declaration; it compares each recursor the file
carries with the one the kernel derived, and never takes one from the file.
The ignored test `init_rechecks` re-checks Lean's whole `Init` this way, in an
`Env::lean()`, which adds the rules Lean's kernel has and the logic does not:
arithmetic trusted by Lean's names, `String` literals, quotients and Lean's
three axioms. No proof of Vyrn's is checked in one.
`Env::check` checks a term against a type and adds nothing; `Env::whnf`
evaluates a closed term.

Every theorem the compiler reads is written in Vyrn, under `std/`, and nothing
comes from Lean's library: std/logic declares equality, `And`, `Or`, `True`,
`False` and `not` as propositions by rules, and proves the lemmas a rewrite
applies. The elaborator declares `Bool`, the language's own type
(`Elab::found`). The test `logicimages::each_image_is_the_checked_export`
(vyrn-cli) writes the images the compiler embeds (`vyrn_logic::image`).
`logic.image` is std/logic proved over nothing, `proofs.image` is std/logic/arithmetic's
theorems proved from its Vyrn source over `logic.image`, `prove.image` is the
same with each theorem by its statement alone and without the lemmas only
std/logic/arithmetic's own proofs cite, `cert.image` holds only what its `followsOf`
reaches, `seq.image` is std/logic/array-model's and `body.image` std/logic/body-model's
(`vyrn_lower::theorem::library`). A module `proofs.image` holds is proved over
`logic.image`, never over itself. A check
reads `prove.image`, because it needs no proof's value; `vyrn emit-lean` and
the list of a theorem's axioms read `proofs.image`. `prove.laws` lists what
the theorems `ring` and `omega` apply take by their bounds, and what each
type proved in std/logic/arithmetic gives them, which a run reads for the types its
theorems name. The images and `prove.laws` are pins
that `VYRN_PIN=write` rewrites and a stale copy fails. The compiler loads an image without checking it, so
trust moves to the test, as Lean trusts an `.olean` it checked: `prove.image`
on the first theorem of a run. `Env::check` still checks every term the
prover builds.

`vyrn-prove` builds proof terms and trusts none of them: `prove` runs a
tactic script over a statement and answers a term, which `Env::add` then
checks as a theorem. A goal is a hole with hypotheses and a target; a
tactic fills one hole with a builder over the holes it opens, and the script
works on the first open hole, as a Lean tactic block does. The tactics are
`intro`, `exact`, `apply` (first-order matching, and Miller's patterns for a function; a claim a
definition names applies as what it stands for), `induction` and `cases`
(the recursor with a motive; `cases` on a proposition is `dite` on its
decision, `vyrn_prove::decision`, each arm's goal taking the branch of each
`ite` on it by `if_pos` or `if_neg`), `rw` (`Eq.mpr` over `congrArg`), `simp` (the
unfolding of a structural definition where its recursion reduces, folded
back to the definition, and rewriting with equations), `ring` and `rfl`.
`ring` and `omega` apply std/logic/arithmetic's theorems, which are proved in Vyrn with
neither tactic. Both read a side as a `std.logic.arithmetic.Term` over a list of atoms,
through the type's `Add`, `Sub` and `Mul` impls and its literals; a constructor
that is definitionally `x + 1` or `0` reads as that. `ring` closes an
equation with `ringOf`, so the kernel evaluates whether the two terms have
one normal form (`norm`, a sorted sum of monomials). `omega` reads the goal
and each hypothesis that is an equation or an order as `low <= high`
(`a < b` as `a + 1 <= b`). Fourier-Motzkin elimination over the rationals
(`omega::refute`), each premise also tightened over the integers (its
coefficients divided by their greatest common divisor, the constant
floored), finds the multipliers that refute the goal's negation, and they
become a `std.logic.arithmetic.Cert`: a `Sum` of facts by multipliers, or a `Cut`, a
sum divided and rounded that is one more fact for the rest. `orderOf` holds
the goal once the kernel evaluates `check`, which compares normal forms. The
search is complete over the rationals with tightened premises, not over the
integers: Pugh's dark and grey shadows are not built. `ringOf` is a theorem
about any `T: Semiring` and `orderOf` about any `T: Ordered`, so the tactics
name no type: `vyrn_prove::Dicts` holds the members and laws each impl gives,
and a type parameter's come from its bound. `omega` adds the fact `0 <= x`
for each atom of a type that is also `Natural`.

A claim's decision is a `Bool` with a proof each way that the claim holds
where the `Bool` is `true` (`vyrn_prove::Decision`). The logic has no other
kind. `Prover::decision` builds one from the claim: `a == b` over `T` from
`T.eq` and `T`'s two laws in std/logic/lawful-equality's `LawfulEq`, an order from its own
`Bool`, and a connective from its operands by a lemma of std/logic
(`andTo`, `andFrom` and their siblings). `Prover::reads` goes back from a
body's `Bool` to the claim it decides. `decide` has the kernel evaluate the
`Bool` to `true`, `cases` on a proposition splits on it, and `simp` reads
`b == true` as the claim. A body's `if`, `&&`, `||`, `==>`, `!` and `==` on
`Bool` are std/logic's `choose`, `both`, `any`, `implies`, `flip` and
`agree`, ordinary functions of Vyrn source.

An order `a < b` over `T` is the equation `T.less(a, b) == true`, and
`a <= b` is `T.less(b, a) == false`, by `T`'s `Ord` impl; the logic has no
other order. The kernel computes std/logic's `+`, `*`, `==` and `<` on
literals, and std/logic/arithmetic's difference of two (`vyrn_logic::NAT_OPS`), as it
does Lean's. `Env::add` accepts a
definition of such a name only where its defining equations hold, so the
shortcut trusts nothing the definition does not say.
The test `b1.rs` proves the
design's benchmark B1, `oddSum(n) == n * n`, and a false variant leaves its
`Zero` case open. An open goal leaves `prove` as terms (`Unsolved`), and
`theorem::Elab::unelab` turns a term back into the Vyrn expression the
elaborator maps to it, so `check::spelled` prints the goal as source.
Given a trace, `prove` also records the goals before and after each tactic
and the goal of each `case` arm (`Seen`), a tactic named by its index in the
script's preorder. The editor's check traces, and `theorem::check` places
each record at the tactic's span with the same printer (`TacticGoals`).

A type parameter `T` of a logic function or a theorem is a binder
`T : Type u_T` over the universe parameter `u_T`. A named constant's
universe parameters, and a generic call's type arguments, are
metavariables (`vyrn_prove::Metas`) that first-order matching assigns: a
tactic matches a cited theorem's conclusion with the goal, and the
elaborator matches a callee's parameter types with its arguments' types,
then its result type with the expected one.

A logic function's `match` is the recursor of its scrutinee's type, and in
each arm the scrutinee is the arm's pattern. A `match` on a parameter that
is the function's whole body is its structural recursion, built as Lean's
equation compiler builds it: a parameter that some recursive call changes
is generalized in the motive, and a call on a field of the matched
constructor is the field's induction hypothesis applied to the changed
arguments. `simp` folds such a call back to the function, matching the
recursor up to its minor premises. Any other `match` splits without
recursing, and a call of a function from its own elaboration is refused.

`vyrn_lower::model` reads a core body as `model::Stmt`, and
`vyrn_lower::bodyproof` writes that as a `Step` of std/logic/body-model, a deep
embedding in Vyrn. `run(w, p, s, f)` is what a run of the step `p` does from
the state `s` where each loop has `f` turns: it is done, it traps, or it is
out of turns. A `State` holds the words, the arrays and a clock that numbers
the unknown values read. A `World` holds what no run writes: the relations,
the calls' values, the value an overflowing operation gives, the unknown
values, and which claims hold. `wp` is the condition under which every run
ends as asked, and the theorem `runs` proves it enough in every honest world,
one whose decisions agree with the claims.

The fragment is every body whose names are integers, `Bool`s, arrays,
records and sums the slots hold (`model::Slots`; a `Bool` is a slot holding 0
or 1). `Fit(down, hi, e)` is the one operation that wraps: `e` where it lies
in the window, else whatever the world says, and its condition holds `e` in
the window, so one constructor serves every width. A division, a call and a
havoc are a `Forget` of what they write, then a `Suppose` of what is known of
it. The types' windows, a callee's clause and the laws of the relations a body
reads are supposed too: `oneWay` and `level` for an order's `before`, which
never holds both ways and what it does not put after chains, `inTurn` for
`Then<A, B>`'s, which is `A`'s and then `B`'s among ties, and `reverseOf` for
`Desc<A>`'s, which is `A`'s with its operands turned round. The trusted part is
the `Step`: that it does what the body does, and that each thing it supposes
holds of every run.

A slot stands for less than a value where the value is no word: a string or an
inner array is its length there, and a record in an array is one word for each
field. A relation reads an argument only where one word is one value
(`Slots::word`): an integer, a `Bool` or a value of a type parameter. `==` of a
type parameter is any answer, since the type's own `impl Eq` gives it. A row
the model does not read sets each word it may write to any value.

`bodyproof::prove` walks the step forward from a state of unknown words and
arrays and builds the proof of `wp`. A value is held as a term, a shape over
atoms and a `Poly`, by which the search finds a certificate; the proof it
writes is an application of std/logic/arithmetic's `followsOf`, of std/logic/array-model's laws of
arrays and of std/logic/body-model's lemmas, which the kernel checks whole. A search
stops at a count of goals and of facts read, so it takes the same time on every
machine, and a body past it stays with the fact walk. A certificate scales
premises and products of premises, and the residual must be a constant at
least 0.
A clause atom becomes the facts `0 <= p` that make
it hold, with each product and partial sum of a side within `Int64`, as the
emitted check requires. A clause `Product` becomes its facts alone: no
check runs it, so it is a fact of mathematical integers. `model::Logic` holds the logic kernel with an export
of std/logic loaded and evaluates terms in it.

`facts::Cert::verify` has the logic kernel check a proof that a certificate
closes its goal: it writes each form as an order of two std/logic/arithmetic `Term`s, its
negative part at most its positive one, each term numbered by its order, and a
`Cert::Sum` as std/logic/arithmetic's own, and checks the term `followsOf fs low high c
rfl` against `follows fs low high`: over the integers, `low <= high` wherever
each of `fs` holds. The `rfl` holds only where std/logic/arithmetic's `check` evaluates
to `true`. A goal proved divided by a factor of its coefficients is the same
sum, that many times. The kernel loads
`cert.image`, which keeps `followsOf` as its statement alone, on a
process's first question, under one lock with the answers, so a process
that asks none pays nothing. A check row the walk removes is removed only
on such a term for each of its goals; a literal divisor's goal is its
magnitude less one. The premises of a certificate, `State::norm`'s
rewrite of the goal, `Cert::Dead`, and a divisor's disequality stay in
Rust: std/logic does not model the state.

A build leaves out a check the walk removed only where the kernel also proves
the whole body without it. `World::keep_unproved` asks `vcgen::removed` for one
proof of every removed row, each kept row assumed. A row no search shows is a
kept one from there on, so that proof names each row it leaves out and shows
the rest. Where a goal of no row stays open, or the proof runs past its limit,
it asks for each half with the rest run, down to a row alone. The proof asks
nothing of the result clause, which the function's own proof shows, and leaves
out a loop's quantifier the model does not read at the instance's types. A row no proof
shows is kept (`check::Why::NoProof`). Before that, `vcgen` asks for each check
by itself: `model::alone` cuts the body to the rows the check depends on, so the
counting loop of a `for` is the same claim in every body and is proved once. The
proof of the whole body is asked only for the rows this leaves. What the walk assumed of callers, callees and
types is a `Contracts` each body proves, a greatest fixpoint
(`World::contracts`). An analysis that feeds no emitter, an editor's, shows
what the walk removed.

The model has no reading yet of these shapes, so a check the walk shows there
stays: a borrow of a global, an element of an array of arrays, a `BoundedArray`,
a record inside an `Option`, a length two records share across a call, a
counter that halves, and what a recursive callee keeps of an array where its
measure is no smaller. `emit-lowered` marks each `unproven`, and the tests in
`tests/all/elide.rs` that hold one say so, so a proof that reaches it fails them.

`answers::ask` proves a claim once. Its key is a hash of the claim itself: the
model's statements, what holds at the start, what holds of the result and the
types' windows, with no name, line or file. The steps of a fact walk are one
claim too, with the orders and the laws they rest on (`factcert::claim`): each
instance of a generic sort is one, and a program proves it on its first check
only. Std's answers are in
`std/proofs.lock`, which the compiler embeds and the ignored test `stdproofs`
proves again; the rest lie in the generator cache as `proof-<key>`, under its
per-user secret. `VYRN_NO_GEN_CACHE` reads and writes only the first.

A clause a sampled call breaks is refused with the call, and the kernel
replays it: `bodyproof::run::traps` evaluates `outcomeOf` from the sampled
arguments in a world whose overflows wrap as the machine's do (`wrapping`),
proves each claim it meets or its negation, and so proves that the run traps.

The ignored test `the_model_agrees_with_the_wasm` (`vyrn-cli/tests/all/modelgate.rs`)
runs each function of the corpus the model reads on sampled arguments twice: its
model, evaluated by the kernel (`bodyproof::run::ends`), and its wasm. A
difference in value, or a trap on one side only, fails it. The test
`count_up_is_proved_and_its_wrong_body_is_refuted` proves `countUp` and
refutes the body that adds 3.

## The emitter

`vyrn_codegen::direct::compile` writes a self-contained `wasm32-wasi` module:
its own memory, heap and runtime, importing only the WASI calls it makes and
one `vyrn` import per `extern fn`. An intrinsic
with no `prelude::intrinsic_ops` row, such as `std/time`'s clock read, is its
instructions (`direct::mem_ins`). `direct::wat` prints the same module as
text (`vyrn emit-wat`). `direct::compile_gen_host` compiles a generator: the
same module plus the `vyrn_gen` imports, and `Code` as an `i64` handle.

The emitter walks each body from the core. `lower_body` fetches the body the
core built under the instance's key (`World::body_of`), and `Fn_::core_walkable`
screens it; a body the screen rejects is refused with "the body of `f` the
core did not state". The emitter places no release and derives no type: a
`St::Drop` becomes a call, and an expression's type comes from the checker's
record (`core::node_ty`). It reads no statement of a function's source: a
lambda's parameters and captures come from its frame, a `let`'s annotation
from `NameInfo::annotation`.

The declared functions are emitted on every thread, and the module is the same
on any thread count. A body never touches the module. What it asks of the
module goes into its `Log`: a function index for an instance, a dispatcher or
a shape, a data address, a counted site, a stored-closure tag. Its code holds
a placeholder for each (an index from `LOCAL` up, or a `Frame::hole`).
`merge` replays the logs in source order against the module and the
registries and fills the placeholders, so the module is the one a walk in
source order writes. A body that asked the registries a question an entry
added since would answer otherwise (`Query`) is emitted again in place. The
drain, the initializer and the derived bodies take the same path, one at a
time.

The emitter writes the shape each engine optimizes well: a field read is one
scalar load at a computed offset, never a copy of the aggregate
(`tests/all/fieldstore.rs` counts the instructions). An optimization of its own
lands where a benchmark licenses it (`docs/decisions.md`). `--wasm-opt` runs
Binaryen's `wasm-opt -O3` over the written module, after the emitter and
before wasm2c; `toolchain::WASM_OPT_FEATURES` names the features it
validates against.

The module's shape:

- Memory (`wasm.rs`): a shadow stack of `STACK_BYTES` growing down from
  `STACK_TOP`, then data from `DATA_BASE` up to `STATICS_LIMIT`, then the
  heap from `STATICS_LIMIT` in every module. A frame push past address 0
  wraps and traps on first access instead of overwriting data.
- Values: a scalar lives in a wasm local; an aggregate lives in a frame slot
  and travels as its `i32` address; an aggregate result goes through a hidden
  leading address (`Ret::Out`), except a flat one. A `read` parameter is used at the caller's address unless
  the callee may store into module state that is an aggregate or owns heap
  other than a `String`'s (`Cx::aliasing`), as the effect judgment answers per
  frame (`World::state_use`). Otherwise the callee copies it in at entry. An
  aggregate `modify` parameter is used at the caller's address. A scalar one is
  loaded into a local at entry and stored back at the one exit, or at each write
  if it owns heap (`Frame::mirror`), because a server runs on after a trap and
  its module state must not name a freed block. A `consume` parameter is
  used at the caller's address, except in an `export` or `gen` function with an
  aggregate result. Every call's destination is proved apart from its
  `consume` arguments (`Fn_::dest_apart`), or the call writes a fresh slot
  and the result is copied after. If every `return` yields the parameter
  (`Sig::in_place`), it
  is the result, the call has no out-pointer, and the caller moves the
  argument into the destination. It passes `x`'s storage instead for
  `x = f(x, ..)`, and for an argument whose extent ends at the call and that
  holds a frame slot, which the result then takes.
- Flat aggregates (`Cx::flat`): a record of one or two scalar fields, or a
  sum of one or two words (`Option<Int64>`, `Option<Bool>`: no payload boxed
  by `types::payload_boxed`), that owns no heap and has no declared release and no `where` rule.
  A flat result crosses as wasm results, one per part (`Ret::Words`), except
  from an `export extern` or `gen` function, whose host or driver passes an
  out-pointer. A flat name lives in wasm locals, one per part
  (`Place::Words`), when every row that names it is one `Fn_::core_flats`
  admits. It is written by the variant or record row that builds it, or by a
  call whose result is `Ret::Words`. It is read by a switch on its tag (the
  first word; a payload binder decodes its word into a local of its own), a
  scalar field read, a store into a place with an address (part by part) and a
  `return`. It is released by nothing, because it owns no heap. Any other row
  keeps the name in its frame slot, and a call lands its parts there. No row
  takes the address of a name in locals, so nothing spills: a row that needs
  an address (an argument, a part of a larger value, a join, a copy) decides
  the slot up front. The slot home goes when each such row has a form over
  the parts; arguments by value come first.
- Layout (`vyrn_frontend::layout`, below the emitter so the checker reads
  it): `shape_of` maps a type to a `Shape` of `Leaf`s, and sizes, alignments,
  offsets, loads, stores and the call ABI are all read off it. An address has
  the `Width` that `std/runtime/address`'s `Addr` declares (`Width::of`), 32 or 64 bits. Equal shapes are one representation. Every size is a
  checked `u32`. A built-in header's parts and field indexes come from
  `prelude::layouts`, which a test writes from the `intrinsic type`
  declarations in std; `header_part` gives a field's offset. The runtime's own
  words are such types too (`Heap`, `Region`), so the emitter reads their
  offsets there. A leaf's wasm type, load and store are `wasm.rs`'s.
- Addresses in std: `std/runtime/address` names the type of an address, `Addr`, and the
  same bits as a number that is never negative, `UAddr`. They have 32 bits for a wasm
  module and 64 in its native twin, and nothing else in std says how wide they are. A
  module over `std/runtime/memory` converts a number it adds to one, `p + Addr(n)`, and
  measures with `addrBytes()`, `fieldBytes("Heap")` and part names, which the
  core builder writes as constants. `addresses::std_checks_with_addresses_of_64_bits`
  checks those modules with both types at 64 bits, where a block still has at
  most 2 GiB (`malloc`'s classes).
- Addresses in the emitter: `Frame::addr*` push, add and compare one, and
  `addr_of_i64` and its siblings convert, each at the module's width, so no
  other code names the width. What is a number and no address (a tag, a map's
  position, a file descriptor) stays an `i32`. With both types at 64 bits the
  module has a 64-bit memory. The hosts of `vyrn run` and `vyrn debug`
  (`vyrn_genwasm::wasi::Address`) and `wasi_host.c` (`guest`) read the width
  from the module. `web/wasi-min.js` takes 32 bits only.
- Control flow: `St::If`, `St::Loop`, `St::Block` and `St::Switch` map onto
  wasm's `if`, `block` and `loop`, and `break` and `continue` onto `br`. A body never emits `return`, which would skip the frame's
  epilogue; a `return` is a `br` to the body's outer block.
- Waiting bodies: a function that waits takes one more address, its frame, and
  returns one more, its status: 0 done, 1 cancelled, else the frame's
  address while it waits. The frame is a heap block (`Frame::heap_prologue`).
  A body waits when its core holds an awaited call and the program waits.
  Each awaited call row is a resume point, numbered in source order; one
  into a frame that does not wait is a plain call, never suspended at. A
  suspension saves into the frame each local that the body may read before it
  writes it (`Frame::save_locals`, `live::first_read`), or every local in a
  debugger's module, and returns. A resume restores them, and at each structured construct on the
  path to the point a `br_table` enters the arm that holds it
  (`Fn_::resume_dispatch`), so no relooper exists. A cancelled callee sends
  the caller down the row's cancellation edge, then out with status 1
  (`Fn_::await_close`).
- The run queue: `std/task`'s module state holds a `Run` per task and a wait
  per operation a task waits on, found by the operation's id: a host's count
  up from 1 and the queue's own down from -1. `wake` is `deliver`, which
  readies the task that waits, then `drain`, which runs the ready tasks in
  wake order. An owned task's end completes the operation its owner
  watches; a task whose handle was released has no owner, and its root frees
  its block (`taskUnowned`). A task's root is `main` (0) or a waiting export (from 1),
  whose export is a step that begins the task. The step takes the host's id
  for the task first; the root's end hands its result word to `taskResult`,
  and `taskEnd` calls `hostDone`, the import `vyrn_wait.done`, with the host's
  id, the status and the result. `__vyrn_wake` calls `std/task`'s `wake`,
  then exits with `main`'s code once `main` ended and no task runs
  (`mainEnd`, `exitDue`); `wake`'s `hostResume` call is the emitter's `$resumeRoot` dispatcher
  over the roots. `hostSleep` is the import `vyrn_wait.sleep`, each `hostX` of
  `prelude::HOST_OPS` the import `vyrn_wait.x`, whose
  wake's payload `payloadOf` reads, and `hostCancel`
  the import `vyrn_wait.cancel`, which drops a cancelled wait's operation.
  After a trap the host calls `__vyrn_trapped`, `std/task`'s `taskTrapped`,
  which forgets the running task and every wait it held and returns the host's
  id for it, so the trap ends that task alone.
- Regions that wait: a `region` that holds a point keeps the arena outside it
  in a local (`Region::Own`). `std/task`'s `regionSwap` exchanges the two
  where the region opens, at each suspension inside it (`Fn_::regions_suspend`)
  and at each resume that enters it (`Fn_::region_enter`); `regionClose` and
  `regionCarry` end it. They use `std/runtime`'s `arenaSwap`, exported only
  to `std/task`, and `regionExit` and `free`, so the emitter writes no arena
  layout.
- Regions with an allocator: `region in a { .. }` is a call of `std/allocators`'
  `open(a)` and a block whose memory is `Memory::Placed`. The region word holds
  the count of open regions in its low byte and the open buffer's address above
  it, so a host that restores the word after a trap leaves the buffer too.
  `Fn_::placed_sig` sends `std/runtime`'s `malloc` and `free` to `std/allocators`'
  `allocate` and `release` in a program that links the module. Each exit edge
  calls `close` with the word the region opened with. A `return` that releases
  the allocator closes the region first (`Fn_::core_drop`).
- An `else` of such a region is a rewrite of the source tree
  (`vyrn-frontend/src/attempt.rs`): what the region assigns to an outside name
  waits in a slot, which the name takes at the end. A name changed in place is a
  copy in the region; `vyrn-lower/src/attempts.rs` refuses that for a type that
  owns heap, and with `Judged::row_rules` whatever else an `else` cannot undo. A full buffer throws
  the one wasm tag; `Fn_::core_attempt` catches it, restores the stack pointer
  and the region word, ends the plain regions opened inside, tells the GPU host
  to forget the arrays in the buffer, and frees the buffer. A module has the tag
  and `try_table` only if it has such a region.
- Function values: a waiting type's dispatcher (`World::waits_through`) takes
  and returns a frame as a waiting body does, and holds a block of its own
  with the tag and its target's frame while the target waits
  (`lower_dispatcher`).
- Tasks: `fork f(x)` is one call row of kind `Callee::Fork`, whose arguments
  the builder states as `consume`. `Fn_::core_task` allocates the task's block
  (`task_block`: the run queue's id at 0, the callee's frame at 8, the result,
  then each argument), stores the arguments in it, and calls the call's root,
  one per callee instance (`lower_fork_root`), which is run-queue root
  `FORK_ROOTS` plus its position in `$resumeRoot`. The root starts the call
  from the block between `taskFork` and `taskForked`, or resumes its frame, and
  at the call's end stores a scalar result and releases each argument the
  callee only read. `taskId`, `taskTake` and `taskFree` read and free a block
  (`Fn_::task_op`); `taskWait` waits on one of the run queue's own operations.
- Traps: a failed check stores its row and value and branches to the one
  `trapAt` call per function. The wording is `vyrn_frontend::trap`'s table,
  laid out as data; `std/runtime` prints it. `tests/all/traps.rs` fails if any
  other source file spells a wording.
- Boundaries: `layout::coerce_plan` picks the rung a value takes into a declared type
  (`Rung`): validate, resize, cross the float line, rebuild a record, reshape
  a sum, and the rest. `Rung::Validate` runs the type's `where` predicate.
- `Module::sweep` drops every import and function the program never reaches,
  writes no byte of a datum it never reaches, and ends the static area at the
  last live datum or reservation. Addresses do not move, so a dead datum below
  that end keeps its address space.

`std/runtime.vyrn` is the runtime: allocator, arena, strings, arrays, maps,
UTF-8, number formatting, file and console I/O, and the trap printer. It is
ordinary Vyrn over the primitives of `std/runtime/memory`, whose functions have no body:
the emitter lowers each call to one wasm instruction or one host import
(`mem_ins`). The map value paths (`map_set`, `map_tally`, `map_at`)
stay emitted in `direct.rs`: under wasmtime one extra call level costs 14%
on k-nucleotide, and their per-type value steps have no Vyrn home. They move
when the wasm route inlines runtime leaf calls.

## A function as data

`translated(f, with)` of `std/generator/checked-code` is constant bytes: what the library
function `with` makes of `f`'s checked code while the program compiles. The
compiler holds no GPU knowledge. `std/gpu/spirv` is one such library, and
`std/gpu` calls `translated<F>(f, spirv)`, where `F` is what the device was opened for.

`vyrn_codegen::fncode` writes `f` from the same core bodies the wasm emitter
reads, as the value `CheckedCode` of `std/generator/checked-code`: one `Func` per function it
calls, with structured rows of about 25 steps. Generics, lambdas and captured
functions are resolved (`core::Target`), so a function that takes one is written
once per target. A record is each scalar and array it holds, in memory order
(`verdict::leaves`), so a function answers one value per number of its result, and an array of
records has a `Layout` that says where each number stands (`layout::in_layout_order`). Each check no pass proved is an `If` around a `Fail`. A
`parallel` loop inside another is a function of its own that a `ParallelCall` row calls once per number,
and a fixed array its turns change is one of the outer function's `shared` arrays. The
compiler's core stays private: a change to it moves `fncode.rs`, not a library.

`with` is an exported `gen fn(CheckedCode) -> Translation`. The build runs it as it runs
a generator (`gen::translate`), with the same cache, so a kernel seen before costs
no run. The bodies are emitted on many threads, and a translation waits for the
merge: the emitter leaves a hole for the bytes and their size
(`Const::Translated`), and `Made::translation` fills it once per translator and
code. A translator reads what a build chooses from a `setting` of its own module, as any module
does (Build settings).

Two sides refuse. The compiler refuses what no `CheckedCode` holds: a value that is no
integer, `Bool` or `Float32`, record of them or `read` array of either, a call it cannot
resolve, and allocation. A function's `name` and `file` are the same on every machine for one of std, so a
translator may write its machine's own instruction where a program calls that function
(`examples/translator.vyrn`); std/gpu/spirv replaces none, because the results may differ from the
CPU's. The translator refuses what its target cannot do, as
`refused(at, line, has)`, and the compiler prints that at the user's line with the
calls that lead there. A translator that fails itself is named with the function it was
given. Only the emitter knows which function a call hands on, so
`vyrn check` emits a program with a `main` that calls `translated`. A library with
none and the editor show no such refusal.

A function may promise that a translator accepts it: `where Gpu<Float32>.runs(weigh)`. The parser
moves the parts of a result clause that pass the function its own name into a function of their
own, `weigh@where() -> Bool` (`ast::claim_name`), so every pass checks them as it checks any body,
and nothing calls it. `fncode::settle` answers each one before a module is emitted: `decide::claims`
follows the core's rows as it does for a build setting's `if`, and at `translates(f, with)` it writes
the `CheckedCode` of `f`, runs `with` and keeps only whether it accepted. `vyrn check` settles a
program with no `main` too, and the editor and the playground load the file as a build does if a
clause of it is of this kind (`fncode::unsettled`), because their own analysis builds no body.

### SPIR-V

`std/gpu/spirv` writes a module with one entry point, `main`. A dispatch runs the function
once per lane and stores each result at the lane's index. The host binds descriptor
set 0:

| Binding | Holds |
|---|---|
| 0 | 8 bytes per parameter: a scalar's value, or an array's length. Then the first lane, the number of lanes, and whether a lane failed |
| 1 | the results, laid out as an `Array` of the result type; a `parallel` loop has none |
| next | each array's elements, in parameter order |

A group is 64 lanes, and a lane past the number of lanes stores nothing. A
callee is one SPIR-V function per set of arrays it reads, because a buffer is
no value a function takes.

The bytes hold two forms of a kernel, each a module after its number of words. The first
uses `shaderInt64`, `storageBuffer8BitAccess` and `storageBuffer16BitAccess` where the
kernel has such an integer. The second (`Module.plain`) needs none of them: an integer of
64 bits is two words, and an array with elements of 8 or 16 bits is an array of words, where
a store clears its bits and sets them by two atomic steps. `gpu.c` runs the first form whose
capabilities the device has (`pick_form`).

`matmul` of `std/gpu` calls `translated<NoFloats>(f, matrixProduct)`, where `f` computes one
element of the product. `matrixProduct` of `std/gpu/spirv` puts one more form first
(`writeProduct`), whose lanes do not run `f`: a group of them loads tiles of both matrices,
multiplies them with the device's matrix unit and stores a tile (`SPV_KHR_cooperative_matrix`).
The sizes of a tile are constants `gpu.c` sets from what the driver lists (`find_tile`).
`matmul` first fills the matrices with zeros up to multiples of 16 rows, 16 columns and 32
products, which the tiles divide.

`spirv` takes integers and `Bool`, and also `Float32` if the call is
`translated<Float32>(f, spirv)`. `CheckedCode.given` holds that type as data. A module
written for `Float32` asks for `DenormPreserve`, `RoundingModeRTE` and
`SignedZeroInfNanPreserve`, and forbids contraction. A driver need not offer all
three: NVIDIA's 610.88 lacks the first. So `std/gpu`'s C passes the module
through `vyrn_gpu_adapt` (`std/c/gpu.c`), which refuses such a device, or removes what it
lacks where `--set std/gpu/spirv.nativeFloat=true` marked the module.

### A kernel called from a program

`Kernels.map` and `Kernels.reduce` are `fill` of a lambda that calls the function
they take (`std/gpu`). `reduce` gives a lane to each full run and folds the last run
and the answers on the CPU.

`fill(n, f)` on a `std/gpu` device calls the intrinsic
`runLanes(n, device, how, f, code, host)` with `code` from `translated`, and each `f` gives an
instance of its own. `runLanes` passes `f`'s captures in the order its
`CheckedCode` has them, before the lane. `host` is a function of the library, `fn(Array<Int64>) -> Bool effects foreign`, and the
one way from a kernel to a device: the emitter knows no GPU and no import of its own.
It calls `host` with a table of words in its frame (`Fn_::work`), which says where the
table is, what is asked, the devices, the lanes, how they run, where the code is and its
size, where the memory's number is, and then for each binding its address, its length and
its role: read, results, or changed in place (`std/c/gpu.h`), with a bit for elements a
kernel stores in parts, which `gpu.c` makes in the device's own memory and then copies, and a bit
for an array that other code may write while the kernel runs. `how` is 0 where the program stands
still until the results are back, 1 for `keep`, 2 for `start` and 3 for `fill`. `std/gpu`'s host passes the table to
the C function `vyrn_gpu_work`. It answers true where a device ran the lanes. On false the
intrinsic answers an empty array. `Gpu.open()` and
`Gpu.open<Float32>()` run a kernel of one lane and answer `None` on it, so a program
knows before its first fill.

`device` is a set of bits, one for each device of the host's list. A library may also hand
its host a table of its own by the intrinsic `askDevice(work, host)`, which returns the
table with what the host wrote into it. `std/gpu` reads what each device says of itself that
way (`DeviceInfo`), and picks and orders devices in Vyrn (`listed`).

A `Gpu` has one bit. `DeviceGroup` calls the `Shares` members of its devices' type, which
`std/gpu` answers with the bits of all. If more than one bit is set, `gpu.c` shares the lanes (`run`). A device first takes a few
lanes, and then half of its share of the rest by its measured speed. A kernel stores its
results from element 0 and gets its first lane as an argument, so a part is the same
module over a smaller array. An array the lanes change is copied to each device whole.
Afterwards the copies are joined (`merge`) by the operator of a total, which the binding's
role names, and otherwise by the bits each device changed, because no two lanes write one
element. The results reach the program's memory after the last part, or not at all
if a lane failed.

A lane that fails a check leaves every function it is in, writes no result and
sets the last slots: that it failed, the text of the check and the number the text shows. The
text stands in the module (`Fail` of `std/generator/checked-code`, `OpString`). To name the first lane that
failed, `gpu.c` runs halves of the lanes again over the arrays the kernel read (`name_check`). `fill` then
asks the host why there is no result (`Asked::Why`) and ends with the text it writes into the
table: what the check prints, or why no device ran the kernel. The CPU runs no lane again,
because module state may have changed since. Before it runs halves of a loop's turns again it
gives their arrays what the program's own still hold (`restore`).

With `how` 1 to 3 the intrinsic answers at once, and `came` of `std/gpu/kernels` waits. Its
`arrayAsk(xs, work)` passes the host a table with the block of `xs` in it, and the host goes
one step towards the elements (`VYRN_ASKED_NEXT`). It answers with a function of C to wait for, and
`hostForeign` calls that on a thread of the host. `gpu.c` has one timeline semaphore per device,
whose value counts the jobs that ended, and the function waits for a value of it. Before that
`gpu.c` waits up to 100 microseconds itself (`is_slow`), since a thread costs more than a short kernel.

A device may read and write an array where it is (`lend` in `gpu.c`) only if nothing else
writes it until the kernel ends. Whether an array is module state is known at run time alone,
as a function gets it as an argument: `Fn_::is_state` compares its address with those of the arrays
in the program's `let mut` state (`World::device_state`). `malloc` starts the elements of an array of 64 KiB or
more at a multiple of 64. Vulkan allows a driver to ask for up to 256 (`minStorageBufferOffsetAlignment`),
and an array that starts elsewhere is copied. The test of the size runs on every new block, which adds
up to 0.33% to the fuel of a benchmark program.

`std/c/gpu.c` runs them, the C library `gpu` of std's `vyrn.von`. A native build
compiles it as it does any library. `vyrn` holds it (`clib::BUILT_IN`, `build.rs`), so
`vyrn run` needs no C compiler for it. It opens the machine's Vulkan loader at run time, so neither
needs a Vulkan SDK or a GPU. A device it cannot use, a module it may not run
there and a failure at any step are each an answer of 0. It keeps up to 64
kernels ready, by their bytes. A generator has no device, nor has a module for a page if the host
of one of its devices calls a C library the page does not give (`ast::Host::no_device`,
`sends::place_in_page`): the emitter calls no host, so `Gpu.open()` is `None`
there. A function that hands work to a device has the effect `device`, which every target
allows, and the floor counts the host itself for no artifact (`sends::hosts_alone`).

In a page `web/vyrn-gpu.js` is the host: the library `gpu` has the key `page`, so the module
imports `vyrn_gpu_work` from `vyrn_foreign`, and its section `vyrn:foreign` names the library. `wasi-min.js`
loads `vyrn-<library>.js` and gives the import. It reads the table of `gpu.h` as `gpu.c`
does, with these differences:

- `std/gpu/translators.page` translates with `std/gpu/wgsl`. WGSL has no 64-bit integers, so an `Int64` is a
  `vec2<u32>` there, and an element of 8 or 16 bits is a part of a `u32`. WebGPU promises no
  exact `Float32`, so the translation of a kernel with a float is empty, and the CPU runs it. So
  is one of more than 8 arrays, the number every WebGPU device has.
- A page never stands still. A run that the program would stand still for (`how` 0) is answered
  with 0. `opens` asks with `how` 4 (`VYRN_HOW_TRY`), which has no result to wait for.
  `VYRN_ASKED_NEXT` answers the number of a promise, and the import `foreign` waits for that one.
- A failed check leaves the lowest lane that failed in the module's state. The page runs that lane
  again alone, which leaves the number and the text. The texts are the comments at the start of the WGSL.

A `DeviceArray` is a record of one `Array`, whose block in the program's memory
stays where it is. `gpu.c` holds a buffer of the device under the block's address and
the number of its memory (`held`), which it writes into the memory the first time
(`Heap.memory` of `std/runtime`). Each device has buffers of its own, and a run on a device that lacks one
first copies it from a device that has it, through the program's memory. A run binds that buffer where a span has the
address of one, with no copy. `keep` runs the lanes with `how` 1, and the
elements are then on the device alone. The array's header says so: a length of 0
and a capacity of the count below zero. So `a[i]` fails its bound and nothing
else asks where an array is; `at` then asks the host to fill the block,
and the header is an ordinary one from there on. The buffer stays, so the next
kernel still copies nothing. A loop on one device that changes an array the device holds
runs on a copy of the buffer, which takes the buffer's place once no lane failed (`stay`). The
host says so in the binding's role (`VYRN_SPAN_STAYS`), and the emitter then writes the away header. For
a loop on several devices the host first fills the block, and no device holds the array
afterwards (`VYRN_SPAN_HERE`). A loop on the CPU asks for each array its turns index through
`Away::Home` before them (`take_turns_home`), and makes the devices let go of those they write. With `how` 2 and 3 the array is away too, and the host
waits for the kernel when it is asked for the elements. A release asks the host to forget it, and a memory with no
number asks nothing. `get` asks for one element (`VYRN_ASKED_NEXT` with the count of them), which
the host writes into its place in the block, and `arrayElement` reads it there although the
header says the array is away. An address names a
buffer whoever chose it, so an allocator other than the runtime's can place these
blocks. In a kernel every array is on the device, so the checks of `at` are
constants there. A worker has none of the buffers: a job that reads such an
array fails, and the program runs it itself, as any job that fails.

A `parallel` loop whose device may be a `std/gpu` one is a kernel too
(`fncode::turns`): its body as the threads' function has it (`lanes::outline`),
with each capture a leaf of a parameter. It has no result binding. An array the
turns write is bound for writing, the host copies it in, and copies it back once the loop has
ended, if no lane failed. `await parallel` is the loop and, after it, a call of `landed` in
`std/parallel/turns`, which the parser writes. That one asks the host about the loop started last
(`VYRN_ASKED_LAND`) and waits as `came` does. A scalar total goes to its place after that call
(`landing` of the lowering's frame). If the task is cancelled, the release of `Running` ends the
loop (`VYRN_ASKED_LEAVE`), and it writes nothing. The proof that no two turns
write one element is the threads' (`Raises::Lane`), so the kernel needs no
barrier. `lanes::Devices` finds the loops: those whose `lanes` call may reach, through the instances of
generic functions too (`World::runners`), the intrinsic `laneTurns<F>(device, with, host)`, which `Turns.jobs` carries as -1 less the index of `with` and `F`
among the program's translators, and in the high half the devices (`Fn_::on_device`). What a thread cannot have, a loop runs in order; what a GPU
cannot have is refused, because nothing falls back in silence.

`vyrn why --cost` follows each lambda to the intrinsic (`vyrn-lower/src/sends.rs`)
and names the arrays a run copies: those of a call's lambdas, and those a callee
hands on. An array is held where its type's release calls `arrayForget`.

`std/gpu/kernel-tests` holds kernels that use each step of a `CheckedCode`, and compares
a device's results with the CPU's, so a library that translates for another target
runs them on it. `vyrn-cli/tests/gpu.rs` runs them and the other programs of
`tests/gpu` on every Vulkan device of the machine, under `vyrn run` and as native
programs, and gives each module to `spirv-val`; CI runs it on Mesa's `lavapipe`
(`scripts/ci/gpu.sh`).

## Where the module runs

| Route | Command | How |
|---|---|---|
| In process | `vyrn run`, `test`, `bench --check`, `serve` | the embedded `wasmtime` under `vyrn_cli::wasmrun`, a hand-written host for the WASI calls `direct.rs` declares |
| A file | `vyrn build --target wasm` | the bytes as emitted; `wasmtime run --dir .` runs them |
| Native | `vyrn build`, `vyrn bench` | `vyrn_x64::program` writes the machine code of the module and puts it behind a host built once with the compiler |
| Native, by clang | `vyrn build --clang`, and what `vyrn-x64` does not write (`Project::tools`) | `build_wasm2c`: wasm2c turns the module into C, and clang compiles it against a precompiled header and links it with `wasi_host.c` and wabt's `wasm-rt`; `nativec` caches every object |
| Browser | `web/`, the site's playground | `web/wasi-min.js` answers the same imports with a browser's limits: no argv, EOF on stdin, no files |

`vyrn_codegen::toolchain` finds wasm2c, clang, simde, wasmtime and
`wasm-opt`. `vyrn.lock` pins wabt, simde, wasmtime and binaryen by sha256
under `tool:` rows, unpacked under
`~/.vyrn/tools/`. clang is recorded, not pinned. `--native-target` picks the
x86-64 level (the default is `v2`). clang always runs with
`-ffp-contract=off`, so a native float result equals the wasm result.
On Windows x64 the driver declares each multi-value function `sysv_abi`
before clang runs (`toolchain::sysv_multi_returns`), so a two-word result
returns in registers, as it does on Linux.

The cache of the route by clang is `~/.vyrn/cache/native/<key>/` (`nativec.rs`). The
key hashes `clang --version`, the wasm2c version, simde's `simde-common.h`,
every compile flag (so `--native-target` and `VYRN_DEBUG_SYMBOLS` select a
directory) and wabt's `wasm-rt*` files; a changed input names a new directory,
so no entry is stale. It holds the precompiled header (wasm-rt, libc, simde),
wabt's two runtime objects and the programs' objects. A program's object is
named by the hash of its whole C text and of the precompiled header's `.sum`.
A `prog-<hash>.objs` list, keyed by the compiler build and the wasm module,
names the objects of a module, so a module built before runs no wasm2c and
compiles nothing; it still links, because the link reads the system's
libraries. Every entry is renamed into place, and a `.sum` file beside it
holds the object's SHA-256 (the header's length), so a damaged entry is
rebuilt. `nativec::prune` keeps the programs' entries to `PROGRAMS_CAP`, and
`manifest::marked_dir` removes a directory unused for seven days.

`w2csplit` divides the C of a module of `SPLIT_FROM` bytes or more into texts
of about `PART` bytes that compile in parallel. A call into another text cannot
inline, so each text holds `gnu_inline` copies of the small functions it
calls, and only the declarations it names.

A module that imports a host wait but `sleep` also links `wasi_ops.c`, which
polls the operations that wait for a socket and runs the ones that block on
threads, and one that imports `vyrn_wait.socket` links `wasi_socket.c`. One that
imports `vyrn_wait.tls` links the TLS client `wasi_tls.c`, rustls-ffi's static
library and an object of the roots. `vyrn-cli/build.rs`
builds the library with fat LTO through a cargo of its own, takes `rustls.h`
from rustls-ffi's include directory and writes the roots of
`webpki-root-certs` as PEM; `vyrn` embeds the three, so a user's machine needs
no cargo. The library and header names carry `VYRN_TLS_KEY`, a hash of
the three files. The client's object name hashes that key and its text; the
roots' object name hashes the PEM, so a `VYRN_TEST_TLS_ROOT` build gets an
entry of its own. `wasi_tls.c` loads the PEM through rustls-ffi's
`rustls_root_cert_store_builder_add_pem`.

### Libraries of other languages

`foreign.rs` holds what an `extern "library"` declaration means. An opaque type is a
record of one private field no source can spell. A record with fields is a record whose
`Field::placed` is set: `layout::in_order` keeps its order, and `types::assignable` gives it
to nothing but the same record. One by value is an array of one element, its result an array the
library writes, so the layout of a row names each field's place and the library's compiler checks it. `foreign::expand` runs at the
end of a module's parse and keeps a bodiless function that takes only scalars,
byte blocks and arrays. A Vyrn function around it, parsed from text, has the
signature as written and is what the module's calls and function values reach.
So the checker, the memory judgment and the emitter see an extern and an
ordinary function. The program's names stand in that text by number, so none is
taken for a generated one.

The emitter imports the bodiless one from `vyrn_foreign`, and writes a row into the
custom section `vyrn:foreign` for each import the sweep keeps
(`vyrn_codegen::foreign`): the library, the declaration's place and how each value
crosses. `ForeignLibrary.loaded` tells the library's module which of two shapes to write. A
function that is linked takes the module's memory and each number in a register, and ends the
program through `vyrn_stop`. One that `vyrn run` loads takes the memory and an array of 64-bit
slots, and returns an error text or `NULL`. A number or a pointer comes back in slot 0. An
`Option` or a `Result` has its case there. Every other value goes to a place whose address is in a
slot after the arguments. A text or an array comes back as its address, its length and the
function that frees it: `std/runtime/foreign` allocates, copies and then calls that function.

The code of `vyrn-x64` tests no address, so an array may stand outside the program's memory, and its
address is the distance from there. A library says how many bytes before its elements the
program may write. With 40 or more, `vyrn_adopt` writes an array's header there, behind a block header of
class 116, and the array is used in place. `free` puts such a block on a list as any other, and
`nothingKept` gives the list back before the next call that returns an array or a text. In Rust
that room comes from a global allocator (`std/foreign/rust-memory.rs`), which has it before
each block of 4 KB or more. The other engines answer 0 and the array is copied, as it is under
the leak check, which counts only blocks of `malloc`.

A function that the program lends crosses as the address of its value. `Around::callback` first
makes a lambda around it that takes and returns only numbers. So the effects, the borrows and
the waiting rules judge a lent function as one the caller runs itself. The module exports a dispatcher
`__vyrn_callback_<n>` for each type of such a value, and `vyrn_callback(n, ..)` of the host
gives the library its machine code. If the lambda only passes its numbers on, the emitter
stores the program's function itself (`Body::forwards`). A trap jumps over the library, so the host
counts the calls of each thread that lend (`vyrn_lent`), and one inside them ends the process. The memory never moves (`vyrn-x64/src/memory.c`),
so what a library borrows stays where it is when such a function allocates.

A function with `effects waits` crosses as two calls. The first, made at once, gives the
address of a *job* in the library's memory (`std/foreign.vyrn`, `ForeignCall`): the arguments, and
two functions. `hostForeign` has the host run the first one on a thread, as it does for a kernel
of a GPU, and the wake ends the wait. Then `worked` of `std/runtime/foreign-work` reads the result
from the job and calls the second, which frees it. `Around::finish` names each argument again after the
wait, so the borrow rules keep what is lent until then, and refuse module state. `holdOn` of
`std/task` makes a cancellation wait for the call, because the library still reads the frame.
`vyrn run` joins those threads before the memory goes (`wasmrun::Opened`). A native program leaves
its memory in place, and the system ends the threads with it.

`extern "x" impl T` is an impl whose methods are bodiless, and `foreign::release` adds an `impl
Owned` beside it, whose `release` is one more call to the library. An argument given away with
`consume` leaves address 0 behind, for which `release` does nothing.

The compiler knows no other language. `vyrn_cli::foreign::with_built` hands the rows
of a library and its fields in `vyrn.von` to the module that declares its type, as the value
`ForeignLibrary` of `std/foreign`. That module runs as a generator does, sandboxed and
cached. It answers the code between the two languages and the commands that build it,
which become the section `vyrn:built`. std has two. The flags of `std/foreign/c`
make clang hold a declaration to the library's header. `std/foreign/rust` writes a Cargo package
whose functions call the crate. A line `//@ file:line` in what it writes says which declaration
the lines after it are for, and `vyrn` puts that place in front of rustc's message.

The library of TLS is Rust too. `build.rs` gives the names that every Rust library has, such as
`rust_eh_personality`, another last letter in it, so that a program can hold both.

`foreign::build` runs those commands. A native build links the objects with the host's own
into a new host, which the cache keeps, and `vyrn-x64` calls each function directly. For
`--clang`, `wasi_host_c` writes each call. `vyrn run` links the objects into a shared library
and calls it through `dlopen`, one call at a time.

For a WebAssembly module (`host` is `wasm`) the library's module answers steps that write such a module,
or none if JavaScript gives the functions. `join::joined` puts each into the program's own. The
library was linked for its place, after the program's data and its table (`join::place`, which
rounds up, so a changed program seldom links it again). So only the indices of functions, globals
and types change. It takes the program's memory, its stack pointer and its `malloc`. A call goes
through one small function, which turns 64-bit addresses into 32-bit ones.
The section `vyrn:foreign` then no longer names the library.

### A module as a library

`exports::of` writes a second root for an artifact with the target `library`. That module imports
what the entry exports and has one `extern fn __vyrn_export_k` of plain numbers for each function,
so the checks of a parameter's rules are those of any call. A record with a rule is read as a twin
without it, and making the record from the twin checks the rule. A result that is no number
goes to the caller through `vyrn_hand` of `std/runtime/foreign` before the function ends, and the
caller copies it from there.

`vyrn_x64::program::piece` writes the machine code of that module with no host and no address in
it: a head, the code, its data, and a table of the functions. It calls its host through jumps
behind its end, which the package writes. Each function takes the instance and one array of
words, so the package needs no rule of any system's calls. It answers 1 if the code gave up:
the host's `trap` and `proc_exit` call `give_up`, which puts the stack back to where the call
began. Memory stays as it was at that moment, and a `modify` parameter may have left a header of
module state that points to a freed block. So `rust-program.rs` starts a program with no mutable
module state again (`exports::keeps_state`), and one with such state is spent. There, `Fn_::begins`
writes a call of `vyrn_begin` between the checks of the parameters' rules and the call of the
function: a failure before it frees the copied arguments through the last function of the root, and
the value goes on.

`exports` of the module that declares the artifact's record gets the functions, the records and the code as the value
`ExportedLibrary`. `std/foreign/rust` writes the code as assembly text and adds `rust-program.rs`, a
small host: the memory, with room around it as in `program.h`, and the functions the code calls.

### Host waits

A host wait is an `intrinsic fn` whose `prelude::intrinsic_ops` row is
`Spec::HostWait`: `hostSleep` (`std/task`), `hostFetch` (`std/web/http-client.page`),
`hostSocket` (`std/sockets`), `hostTls` (`std/tls`), `hostProcess` (`std/process`) and `hostForeign` (`std/runtime/foreign-work`), each an import of `vyrn_wait`. Its call starts the operation, takes the host's id
and waits on it; the wake's payload is its result. `hostFetch` declares `net`,
so it is the floor's `net` carrier (`floor::declared_carriers`), as `hostSocket`
is the `socket` one and `hostProcess` the `process` one. `print`'s buffer is
written before the call and after each wake, so what was printed shows while the
program waits.

A request or a reply crosses the boundary as an `Array<UInt8>`, a list of fields: each its
byte length in decimal ASCII, `:`, then its bytes (`vyrn_cli::wire`,
`std/runtime/host-fields`). `hostFetch`, which only a page answers, takes a request as the method,
the URL, the header count, each header's name and value, and the body. A reply
is `ok`, the status, the header count, each header's name and value and the
body, or one of `badUrl`, `unreachable`, `untrusted` and `badResponse` alone.
Its headers are the Fetch standard's sort and combine, which a page's `fetch`
applies itself: names lower-case and sorted by bytes, the values of one name
joined by `, `, and `set-cookie` left out, which `std/web/http-client` hands out, a line for each. A header that is not UTF-8
makes the reply `badResponse`; a body is any bytes. `web/wasi-min.js` produces
these bytes, and the other hosts answer `unreachable`: outside a page `std/fetch`
runs `std/web/http-client`, HTTP/1.1 in Vyrn over `hostSocket` and `hostTls`.
`tests/all/fetch.rs` holds the two clients to one output.

A std module `<stem>.page.vyrn` is the page twin of `<stem>`, and `<stem>.native.vyrn`
its twin in a program that `vyrn build` writes for the machine: such a load reads the twin
wherever the program imports `std/<stem>` (`loader::TWINS`, `LoadOptions::runs`), and the
two export the same names. A load is for a page
where its root is the entry of a `browser` artifact, where `vyrn build --target
wasm` builds a root that is no artifact's entry, and in the playground.

`hostProcess`'s request is `run`, with a program, its folder, whether it shares
the standard streams, its arguments, its variables and its input, or `signal`.
The reply is `ok`, the exit code and both outputs; `notFound`, `denied` or
`failed` and why; or `interrupt` or `terminate`. One C source answers it on both
hosts, `process.c`, which `vyrn run` links too (`vyrn-cli/build.rs`). A job
starts before the import returns and is waited for on a thread, and a
cancellation runs what unblocks it (`vyrn_op_blocks`, `Abort::blocks`).

`hostSocket`'s request is an operation on the module's sockets: `lookup` a
host's addresses; `connect`, `listen` or `bind` an address, a host as digits and
a port, or a path and no port for a Unix socket; `accept`; `read`, `write` and
`finish` a connection; `answer` on one, which writes an answer and then reads the
next request within a time, or answers `late`; `enough`, after which a connection's
reads end as if the other side sent no more; `receive` and `send` datagrams; or
`close`. A socket is a number. A reply is `ok` and what the operation gives, or `error`, the word that
`std/sockets` reads as a `NetError`, and the system's sentence. `std/sockets` packs them
all, `std/web/server` stands on it and `std/web/http-messages` reads HTTP, so a host holds no
protocol: the embedded one is `vyrn-cli/src/sockets.rs`, the native one
`wasi_socket.c`.

No socket blocks. An operation runs as far as it can when it starts; one that has
to wait says for what, and the event loop waits for all of those at once
(`fetch::Net::wait`, `vyrn_op_wait`) and runs each again when its socket is ready
or its time came. A native program hears only of the sockets with news, so a silent
connection costs it nothing. On Linux (`epoll`) and macOS (`kqueue`) it names each
socket to the system once. On Windows 11 it does so too for the
sockets it reads (`ProcessSocketNotifications`). Every other wait there, and each one on
Windows 10, leaves one request with the driver of the system's sockets (AFD). Both
answer at a completion port.
The embedded host hands the whole list to `poll` each time. So a connection that waits costs no thread, a read waits beside
a write, and a cancelled read leaves its bytes for the next. While replies are
there, the loop polls once for each batch the last poll found and 16 replies more,
so a program that never waits holds up no socket. The native host keeps the lines of
`answer` for standard error until it polls, and writes them in one call. A name lookup alone
takes a thread, whose reply wakes the loop, through a socket of its own or the completion port.

`hostTls` turns bytes into bytes and touches no socket, so each of its operations
is done when it starts: a `step` takes what came off the wire and what the
program says, and answers what the other side said and what goes on the wire.
`std/tls` moves the bytes over `std/sockets`, so a wait is a socket's, and only a
program that reaches `std/tls` or `std/fetch` links rustls. `vyrn-cli/src/tls.rs`
and `wasi_tls.c` say which operations there are.

An operation that is cancelled when its reply is ready gives back what came: the
bytes to their connection or session and the connection to its listener
(`sockets::Undo`, `op.undo`).

`vyrn serve` and `vyrn dev` open the port before the program starts, for their
workers and rebuilds to share, and answer the operation `door` with it. A `read`
that ends in `request` begins a request: the host counts it, and answers 503
where a rebuild ends the program before it does.
`dev` also puts its front, the page's files and `/__reload`, before `handle`
(the operation `front`). `tests/all/serve.rs` runs its stream, WebSocket, wait
and trap tests on both hosts. Once a module listens, both hosts give a trapped
wake to `std/task`'s `taskTrapped` and run on.

`vyrn test` and `vyrn bench --check` compile the selected bodies into one
module, each an exported `__vyrn_body_<k>`, and run them in one instance, so
a body sees the module state the one before it wrote. A trap ends its body,
prints the `FAILED:` line, and the next body runs.

A `gen fn` runs inside the load. `vyrn-genwasm` compiles the generator's
module with a synthesized `main` that dispatches on its first argument, runs
it in wasmtime, and reads the result through the `vyrn_gen.result` import. A
module generator returns `Code`; an editor companion's `String` answer crosses
as one span of the call site's data. File reads
go through the loader's resolver and are recorded as the generator's inputs;
`lex`, `vyrnModule`, `vyrnType`, `moduleInterface`, `moduleCode` and `contractOf` cross as a host
encoding and a synthesized decoder. `syntaxParser` reads its grammar the same
way and answers with one span: the module `vyrn_syntax::parser` writes, by the
generator's module, or a report at the grammar's line and column. A generator
the engine declines is an error: "the installed generation engine declined it".

A `Code` value is a rope of spans (`gen::Rope`): concatenation is a node, not
a copy. Each span carries its author (`gen::Author`) and where its errors show
(`gen::Shown`). A quote desugars to one call (`ast::QUOTE`) holding every part
with its position and every hole; the loader stamps it with its module's key
after the parse, in the walk that stamps `panic`, so a quote's text is written
by the module that holds it. A `String`, number or
`Bool` in a hole is the call site's. A result reaches the loader as
`gen::Written`: the text, a span table sorted by offset, and the reports. A
report is a `Diag` span (`gen::Kind::Diag`) that writes no text; the loader
reads it as a diagnostic, and `render` skips it. The cache entry stores the
table and the reports inside the authenticated body, and `OriginMaps` reads
its regions from the table's `shown` column (`add_spans`). The loader refuses
an imported generator that does not return `Code` before it runs.

The link judges each import of a generated module by the span under its
`import` keyword (`loader::author_of`, the parser records the keyword's column
in `ImportDecl::col`): a `File` span as that module, a `CallSite` span as the
file that wrote the generator call. `admits` stays the one visibility rule. A
refusal there shows at the author's file and the line it wrote the `import`
keyword on, with a note naming the generated module and its generator call. A
name the call site wrote, a `CallSite` span, resolves in the importer without
an import (`call_site_wrote`); a name a quote spells resolves in the quote's
module.

## What each gate proves

`AGENTS.md` lists the commands and when to run them. This section says what
each one is evidence of. The tests live in `compiler/vyrn-cli/tests/`.

The output of programs:

- `fixtures.rs`: every example, run as compiled wasm in the embedded engine,
  prints its recorded `examples/expected/<name>.stdout`, `.stderr` and
  `.exit`. It proves the output has not moved since a person reviewed it.
- `route.rs`: every corpus program built natively prints the same bytes and
  exits with the same code as its wasm under the `wasmtime` CLI. It needs
  clang and the pinned tools.
- `wasmhash.rs`: the SHA-256 of every example's wasm against the manifest
  `compiler/vyrn-cli/tests/pins/wasm-sha256.tsv`. CI runs it on every platform with
  `VYRN_WASM_MANIFEST=check`, so output that depends on the host (a hash map's
  order, a platform `usize`, a path in the bytes) fails on the leg where it
  differs. `VYRN_WASM_MANIFEST=write` rewrites the manifest; read every moved
  row with `wasm2wat` before committing it.
- `reproducible.rs`: one source builds to one artifact in every process.
- `syntaxgate.rs`: `tests/pins/parse-diagnostics.tsv` holds what the parser says
  over every corpus root and 20 mutants of each, as a count and a hash per root.
  Every lex and parse row is named by the grammar and refused by some root.

The refusals:

- `refusals.rs`: one minimal program per ownership refusal in
  `tests/refusals/`, with its whole sentence and the pass that states it. A
  row runs twice, with and without the kernel (`VYRN_NO_KERNEL=1`), to
  attribute the sentence.
- `check.rs`: every `tests/check/<name>.vyrn` against `<name>.stderr`, the
  exact output of `vyrn check`. No `.stderr` means accepted. Add a test as the
  two files; `VYRN_PIN=write` writes the `.stderr`.
- `scripts/check-corpus.sh <tree> <out>` runs `vyrn check` over every `.vyrn`
  file in `examples`, `std`, `site` and the test directories, and writes each
  file's stdout, stderr and exit code. `diff -r` of main's output against the
  branch's is the refusal corpus: every refused program stays refused, on the
  same line, with the same sentence.
- `testsweep.rs`: every Vyrn program written inside a test's string literals,
  checked with and without the kernel. A program only the kernel refuses is a
  finding.
- `columns.rs`: every refusal the editor shows sits on a real token.

The core and the judgments, over the whole corpus. These are `#[ignore]`d and
run as their own gate:

- `kernel.rs`: every instance, initializer, `test`, `bench` and lambda frame
  lowers to the core and passes the linear judgment.
- `coredrive.rs`: the emitter takes every body of the corpus and of
  `tests/shapes/` from the core's rows. A shape is a small program for a case
  the examples miss; add one as a new file.
- `coretables.rs`: a census of the core's side tables; every `Rhs` names the
  type its node produces.
- `effects.rs`: the effect judgment agrees with the floor and the audience
  pass, or the disagreement is on the ratchet.
- `typed.rs`: every store into a place of a refinement type has a legal producer.
- `fnverdicts.rs`: each function's trap-free and kernel verdicts, against
  `tests/pins/fn-verdicts.tsv`.
- `given.rs`: every load that gives std bodies their stored rows, checked
  twice so the second gives what the first wrote a closed entry for, prints
  what the load that builds every body prints.
- `canon.rs`: how many relations and conditions of the corpus share an
  identity at each layer of `canon`, against `tests/pins/canon.tsv`.

Memory at run time:

- `residue.rs`: every corpus program under the free audit (`VYRN_LEAK_CHECK=1`)
  on both routes, against `compiler/vyrn-cli/tests/pins/residue-baseline.tsv`. The baseline
  only shrinks.
- `memory.rs`: a long-lived instance's memory after N calls equals its memory
  after 4N; selected shapes under the audit.

The size of the compiler. A census tiles a file into sections, each an anchor
item with its doc comment, so the counts add to the file's length. Each
section has a kind and a count of diagnostic sites, so a rule that leaves a
file moves both numbers. The pins are in `tests/pins/`:

| Test | Counts |
|---|---|
| `checker_census.rs` | `checker.rs` by section, and its rules (`checker-census.tsv`, `checker-rules.tsv`) |
| `emitter_census.rs` | `direct.rs` by section, and what each class reads (`emitter-census.tsv`, `emitter-reads.tsv`) |
| `frontend_census.rs` | `loader.rs`, `symbols.rs`, `project.rs`, `movecheck.rs` (`frontend-census.tsv`) |
| `parser_census.rs` | `parser.rs` and `lexer.rs` (`parser-census.tsv`) |
| `cli_census.rs` | the CLI crate, by kind and by command (`cli-census.tsv`, `cli-commands.tsv`) |
| `forms.rs` | every statement, expression and pattern form, declaration and keyword, priced in compiler lines (`forms.tsv`, `keywords.tsv`, `contextual.tsv`, `declarations.tsv`) |
| `surface.rs` | every `ast::Type` constructor and its cost (`surface.tsv`) |

A pin is data a gate writes. Rewrite it with `VYRN_PIN=write`, read every
line that moved, and commit it with the change that moved it. Never merge a
pin file by hand; `.gitattributes` marks them `merge=pin`.

The smaller gates: `lowered.rs` (the emitter's type at each expression equals
the lowering's), `traps.rs` (one home for trap wordings), `limits.rs` (each
resource limit refuses with a named cause), `std_suite.rs` (every `test` block
in `std/` runs), `vyrn doc --std --verify` (the API docs match `std/`), and
`fmt.rs` with `cargo fmt --check` (the formatter's re-lex invariant and the
Rust style).

### Jobs on worker instances

`std/parallel` builds a job in one span of memory, its image. It sets the
allocator's free lists and arena words aside, so every new block comes from
the end of the heap, and puts them back once the host has the bytes. The first
block is the root, which holds the closure or the result. `blockFor`,
`blockPut` and `blockMoved` (`prelude::Spec::Blocks`) make, fill and take a
block of any type. `blockMoved` runs the copy walk of the type in
`Dup::Moved`: it adds the distance the image moved to each owned address and
allocates nothing, so a type that copies also crosses. The import names are
`direct::PAR_HOST` and the exports `direct::PAR_EXPORTS`: `parRoom` makes the place for
a job's image, `parRun` runs it and says where the image of the result starts, and `parEnd`
says where that ends. The hosts are
`vyrn_cli::workers` and the `VYRN_PAR` part of `wasi_host.c`.

`beside` sends the image of a closure that never answers. `hostBeside` starts a
thread for it, outside the count of workers, and returns the program's end of a
channel: end 2k is the program's and 2k + 1 the thread's. A value sent is an image
that the host keeps as a finished job, so the receiver takes it as it takes a
result. `hostReceive` gives the job's id, 0 if nothing is there or the other end
is gone, and a number below -1 for a trap, whose text is then the image. The
release of a `Channel` calls `hostHangUp`.

A `parallel` loop is a `St::Loop` whose `lanes` names the turn, the counter, the
count and the most threads. `vyrn_lower::lanes` states a `Raises::Lane` row
before each access of an array the turns write, and the program is refused if
one is kept. A `Raises::Near` row bounds each read of another array; a kept one
refuses nothing. `lanes::outline` makes the loop a body of its own, and
`direct::turns` emits three functions for it: the loop, the one that shares the
turns out, and the job. The emitter writes these images part by part, because an
image holds only a run's own elements of a written array, and `std/parallel/turns` sends
them. The size word of an image's first block is 0xFFFFFFFF, which no block has,
so `parRun` tells it from one of a closure. A run that no worker finished runs in
the program, in its order among the runs, so the first trap is the loop's.

If a loop's function reaches no allocator, no host call and no function that
calls itself, its turns need no images. `Module::share` finds that out in the
finished module, with the most stack a turn takes, and `hostTurns` then runs the
turns on threads in the program's memory. A thread has an instance of its own,
whose globals are its own and whose stack lies below the program's. Natively that is a
copy of the instance's struct. Under `vyrn run` it is an instance on an engine
whose memories `lanes::Aimed` makes, which point at the program's. A trap is
written through the runtime's own bytes, so a thread that traps calls `hostHalt`
first, which lets one through at a time, and the host keeps the text of the
earliest turn. The host takes the images' way instead where the instance outlives a trap
and a turn may trap, because later turns' writes would stay.

`vyrn_lower::totals` finds the places that turns only update. A single integer
moves into an array of one element before the loop and back after it, so every
later step sees only arrays. If the rows of a total's array are all proved, it is
an ordinary written array. Otherwise its `lanes::Part` names the operator. The
thread that reached the loop updates the array itself, and each other thread
updates a slot on the program's heap that starts at the operator's neutral
value: 0, or all ones for `&`. The slots are joined to the array after
`hostTurns`, and so are the answers of worker images. A total that every update
joins one literal to (`Total::steady`) needs no slot.

`claim(xs, i)` of `std/gpu/kernels` (`Spec::Claims`) names an array whose elements a
turn stores with no `Raises::Lane` row. Its `lanes::Part` is `open` and has no
span, so such a loop runs in place or in order, never on worker images.

## Switches for diagnosis

| Variable | Effect |
|---|---|
| `VYRN_NO_KERNEL=1` | stands the kernel aside, to attribute a refusal |
| `VYRN_KERNEL_TRACE=1` | prints each release the placer adds or cannot place |
| `VYRN_THREADS=<n>` | types, walks, builds, places and emits bodies on `n` threads; `1` keeps a trace in body order. Without it, a process starts its threads once it has enough work (`par.rs`, `START_AT`) |
| `VYRN_SHUFFLE=<seed>` | permutes the order the checker's, the lowering's, the placer's and the emitter's threads take bodies in |
| `VYRN_LEAK_CHECK=1` | builds with the free audit |
| `VYRN_FUEL=<file>` | meters `vyrn run` and appends the fuel `_start` spent, tab-separated from the program's name |
| `VYRN_WASM_NAMES=1` | writes function names into the module |
| `VYRN_GENWASM_TRACE=1` | prints the generation engine's phase timings |
| `VYRN_TYPED_DUMP=<file>:<fn>` | prints one body's judged stores (`typed.rs`) |
| `VYRN_EFFECTS_DUMP=<file>:<fn>` | prints one function's effects and callees (`effects.rs`) |
| `VYRN_PIN=write` | rewrites the census pins |
| `VYRN_WASM_MANIFEST=check` or `write` | compares or rewrites the wasm manifest |
| `VYRN_BLESS=1` | re-blesses the `emit-lowered` snapshots |

`vyrn check --profile` and `VYRN_BUILD_PROFILE=1` print where a load or a run
spent its time, per phase (`prof.rs`). `--profile` before `run`'s or `test`'s
file measures the guest: `vyrn_lower::profile` is the one model of a measured
run, and its `METRICS` the one list of what a run can measure. The counting
module fills it from the call paths (`paths.rs`) and the site table
(`std/runtime` `auditBirth`); `--profile=time` fills it from samples of the
plain module's stack (`sampler.rs`), which epoch interruption takes. The
reports, `vyrn profile`, the exports and the editor read the model alone.

`vyrn why --cost` prints `insight::facts` (`insight.rs`): per line, the rows of
the decided core that allocate, copy, grow a container or keep a check. A
callee outside the root file counts at the calling line through
`World::allocates`, the effect judgment's `alloc`. A kept check carries its
reason in `Check::why`, written beside the verdict by `elide::Walk::why` from
the first goal that failed and the origin of its names (`elide::Origin`); it
calls the prover no more often.

`verdict::table` (`verdict.rs`) gives each function of the root file its
trap-free and kernel verdicts for the same report. It walks the decided bodies
the root's functions reach by direct calls and declared releases: a frame's
own cause is its first explicit trap call, kept check row, call through a
function value, extern call or call into a row with no body. The distance in
calls to the nearest own cause is solved by `fixpoint::solve`, so a cycle with
no cause is trap-free (the greatest fixpoint). It cannot join the effect
judgment's walk, which runs before `check::state` adds the rows. The kernel
rules read the effect set the judgment kept (`World::state_use`), the call
graph's components (`fixpoint::components`), callees first, and the loop form
`elide::counter_loop`, beside the `elide::bound_test` it starts from. A
kernel's `verdict::Form` joins its own types' forms with its callees'.
`tests/all/fnverdicts.rs` pins both verdicts of every function of the corpus.

`verdict::erased` judges every row a call for its effect (`St::Do`) enters, in
the bodies `World` serves, by the kernel's walk with the kernel's types
replaced by `read` parameters (`verdict::Rules`). The emitter takes the table
once, after the checks phase, and emits nothing for a row
`verdict::Erased::erases` names, nor reads it for a first read. `vyrn why
--cost` prints a call into a function with a result clause that stays
(`insight::Kind::Stays`), with the rule `Erased::stays` names.

`vyrn why --provenance` prints `provenance::table`: per function of the root
file that returns an array, the class of the backward map from the result's
positions to each array parameter's, read from the same bodies as `--cost`.
`provenance::of` interprets one body abstractly: per array it keeps each
parameter's monotonicity, last and first index pushed, and for an in-place
store the one duplicated position and the names that hold the content it
displaced. A builtin's effect on positions is its `ShapeMap`
(`prelude::shape_map`). A loop
whose head test is its only exit, whose counter steps by one, and which
pushes one element of a parameter at the counter every turn covers the
parameter from the counter's start to the bound. `tests/all/provenance.rs` pins
the classes of the functions the analytic report classified by hand.

## Relation identity

`canon.rs` decides when two relations a fact names are one: a predicate, a
key lambda, a loop-free function, or a condition. No compiler pass
reads it; `tests/all/canon.rs` is its census. It reads the decided bodies.
`Table::relation` replaces each name of a body by the tree of its value,
numbers the parameters by position and names a capture by its spelling; an
`if` with a branch that returns runs the rest of the body under each branch.
A loop, a `match`, a store outside a local or a call for its effect leaves
the body without a tree. `Table::conditions` keeps the names the reader bound
as leaves. Every node lives hash-consed in one `Table` per program, so an
identity is an `Id`, and `Table::key` spells it across programs.

Each layer is a rewrite that keeps the value and the traps on every input:

- Layer 0, `Level::Syntax`: the tree, with the operands of `==` and `!=` in
  key order. The core already writes `a && b` as `if a { b } else { false }`.
- Layer 1, `Level::Boolean`: `!`, an `if` at a Bool position and `==` between
  Bools are structure; every other Bool is an atom, `a != b` as `!(a == b)`.
  The structure becomes two reduced ordered decision diagrams, answers true
  and answers false, over atoms ordered by key. An atom with an element that
  may trap (an index, a key, a division, a remainder, a shift by a
  non-literal, a call `verdict::TrapFree` does not clear) answers only where
  a definedness variable per element holds.
- Layer 2, `Level::Atoms`: an integer comparison compares linear forms
  modulo `2^w` over opaque terms; an equality moves every term to one side,
  an order comparison flips to `<` and steps a constant. A `String` comparison
  flips and negates, a float one only flips. An integer key body is its
  linear form.

Past `BUDGET` (16 atoms, 1,024 nodes) a Boolean structure degrades in steps:
trap-free conjuncts over disjoint atoms are decided apart, then sifting
looks for a variable order within budget, then each part that fits is
decided and the rest stays syntax (`Step`).

## Where a change goes

- A new surface form: a desugar in the parser, or a lowering in `core::build`.
  The kernel and the emitter learn nothing new if the form lowers into
  existing statements.
- A new ownership rule: `kernel.rs`, with a program in `tests/refusals/` and a
  row in `refusals.rs`. The checker states no ownership rule.
- A new refusal or acceptance test: a program in `tests/check/` and its
  `.stderr`, never a program in a Rust string.
- A new builtin: one `prelude::Builtin` row, with its contract (a capability
  per parameter), method spelling, `Spec`, effect, route and editor text;
  its shape map, as a clause on its `intrinsic fn` declaration in its type's home; its operand count (`takes`) and, when no `sig` types it, its
  operand and result types (`typed`); `fresh` when the result shares no
  storage with an operand. A row whose typing needs a receiver's kind or a
  name keeps one arm in the checker. Its body is in `std/runtime` when it can
  be Vyrn, otherwise a lowering in `direct.rs`.
  A seeded row's body is the builtin's meaning: where it disagrees with the
  lowering, one of them is wrong for every program.
- A change to std: `vyrn check std/<module>.vyrn` and the corpus gates judge
  it. A program that imports the module reads only its interface and stored
  rows, so check the std file before calling a std run-time oddity a
  miscompile: the check may refuse the line.
- A walk keyed by a name: a match arm's binder shadows a parameter of the
  same spelling, so key by the binding. Name-keyed lookups were the most
  common cause of false proofs in the prover. A record fact that some literal
  breaks is no type invariant: it follows the value.
- A new trap wording: `vyrn_frontend::trap`, and nowhere else.
- A new effect: the builtin row's `effect`, or `effects::RUNTIME_ATOMS` for a
  runtime function, then the floor's table.
- A change to emitted bytes: rewrite the wasm manifest and explain every
  moved row.
