# Tooling

This page describes the `vyrn` command, the editor support, packages, the
playground and the site build. `vyrn` with no arguments prints the usage screen
and exits 2; `vyrn --version` (or `-V`) prints `vyrn <version>`.

## The file argument

Most commands take an optional `file.vyrn`. Without one, `vyrn` uses the
`"main"` of the nearest `vyrn.json` above the working directory, or exits 2.

Two flags apply to every command that loads a program:

- `--offline` (or `VYRN_OFFLINE=1`): never touch the network. A remote import
  that is not in the lock or the cache is an error.
- `--deny-warnings` (or `VYRN_DENY_WARNINGS=1`): any load warning fails the
  command. Without it, warnings go to stderr and change no exit code and no
  byte of the program's output.

## How a program runs

Every command that executes Vyrn code compiles it to one wasm module first.
`run`, `test`, `bench --check`, `serve` and `dev` run that module in an embedded
wasmtime (Cranelift) with a 32 MiB stack. `build` without `--target wasm` hands
the same module to wabt's `wasm2c` and compiles the C with clang; the binary
runs on the thread's own stack. There is no interpreter. Each host hands a
stack overflow to the module, which traps `call stack exhausted`.

A module that waits imports `vyrn_wait.sleep(ms) -> id`,
`vyrn_wait.cancel(id)` and `vyrn_wait.done(task, status, result)`, and exports
`__vyrn_wake(id, status, payload)`. A cancelled operation is never delivered.
A host that calls a waiting export names the task it starts: the wasm function
takes the host's id for it before the declared parameters and returns nothing.
When the task ends, the module calls `done` once with that id: status 0 and
the result as one `i64`, or 1 when it was cancelled. An `i32`-sized result is
zero-extended, a float crosses by its bits, and a `String` crosses as its
address, which the host reads and then frees with `__vyrn_free`. `vyrn:exports`
names the result's type and flags the export as waiting. A native binary only
runs `_start`, so it starts no such task. Each host runs the event loop after
`_start`, and after each export call that waits: it delivers the earliest
pending timer, ties by id, as it comes due, until none is pending. The embedded
wasmtime, the native host and `web/wasi-min.js` share this rule. The shim arms one
`setTimeout` per timer, so a timer one task sets while another waits fires at its
own deadline.

A page's module that sends requests also imports `vyrn_wait.fetch(request, length) -> id`.
The host copies the packed request ([compiler.md](compiler.md), Host waits),
sends it, and wakes the id with the address of the packed reply, a String it
wrote with the module's `__vyrn_malloc`, which the module owns. A cancelled
request is aborted. Outside a page `std/fetch` is `std/web/http-client`, HTTP/1.1 in
Vyrn over the operations of `std/sockets` and `std/tls`; `vyrn build --target wasm`
builds that form for an artifact whose target is `wasi`. A native binary links
sockets (`wasi_socket.c`) only when it imports `vyrn_wait.socket`, and TLS
(`wasi_tls.c`) only when it imports `vyrn_wait.tls`. The embedded wasmtime and
the native host both speak `https://` through rustls with the `ring`
provider and trust the Mozilla roots of `webpki-root-certs` alone: the embedded
wasmtime through the crate, a native binary through rustls-ffi's static
library, which `vyrn` carries. On Windows that binary links the static C
runtime, as every native binary does. No switch turns certificate verification
off. A native build also trusts the PEM root that `VYRN_TEST_TLS_ROOT` names and
says so on stderr; `tests/all/fetch.rs` uses it for its own server. The shim sends each request with the page's `fetch` and
aborts it with an `AbortController`, so a page reads only what CORS lets it.

A module that uses `std/parallel` imports `vyrn_par.hostWorkers() -> n`,
`hostStart(at, end) -> id`, `hostJoin(id) -> size` and `hostTake(id, at) -> from`,
and exports `parRoom(size) -> at`, `parRun(at, by) -> start` and `parEnd() -> end`. A worker is a
thread with an instance of the module. The host copies the bytes from `at` to
`end` to where the worker's `parRoom` says, and calls `parRun` with the
distance they moved. The answer is where the result starts, and `parEnd`, called
next, says where it ends. `hostJoin` answers -1 for a job that trapped or that
no worker took, and the program runs that job itself. A program with a
`parallel` loop also imports `hostTurns(block, n, jobs, room, own) -> done` and `hostHalt() -> 0`,
and exports `__vyrn_turns(block, from, to)`, which runs those turns of the loop in `block`.
A host without threads answers 0 to `hostTurns`, and the loop runs in order.
A program that calls `beside` also imports `hostBeside(at, end) -> channel`, `hostLine() -> channel`,
`hostSend(channel, at, end) -> sent`, `hostReceive(channel, wait) -> id` and `hostHangUp(channel) -> 0`.
A host without threads answers 0 to `hostBeside`. `vyrn run`, `serve`,
`test` and a native binary start up to `VYRN_WORKERS` threads, by default as
many as the machine runs at once. A run that counts (`--profile`, `VYRN_FUEL`)
starts none, and neither do the shim and a generator, which answer 1 worker.
`wasmtime run` lacks these imports and refuses such a module.

A program that uses `std/gpu` calls std's C library `gpu` (compiler.md, "A kernel
called from a program"). `vyrn run`, which holds that library and needs no clang for it,
and a native binary run the kernel through the machine's Vulkan driver, on a discrete GPU
first. A module of `vyrn build --target wasm` and a page call no C, so `Gpu.open()` is
`None` there. `VYRN_GPU=off` uses none, and `VYRN_GPU=<part of a name>`
picks the devices with that name, a software one included. `VYRN_GPU_LOG=1`
prints a line per kernel on stderr: the device, whether it ran, and the bytes
it copied to the device and back, and a line per array copied by itself, from another
GPU too. A group prints a line for each GPU with the lanes it ran. The
first is the kernel `Gpu.open()` tries.

The clock is logical. `sleep(ms)` is due `ms` after the deadline of the wake
the program runs in: 0 at the start, and in `serve`, `dev` and a page's call
of an export the time the host began the call. A host waits out real time
before it delivers a timer, but the time the program computes never moves a
later deadline: a loop of work and `sleep(Duration.millis(10))` keeps its rate, and wakes at
once when it falls behind. So the order of wakes is `vyrn test`'s on every
host and machine. A reply is delivered when it arrives, and now becomes its
arrival. `vyrn test` delivers every pending reply, in start order, before the
next timer, so a request takes no time there.

A `gen fn` generator also runs as compiled wasm, in the same embedded engine,
while the program loads.

## Commands

### `vyrn run [file] [args...]`

Compiles the file and runs it. Arguments after the file reach the program's
`args()`. The process exits with `main`'s return value once every task has
ended; a trap prints one `error: ...` line on stderr and exits 1.

