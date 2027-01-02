# std/foreign

How a program calls the libraries of another language.

A program declares each function it calls, as in `extern "zlib" fn crc32(..)`, and `vyrn.von`
says which module writes the code between the two languages. That module, such as
`std/foreign/c`, exports a `gen fn library`, which gets the declarations as a `ForeignLibrary`
while the program compiles and answers the steps that build the library:

```vyrn
import { built, ForeignLibrary } from "std/foreign"
import { Translation } from "std/generator/checked-code"

export gen fn library(lib: ForeignLibrary) -> Translation {
    return built([], [])
}
```

Each call becomes one function with the name `ForeignCall.entry`. A native program is linked
with it, and then it takes the program's `unsigned char* memory` and the arguments after it,
each in as many numbers as `slots` of this module says, and then the addresses that `Answer`
asks for. Each number is a `uint64_t`, or the float that `passed` says. It returns what `Answer`
puts in slot 0, as `answered` says. An address counts from `memory`, except that of a
`ForeignPointer`. If the call cannot be made, it calls `void vyrn_stop(const char* why)`, which
the program has and which does not come back.

`vyrn run` loads the library instead, where `ForeignLibrary.loaded` is set. The function is then
`const char* entry(unsigned char* memory, uint64_t* slots)`, with the same numbers in `slots`, a
float as its bits. It writes slot 0 and returns NULL, or why the call cannot be made.

## FloatKind

```vyrn
type FloatKind = { bits: Int64 }
```

A floating-point number of 32 or 64 bits.

## ScalarKind

```vyrn
type ScalarKind = IntKind | FloatKind | BoolKind
```

A number or a `Bool`, which takes one slot. A float is there as its bits.

## RecordKind

```vyrn
type RecordKind = { of: String }
```

The library's record `of`, which `ForeignLibrary.records` describes.

## PlaceKind

```vyrn
type PlaceKind = IntKind | FloatKind | BoolKind | RecordKind
```

What stands behind an address.

## Nothing

```vyrn
type Nothing = {  }
```

A function with no result.

## Scalar

```vyrn
type Scalar = { kind: ScalarKind }
```

## LentText

```vyrn
type LentText = {  }
```

A String: its address and its length. Nothing says where it ends but the length.

## MaybeText

```vyrn
type MaybeText = {  }
```

An `Option<String>`: 1 or 0 for `None`, then the address and the length.

## MaybeScalar

```vyrn
type MaybeScalar = { kind: ScalarKind }
```

An `Option` of a scalar: 1 or 0 for `None`, then the scalar.

## Elements

```vyrn
type Elements = { kind: PlaceKind, written: Bool }
```

An array lent for the call: the address of its elements and how many they are.

## Place

```vyrn
type Place = { kind: PlaceKind }
```

A scalar or a record the function may change: its address.

## Whole

```vyrn
type Whole = { of: String }
```

The library's record `of` by value: its address.

## ForeignPointer

```vyrn
type ForeignPointer = { of: String, maybe: Bool, written: Bool, given: Bool }
```

A pointer to the library's type `of`, which takes one slot. With `maybe` it may be NULL. With
`written` the function may change the value behind it, and with `given` the value is the
library's from now on.

## PointerPlace

```vyrn
type PointerPlace = { of: String, maybe: Bool }
```

A pointer to the library's type `of` that the function may replace by another: the address of
8 bytes that hold it. With `maybe` it may be NULL, before the call and after.

## Callback

```vyrn
type Callback = { number: Int64, args: Array<Argument>, result: Returned }
```

A function of the program that the library may call until its own call ends, and on no other
thread. Of `args`, an `Elements` is never written, and the value behind a `ForeignPointer` stays
the library's.

It takes one slot, which holds the address of a value of the program. To call it, hand over that
address and then, for each argument, the numbers:

- a `Scalar` itself. Less than 64 bits cross as an `int32_t`, and a float as it is.
- a `LentText`: the address of the text and its length in bytes.
- an `Elements`: the address, the count of elements and their bytes. A `Whole` is an array of
  one.
- a `ForeignPointer` itself.

These addresses are those of the process. The result is a `Scalar`, `Nothing` or a `KeptText`,
which comes as the address of `struct { void (*give)(void*); uint64_t length; char text[]; }`,
or as 0 if there is no memory. The library reads it and then hands it to its `give`.

