# std/foreign

How a program calls the libraries of another language.

A program declares each function it calls, as in `extern "zlib" fn crc32(..)`, and `vyrn.json`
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

Each call becomes one function with the name `ForeignCall.entry` and the C signature
`const char* entry(unsigned char* memory, uint64_t* slots)`. `slots` holds the arguments, as
many as `slots` of this module says, and after them the addresses that `Answer` asks for. An
address in a slot counts from `memory`, except that of a `ForeignPointer`. The function answers
NULL, or why the call cannot be made, which ends the program.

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

## Argument

```vyrn
type Argument = Scalar | LentText | MaybeText | MaybeScalar | Elements | Place | Whole | ForeignPointer | PointerPlace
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

An array in the library's memory, as five numbers of 64 bits: the address of its elements, how
many they are, how many bytes they take, the address of the function that gives the memory back
to the library, and a number for it. The program copies the elements and then calls
`void give(void* address, uint64_t count, uint64_t number)`, unless its address is 0.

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
type ForeignCall = { callee: Callee, entry: String, file: String, line: Int64, args: Array<Argument>, result: Answer }
```

A function the program calls, declared at `line` of `file`.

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

A key of the library in `vyrn.json` with its strings. A relative path in it starts at `folder`.

## ForeignLibrary

```vyrn
type ForeignLibrary = { name: String, host: String, project: String, settings: Array<Setting>, records: Array<Shape>, calls: Array<ForeignCall> }
```

A library and the functions of it that the program calls. A record stands after those that its
fields hold. `host` is the system the program is
built for: `linux`, `macos` or `windows`. `project` is the folder of the project that is built.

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

## BuildStep

```vyrn
type BuildStep = { tool: String, args: Array<String>, offline: Array<String>, files: Array<WrittenFile>, kept: Array<KeptFile> }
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

## slots

```vyrn
fn slots(a: Argument) -> Int64
```

How many slots the argument `a` takes.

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
