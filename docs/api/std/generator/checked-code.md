# std/generator/checked-code

A checked function as data, for a library that turns it into code of another machine.

The compiler hands a `CheckedCode` to a translator, a `gen fn` a library exports, while the
program compiles:

```vyrn
import { CheckedCode, Translation, translation } from "std/generator/checked-code"

export gen fn count(code: CheckedCode) -> Translation {
    return translation([UInt8(code.fns.length)])
}
```

Each check of the function is spelled out as a comparison and a `Fail`, each generic function
is one per type, and a record is a value or an array per field, or the parts of an element. No
row allocates, does I/O or calls its own function again.

## IntKind

```vyrn
type IntKind = { bits: Int64, signed: Bool }
```

An integer of 8, 16, 32 or 64 bits.

## Float32Kind

```vyrn
type Float32Kind = {  }
```

## BoolKind

```vyrn
type BoolKind = {  }
```

A `Bool`, which an array holds as a byte that is 0 or 1.

## Kind

```vyrn
type Kind = IntKind | Float32Kind | BoolKind
```

## Value

```vyrn
type Value = { kind: Kind, once: Bool, many: Option<Int64> }
```

What a function computes in. A value is a number of `kind`, or as many of them side by side as
`many` says, which a fixed array is. One that is `once` is made by one row, and read only by
later rows of the same block or of a block inside it. A value with a `many` never is.

## Answer

```vyrn
type Answer = { kind: Kind, many: Option<Int64> }
```

A result of a function, which is a number or `many` of them as a `Value` is.

## ByValue

```vyrn
type ByValue = { value: Int64 }
```

A parameter that is a copy in value `value`.

## ByPlace

```vyrn
type ByPlace = { value: Int64 }
```

A parameter that is the caller's value, in `value`: what the function sets, the caller reads.

## Part

```vyrn
type Part = { kind: Kind, at: Int64 }
```

A number that an element of an array holds, `at` bytes after the element's first.

## Layout

```vyrn
type Layout = { parts: Array<Part>, size: Int64 }
```

How an array holds an element: its parts and the `size` bytes it takes. A record has a part
for each number in it and in the records inside it, in the order of their places, and maybe
bytes that are no part. Anything else is one part.

## ByArray

```vyrn
type ByArray = { element: Layout, written: Bool }
```

A parameter that is an array. The rows of a function name its arrays by number, in the
order of its parameters. Two parameters may be one array.

## Param

```vyrn
type Param = ByValue | ByPlace | ByArray
```

## OwnArray

```vyrn
type OwnArray = { element: Layout, length: Int64 }
```

An array of a function's own, of `length` elements. They hold nothing until a row stores them.

## Plus

```vyrn
type Plus = {  }
```

## Minus

```vyrn
type Minus = {  }
```

## Times

```vyrn
type Times = {  }
```

## Quotient

```vyrn
type Quotient = {  }
```

The quotient, rounded toward zero. The divisor is not 0, and the quotient fits.

## Remainder

```vyrn
type Remainder = {  }
```

The remainder, with the sign of the dividend. The divisor is not 0, and by -1 it is 0.

## And

```vyrn
type And = {  }
```

## Or

```vyrn
type Or = {  }
```

## Xor

```vyrn
type Xor = {  }
```

## ShiftLeft

```vyrn
type ShiftLeft = {  }
```

A shift by 0 up to the bits of the kind, that number excluded. `ShiftRight` of a signed integer
repeats its sign.

## ShiftRight

```vyrn
type ShiftRight = {  }
```

## Equal

```vyrn
type Equal = {  }
```

## Unequal

```vyrn
type Unequal = {  }
```

## Less

```vyrn
type Less = {  }
```

## LessEqual

```vyrn
type LessEqual = {  }
```

## BinaryOp

```vyrn
type BinaryOp = Plus | Minus | Times | Quotient | Remainder | And | Or | Xor | ShiftLeft | ShiftRight | Equal | Unequal | Less | LessEqual
```

An operation on two values of one kind. An integer result wraps to its kind, a `Float32`
one is rounded to nearest even, and each from `Equal` on makes a `Bool`. A comparison with a
NaN is false, and `Unequal` is true. `a > b` is `Less` of `b` and `a`.

## Negate

```vyrn
type Negate = {  }
```

## Not

```vyrn
type Not = {  }
```

The other `Bool`, or an integer with each bit flipped.

## Leading

```vyrn
type Leading = {  }
```

How many of an integer's bits are 0 above its highest 1, or below its lowest: all of them if
it is 0.

## Trailing

```vyrn
type Trailing = {  }
```

## Ones

```vyrn
type Ones = {  }
```

How many of an integer's bits are 1.

## Root

```vyrn
type Root = {  }
```

The square root of a `Float32`, rounded to nearest even. It is NaN below zero.

## UnaryOp

```vyrn
type UnaryOp = Negate | Not | Leading | Trailing | Ones | Root
```

## Const

```vyrn
type Const = { to: Int64, bits: Int64 }
```

Makes `to` from the low bits `bits`: an integer, a `Bool` as 0 or 1, or a `Float32`'s bits. Each
number of a `many` is that.

## Unary

```vyrn
type Unary = { op: UnaryOp, to: Int64, a: Int64 }
```

## Binary

```vyrn
type Binary = { op: BinaryOp, to: Int64, a: Int64, b: Int64 }
```

## Convert

```vyrn
type Convert = { to: Int64, a: Int64 }
```

Makes `to` from `a`: an integer wraps to the kind of `to`, or is rounded to a `Float32`. A
`Float32` loses its fraction and becomes an integer of 64 bits: the nearest one if it is out of
range, and 0 if it is NaN.

## Bits

```vyrn
type Bits = { to: Int64, a: Int64 }
```