In a native program, `const void* vyrn_callback(uint64_t number, void** program)` gives the
function that makes the call. It takes `program` before the address. What the call says while
it runs ends the program past the library, which may not go on then: add 1 to
what `uint32_t* vyrn_lent(void)` points at before the library's function and take it away after.
It counts for the thread that asks.

A thread of `beside` may call a library too. `uint32_t vyrn_beside` is 0 until one was started.
From then on `void vyrn_wait(uint32_t* busy)` waits until `busy` is 0 and sets it to 1, and
`void vyrn_wake(uint32_t* busy)` sets it back, for a language whose functions ask for one thread
at a time.

In a loaded library, slot -1 holds the address of
`int call(uint64_t number, uint64_t* slots)`, which takes the same numbers in `slots`, a float as
its bits, and writes the result to slot 0. If it does not return 0, the program has ended: leave
the library's function at once and return any text. With the number `UINT64_MAX` it ends the
process and says why, the text whose address is in slot 0.

## Argument

```vyrn
type Argument = Scalar | LentText | MaybeText | MaybeScalar | Elements | Place | Whole | ForeignPointer | PointerPlace | Callback
```

How an argument crosses.

## ReturnedPointer

```vyrn
type ReturnedPointer = { of: String, owned: Bool }
```

A pointer to the library's type `of`, never NULL. With `owned` it is the program's, which ends
it with a `Release`.

## KeptText

```vyrn
type KeptText = {  }
```

A text in the library's memory, written as `KeptElements` is.

## KeptElements

```vyrn
type KeptElements = { kind: PlaceKind }
```

An array in the library's memory, as seven numbers of 64 bits: the address of its elements, how
many they are, how many bytes they take, the address of the function that gives the memory back
to the library, a number for it, how many bytes before the elements are the program's to
write, and 1 if this is a text that is UTF-8 for certain, which the program checks otherwise.
They all start as 0.

The program copies the elements and then calls
`void give(void* address, uint64_t count, uint64_t number)`, unless its address is 0. If there
are 40 bytes before the elements, a native program may use the array where it is, as its own. It
calls `give` later then, at the latest before the next call that returns an array or a text.

## Returned

```vyrn
type Returned = Nothing | Scalar | Whole | ReturnedPointer | KeptText | KeptElements
```

A value that a library hands back.

## Always

```vyrn
type Always = { of: Returned }
```

A result of one kind. A `Scalar` and a `ReturnedPointer` go in slot 0. The slot after the
arguments holds the address to write any other to.

## Maybe

```vyrn
type Maybe = { of: Returned }
```

An `Option`: slot 0 takes 1, or 0 for `None`. The slot after the arguments holds the address to
write `of` to, if it is not `Nothing`.

## Either

```vyrn
type Either = { ok: Returned, err: Returned }
```

A `Result`: slot 0 takes 1 for `Ok`, or 0 for `Err`. The slots after the arguments hold the
address to write `ok` to and then the one for `err`, each if it is not `Nothing`.

## Answer

```vyrn
type Answer = Always | Maybe | Either
```

How a result crosses.

## FreeFunction

```vyrn
type FreeFunction = { name: String }
```

A function of the library.

## MemberFunction

```vyrn
type MemberFunction = { name: String, of: String }
```

The function `name` of the library's type `of`. If it takes a value of it, that is the first
argument.

## Release

```vyrn
type Release = { of: String }
```

What ends a value of the library's type `of`, the one argument.

## Callee

```vyrn
type Callee = FreeFunction | MemberFunction | Release
```

What a call reaches.

## ForeignCall

```vyrn
type ForeignCall = { callee: Callee, entry: String, file: String, line: Int64, args: Array<Argument>, result: Answer, waits: Bool }
```

A function the program calls, declared at `line` of `file`.

With `waits` the call is made on another thread, and `entry` only prepares it. It puts the
address of this in slot 0, in the memory of the library:

```c
struct {
    void (*run)(void* job, uint64_t zero);
    void (*give)(void* slot, uint64_t one, uint64_t job);
    const char* why;
    uint64_t slot;
};
```

The program has `run` called on a thread, which makes the call. It writes why the call cannot be
made, a text that stays, or NULL, and what the result puts in slot 0. What the arguments
point at stays until then. Then the program calls `give`, which frees it. `run` may not
call `vyrn_stop`, and no argument is a `Callback`.

## Member

```vyrn
type Member = { name: String, kind: PlaceKind, at: Int64, count: Int64 }
```

