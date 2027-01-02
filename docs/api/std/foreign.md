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
many as `slots` of this module says, and takes the result in the first. An address in a slot
counts from `memory`, except that of a `ForeignPointer`. The function answers NULL, or why the call
cannot be made, which ends the program.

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

A String: its address and its length. It holds no NUL, and none stands after it. As a result
it is the address in the process of a text that ends in a NUL, or 0.

## MaybeText

```vyrn
type MaybeText = {  }
```

An `Option<String>`: an address and a length. The text ends in a NUL, which the length
counts, and `None` has the length 0.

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

The library's record `of` by value: its address. As a result, it is written to the address in
the slot after the arguments.

## ForeignPointer

```vyrn
type ForeignPointer = { of: String }
```

A pointer to the library's type `of`, which takes one slot.

## PointerPlace

```vyrn
type PointerPlace = { of: String }
```

A pointer to the library's type `of` that the function may change: the address of 8 bytes that
hold it.

## Argument

```vyrn
type Argument = Scalar | LentText | MaybeText | Elements | Place | Whole | ForeignPointer | PointerPlace
```

How an argument crosses.

## Answer

```vyrn
type Answer = Nothing | Scalar | LentText | Whole | ForeignPointer
```

How a result crosses.

## ForeignCall

```vyrn
type ForeignCall = { name: String, entry: String, file: String, line: Int64, args: Array<Argument>, result: Answer }
```

A function the program calls, declared at `line` of `file`.

## Member

```vyrn
type Member = { path: String, kind: ScalarKind, at: Int64, count: Int64 }
```

A scalar in a record, `at` bytes after its start: `count` of them one after the other, or one.
`path` leads to it, as in `body.mass`.

## Shape

```vyrn
type Shape = { name: String, file: String, line: Int64, size: Int64, members: Array<Member> }
```

A record the program declares at `line` of `file` and a library takes: where its parts stand
in the program's memory. The module that builds the library has to check that the library
puts them there too.

## Setting

```vyrn
type Setting = { name: String, values: Array<String>, folder: String }
```

A key of the library in `vyrn.json` with its strings. A relative path in it starts at `folder`.

## ForeignLibrary

```vyrn
type ForeignLibrary = { name: String, host: String, settings: Array<Setting>, records: Array<Shape>, calls: Array<ForeignCall> }
```

A library and the functions of it that the program calls. `host` is the system the program is
built for: `linux`, `macos` or `windows`.

## BuildStep

```vyrn
type BuildStep = { tool: String, args: Array<String>, kind: String, text: String }
```

One run of the program `tool` with `args`, which writes an object file or a static library.

In `args`, `outputFile` stands for the path to write. `inputFile` stands for a file that holds
`text`, its name ending in `.` and `kind`. `usedFiles` stands for a file to list what the tool
read, as `make` takes it: with it, the step runs again only if one of those files changed.

## outputFile

```vyrn
fn outputFile() -> String
```

The word of `BuildStep.args` for the file the step writes.

## inputFile

```vyrn
fn inputFile() -> String
```

The word of `BuildStep.args` for the file that holds `BuildStep.text`.

## usedFiles

```vyrn
fn usedFiles() -> String
```

The word of `BuildStep.args` for the file that lists what the tool read.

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

## built

```vyrn
fn built(steps: Array<BuildStep>, link: Array<String>) -> Translation
```

Answers the `steps` that build a library, and the arguments that `link` a program with it, as
clang takes them.

## refusedLibrary

```vyrn
fn refusedLibrary(why: String) -> Translation
```

Refuses the library because of `why`, a sentence with no full stop.