`vyrn run --profile [file] [args...]` and `vyrn run --profile=time [file]
[args...]` also measure the run: see [`vyrn profile`](#vyrn-profile-file). The
flag counts only before the file, so a program can take its own `--profile`.
`VYRN_FUEL=<file>` appends the fuel `_start` spent to a file.
`VYRN_BUILD_PROFILE=1` prints the time of each compile phase.

### `vyrn profile [file]`

Answers questions about the last measured run of a file, without running it
again. Two flags of `run`, `test`, `serve` and `dev` make the measurement and
save it; `run` and `test` also print its report to stderr:

- `--profile` counts, on an audited build with counters (`docs/memory.md`):
  the wasm operations, the calls, and the heap blocks and bytes made, per call
  path. A program that reads the same input gives the same counts on every
  machine, so two runs compare without noise.
- `--profile=time` samples the wall time of the module a plain run executes,
  once a millisecond. Time in a host call, such as a read of a file or a write
  to a socket, is the row `(host)` under the function that made the call. Time
  in which every task waits, as at an awaited `sleep`, is in no row. A sample
  lands at a function's entry or a loop's head, so its line stands for the
  code that led there.

```
$ vyrn run --profile examples/knucleotide.vyrn < examples/knucleotide.stdin
run: 13,529,618 operations; 227,296 calls; 1,141 blocks; 1,403,376 bytes; 1,141 freed; peak live bytes 337,960; live blocks at exit 0

operations   self  with callees          calls  blocks  bytes  function
 2,683,899  19.8%    12,240,349  90.5%       7       0      0  countKmers
 2,553,516  18.9%     4,022,928  29.7%  34,986       0      0  runtime$mapFindI64
...

    bytes  blocks  freed  line
1,331,584     153    153  examples/knucleotide.vyrn:60  countKmers  `tally(..)` may allocate when it outgrows its capacity
...

operations          call tree
13,529,618  100.0%  _start
13,529,443  100.0%    main
10,080,468   74.5%      countOf
10,075,362   74.5%        countKmers
...
```

`self` is what a function's own body did, and `with callees` adds what it
called. The tree leaves out the paths under one percent. A recursive call
counts at the function's first place on the path, so recursion adds no depth.
Under `vyrn test`, each test is a root of the tree under its name, and a test
that fails is still measured. A program that traps is measured up to the trap. A measured
run starts no `std/parallel` workers: each job runs on the calling thread, so its work
is in the tree.

A server's profile is on disk while it answers, under `vyrn serve`, `vyrn dev`
and `vyrn run`, so `vyrn profile` in another terminal reports every request so
far:

```
$ vyrn serve --profile=time app.vyrn
serving app.vyrn on http://localhost:8080
profiling: `vyrn profile app.vyrn` answers while this runs
```

Its `run` line counts the `requests`. One that a client sent before the answer
to its last is not counted. The server is `std/web/server` and runs in the program, so its
functions and those of `std/web/http-messages` are rows beside `handle`. The time in which
the server waits for a request is in no row. A row under `live` that grows with
the requests is a leak. The server saves when it next waits, and rests 19 times
as long as a save took before the next, so a report can miss the last few
milliseconds. Each `vyrn dev` build starts a new profile, and `vyrn dev`
measures the server only, not the client in the browser. A profile measures one
instance, so `--workers` is refused beside it. On a request of 2.2 ms, sampling
adds 0.1 ms and counting 2.7 ms (medians of 1,000 requests, best of 3 on 4
cores).

| Question | Command |
|---|---|
| The report again | `vyrn profile app.vyrn` |
| Ranked by another metric | `--by bytes`; a wrong name lists the ones the run has |
| One function: callers, callees, lines | `--function countKmers` |
| More or fewer rows | `--rows 30` |
| All of it, for a script or an agent | `--json` |
| What changed since an earlier run | `--compare before.json`, a file `--json` wrote |
| A flame graph | `-o app.cpuprofile` (time) or `-o app.heapprofile` (bytes), which VS Code and Chrome's DevTools open |

The JSON lists its `metrics`, each with its unit and what it means; then
`functions`, `paths` (each a function, the path that called it and its own
values) and `lines`. A value that is absent is 0.

A count and a time of the same source, imports and arguments share one saved
run, so one `vyrn profile` answers both. When the source changed since, the
command says so on stderr and answers from the old run. Runs are saved one
file per root under `~/.vyrn/cache/profile` (`VYRN_PROFILE_DIR` overrides).
`vyrn why --cost` and the editor read the same file.

The operations are counted as wasmtime's fuel meter counts them, less the
instrument's own, so they equal the fuel of a plain run. `memory.copy` and
`memory.fill` cost one operation per byte, as in the meter. Counting costs
time per call: `binarytrees` at order 18, with 341 million calls, takes 3.9
times as long as a plain run, and `nbody` at eight million steps 1.4 times.
Sampling them takes 1.0 and 1.15 times (best of 3 on 4 cores). `VYRN_PROFILE=1`
builds the counting module for any command that emits wasm, such as
`vyrn build --target wasm`.

A native binary has no instrument of its own. Its counts are those of
`--profile`, because it is the same module. Its time is not quite that of
`--profile=time`: clang optimizes the module again, so of five benchmarks two
kept their hottest function and `binarytrees` spent 37% in `malloc`, not 11%. To
sample the binary itself, such as a native server under load, build it with
Vyrn's names and give it to the system's profiler, such as `perf`, VTune or
Instruments:

```
$ VYRN_WASM_NAMES=1 VYRN_DEBUG_SYMBOLS=1 vyrn build app.vyrn
$ perf record --call-graph dwarf ./app && perf report
```

A function `f` is `w2c_prog_f` there. Without `VYRN_DEBUG_SYMBOLS`, clang's
inlining hides most functions in `_start`.

### `vyrn repl`

Reads an entry, runs it and shows the value of its last expression, until
`:quit` or Ctrl-D. An entry is any number of declarations and statements.

```console
$ vyrn repl
1> let mut names = ["Ada", "Alan"]
2> names.push("Grace")
3> names.map(n -> n.byteLength)
[3, 4, 5]
4> it[2]
5
```

A `let` stays for the entries after it, and `it` is the last value shown. A
declaration replaces the one of its name, and the functions that call it call
the new one; the entry is refused where one of them no longer fits. If a type
or a protocol changes, the variables that hold one are forgotten, and the entry
names them. An import is relative to the working directory.

An entry continues on the next line while a bracket, a block or a `"""` string is
open. An empty line ends it. A line that starts with `:` is a command, which its
first letters also name:

- `:type expression`: the type of an expression, which does not run.
- `:list`: the declarations and the statements that ran, as a program.
- `:variables`: each variable and its type.
- `:load file.vyrn`: enters a file's declarations and statements, without its
  `main`.
- `:save file.vyrn`: writes what `:list` shows.
- `:reset`: forgets everything.
- `:help`: this list.
- `:quit`: leaves.

An entry runs with the access `vyrn run` gives a program. A refused entry runs
nothing. An entry that fails, or that Ctrl-C stops, keeps what it wrote before
that. Tab completes a name, and the arrow keys find earlier entries, which
`~/.vyrn/repl-history` keeps.

If standard input is not a terminal, there is no prompt, and the exit code is 1
if an entry was refused or failed.

A variable is module state, so what module state cannot hold is refused: a task
or a stream lives inside one entry. A `let` with a pattern is refused. An array
literal with no written type makes an array that grows.

### `vyrn debug`

Runs a program under a debugger that an editor drives, over the
[Debug Adapter Protocol](https://microsoft.github.io/debug-adapter-protocol/)
on standard input and output. The VS Code extension starts it; another editor
names `vyrn debug` as the adapter's command. The launch request takes:

- `program`: the root file. If absent, the `main` of the project's `vyrn.json`.
- `args`: the program's arguments. A file that declares `handle` serves, and
  takes `--port` here.
- `cwd`: the directory to run in.
- `stopOnEntry`: whether to stop at the first line of `main`.

It answers breakpoints, also with a condition or a log message, a step in, over
and out, pause, the call stack, variables and watches. A breakpoint on a line
with no code moves to the next line that has some. One in a function the
program never calls stays unverified, because the module does not hold that
function. A step enters the program's own files and passes over std. A step
over `await` stops at the line after it, once the task runs on. The program
also stops where it fails, such as at an index out of bounds; the editor can
turn that off.

A condition, a log message's `{..}` and a watch read names, fields, elements
and operators. They call no function, so they change nothing.

A value shows as the program would write it. A variable that was moved out or
released is not listed. A field moved out of a record is still shown with the
record, as `<unreadable>` or with what its storage holds now.

The program is compiled as for `vyrn run`, except that `print` writes at once,
each check calls its failure on its own line, and no two variables share a
place. It writes the same output and exits with the same code, but runs slower,
so measure with [`vyrn profile`](#vyrn-profile-file). The program's standard
input is empty, because the editor's requests arrive there. The debugger does
not run `test` blocks, native binaries or the browser client.

### `vyrn check [file] [--json]`

Loads the program, runs every generator, type-checks, move-checks and judges
it, and prints `ok`. It also runs the instantiation bound, so a `check` that
passes predicts that `build` terminates. `run` refuses what `check` refuses,
with the same sentence.

A file in another language is checked by the module that reads it: the one its
`languages` entry in `vyrn.json` names, or `std/generator/grammar` for a `.syntax` file.
`vyrn check orders.calc` prints what the editor shows on `orders.calc`. Any other
command that takes a program refuses such a file.

Diagnostics print as `file:line:col: message`; `col` is 0 when a stage knows
only the line. Once a file parses, every type and ownership error across all
functions is reported. The parser recovers per declaration and per statement,
and while any parse error exists the later passes are skipped.
[refusals.md](refusals.md) lists every rule a diagnostic can state.
In the editor a diagnostic's code is the name of its rule there.

`--json` prints every diagnostic as one JSON array on stdout instead, for a
script or an agent. The array is `[]` for a program with none, and the exit
code is the same as without the flag. An object has these fields:

| Field | Value |
|---|---|
| `file`, `line`, `col`, `endCol` | where, counted from 1; `col` is 0 when a stage knows only the line, and `endCol` is 0 for a single character |
| `severity` | `"error"` or `"warning"` |
| `rule` | the name of its rule in refusals.md, or `null` |
| `message` | the printed text, without its `fix:` lines |
| `fixes` | the text of each `fix:` line, because an error may have several ways out; `[]` for none |
| `note` | the printed note, or `null` |
| `edits` | the edits `vyrn fix` would apply, each `{"line", "col", "delete", "insert"}`: at that place, delete that many characters and insert the text |

A mistake before the check, such as a file that does not exist, prints to
stderr and no array.

`vyrn check --profile` reports the generation phases alone. It needs a cold
generator cache to mean anything.

### `vyrn fix [file]`

Applies the `.copy()` that a diagnostic carries as a `Fix`, at the line and
column the diagnostic gives, in the file given. A `consume p.f` that a hole
refuses becomes `p.f.copy()`: the fix deletes the keyword and inserts the call,
because `consume p.f.copy()` is refused. Every other fix on the menu
(`consume`, `for x in consume xs`) changes an API or a caller's contract, so
`fix` refuses it. A diagnostic with no `Fix` is reported, so is one in an
imported file. A round is kept only if the diagnostic count falls.

### `vyrn build [file] [-o out] [--target wasm] [--quick] [--clang]`

With `--target wasm` (or `wasm32-wasi`), writes the module (default
`<stem>.wasm`). It needs no LLVM, clang or sysroot.

A kernel of `Float32` gives the CPU's bits, NaN payloads aside, and runs only where the
driver promises to keep subnormals, to round to nearest even and to keep signed zeros,
infinities and NaN. NVIDIA's 610.88 does not promise the first.
`--set std/gpu/spirv.nativeFloat=true` runs the kernel there too, and then a result may
differ from the CPU's where a subnormal takes part. It is a build setting, because
whether results must match is the program's property.

With no `--target`, writes a native executable (default `<stem>`, `<stem>.exe` on
Windows). `vyrn-x64` writes the finished program: its machine code, behind a host that
`vyrn` carries ready-made. That needs no clang, no `wasm2c` and no linker, also for a
program that speaks TLS or uses `std/gpu`. It works on Linux, macOS and Windows, each with
an x86-64 or an ARM processor (AArch64). An address in a native program has 64 bits, and
one in a wasm module has 32. The module stays beside the output as `<out>.wasm`.

Clang compiles the program in these cases:

- `--clang` asks for it.
- The program is for a processor other than the default one (`--native-target`), or has
  debug symbols (`VYRN_DEBUG_SYMBOLS=1`).
- The program uses something that `vyrn-x64` does not know yet, or the machine is another
  one. The build then says why.

If a project has libraries of its own in another language, clang links them with the host,
or `cc` if the machine has no clang. The program's own code comes from `vyrn-x64` even then,
and that link is kept for the next build.

With `--quick`, every runtime check stays, so no time goes into proving that one can go.
The build takes less time, and the program runs a little slower. Theorems and contracts
are proved or refused as in every build.

Clang gets the same module through `wasm2c`, with the C WASI host
(`compiler/vyrn-codegen/src/wasi_host.c`) and wabt's `wasm-rt`. A repeat build compiles
only what changed. The precompiled header, the
runtime objects and each program's objects come from `~/.vyrn/cache/native`.
A module built before only links. A module of 128 KiB or more compiles in
parts, in parallel, and an edit compiles only the parts whose C it changes. A
longer string or an added function moves addresses and function numbers, so
it changes most parts.

Every build by clang passes `-O2 -ffp-contract=off`: contraction into FMA would
change float bits. On macOS it also passes `-mmacosx-version-min` with
`MACOS_MIN` from `vyrn-cli/build.rs`, the minimum rustls-ffi's library is
built for too, so the link mixes no newer objects. The microarchitecture comes from a curated set, never a
pass-through `-march`:

| Value | Meaning |
|-------|---------|
| `v1` | `x86-64` baseline, SSE2 only |
| `v2` | `x86-64-v2` (the default) |
| `v3`, `v4` | `x86-64-v3`, `x86-64-v4` |
| `native` | the build machine |

The first of these wins: `--native-target`, `VYRN_NATIVE_TARGET`, the
manifest's `"nativeTarget"`, the default. The setting is inert off x86-64.
`VYRN_DEBUG_SYMBOLS=1` adds `-g`.

`--wasm-opt`, before or after the command, rewrites the module with
Binaryen's `wasm-opt -O3` before it is written as the output or handed to
`wasm2c`. It applies to `build` on both targets, to `bench` and to the client
`dev` builds. Without the flag the module is the emitter's, byte for byte.

Tool discovery: clang through `$CLANG`, then `PATH`, then
`C:\Program Files\LLVM\bin\clang.exe`. `wasm2c`, simde and `wasm-opt`
through `$VYRN_WASM2C`, `$VYRN_SIMDE` and `$VYRN_WASM_OPT`, then the
`vyrn.lock` pin, then a `tools/` walk from the source and from the compiler.

### `vyrn test [file|dir ...] [--name <substring>] [...]`

Runs `test "name" { ... }` blocks and exits 1 if any failed. One file runs in this
process, its tests in declaration order in one instance, so a test sees the module
state the one before it left. A file with no tests, or none that `--name` selects,
prints `no tests` and exits 0. Timers wake in the order every host gives them without
waiting out their deadlines, so a test that sleeps an hour ends at once. `assert` and
`assertEq` are legal only inside a test body. The root's test blocks are type-checked
with the program and stripped from `run` and `build`; an imported module's are neither
parsed nor checked. Every check at run time stays, also the ones a build proves away:
a test is over sooner than such a proof. Under `--profile` the tests run as a build
ships them.

With no file, inside a project, it runs every module under the manifest's directory
that declares a test; with a directory, every one under that. Each file runs in a
process of its own, `--jobs` at a time, by default as many as the machine has cores. The
largest start first, and each file's output prints whole, under a line naming it, in the
order of the paths. The last line is `N modules, F failed`. It skips a directory that
holds its own `vyrn.json` or `Cargo.toml`, a hidden directory, and `target`, `vendor` and
`node_modules`. It exits 1 if any module fails to check or any test fails.

Files share no module state, but they share the machine. Two files that open the same port
or write the same path meet when they run at once: ask for port 0, write under a name of
the file's own, or pass `--jobs 1`.

- `--name <substring>`: runs the tests whose name holds it. Hooks always run.
- `--bail <N>`: starts no test after N failures.
- `--timeout <ms>`: fails a run that takes longer in real time, where the test's
  `@Timeout` sets no other limit. Without either, a test has no limit. A run under
  `--profile` has none, because measuring slows it.
- `--shuffle`: runs each file's tests in another order every time and prints the seed;
  `--seed <N>` repeats an order. A test that fails only then depends on another. The seed
  also chooses the values of a test that asks for some.
- `--fuzz <seconds>`: goes on for this long with each test that asks for values, below.
- `--shard <i/n>`: runs the i-th of n equal parts of the files, one part for each CI job.
- `--reporter <name[=file]>`: how the run is told. `list` (the default) prints a line for
  each test, `failures` only the failed ones and `dots` a character for each. `json`,
  `junit`, `github` (annotations on a pull request) and `lcov` write one document over every
  file, to the file or to standard output. Give it again for a second document:
  `--reporter dots --reporter junit=out.xml`.
- `--coverage`: prints the percent of the functions and lines the tests ran, per file, and
  the lines they did not. `--reporter lcov=lcov.info` writes the same for an editor or a
  coverage service. A run over a directory adds the modules no test loads, at 0.
- `--min-coverage <percent>`: prints the coverage and exits 1 where fewer lines ran.
- `--update`: keeps the text of each snapshot that differs and removes the snapshots
  no test reads.

A mark on a test, such as `@Skip`, `@Retry` or a hook, comes from
[`std/test`](api/std/test.md). A marked block states its plan in an instance of its own
before the tests run. A hook that fails fails the test it ran for, and its message names
the hook; after a failed `@BeforeAll` no test runs. `@Skip`, `@SkipIf`, `@Todo` and
`@Timeout` work on a hook as on a test, and any other mark on one is refused. `@AfterEach` and `@AfterAll` run
whatever failed before them.

[`mock(f, with)`](api/std/test.md#mock) puts `with` in place of the function `f` until the
test ends, for every caller, and `calls(f)` is the arguments of each call of `f` since the
test began. `f` may be a function of any module, std's and the host's too, or a method.

A test that calls [`anyValue`](api/std/test/values.md) or a function beside it asks for
values. It runs 100 times, or as often as `@Cases` says, with different values, small ones
first. Each run starts from the memory the test before it left, hooks included, and prints
nothing. If a run fails, the search for the smallest values goes on for at most 3,000 runs
or 10 seconds, and takes only a failure at the same place for the same one: the line the
message names. The report shows those values and what the test printed with them. A run
whose values meet no rule, or that `assume` leaves out, does not count, and a test fails if
ten times as many are left out as it asks for.

In half of the runs 2 of 3 numbers are ones that code often forgets, and in the others 1 of
6: an end of the type or of its `where` range, 1 or -1, a power of two, a number in a file
of the project that the test uses, or one beside any of these. Such a number can also go
together with an earlier one of the run: an equal one, or one whose sum with it is one too
large. Floats take `NaN`, the infinities, -0.0, the largest and the smallest ones, those of
`Float32`, and the floats in those files. Arrays and texts are empty or as long as they may
be at times, or have a length beside 16, 32, 64, 128, 256 or 1024, and texts take zero bytes
and the first and last character of each length in UTF-8. A longer array never comes, and a
number that the code computes only while it runs comes only with `--fuzz`. The values
depend on the test's name, the seed and those files.

`--fuzz` keeps the cases that ran a new line of the project's own code, or ran one far more
often, and makes the next ones from them. Half of the changes choose a value anew, which can
be one that code often forgets. It also sees both sides of each comparison of two numbers or
two texts in the project's own code, the first two texts that a call there reads, and the text
that `has`, `get` or another call looks for in a map. A later case changes the one side to the
other: where a value is equal to it, or at any one place by as much as the sides differ. So it
gets past `code == checksum(text)`, whose answer stands in no file, and two such values get
smaller together. It sees the last few pairs of a comparison, the first 64 bytes of a text, and
nothing that std compares. A run that takes over 5 seconds fails, where no
other limit is set. A failing case is written to `cases/<test file>.txt` beside the test
file, and every `vyrn test` runs the cases there first. Such a case is the list of choices
the values were made from, so it stands for other values once the type or the generator
changes; the line above it says which values it stood for.

[`assertSnapshot`](api/std/test/snapshot.md) compares a text with the file
`snapshots/<test file>/<name>` beside the test file. A run writes a file that is missing,
fails on one that differs and shows the lines that changed. Where the variable `CI` is
set, a missing file fails too. A snapshot no test read is named only after a run in which
every test of the file ran and passed. The files must be under the working directory.

[`std/test/views`](api/std/test/views.md) tests a view with no browser. `showView(view)` renders a
function that returns `Html`, a `.vyx` component included; `clickOn`, `typeInto`, `pressKey`
and `sendForm` send events to the element a selector finds, and `textOf`, `countAll` and
`valueOf` read what the view shows then. It has no layout and runs no JavaScript, so what
depends on those needs a browser.

Coverage counts the lines the compiled program has code for, in the project's own files:
not `std`, a dependency, generated code or the `test` blocks. A line that ran in part, such
as one arm of a `match` on one line, counts as run. `main` counts as never run, because no
test calls it.

### `vyrn bench [file] [--name <substring>] [...]`

Runs the root file's `bench "name" { ... }` blocks in declaration order.
`blackBox(x)` is legal only inside a bench or test body.

- Default: times each body in a native harness (the `build` route) and prints
  min, median and mean per iteration.
- `--check`: runs each body once, compiled, with no timing; exits 1 if any
  trapped. This is the deterministic half CI blocks on.
- `--json`: the machine-readable report.
- `--compare <baseline.json> [--threshold <factor>]`: compares each min with
  the baseline's, corrected for the host's speed, and fails only on a bench
  slower by more than the factor.
- `--ungate <file>`: with `--compare`, names benches, one per line (`#` starts
  a comment), whose regressions are reported and do not fail the command.

`--check` excludes `--json` and `--compare`. The harness is imported from
`std/test/benchmark` and loaded with the program once, never merged into it.

### `vyrn serve [file] [--port N] [--workers N]`

Serves the file's `fn handle(req: Request) -> Response` over HTTP/1.1 on
`127.0.0.1`. The default port is 8080, and `--port 0` takes a free one. The
line `listening on http://127.0.0.1:8080` on stderr names it. `Request` and
`Response` are records of `std/http`, so `handle` is an ordinary function that
tests and `main` can call. A body crosses as bytes both ways.

The server is `std/web/server`, which runs in the program: it reads the requests,
calls `handle` and writes the answers, and the host only moves bytes on
sockets. So these answer alike:

- `vyrn serve app.vyrn`, and `vyrn dev`.
- A file with a `handle` and no `main`: `vyrn run app.vyrn --port 8080` serves
  it, and `vyrn build app.vyrn -o app` makes a native server, run as
  `./app --port 8080 --host 0.0.0.0`.
- A `main` that ends with `return await serve(handle, Listen { host, port })`
  or `return await serveArgs(handle)`, which reads `--port`, `--host` and
  `--max-body` and refuses any other argument (`std/web/server`).

The server answers 403 to a request that a browser sends for a page of another
origin, if its method is not `GET`, `HEAD` or `OPTIONS` or if it opens a
WebSocket. `Sec-Fetch-Site` decides, and `Origin` against `Host` where that is
missing; a client that sends neither header is no browser and passes. A program
that other sites may call starts its server in a `main` and names them:
`serveArgs(handle, (req, origin) -> origin == "https://shop.example")`.

On a loopback address the server also refuses a request whose `Host` is another
name, and a `GET` whose `Origin` is another site's. So no page elsewhere changes
or reads anything on a server of this machine, though a link may still run its
handler. On any other address the server answers every `Host`.

Without `--workers`, one instance answers every request, so module state
needs no locking. A `handle` that does not wait runs each request to its end
before the next starts. A `handle` that waits runs each request as a task on
that instance: the request parks at its first `await`, the next request,
due timer or arrived reply to a `fetch` runs, and each response goes to its own
connection when its task ends. So module state may change at an `await` between requests: a request
that read a global before it waited may find another request's write after
it. A stream answer waits for each write, so other requests run between two
frames.

A trap inside `handle` is logged and answered with a 500 for its own request,
and the requests its task sent are aborted; the requests parked beside it run
on, on the same instance. The call stack and
region nesting return to their state before the call that trapped. Module
state keeps what the handler wrote, and heap blocks it held leak.

`--workers N`, of `vyrn serve` and `vyrn dev` alone, runs `handle` on N threads, each with its own instance, which
interleaves its own waiting requests as the one instance does; an idle worker
takes the next connection. Startup refuses it, naming the call path, if `handle` changes module
state, through a call or a function value too. `main` runs once, and each instance
starts from a copy of the memory it leaves, so state that `handle` only reads is the same in all of them.
So the server needs about that much memory for each worker.
The server's own numbers are the exception to this: each worker counts its own requests,
and `metricsPage()` and `serverStats()` show one worker.
Startup also refuses a program that, before it serves, leaves a file or a connection open or calls a C library, as `std/gpu` does, because a copy of the memory does not hold those. The run queue and the connections `fetch` keeps are each instance's own and do not count. Printing and file I/O do not block workers; each output
line stays atomic.

### `vyrn dev [--port N] [--workers N]`

The full-stack loop. It needs a `vyrn.json` with `"server"` (the module with
`handle`) and `"client"` (the module built to wasm). It builds the server,
writes the client to `.vyrn-dev/client.wasm`, then serves the server's `handle`
with the `"public"` directory (default `public`) and the browser runtimes from
`web/` in front. A first build that fails ends the command.

It then watches the files the last build read: every module and generator
input the loads read or listed, the two roots, `vyrn.json` and `vyrn.lock`. A
file outside that set starts no build, so a `public/` asset is served fresh
but reloads no page. Every 50 ms it compares each file's modification time and
length with what it saw before the read; after a change, it builds once no
further change arrives within one poll, so a burst of saves makes one build.
The `server`, `client` and `public` keys and the flags are read once, at start.

A good build replaces the server instance before the next request or due
timer, and its `main` runs again: module state does not carry over. Each
request parked at an `await` on the old instance answers 503, because its
task does not carry over either, and each request the old instance sent is
aborted. A failed build prints its
diagnostics and leaves the last good build serving, `.vyrn-dev/client.wasm`
included.

Each HTML response, from `handle` or from `public/`, ends with a script that
listens on `/__reload`, a stream of server-sent events. The page reloads when a
newer build is up, and shows a failed build's diagnostics until the next good
one. Such a response loses its `ETag` and `Last-Modified`, so the browser never
revalidates a copy that names an older build. `vyrn serve` and `vyrn build`
inject nothing.

### `vyrn fmt [file ...] [--check]`

Formats `.vyrn` and `.von` files by the rules of the nearest `vyrn.json`. With
no files it formats the project's `main` and its local imports; if that load
fails, it formats `main` alone and exits 1. `--check` writes nothing, lists the
files that would change and exits 1 if any would.

It lays the lines out by the lists of the language's grammar
(`recognizer::layout`):

- A line break of the source stays. A line over 100 columns breaks at its
  outermost list or operator, one item per line with a comma after the last.
- A body of two or more statements, or with another body inside, has a line for
  each. A body of one statement may share the line of its braces.
- The `{` of a body ends the last line of its header. The other lines of a
  header that breaks sit two levels deep, so they do not line up with the body.
- Once a header does not fit, each `where` and `effects` starts a line of its
  own. A clause that fits on the line of a closing `)` stays there.
- An operator at a break starts the next line, and a looser one sits further
  left.
- A blank line stands around a declaration of several lines. Runs of blank
  lines become one.

It drops semicolons, except one whose removal would join two statements: one
before a token that continues an expression, as in `let x = 1; -2`, or after a
bare `return`. It never rewrites a literal.

`"format"` in `vyrn.json` changes the rules, and the language server and the
playground read it too:

```json
{
    "format": {
        "lineWidth": 120,
        "lineBreaks": "fit",
        "mostPerLine": { "parameters": 3 },
        "skip": ["generated/**"]
    }
}
```

| Rule | Default | Sets |
|------|---------|------|
| `lineWidth` | `100` | the column a line breaks at |
| `indent` | `4` | the spaces of a level, or `"tab"` |
| `lineBreaks` | `"keep"` | `"keep"` leaves the source's line breaks. `"fit"` joins what fits on a line; a body stays open |
| `trailingComma` | `true` | a comma after the last item of a list on several lines |
| `shortBodies` | `true` | a body of one statement may share the line of its braces |
| `braceOnOwnLine` | `false` | the `{` after a header of several lines has a line of its own, unless the last line starts with `)` |
| `blankLines` | `true` | a blank line around a declaration of several lines |
| `mostPerLine` | none | the most items on a line in each of `parameters`, `arguments`, `fields`, `elements`, `names` and `patterns` |
| `skip` | none | globs of files to leave alone |

A key or a value that is none of these is an error that names it. To keep the
text of one statement or declaration, write `// fmt: skip` on the line above:

```vyrn
fn identity() -> Array<Int64> {
    // fmt: skip
    return [1, 0,
            0, 1]
}
```

The safety invariant: the output's tokens are the input's, less the dropped
`;` and with other commas before a closing bracket, and the parser gives the
same program and diagnostics for both. `fmt` checks it on every change; a
mismatch is an error and the file is left untouched. The input needs only to
lex, not to parse, so format-on-save works on a half-typed buffer: lines the
grammar does not read stay where they are.

`vyrn fmt --from-json <file.json> [--as <Type>] [--from <module>]` prints a
JSON file as VON (Vyrn Object Notation) with a typed header.

### `vyrn doc [file|dir] [-o <dir>] [--std] [--verify]`

Writes Markdown API docs: one `.md` per module plus `index.md`, with each `///`
block verbatim (fenced Mermaid blocks pass through). It documents exports only,
an exported theorem by its statement and a protocol with the laws it states,
and reads a parse, not a checked program. Output is byte-stable: every list is
sorted, newlines are LF. The default output is `docs/api/`; `--std` documents
the standard library.

`index.md` lists the pages a run wrote. The next run removes those that no module has
any more and says how many. A file the index does not list is your own: the run leaves
it, and refuses, before it writes anything, to put a page in its place.

`--verify` writes nothing and exits 1 if the output directory differs from what
would be generated. CI runs `vyrn doc --std -o ../docs/api --verify`, so a
change to `std/` commits the regenerated `docs/api/`.

### `vyrn why`

Explains a verdict from the source tree. It works on a file that does not
compile, except `--contract`.

- `vyrn why <file>`: the module's audience, the path segment that decided it,
  and every import chain that reaches it.
- `vyrn why --contract <file>`: the module contract that governs the file and
  each export's status against it, as `std/generator/contract` reports it. A `.vyrn`
  module is linked first, as `moduleInterface` links it, so a type reached
  through `import * as m` reads as the generator reads it; a module that does
  not link prints the loader's diagnostics and exits 1, with no report. A
  generator input is read through its generator's view
  (`audience::InputView`), and a member its form writes reads "the file's
  form writes it". The app root is the editor's: the directory of the nearest
  `vyrn.json`, at any depth, else the file's directory. Exits 1 if the file
  has no role.
- `vyrn why --cost <file>`: per function of the file, the lines that allocate,
  copy, grow a container, enter an allocating function of another file or keep
  a check, with the loop depth of each, and a summary. A row names what it
  allocates or copies by type, such as allocates `Folded`. A copy the compiler makes
  where the program wrote none says why. A kept check says what it needs, why
  the compiler cannot show it, and what would drop it, where something would.
  In a module the manifest's `proved` key names, a kept check reads `check
  refused`, and the report answers although the program is refused for it. A
  proved check prints nothing. A call into a lemma
  that the emitter keeps reads ``call kept: `down(..)`, because it is
  recursive``, with the first rule the callee fails (language.md, Proofs).
  A `=~` over a pattern with a backreference, an atomic group or a possessive
  repeat reads `` `=~` backtracks ``, with why its time has no linear bound.
  A call into a function of
  another file counts that function's allocations at the calling line. A call
  that runs a kernel names each array the kernel reads and no device holds, ``each
  run on a GPU copies `xs` there``. A
  function with nothing to report is left out. The LSP's hover keeps the
  per-binding memory rows. After a `vyrn run --profile` of the same source and
  imports, each allocating, copying, growing or entering row also reads
  `last run: N blocks, B bytes`. If the source or an import changed since that
  run, the report prints one line, `profile: stale; ...`, and no counts.
  After the summary, one line per function of the file gives two verdicts,
  each `yes` or `no, ` and the first reason with its line. `trap-free:` says
  whether a call from it can reach a `panic`, an `assert`, a check the
  compiler keeps (a proof row the logic kernel closed runs nowhere and counts
  as proved), a call through a function value, an extern, or a callee
  with no body to judge; a callee that is not trap-free is a cause, so
  following the causes ends at one of those rows. It does not cover
  allocation failure, call-stack exhaustion, a `region` nesting past its
  limit, or a failure inside a builtin with an I/O effect. A `yes` reads
  `yes, the logic kernel proves its N removed checks` where the compiler
  proves, for the function's whole body, that no check the elision removed
  can fail while each kept check runs; elsewhere the removed checks rest on
  the elision's own facts. Such a proof may read a record's invariant, a
  fact the elision infers of every value of its type (`at <= text.length`),
  where the record comes from a parameter, a call or an element: the
  compiler proves it holds wherever any body hands such a record on, and
  drops the type's invariants if one body does not. It may read a private
  function's entry facts, which the elision infers from its callers, and
  each caller then proves them at its call; and a callee's result facts,
  which each of the callee's returns proves, read at a call outside the
  callee's recursion only. A line below the function states each such
  contract and what shows it, as ``requires i < xs.length (inferred); every
  caller shows it: `main` ``, or the body that does not, as ``unproved:
  caller `main` does not show it``, and a line per record type states its
  invariant. `kernel:` says
  whether a GPU could run it, by these rules in this order: it has
  no effect but `trap`; it traps only by a kept check or a `panic`, which ends
  the lane; it is in no cycle of the call graph; every
  parameter, local and result is an integer, `Float32` or `Bool`, or a `read`
  array or record of them, so `Float64` is a named reason; every loop is a counter
  loop or states a measure; and every callee is a kernel, a call the emitter erases aside. Its `yes` names the form the kernel
  needs on a GPU and the first type that needs it: `native` for 32-bit
  integers and `Bool`, `packed` for 8- and 16-bit integers held in `u32`
  words, and `emulated` for `Float32` and 64-bit integers held in `u32` words, as in
  `kernel: yes, emulated Int64`. A callee's form counts, so the type may be a
  callee's. A counter loop opens with `while k < c`, where `c` is a literal
  or a value the loop does not write, and each turn steps `k` by a positive
  literal, its only write. `std/gpu/spirv` uses
  the device's own `Float32` and 8-, 16- and 64-bit integers in place of the packed and
  emulated forms.
- `vyrn why --postulates <file>`: each clause on a declaration with no body,
  which no proof checks and every call assumes: a clause of an `intrinsic
  fn` the program links, and the clause each builtin's declaration in
  its type's home states (`Array.push`, `Array.pop`, `Array.swapRemove`, `String.bytes`), then their count.
  `compiler/vyrn-cli/tests/pins/postulates.tsv` counts std's and refuses a
  write that grows it.
- `vyrn why --goals <file>`: every obligation of the file, by its name, and
  how it is met. A function's obligations are its checks, each at its line:
  `closed by auto` where the compiler proves it, `kept as a check` where it
  stays a run-time check, and `refused` in a module the manifest's `proved`
  key names. A theorem's head line says it is proved, or is its refusal,
  which names the goal it leaves open. Each goal its tactics act on follows
  at the tactic's line and column, named as Lean tags a case (`oddSumSquare.Succ`: the theorem, then
  the constructor of each arm that holds the goal), with the tactic that
  closes it or the number of goals the tactic reduces it to. The summary
  counts the obligations closed, kept, refused and open. A file whose
  theorems are refused still reports, under every `why` flag.
- `vyrn why --axioms <theorem> <file>`: the axioms the theorem's statement
  and proof rest on, through every declaration they name, as Lean's `#print
  axioms` prints them; `--postulates` lists the clauses the program's
  functions assume. A name that is no theorem of the file, and a refused
  theorem, exit 1.
- `vyrn why --proofs <file>`: per function of the file, each check the
  compiler removes, in source order, with its goal and each premise the
  proof read, indented under the facts it follows from. A premise names its
  source: a parameter clause, a callee's result clause at its call, a test
  and its side, a check that stays, an invariant the loop head inferred or
  the loop declares, a `let`, a type's rule, a length axiom, or a step (a join, a sum, a raised
  bound). A premise marked `inferred` is one only the emitting walk reads,
  so a change to another body can bring the check back; the summary counts
  the checks that rest on one. `--uses fn` lists instead every removed check
  of the program whose proof rests on a clause of `fn`, the inferred ones
  under `inferred`; a name the program does not declare exits 1. The report
  walks each body once more with every fact tagged (`elide::proofs`); `vyrn
  check` tags nothing.
- `vyrn why --provenance <file>`: per function of the file that returns an
  array, which positions of its array parameters the result's positions read,
  such as ``identity+fresh(end) pointwise, from `path` ``. The class is
  identity, prefix, suffix, subsequence, stutter, reverse,
  reverse-subsequence, permutation, injection or gather, or concat or shuffle
  where two parameters meet, each then named with its own class.
  `+fresh(end)` and `+fresh(inside)` mark positions the body writes from no
  parameter; `pointwise` and `field-update(f)` mark changed values. `fresh`
  means no position reads a parameter, and `unknown` gives the reason. A
  generic function is reported through its first instance in the file. The
  report accepts and refuses nothing.
- `vyrn why --capability <fs|stdin|args|env|extern|foreign|net|socket|process> <entry-or-artifact>`: every
  import chain that pulls that capability into an artifact's closure.

### `vyrn routes [file] [--json]`

Prints the resolved wire table: every derived, pinned, hand-written and page
path the router mounts, with its source. It reads the symbol maps generators
bake in (rpc procedures and pages) and what the program hands `mount(..)`; it
never recomputes a path. `--json` prints the same rows, each with the
declaration its symbol map names, or `null` for a page or a hand-written route.

### The `emit-*` commands dump to stdout

- `vyrn emit-wat [file]`: the module `build --target wasm` writes, as WAT.
- `vyrn emit-lean [file]`: each theorem of the root module and every declaration
  it reaches, std/logic's included, in Lean's NDJSON export
  format (`lean4export` 3.1.0), so a checker that shares no code with the logic
  kernel re-checks them. Binder names are anonymous. Stderr counts what it wrote;
  a refused theorem exits 1.
- `vyrn emit-lowered [file]`: the named core the emitter reads, root module only.
  The text is deterministic and starts with a version line; its format promises
  no stability, and nothing parses it.
  A check row starts with `proved` where the build leaves the check out,
  `check` where it runs, and `unproven` where it runs because the fact walk
  shows the check cannot fail but the logic kernel has no proof of it.
- `vyrn emit-gen [file] [--maps]`: the source of every module a generator import of the program
  synthesizes, each under a `// ==== ... ====` banner naming its call site.
  `--maps` prints each module's symbol map as one JSON document per line, with
  the banners on stderr.

### `vyrn new <name>`

Scaffolds `vyrn.json`, `src/main.vyrn` and `.gitignore` under `<name>/`.

### `vyrn help [command]`

Prints the usage screen to stdout and exits 0, as `vyrn --help` and `vyrn -h` do.
With a command's name it prints that command's part alone, as
`vyrn <command> --help` does. `vyrn run` hands `--help` to the program.

## Packages

### `vyrn.json`

The manifest is optional; a single file always runs without one. `vyrn` finds
it by walking up from the file (or the working directory). A manifest that is
not valid JSON, or a key with the wrong shape, is an error, never an empty
policy.

| Key | Holds |
|-----|-------|
| `main` | the entry file for commands given no file |
| `server`, `client`, `public` | `vyrn dev`'s server module, client module and static directory |
| `dependencies` | alias to import specifier; `import { x } from "alias"` |
| `toolchain` | tool name to version: `wasmtime`, `cargo-nextest`, `wabt`, `simde`, `binaryen`, `lean` |
| `format` | the rules of `vyrn fmt` (see `vyrn fmt`) |
| `settings` | build settings and their values, for every command: `{ "std/log.lowest": "Debug" }` |
| `build` | `{ "settings": { .. } }`, which `vyrn build` reads over `settings` |
| `nativeTarget` | the default for `--native-target` |
| `audience` | which directory segments are server, client or universal code |
| `artifacts` | named entry plus target (`native`, `wasi`, `browser`); `main`, `server` and `client` are sugar for entries |
| `roles` | directory to module contract, for example `"routes": "std/web/pages:Page"` |
| `hints` | per-rule severity for the hint libraries (`std/generator/hint-levels`, `std/generator/vyrn-hints`, `std/vyx/hints`) |
| `stylesheets` | globs naming the app's own CSS that no layout links, whose classes the editor offers and whose rules it shows |
| `inputs` | globs naming the generator inputs the editor sends the language server, beside the `.vyx` files the VS Code extension sends |
| `languages` | an array of `{ "files": glob, "module": specifier }`, read in order: the last entry whose glob names a file decides which module reads it (`[{ "files": "*.calc", "module": "./calc" }]`). The toolchain's defaults, `**/*.syntax` to `std/generator/grammar`, are entries before the project's, so a project's entry overrides one. `"module": null` leaves the files it matches plain text, served by no module. An entry may name `"icon"`, the path of an svg relative to the manifest, which the playground shows on the files it reads (see The playground). A relative module or an icon that does not exist is refused at its entry. `vyrn check` and the editor warn of an entry that reads no file because later entries take every file it matches, naming both by index and glob |
| `proved` | globs naming the modules where every check must be proved (language.md, Proofs); `vyrn check`, `build`, `run`, `why` and the editor read it, and no flag replaces it |
| `libraries` | the libraries of other languages that an `extern "name"` declaration may name (below) |

A library is an object under its name. `by` names the module that builds it, and every other
key is a string or an array of strings that this module reads:

```json
"libraries": {
  "sqlite3": { "by": "std/foreign/c", "headers": ["sqlite3.h", "bind.h"], "include": ["c"], "sources": ["c/bind.c"], "link": ["sqlite3"] }
}
```

These are the keys of `std/foreign/c`, which builds C. `headers` are included in order and declare what the program calls. `sources`
are C files compiled into the program. `include` and `search` are directories
for headers and libraries, `link` holds names as `-l` takes them, and `define`
holds macros, `NAME` or `NAME=VALUE`. A relative path starts at the manifest.
Only the root project's `libraries` counts.

A Rust library names its crates:

```json
"libraries": {
  "regex": { "by": "std/foreign/rust", "crate": "regex@1.13", "sources": ["rust/spans.rs"] }
}
```

`crate` holds each crate with its version as Cargo takes it, or with a folder, as in
`mine@./rust`. `sources` are Rust files of the project, each a module whose public functions the
program can call too. `use` brings in more paths, such as `regex::bytes::Regex`: the public items
at the top of a crate are there without one. `features` turns on features of the first crate, or
of another one as in `tokio/net`, and `link` is as for C. It needs Cargo and clang on `PATH`.

The first build writes `<library>.cargo.lock` beside `vyrn.json`, which pins every crate by version
and hash. Commit it. To take newer versions, delete it.

`by` may name a module of the project, such as `"./zig"`, so a project can add a language.
Such a module exports `gen fn library(lib: ForeignLibrary) -> Translation`, and `std/foreign`
says what it gets and what it answers: the commands that build the library. They run on your
machine, so name only a module you trust.

A dependency that has such a library describes it in the `vyrn.json` of its
directory. The root project allows it by name with `from`, the path of that
directory or its place in a GitHub repository:

```json
"libraries": {
    "sqlite3": { "from": "libs/sqlite" },
    "box3d": { "from": "github:someone/vyrn-box3d@v1.2/lib" }
}
```

A key beside `from` replaces the dependency's own. The entry `from` names has no
`from` itself.

`github:owner/repo@ref/directory` names a directory, and without one the whole repository.
The first command that reads the manifest fetches its files with `git` and pins their commit and
hash in `vyrn.lock`, so a tag that moves changes nothing until `vyrn update <library>`. The
sources, the headers and what they include must all be in that directory. Files of a git
submodule are not fetched. The pin covers the library's files only: a module of the package is an
import of its own.
Building a library runs the commands its module answers, so name only a package you trust.

`page` is `true` if a web page gives the library's functions in JavaScript. A module for
a page may then call them, and `web/wasi-min.js` loads `vyrn-<name>.js` from beside itself, or
takes the functions from its option `libraries`. None of them may have `effects waits`.

`on` holds what differs by host: an object of these keys under `linux`,
`macos` or `windows`. A key there replaces the library's own on that host.

```json
"sqlite3": { "by": "std/foreign/c", "headers": ["bind.h"], "link": ["sqlite3"], "on": { "windows": { "link": ["winsqlite3"] } } }
```

An unknown tool name under `toolchain` is refused and the error lists the known
tools. With no `audience` key every module is universal. With no artifacts
there is no capability floor.

### Imports and remote modules

`import { a, b } from "./path"` resolves relative to the importing file, with
`.vyrn` appended. `std/...` is the standard library, found at `$VYRN_STD` or
the `std/` directory near the executable. A remote import is one of:

- `github:owner/repo@ref/path` (a floating ref is resolved to a commit with
  `git ls-remote`; `@ref=<ref>/<path>` names the split when the ref has a `/`),
- `gist:user/id[@rev]/file`,
- `https://...`.

`import type { T } from "x.json"` imports a JSON Schema as Vyrn types.

### `vyrn.lock`, the cache and `vendor`

The first load of a remote fetches it with `curl` and writes a pin to
`vyrn.lock`: one tab-separated line of specifier, immutable URL and sha256. A library's `from` is
pinned the same way, with the hash of the archive that `git archive` writes. Every later load verifies the sha256. Only `vyrn update` changes a
pin.

- `~/.vyrn/cache/sha256/<hex>`: the per-user module cache, content-addressed.
- `vyrn_vendor/sha256/<hex>`: the project's vendored copies.
- `~/.vyrn/cache/gen`: the generator cache (`VYRN_GEN_CACHE_DIR` overrides it;
  `VYRN_NO_GEN_CACHE` disables it). A generation is keyed by everything it
  observed, absent inputs included, and each entry is authenticated with a
  per-user secret. Never restore it from another machine or CI run. Each
  compiler build keeps its entries in `gen/<build>/`, named by a hash of its
  identity, and records its executable's hash in `gen/exe/`. A build stamps
  its directory at most once a day and then removes the other build
  directories and executable records unused for seven days.
- `~/.vyrn/cache/native/<key>/`: the precompiled header and the objects of the
  native route that no program changes, for one clang, wasm2c, simde and flag
  set. A program that sends requests adds rustls-ffi's static library, its
  header, and the objects of the client and of its roots. The programs' objects
  keep to 256 MB, least recently used first, and a directory no build uses for
  seven days is removed. Safe to delete; the next `vyrn build` refills it.
- `~/.vyrn/cache/foreign/<key>/`: the objects of a program's libraries of other
  languages and the shared library `vyrn run` loads, for one tool such as clang. A
  changed header or source builds its object again. A directory no build uses for seven days is
  removed.
- `~/.vyrn/tools/<sha>/`: unpacked toolchain archives and packages of libraries.

Commands:

- `vyrn add <specifier> [--name alias]`: fetches the module (so a typo fails
  at once), pins it, and adds it to `dependencies`. The alias defaults to the
  file stem.
- `vyrn update [alias]`: re-resolves one dependency, library or tool, or all of them.
  `--locked` reads through the existing pins and never writes the lock; CI
  acquires its tools this way.
- `vyrn vendor`: copies every locked blob into `vyrn_vendor/`. `--check`
  verifies that each one is there and intact.
- `vyrn deps [artifact]`: prints each declared artifact's module graph, then
  the toolchain rows: each tool's path, version and how it was found (pinned,
  an environment override, or discovered).

A toolchain pin is a `tool:<name>@<version>/<platform>` line in the same lock,
for the five platforms `x86_64-linux`, `aarch64-linux`, `aarch64-macos`,
`x86_64-windows` and `aarch64-windows`. wabt and Lean publish no build for the last,
so its lines name their x86-64 one, which Windows on ARM emulates. Discovery order is the environment override (reported as
one), then the pin, then `PATH` or the `tools/` walk only when nothing is
pinned. A pin that cannot resolve fails; it never falls back to `PATH`. clang
is never pinned, because a native clang links against the host's libc and
linker. `vyrn deps` records its path and version instead.

### `vyrn laws [accept]`, `std/laws.lock` and the laws in `vyrn.lock`

`std/laws.lock` records the clauses of every exported std function: one
tab-separated row per function, its module, its name, then each conjunct as
`param: conjunct` or `-> conjunct`. A project's `vyrn.lock` records the same
rows, each prefixed `law:`, for the exported functions of each module its
`proved` key names; the module is its path relative to the manifest's
directory, without `.vyrn`. A caller outside the module rests on them, so a
law only strengthens. The load of a std root, and of a proved module, refuses
a result conjunct the lock records and the module no longer states, a
deleted function's included, and a parameter conjunct the lock does not
record. One clause implies another only where it holds each of the other's
conjuncts, spelled alike, so an equivalent rewrite also reads as lost.

A load that checks or emits (`vyrn check`, `build`, `run`) records a proved
module's accepted change in `vyrn.lock`: a new function, a stronger result
clause, a weaker parameter clause. The editor writes no lock, and no load
writes `std/laws.lock`.

- `vyrn laws`: in a project with a `proved` key, writes its `vyrn.lock` rows
  from the proved modules, and elsewhere `std/laws.lock` from std's. It
  writes nothing where a module breaks a row. The test
  `the_laws_lock_records_std` fails on a stale `std/laws.lock` and does the
  same under `VYRN_PIN=write`.
- `vyrn laws accept`: writes the lock whatever was lost. A person decides
  to break the promise; no gate runs it.

## Editor support

### The language server

`vyrn-lsp` (`compiler/vyrn-lsp`) is a synchronous server over `lsp-server`,
with no async runtime. It is a pure adapter: it calls the front end's
`analyze_judged` with `vyrn_lower::JUDGE`, the pipeline `vyrn check` runs, once
per change, caches the result and answers every request from the cache, so the
editor and `vyrn check` report the same errors. It
resolves imports through the same loader as the CLI, including manifest aliases
and pinned remotes read from `vyrn_vendor/` or the cache. The editor never
fetches; an unpinned remote gets a diagnostic that says to run `vyrn check`
once.

If the client sends `workspace/didChangeWatchedFiles` with relative patterns,
the server asks for every change under its workspace folders and the std
root. It then reads a file under them again only after an event names it, so
a change the client does not report is seen after the server restarts. A
client without the capability has every module and generator input read on
each change, as `vyrn check` reads them.

It serves diagnostics, hover, go-to-definition (across files), completion
(the names in scope, with the locals the enclosing function binds above the
cursor, and `.member` completion from protocol impls and record fields),
document symbols, document highlight, find all references and rename (both
across the project and across a generator boundary), formatting (the same `fmt`), code actions
(fixes, and "Turn into `match`" on three or more `if`s that compare one value with
constants), inlay hints and semantic tokens. Colour and hover use one resolution order, so
they agree. Find all references and rename read one list
(`references::in_project`): every `.vyrn` file and generator input under the
project's root whose text holds the name and whose imports reach the
declaration. A method is its protocol's member and a field is its record's, by
the types the checker gave each receiver, so a like-named function or field of
another type is not listed. A file that holds the name and does not load may lack
references: the search shows a warning that names it, and the rename refuses. Hover reads an imported declaration from its declaring module's own source, so it does not depend on what the link keeps. The hover of a function that waits says so (language.md, Waiting). A generator input, such as a `.vyx` file, is analysed through the
module that claims it (`audience::Claim`): of the `MAX_OWNER_CANDIDATES`
`.vyrn` files nearest it, up to the nearest `vyrn.json`, the first in path
order whose generator import names the file or a directory above it, and whose
generated code maps to it (`OriginMaps`). An input without an owner gets
one warning that names the search. Completion and go-to-definition in the
input's own grammar come from the `gen fn vyrnComplete*` and
`vyrnDefinition*` in the claiming generator module's editor companion
(`loader::call_generator`), `std/vyx.editor`'s for `.vyx`; anywhere else the
cursor maps through `OriginMaps` into the generated module. A document the
languages list names (`manifest::language_of`) is claimed by its language module
instead, with no search: the companion's `vyrnCheck*` gives its diagnostics,
else the `report<Start>` that `syntaxReport` writes from the grammar the module
states (`loader::grammar_of`); `vyrnHover*` gives its hover, `vyrnComplete*` and
`vyrnDefinition*` the rest, and its semantic tokens are `vyrn_syntax::colour::runs`
over that grammar, mapped onto the legend. A change to any open document reads
every other open language document again, so a grammar edit reaches them. The server registers the
globs of the entries with a module with the client, the defaults at start and a project's beside
its `inputs`, and publishes the manifest's warnings on its `vyrn.json`; a file an entry leaves to
no module is served nothing. `std/generator/grammar.editor` serves `.syntax` files. Every `vyrn.json` under a
workspace folder is a module root, found at start by the walk owner discovery
makes, and its globs are registered relative to its directory. An event that
creates, changes or deletes a `vyrn.json` withdraws that module's globs and
registers the manifest then governing its directory. The extension starts the
server in a workspace that holds a `vyrn.json`, so a `.calc` file opened first is
served. In a static `class` or a string literal of a `:class`, completion offers the classes `vyrn_frontend::classes` reads, each with its source: the component's own style block (local), the stylesheets the app's layouts link with `stylesheet("...")`, mapped to the files under the manifest's `public` directory, and the files the `stylesheets` globs name (global); the theme's alphabet follows. Hover shows each rule that defines the class with its file and line, local first, and definition jumps to the first. There a name on an
import line the module dropped as a repeat maps to the import that kept it, and
a component tag to the declaration of the view its file provides, so its hover
shows the props. The module is analysed as the root's load saw it: its text
under its banner key, with its span table (`LoadOptions::root_spans`), so each
import resolves beside its author and is judged by it, as an `export to` asks.

Each line that allocates, copies, grows a container, enters an allocating
function of another file or keeps a check ends in one inlay hint for its rows of
`vyrn why --cost`. A line with none of these has no hint. The hints show
every row, in a loop or not. Each fact of a row carries the span of the
expression it costs at: the parser gives every expression the end of its last
token, the core keeps the span of a `let`'s value and of a statement, and a
check takes the span of the row it guards.

The client's `hintStyle` initialization option picks how a row reads. In the
`compact` style, the default, a row is one glyph with its count in superscript;
a count of one has none. The glyphs are `vyrn_frontend::glyphs::GLYPHS`, which the
playground draws too, one per
verb: copies, allocates, enters, grows, check kept, check refused, call
kept and backtracks, and the proof glyph for a check the compiler proved and
a call the emitter erases, which only this style shows; `cost::LAST_RUN` precedes the
blocks of the last run. The proof glyph's hover is resolved on demand
(`inlayHint/resolve`): the server analyzes the document once more with the
proofs traced (`vyrn_lower::JUDGE_PROOFS`) and adds the facts the proofs of the
hint's checks rest on. Measured on 2026-11-26, the CLI's `why
--proofs` takes 297 ms on `site/export.vyrn` against 173 ms for `check`, so a
hover costs about one analysis and an edit nothing. A hint stands after
each expression a fact is about, shared by the facts whose expressions end
there (`glyphs::groups`); facts no expression spells stand at the line's end. The hint's
label holds each verb's glyph with its count there. Its hover holds, per verb, a
bold title that says the result (`Always safe, no check needed`, `Checked when
this runs`, `Allocates memory`) and the loops around it, one line per reason
with the count where it is more than one, and the fix. A proof's lines are the
facts it rests on, each once, grouped by the place that makes them true: a line,
which is a link, or a phrase such as `always true in this loop`. A fact the
prover derives from the others is left out, and so is an axiom. The words of
each kind of fact are `insight::ground`'s, and the titles are the table's. The
hover ends in a link: on a check, `vyrn._showWhy`, which opens beside the code
what the request `vyrn/whyLine` answers, and on another cost `vyrn why --cost`
on the file. `vyrn/whyLine` takes `{ uri, line }`, `line` 1-based, and answers
the line's reasons in full and its proofs as `vyrn why --proofs` prints them, as
one text. A hover inside a costly expression adds,
after the name's own hover, the hover of the hint after the innermost costly
expression that holds the position, and its range is that expression, so the
client highlights it. In the `full` style a row is a few plain words, such as `copies String, allocates String x3`
or `index checked`, and the tooltip holds each row of `vyrn why --cost` in
Markdown, with the full reason and the loops around it.

If the document's last run under `--profile` ran the same source and imports as
the buffer, each hint also reads the blocks that run made there
(`allocates String`, a middle dot, `171 blocks`; in the compact style a last
glyph with the count), and the request
`vyrn/costLenses` answers one lens per function with an allocating row, such
as `last run: 171 blocks`. If the buffer differs, the hints show no counts and
one lens reads `profile stale`. With no profile there is no such lens. Each
inferred entry or result fact a function's whole-body proof may read also has
a lens above it with the facts its signature does not state, such as
`always: result >= 0`. `why --cost` prints the whole contract and what shows it.
The editor does not infer record invariants: it builds only the document's
own bodies, and an invariant needs every body that writes the type. The facts
come from the analysis that makes the diagnostics, and exist only while the
document has no error. They cost about 9 ms of a 230 ms keystroke on
`site/export.vyrn`. The client's `costHints` initialization option turns them
off, and the server then skips the work.

A client that draws the rows itself reads them from the request
`vyrn/costRows`, which the server advertises as the experimental capability
`vyrn/costRows`. The request takes `{ uri }` and answers the document's rows in
source order, the same rows the hints and the expression hover read: one
`{ line, glyph, count, spans, hover }` per glyph of a line, `line` 0-based,
`glyph` the label with its count in superscript, `spans` the LSP ranges of its
facts (empty for the last run's blocks and for a fact no expression spells),
and `hover` the glyph's Markdown, ending with its link. A
proof
glyph's hover says the result without the facts it rests on, which only
`inlayHint/resolve` traces. The answer is empty when `costHints` is off and
while the document has an error. A client that sends the initialization option
`costRendering` as `decorations` gets no cost inlay hints; the expression hover
stays.

A move of a `let` name ends in a hint naming what took the value, such as
`moved into take(..)`. A move the source writes as `consume x` has none.

The request `vyrn/goals` takes `{ textDocument, position }`, as Lean's
`$/lean/plainGoal` does, and answers the goals of the innermost tactic or
`case` arm of a theorem under the position: `{ before, after }`, each a list
of `{ hyps, target }` printed in Vyrn, a hypothesis as `name: Type`.
`before` holds the goals the tactic acts on, its own first, or an arm's one
goal. `after` holds the goals the tactic leaves; it is `null` for an arm and
for a tactic that fails. Off every tactic the answer is `null`. The goals
come from the proof run that decides the theorem's diagnostic, so the two
cannot disagree. The hover on a tactic or an arm shows its first goal.

The request `vyrn/theoremLenses` takes `{ textDocument }` and answers how that
run left each theorem of the document: `{ line, title, name }`, `line` 0-based,
`title` one of `✓ proved`, `✗ not proved` and `axiom, taken with no proof`,
then how many later theorems of the file cite it. A law that an impl's protocol
proves for it (`impl LawfulEq for Point {}`) stands at the impl and names the
law. `name` is what `vyrn why --axioms` takes. The answer is empty while another
error refuses the document, because no theorem is then read.

A namespace that names a generated module, such as
`import * as reported from syntaxReport("./calc.syntax")`, has no file to
jump to. The definition of the namespace's name, or of a member such as
`reported.reportLedger`, is a location in the read-only document
`vyrn-gen:/<call>.vyrn?owner=<root>&module=<key>`: `call` is the generator
call (`loader::generator_call`) without the characters a path cannot hold,
`owner` the root that generates the module and `module` its banner key. The
request `vyrn/generatedSource` takes `{ uri }` with such a URI and answers the
module's text, as `vyrn emit-gen` prints it, or `null` when the root does not
generate it. The VS Code extension serves the scheme as a read-only Vyrn
document. Every read-only request answers in it as in a file, at the
module's own positions, from the analysis its owner's generation keeps; the
server publishes no diagnostics for it. The definition of the generator's path string opens the file it
names. The namespace's hover lists each member's signature.

The server is outside the Cargo workspace. Build and test it explicitly:

```
cargo build --manifest-path compiler/vyrn-lsp/Cargo.toml
cargo test --manifest-path compiler/vyrn-lsp/Cargo.toml
```

`VYRN_LSP_LOG` names a file for the server's log. In VS Code,
`"vyrn-lsp.trace.server": "verbose"` traces the protocol; `vyrn-lsp` is the
client's id. The extension needs `vscode-languageclient` 11: version 9 sent
relative watch patterns raw, and VS Code dropped them.

Measure the server on its own path. `vyrn check` is no proxy for a
keystroke, whose cost the judgment memo of pure functions decides; hashing
the whole text on each keystroke cost more than the parse it guarded. Paths
reach the server differently from the CLI and differ per platform, so a test
that passes through the CLI or on Windows says nothing of the server on
Linux: the server's tests pin a Unix absolute path.

#### Where a function runs

`vyrn/costLenses` also answers one lens above each function that a library
translates for another machine, and above each function such a function calls.
This includes a function that a `parallel` loop calls on a device's lanes:

```
GPU
GPU, CPU
```

The lens is that short. Its tooltip and the hover of the function say the rest:

```
Runs on the GPU: as `f` of `Gpu.fill`. Needs `Float32`.
Runs on the GPU and the CPU: called by `stone`, `main`.
```

This is as which parameter the program hands the function over and who calls
it, three names at most. A click on the lens lists the references of the
function. A function that runs on the CPU alone has no lens. `Needs` lists the types the program opened the device for, if the
function or what it calls uses them. A library may run a kernel again on the
CPU to find the check that failed, and the lens does not count that.

The compiler names no machine. The words come from the library's translator:
`@Machine { name: "GPU" }` of `std/generator/checked-code` stands above its `gen fn`. For
a translator without one, the lens is the name of the translator. See
`vyrn_lower::runs_on`.

A module of kernels often hands over no function itself. The server then asks
the nearest file that imports the module. It builds the bodies of the whole
program for this, which takes 0.6 s on `examples/rocks`, and asks
again only if a name in the document changed or another document was edited.
While the document has an error, the lenses stay as they were.

#### Checks that stay in a long function

A build leaves a check out only if the logic kernel proves the function without it. The search for
that proof has a limit, and a long function can reach it. Such a function has a lens, `19 checks
stay`. Its tooltip and the hover of the function name the lines. To remove the checks, move a part
of the function to one of its own.

The analysis while you type does not search for these proofs. The server asks for them on a
thread of its own when a document is opened or saved (`vyrn/proofsFound` tells the client that
they are there). Then the hints in the code also show each check as the build has it. After an
edit they show the analysis again, until the next save. With `vyrn.costHints` off it asks for none.

### The VS Code extension

`editor/vscode/` is plain JavaScript with no compile step. `extension.js` starts
`vyrn-lsp` and registers the commands; `vyrn.tmLanguage.json` and
`vyx.tmLanguage.json` colour `.vyrn` and `.vyx` files without the server;
`.von` files have their own language id and reuse the Vyrn grammar.
`vyrn.tmLanguage.json` and `language-configuration.json` are written from
`vyrn.syntax` by `vyrn_syntax::textmate`, and `syntax.tmLanguage.json` and
`syntax-language-configuration.json` from `syntax.syntax`, which colour a `.syntax`
file. A scope comes from a rule's name in `vyrn_syntax::textmate`; the head, reference,
label, capture and operator regexes of a `.syntax` file come from
`vyrn_syntax::colour::naming`, because a regex cannot see the context that places
them. Do not edit them: a test in `vyrn-syntax` holds them, and `VYRN_PIN=write`
rewrites them.

A file the server claims through a `languages` entry opens as the language
`vyrn-dsl`, whose icon its tab shows; a generator input keeps its own language,
and `.syntax` files have an icon of their own. An entry's `"icon"` does not show in
VS Code, which reads the icon of a language from the extension's `package.json` at
install and has no call to set one.
The command "Vyrn: associate project languages" writes a `files.associations`
entry naming `vyrn-dsl` for each `languages` glob with a module, from every
`vyrn.json` of each workspace folder, into that folder's `.vscode/settings.json`,
so the explorer shows the icon before a file is opened. VS Code matches a glob
without a `/` against the file name anywhere, so a root manifest's `*.calc`
associates every `.calc` file of the folder. The extension writes nothing until
the command runs.

The command "Vyrn: Show Goals" opens a panel beside the editor, as Lean's
infoview, that shows what `vyrn/goals` answers at the cursor and follows the
cursor as it moves.

CodeLenses: Run, Debug, Profile and Memory over `fn main`; Run test over each `test`
block and Run all tests, Profile tests and Test memory over the first; the same
run pair for `bench` blocks; Run dev
server over a root module that imports `rpcServer`. Debug starts [`vyrn debug`](#vyrn-debug)
on the file, as F5 does; each of the others runs `vyrn` in a shared terminal
named `vyrn`. Profile samples the run's time and Memory records its
blocks; each then opens the run in VS Code's own profile viewer, as a table
whose rows open the source, and as a flame graph with the extension
`ms-vscode.vscode-js-profile-flame`. The server adds a lens above each function that the
last profile counted (see above), and one above each theorem that says whether
it is proved; a click on it runs `vyrn why --axioms`, which prints the axioms it
rests on.

Settings:

- `vyrn.serverPath`: the server binary. When empty: `vyrn-lsp` on `PATH` or
  beside the `vyrn` on `PATH`, then `compiler/vyrn-lsp/target/debug/`.
- `vyrn.costHints`: the cost hints and lenses above. On by default. A change
  restarts the server.
- `vyrn.hints.style`: `compact` (the default) or `full`, the server's
  `hintStyle`. A change restarts the server.
- `vyrn.path`: the compiler. When empty: `compiler/target/release/vyrn`, then
  the debug build, then `cargo run -p vyrn-cli`.

For development, build the server, open the repository in VS Code and press
F5. The launch does not rebuild the server, because Windows locks the running
binary. The release workflow publishes one `.vsix` for every platform and ships
`vyrn-lsp` in each per-platform archive.

## The browser runtimes

`web/` holds the JavaScript that hosts a Vyrn module in a page. None of it has
a dependency.

- `wasi-min.js`: a WASI preview1 shim. A module that uses input gets graceful
  degradation: no argv, stdin at EOF, no filesystem, so `readFile` returns its
  canonical `Err`. `runVyrn(bytes, { extern: { ... } })` supplies the `extern fn`
  imports; the declared signatures come from the module's `vyrn:exports`
  section. That section flags each export that waits, whose wrapper returns a
  promise of the result, settled when its task ends.
- `vyrn-gpu.js`: runs kernels of `std/gpu` on the page's GPU through WebGPU. `wasi-min.js` loads it
  for a module that asks for a GPU. If the file or the GPU is missing, `Gpu.open()` is `None`.
- `vyrn-microphone.js`: the microphone of `std/sound/microphone`.
- `vyrn-sound.js`: the speakers of `std/sound/speakers`, and the worker that mixes for them.
  `wasi-min.js` loads it for a module that plays sound.
- `vyrn-dom.js`: applies the patch stream `std/html` computes in wasm.
- `vyrn-nav.js`: soft navigation between server-rendered pages.
- `vyrn-ui.js`: keys for `role="tablist"` and `role="menu"`, copy buttons (`data-copy`),
  the current section (`data-spy`) and a choice kept on `<html>` (`data-cycle`), for
  `std/components` and any markup that states the same.
- `vyrn-rpc.js`, `vyrn-query.js`: the client halves of `std/web/rpc` and page data.

`web/build.ps1` builds the demo modules.

A unit test of generator output never runs this JavaScript. Show a behaviour
the browser observes in a browser before it merges; in a runtime that swaps
HTML, a script parsed by `DOMParser` is inert (`vyrn-nav.js`). Read the
renderer's contract before porting a lint rule: `std/html` escapes text except
`TrustedMarkup`, so a rule about entities in text finds nothing.

## The playground

`compiler/vyrn-play` compiles the front end and the wasm emitter to a
`wasm32-unknown-unknown` module for the website. It exports `play_tokens`
(highlighting with the compiler's classifier), `play_check` (diagnostics from the real
loader), `play_compile` (the bytes `vyrn build --target wasm` writes), and
`play_complete`, `play_hover` and `play_signature`, which answer the editor
from the analysis `vyrn-lsp` serves. In a buffer that does not parse, no
local is typed and no import is linked, so completion after a `.` analyses the
line with a placeholder member name, and signature help on an open call
analyses the line with the call closed. The editor underlines each diagnostic
`play_check` returns, its own span or, without a column, its line's text, and
shows its sentence on hover. `play_lenses` says what stands above a line, and what a
press acts on: `main` and each test run, a function or a type lists its references, and
a theorem's verdict shows its first goal. It also says
[where a function runs](#where-a-function-runs), from the other tabs too. `play_files` says what each tab of the project is:
its kind, the name of its language and its icon. The last `languages` entry of
the nearest `vyrn.json` that names the tab decides, as for the compiler, else
the extensions `editor/vscode/package.json` registers. A `vyrn` tab is checked
and run as Vyrn, a `syntax` tab is checked by `vyrn_syntax::load` and coloured by
`vyrn_syntax::colour` reading it with `syntax.syntax`, and a tab of any other
language, or of none, is neither. `play_tokens` and `play_check` take the kind
with the text, so the page holds no list of kinds.
The module runs off the page's thread. `site/public/play-compiler.js` compiles
it once per page and shares two workers (`play-worker.js`) between the page's
editors: one answers the colours and the cursor, one checks and compiles, so a
slow check delays neither. A call has 15 seconds; past them its worker is ended
and the next call starts another. `play-runner.js`, a worker per run, runs the
compiled program with `web/wasi-min.js` and is ended after 5 seconds.
Every entry point but `play_tokens` and `play_tests` also takes the project: the path of the
tab being read and every tab's text by path, so a relative import or a
generator's read resolves to a tab, and a missing one reports
`module not found`. `std/` is embedded at build time.
A generator runs in the page: the module calls its one import,
`vyrn_play.run_generator`, and `site/public/play-wasm.js` instantiates the
generator's module synchronously and serves it its `String` and `Int64`
arguments or its `TypeArg`. The generator's code imports (`text`, `splice`,
`render` and the rest) and its `read`, `syntaxParser` and `syntaxReporter` go
back into the compiler through `code_call` and run in the run's arena
(`vyrn_genwasm::Arena`), which holds the files the load reads as data and
serves the reads through the native host's `serve`, recorded as reads. A
generator whose module calls `moduleInterface`, `moduleCode`, `contractOf` or
`codeAt` fails with a sentence naming the call, unless the lowering refuses its
program, which is then what the page shows.
A diagnostic in another tab names its file.
A `languages` entry may name `"icon"`, a path to an svg relative to its manifest,
which stands wherever the page names a file that the entry reads. `FileIcon` draws
it as an image, so a script in it does not run and an address in it does not load.
It keeps its colours, and an svg that says `currentColor` takes the colour of the
text around it.

The templates are data: `site/play/templates.json` lists them in order, and each
one's folder holds its files, `main.vyrn` among them, and the lines of its
standard input in `stdin.txt`. A template of one file opens as a file, a larger
one as a folder. Every one is a corpus root, and
`site/test/playtemplates.test.mjs` compiles each with `play.wasm`.

A link opens the files of a public repository: `play.html#open=` and the address of the
repository, a folder or a file on its host, with or without `https://`, and with the
host's own mark of a line. `site/play/hosts.json` describes the hosts, and a host with the
same kind of API is a row there:

| Key | What it holds |
| --- | --- |
| `name`, `site` | The name the page shows, and the start of the host's addresses |
| `repo` | The pattern of a repository's path |
| `links` | The addresses the page reads. `{rest}` is a branch, a tag or a commit, and a path after it |
| `page` | The address of a file at a commit, which "Open on ..." leads to |
| `commit` | Where the host names the commit of `{ref}`, and the key that holds it. Without it, `list.commit` is that key |
| `list` | Where the paths are, the key of the `rows`, and the key and value of a row that is a `file`. A list in pages has the `size` of one and the `most` pages to read. Otherwise `cut` is the key that says a list is not whole |
| `text` | Where the text of a file is |
| `raw` | The origins whose addresses are texts another site can read, as a `vyrn.lock` may pin them |
| `reset` | The header with the time at which a host answers again after its limit |

`{name}` stands for a value with every sign encoded, `{+name}` for one that keeps its
slashes. The browser asks the host itself, so a host must allow requests from other sites.

The playground reads the `dependencies` of the nearest `vyrn.json`. A remote module needs
a pin in the `vyrn.lock` beside it, as in the editor: the vendored copy serves first, then
the pinned URL, if a host of `hosts.json` has it. A text whose sha256 is not the pinned one
is refused, and only a build writes a pin.

The page lists a repository once, at one commit, and loads a text when it is needed. It
sends the paths it has no text for as `absent`, and a call that reads one answers
`{"needs": [path]}`; `play-compiler.js` asks again when the page has loaded those. So the
compiler finds the imports, the manifests and the files a generator reads. A folder of 200
files or fewer is loaded whole. In a larger one, a search, a zip and a rename cover the
files that are loaded, and say how many are not. A stored project holds the commit and
what the reader changed, not the rest.

The page's address follows the file in sight, with the branch of the link that was
opened. If that link names no branch, the address names the commit. For a changed copy
the history entry also holds the project's id, so a reload opens the copy, and the same
address in another tab opens the repository.

The editor's commands are data too: `site/play/commands.json` holds each one's
name, group, label, keys and where it applies. The page, the help panel and the
command palette are rendered from it, and the keys are read from the rendered
rows. A command's action is the function of the same name in
`site/public/play-ide.js`, and a test fails for a row without one. These ask the
compiler:

| Command | Keys | What answers |
| --- | --- | --- |
| Run | Shift+F10 | `play_compile` |
| Run the file's tests | Shift+F9 | `play_tests` lists the `test` blocks, `play_test` compiles them to one module with an export for each. The Tests pane shows each with its state |
| Format | Shift+Alt+F | `play_format`, the text `vyrn fmt` writes. It is one step of the editor's undo |
| Go to definition | F12, Ctrl+click | `play_definition`. A declaration of `std/` opens in a read-only tab, which the project does not hold |
| Rename | F2 | `play_rename`, the edits `vyrn-lsp` makes, in every `.vyrn` tab |
| Complete | Ctrl+Space | `play_complete` |

`play_names` colours a name by what it resolves to: a function, a type, a
parameter, a field or a `let mut` variable. It runs after a check, over the
colours of `play_tokens`, and reads the semantic tokens `vyrn-lsp` serves. A
file that does not lex keeps the colours of `play_tokens`.

The row `play_files` returns for a tab carries `editing`, the VS Code language
configuration of its language. The comment command, the bracket pairs, the
closing bracket the editor types and the pair marked at the cursor all come from
it, so a tab with no such file has none of them. Tab indents and Shift+Tab
takes the indentation back. After Escape, the next Tab leaves the editor.

The Changes pane compares each file with its text when it was opened from a
template, a link or the disk, and takes back one change or a whole file.
The explorer is a tree with the arrow keys, Home, End and a filter. A chain of
folders that hold only one folder is one row.

The Proof and cost pane shows `play_why`: the rows of `vyrn why --cost` for each
function, the proof of each check the compiler removed, and at the cursor the
goal of the proof step it is on. It leaves out the inferred contracts and the
`trap-free` summary, which are proved over every body the program links and take
13 seconds in a browser.
A test that calls a generator runs under `vyrn test` only, and a rename does not
edit a `.vyx` tab.

It is outside the workspace, and the build must run from its own directory,
because `.cargo/config.toml` there sets the linker's stack size:

```
cd compiler/vyrn-play
cargo build --release --target wasm32-unknown-unknown
cargo test --release
```

## The site

The website is a Vyrn program. `site/app/` holds the pages and helpers,
`site/app/routes/` the `.vyx` pages, `site/guide/` the programs the chapters
show, and `site/export.vyrn` the static export. `pagesStatic()` from `std/web/pages` builds the
router and lists every path, and `writeStatic()` from `std/web/static-site` writes each
page twice: the document as `<name>.html` and the soft-navigation payload as
`<name>.data.json`. It writes the site's other files and `sitemap.xml` beside
them, and refuses a link that leads nowhere and two pages with one title or
description.

```
python3 scripts/site-history.py > site/data/history.json
python3 scripts/site-demo.py --vyrn compiler/target/release/vyrn > site/data/demo.json
mkdir -p site/built
(cd compiler/vyrn-play && cargo build --release --target wasm32-unknown-unknown)
cp compiler/vyrn-play/target/wasm32-unknown-unknown/release/vyrn_play.wasm site/built/play.wasm
compiler/target/release/vyrn build site/playparts.vyrn --target wasm -o site/built/parts.wasm
compiler/target/release/vyrn run site/export.vyrn out
node scripts/site-cards.mjs out
node --test "site/test/*.test.mjs"
```

The export cannot spawn processes, so the scripts record `history.json` and
`demo.json`; the export refuses to publish without them. `site/release.txt` holds the newest
published tag. The node tests need an empty `out/` before the export, and they serve `out/` under a path prefix and fetch every
page and link.

Everything a page loads is in `out/assets/<version>/`, and the version is a hash
of those files. A page that a browser kept therefore never meets a style or a
script of another version. `site.yml` keeps the last five versions, and
`site/boot.js` loads a page again whose assets are gone. Files that another
program builds, such as `play.wasm`, go to `site/built/`, and the export takes
all of them.

To add a page, write `site/content/<area>/<page>.md`: its header states the
title, the description, the group and the place in the group, and its text is
Markdown. A block that is one link to a program of `site/guide/` shows that
program and what it prints. One to another file there, such as a `.syntax`
grammar, shows the file. One to a file of `site/compare/` shows the same
program in several languages. One to a `.vyx` file of `std/` shows what that
component takes, read from the file, and one to a file of `site/demos/` shows the
example live with its source, or the source alone when the example takes props.
A test fails when a component or an example is on no
page. The `pagesays` test runs each `$ vyrn ..` line of a code block at the
repository root and compares what it prints with the lines under it, where a line
`...` stands for any lines. `site/refused/` holds the programs a page shows being
refused. `site/site.von` holds the areas and their groups
in order, the icons, the menu, the titles and descriptions of the pages written
as components, the group of each `std` module, the address of the site, the
install commands, and the addresses that moved. `site/home.von`,
`site/why.von` and `site/bench.von` hold the rows and the texts of those three pages. A
refused program of the main page is `compiler/vyrn-cli/tests/check/main_page_<id>.vyrn`, and
the others are in `site/home/`, with the output that `pagesays` compares in a `.stdout` file. The sidebar, the pager, the search index, the page heads, the sitemap and the
Markdown copies are read from these files. `site/app/shape.vyrn` declares their
types, so a missing field fails the build at its line.

A shared link shows a picture of its page. `site/app/card.vyrn` holds one record
per page, `Card`, and writes the page's social tags and the picture's markup
from it. The export writes every card to `out/cards.html`, and
`scripts/site-cards.mjs` turns that page into `out/cards/<page>.jpg` with Chrome
and deletes it. `CHROME` names the browser when it is not at a usual place.

`site.yml` runs this on every pull request, plus `vyrn test` over each site
module, `vyrn run site/markup.vyrn` (the template hints) and `vyrn fmt --check`.
On `main` it force-pushes `out/` as one commit to the `main` branch of
`vyrn-lang/vyrn-lang.github.io`, which Pages serves at https://vyrn-lang.github.io/.
The push uses the deploy key in the `SITE_DEPLOY_KEY` secret.