The field `name` of a record, `at` bytes after its start: a fixed array of `count`, or no array
if that is 0.

## Shape

```vyrn
type Shape = { name: String, file: String, line: Int64, size: Int64, members: Array<Member> }
```

A record the program declares at `line` of `file` and a library takes: where its fields stand
in the program's memory. The module that builds the library has to check that the library
puts them there too.

## Setting

```vyrn
type Setting = { name: String, values: Array<String>, folder: String }
```

A key of the library in `vyrn.von` with its strings. A relative path in it starts at `folder`.

## ForeignLibrary

```vyrn
type ForeignLibrary = { name: String, host: String, project: String, loaded: Bool, settings: Array<Setting>, records: Array<Shape>, calls: Array<ForeignCall> }
```

A library and the functions of it that the program calls. A record stands after those that its
fields hold. `host` is the system the program is
built for: `linux`, `macos` or `windows`, or `wasm` for a WebAssembly module, such as a page has.
`project` is the folder of the project that is built.
`loaded` says that `vyrn run` loads the library, and not that a program is linked with it.

## ExportedArgument

```vyrn
type ExportedArgument = Scalar | LentText | MaybeText | MaybeScalar | Elements | Whole
```

How an argument of an `ExportedFunction` crosses.

## Parameter

```vyrn
type Parameter = { name: String, argument: ExportedArgument }
```

A parameter of an `ExportedFunction`.

## ExportedFunction

```vyrn
type ExportedFunction = { name: String, doc: String, params: Array<Parameter>, result: Answer }
```

A function of the program that another language calls.

It takes numbers of 8 bytes, one after the other. Those of an argument are the ones that
`Callback` lists, and a `MaybeScalar` or a `MaybeText` has 1 or 0 for `None` before them. The
addresses are those of the process, and what stands there is read before the function runs.

A `Scalar` that it always returns is the first number afterwards, a float as its bits. Any other
result is handed over before the function ends, as `MachineCode` says. A `Maybe` with no value
hands nothing over.

## MachineCode

```vyrn
type MachineCode = { processor: String, system: String, text: String, calls: Array<String> }
```

The machine code of a library for a `processor`, `x86_64` or `aarch64`, and the calls of a
`system`, `unix`, `windows` or `apple`.

`text` is the code as an assembler takes it. It stands at a multiple of 64 bytes, and directly
behind it stands a jump to each host function that `calls` names, 16 bytes from one to the next.
The code starts with `struct program` of `compiler/vyrn-x64/src/host/program.h`, and the host
gives it the memory and the start that the C file there gives a program.

Where the `callbacks` of that head stand, so do the places of its functions, each in 32 bits
and counted from the head. The first is `void give_up(void* instance)`, which ends the last call
of that instance from any function it calls. Then come the start of the program and the
`ExportedLibrary.functions`, each an `int f(void* instance, uint64_t* numbers)`. It returns 0,
or 1 if the call was given up. Behind its globals an instance has 8 bytes for these two. The last
function frees a block that `vyrn_take` filled, whose address in the memory it gets.

A call that is given up leaves the memory as it was at that moment, and values in it may be half
changed. So the next call needs the memory and the globals as they are after the start. If
`ExportedLibrary.state` is set, module state would be lost with that. The code then calls
`vyrn_begin(instance)` as soon as the arguments keep their rules. A call that is given up before
has changed nothing, and the instance stays good once the blocks of its arguments are freed.

Every host function takes the instance first, but `wasm_rt_trap`, which takes it second. A
result that is no number goes to `vyrn_hand(instance, good, from, count)`: `count` elements at
`from` in the memory, and `good` is 0 for the one of `Err`.

## ExportedLibrary

```vyrn
type ExportedLibrary = { name: String, file: String, state: Bool, records: Array<Shape>, functions: Array<ExportedFunction>, code: Array<MachineCode> }
```

A library that programs of another language use, and the `entry` of a `Product` in `vyrn.von`
that is no `Artifact`. `file` is the entry as the project names it.

The module that declares the product's record exports
`gen fn exports(lib: ExportedLibrary) -> Translation`, which answers the `package` of that
language.

### `state: Bool`

Whether the program has module state that may change.

## package

```vyrn
fn package(files: Array<WrittenFile>) -> Translation
```

Answers the files of a package. The first line of each has to hold `vyrn build` in a comment: a
build writes over no other file.

## WrittenFile