Makes `to` of the bits of `a`: a `Float32` of a `UInt32`, or a `UInt32` of a `Float32`. The sign
and the payload of a NaN that arithmetic made are the machine's.

## Count

```vyrn
type Count = { to: Int64, array: Int64 }
```

Makes `to`, an `Int64`, the length of `array`.

## Load

```vyrn
type Load = { to: Int64, array: Int64, at: Int64, part: Int64 }
```

Makes `to` part `part` of element `at`, an `Int64` inside the array.

## Store

```vyrn
type Store = { array: Int64, at: Int64, part: Int64, value: Int64 }
```

Stores `value` as part `part` of element `at`, which no other run of the entry reads or stores.

## Join

```vyrn
type Join = { op: BinaryOp, array: Int64, at: Int64, value: Int64 }
```

Stores element `at` joined with `value` by `op`, in one step: other runs of the entry may
join a value to it at the same time. The element is one integer.

## Set

```vyrn
type Set = { to: Int64, a: Int64 }
```

Sets `to`, which is not `once`, to what `a` holds, each number of it.

## Nth

```vyrn
type Nth = { to: Int64, of: Int64, at: Int64 }
```

Makes `to` number `at`, an `Int64` inside it, of the `many` that value `of` holds.

## SetNth

```vyrn
type SetNth = { of: Int64, at: Int64, value: Int64 }
```

Sets number `at` of value `of` to `value`.

## Call

```vyrn
type Call = { callee: Int64, to: Array<Int64>, args: Array<Int64> }
```

Calls function `callee` and makes a value of `to` of each of its results. `args` holds a value
or an array per parameter.

## ParallelCall

```vyrn
type ParallelCall = { callee: Int64, count: Int64, args: Array<Int64> }
```

Calls function `callee` once for each number below `count`, an `Int64`, with `args` and then the
number. The calls may run at once or in any order, and all end before the next row. None reads or
stores an element that another stores. A call of a `Join` is one that others may make of the same
element. No `ParallelCall` is in `callee` or in what it calls.

## If

```vyrn
type If = { holds: Int64, then: Array<Row>, other: Array<Row> }
```

## Cycle

```vyrn
type Cycle = { body: Array<Row> }
```

Repeats `body` until a `Leave` or a `Return` leaves it.

## Leave

```vyrn
type Leave = {  }
```

## Again

```vyrn
type Again = {  }
```

## Return

```vyrn
type Return = { values: Array<Int64> }
```

Leaves the function with a value for each of its results.

## Fail

```vyrn
type Fail = { text: String, number: Option<Int64>, rest: String }
```

Ends this run of the entry: a check failed. The program prints `text`, then the value `number`,
if there is one, in decimal, and then `rest`.

## Action

```vyrn
type Action = Const | Unary | Binary | Convert | Bits | Count | Load | Store | Join | Set | Nth | SetNth | Call | ParallelCall | If | Cycle | Leave | Again | Return | Fail
```

## Row

```vyrn
type Row = { line: Int64, does: Action }
```

One step and the source line it comes from. A `Leave`, an `Again`, a `Return` and a `Fail`
are the last row of their block, and so is an `If` or a `Cycle` no path leaves at its end.

## Func

```vyrn
type Func = { name: String, file: String, results: Array<Answer>, params: Array<Param>, shared: Array<OwnArray>, values: Array<Value>, rows: Array<Row> }
```

One function. It has no result, one, or the parts of a record. Its rows number the arrays of
`shared` after those of `params`. `file` is `std/math.vyrn` for
one of std's, empty for one of the program's main file, and starts with `./` for one of another
file in the project's folder, so `./std/math.vyrn` is not std's. A translator may write a machine's
own instruction for a call, if `name` and `file` name a function the machine has: the rows are
what the program computes without that machine, and the two may round differently.

## CheckedCode

```vyrn
type CheckedCode = { fns: Array<Func>, answer: Option<Layout>, given: Array<TypeNode> }
```

The functions a function calls and itself, the entry, at 0. The entry's parameters are what it
captures and then its own. `answer` says how an array holds what the entry answers, a part for
each result, and is `None` if it answers nothing. `given` is the type `T` of
`translated<T>(f, with)` first, and then the types in it, or is empty if the call names none.
A tuple is a node of kind `tuple`.

## Translation

```vyrn
type Translation = { text: String }
```

What a translator answers.

## Machine

```vyrn
type Machine = { name: String }
```

What a translator writes for: `@Machine { name: "GPU" }` above its `gen fn`. The editor
says the name above each function that a program hands to the translator, and above what such
a function calls.

## translated

```vyrn
fn translated<T, A, R>(f: fn(A) -> R effects trap + lane, with: fn(CheckedCode) -> Translation) -> Array<UInt8> effects alloc
```

The bytes the translator `with` makes of `f`'s checked code while the program compiles.
`with` is an exported `gen fn`, given by its name. If it refuses `f`, or `f` is a function no
`CheckedCode` holds, the program does not compile. `T` is a type `with` reads in
`CheckedCode.given`, such as what a device was opened for.

## translates

```vyrn
fn translates<T, A>(f: A effects trap, with: fn(CheckedCode) -> Translation) -> Bool
```

Whether the translator `with` takes `f`, a function of any parameters. Only a `where` clause asks
it, through a function of the library that has `with`, and the compiler answers while the
program compiles.

## translation

```vyrn
fn translation(bytes: Array<UInt8>) -> Translation
```

The bytes the program holds.

## refused

```vyrn
fn refused(at: Int64, line: Int64, has: String) -> Translation
```

Refuses the program for what function `at` has at `line`, or for the whole function if
`line` is 0. `has` follows "it has", as in `a division of Float32`.
