# std/fncode

A checked function as data, for a library that turns it into code of another machine.

The compiler hands a `CheckedCode` to a translator, a `gen fn` a library exports, while the
program compiles:

```vyrn
import { CheckedCode, Translation, translation } from "std/fncode"

export gen fn count(code: CheckedCode) -> Translation {
    return translation([UInt8(code.fns.length)])
}
```

Each check of the function is spelled out as a comparison and a `Fail`, each generic
function is one per type, and a record is a value or an array per field. No row
allocates, does I/O or calls its own function again.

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
type Value = { kind: Kind, once: Bool }
```

What a function computes in: a number per value. One that is `once` is made by one row,
and read only by later rows of the same block or of a block inside it.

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

## ByArray

```vyrn
type ByArray = { kind: Kind, written: Bool }
```

A parameter that is an array. The rows of a function name its arrays by number, in the
order of its parameters. Two parameters may be one array.

## Param

```vyrn
type Param = ByValue | ByPlace | ByArray
```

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

## UnaryOp

```vyrn
type UnaryOp = Negate | Not
```

## Const

```vyrn
type Const = { to: Int64, bits: Int64 }
```

Makes `to` from the low bits `bits`: an integer, a `Bool` as 0 or 1, or a `Float32`'s bits.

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

Makes `to` from `a`: an integer wraps to the kind of `to`, or is rounded to a `Float32`.

## Count

```vyrn
type Count = { to: Int64, array: Int64 }
```

Makes `to`, an `Int64`, the length of `array`.

## Load

```vyrn
type Load = { to: Int64, array: Int64, at: Int64 }
```

Makes `to` element `at`, an `Int64` inside the array.

## Store

```vyrn
type Store = { array: Int64, at: Int64, value: Int64 }
```

Stores `value` as element `at`, which no other run of the entry reads or stores.

## Join

```vyrn
type Join = { op: BinaryOp, array: Int64, at: Int64, value: Int64 }
```

Stores element `at` joined with `value` by `op`, in one step: other runs of the entry may
join a value to it at the same time.

## Set

```vyrn
type Set = { to: Int64, a: Int64 }
```

Sets `to`, which is not `once`, to what `a` holds.

## Call

```vyrn
type Call = { callee: Int64, to: Option<Int64>, args: Array<Int64> }
```

Calls function `callee` and makes `to` of its result, if it has one. `args` holds a value
or an array per parameter.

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
type Return = { value: Option<Int64> }
```

## Fail

```vyrn
type Fail = {  }
```

Ends this run of the entry: a check failed. The program finds out which.

## Action

```vyrn
type Action = Const | Unary | Binary | Convert | Count | Load | Store | Join | Set | Call | If | Cycle | Leave | Again | Return | Fail
```

## Row

```vyrn
type Row = { line: Int64, does: Action }
```

One step and the source line it comes from. A `Leave`, an `Again`, a `Return` and a `Fail`
are the last row of their block, and so is an `If` or a `Cycle` no path leaves at its end.

## Func

```vyrn
type Func = { name: String, file: String, result: Option<Kind>, params: Array<Param>, values: Array<Value>, rows: Array<Row> }
```

One function. `file` is `std/math.vyrn` for one of std's and empty for one of the program's
main file. A translator may write a machine's own instruction for a call, if `name` and
`file` name a function the machine has: the rows are what the program computes without
that machine, and the two may round differently.

## CheckedCode

```vyrn
type CheckedCode = { fns: Array<Func>, settings: Array<String> }
```

The functions a function calls and itself, the entry, at 0. The entry's parameters are what
it captures and then its own. `settings` are the names `vyrn build --set` gives the build.

## Translation

```vyrn
type Translation = { text: String }
```

What a translator answers.

## Translation.reading

```vyrn
fn Translation.reading(self: Translation, setting: String) -> Translation
```

The answer, and that the translator reads `setting`. `vyrn build --set` refuses a name no
translator of the program states.

## translated

```vyrn
fn translated<A, R>(f: fn(A) -> R effects trap, with: fn(CheckedCode) -> Translation) -> Array<UInt8> effects alloc
```

The bytes the translator `with` makes of `f`'s checked code while the program compiles.
`with` is an exported `gen fn`, given by its name. If it refuses `f`, or `f` is a function no
`CheckedCode` holds, the program does not compile.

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