```vyrn
type WrittenFile = { name: String, text: String }
```

A file that stands in `inputFolder` when the tool runs, such as `src/lib.rs`.

A line of `text` that starts with `//@ ` and goes on with a file and a line, as in
`//@ main.vyrn:12`, says what the lines after it were written for. What the tool says of them
is then said of that line.

## KeptFile

```vyrn
type KeptFile = { name: String, path: String }
```

A file that the tool writes to `inputFolder` and the project keeps at `path`. A later build
finds it there again, also on another machine.

## Advice

```vyrn
type Advice = { says: String, answer: String }
```

What the user can do when a tool refuses a library and its output has the text `says`.

## BuildStep

```vyrn
type BuildStep = { tool: String, args: Array<String>, offline: Array<String>, files: Array<WrittenFile>, kept: Array<KeptFile>, advice: Array<Advice> }
```

One run of the program `tool` with `args`, which writes an object file or a static library.

In `args`, `outputFile` stands for the path to write, `inputFolder` for the folder of `files`
and `sharedFolder` for one that all steps of the tool share. `usedFiles` stands for a file to
list what the tool read, as `make` takes it: with it, the step runs again only if one of those
files changed. `offline` are more arguments for a build that may not use the network.

## outputFile

```vyrn
fn outputFile() -> String
```

What stands in `BuildStep.args` for the file the step writes.

## inputFolder

```vyrn
fn inputFolder() -> String
```

What stands in `BuildStep.args` for the folder that holds `BuildStep.files`.

## usedFiles

```vyrn
fn usedFiles() -> String
```

What stands in `BuildStep.args` for the file that lists what the tool read.

## sharedFolder

```vyrn
fn sharedFolder() -> String
```

What stands in `BuildStep.args` for a folder that every step of the tool shares and that stays.

## dataPlace

```vyrn
fn dataPlace() -> String
```

What stands in `BuildStep.args` for the address in the program's memory where the data of a
WebAssembly module begins.

For the host `wasm`, each step writes such a module, which `vyrn` puts into the program's own. It
imports its memory and has no stack: if it exports the global `__stack_pointer`, it gets the
program's. The program calls `_initialize` first, if the module exports that.

From the module `vyrn` it may import:

- `__vyrn_malloc(i64) -> i32` and `__vyrn_free(i32)`. It may not make the memory larger itself.
- `__vyrn_stop(i32)`, which ends the program with the text whose block it gets.
- `vyrn_callback(i64) -> i32`, the function of a `Callback` by its number, which is called as in
  a native program.

It exports what `std/runtime/foreign` calls for texts and arrays, all with numbers of 64 bits:
`vyrn_take`, `vyrn_give`, `vyrn_adopt`, `vyrn_disown` and `vyrn_fail`.

A library with no step for this host has its functions in JavaScript.

## tablePlace

```vyrn
fn tablePlace() -> String
```

What stands in `BuildStep.args` for the place in the program's table where the functions of a
WebAssembly module begin.

## slots

```vyrn
fn slots(a: Argument) -> Int64
```

How many slots the argument `a` takes.

## passed

```vyrn
fn passed(c: ForeignCall) -> Array<Int64>
```

The bits of the float that each slot of `c` holds, which the function `entry` takes as a
`float` or a `double`, or 0 for a slot that it takes as a `uint64_t`.

## answered

```vyrn
fn answered(c: ForeignCall) -> Int64
```

The bits of the float that the function `entry` of `c` returns, or 0 if it returns a
`uint64_t`, which is also what it does for a function with no result.

## under

```vyrn
fn under(folder: String, path: String) -> String
```

The path `path` of a setting whose folder is `folder`.

## named

```vyrn
fn named(c: Callee) -> String
```

The name of what `c` reaches, as the program spells it.

## built

```vyrn
fn built(steps: Array<BuildStep>, link: Array<String>) -> Translation
```

Answers the `steps` that build a library, and the arguments that `link` a program with it, as
clang takes them. One that stands twice is passed once, so a pair is one argument, such as
`-Wl,-framework,Security`.

## refusedLibrary

```vyrn
fn refusedLibrary(why: String) -> Translation
```

Refuses the library because of `why`, a sentence with no full stop.

## refusedAt

```vyrn
fn refusedAt(file: String, line: Int64, why: String) -> Translation
```

Refuses the declaration at `line` of `file` because of `why`, a sentence with no full stop.
