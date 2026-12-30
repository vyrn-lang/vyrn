# std/spirv

A translator to SPIR-V, the form a Vulkan device takes a kernel in.

The module has one entry point, `main`. Lane `i` runs the function with the first lane plus
`i` as its last parameter. Descriptor set 0 holds the slots at binding 0, the results at
binding 1 if the function answers a value, and then each array. A slot is 8 bytes: one per
parameter, where an array's is its length and the last is the first lane, then the number of
lanes, then a word a lane makes 1 where it fails a check. `Gpu` of `std/gpu` runs it.

## Module.id

```vyrn
fn Module.id(modify self: Module) -> Int64
```

## Module.refuse

```vyrn
fn Module.refuse(modify self: Module, why: Translation) -> Unit
```

Keeps the first reason not to translate the code.

## Module.shared

```vyrn
fn Module.shared(modify self: Module, op: Int64, before: Array<Int64>, after: Array<Int64>) -> Int64
```

The type or constant `op`, whose id comes after its first `before` operands.

## Module.ty

```vyrn
fn Module.ty(modify self: Module, op: Int64, operands: Array<Int64>) -> Int64
```

## Module.int

```vyrn
fn Module.int(modify self: Module, bits: Int64, sign: Bool) -> Int64
```

## Module.stored

```vyrn
fn Module.stored(modify self: Module, kind: Kind, bits: Int64) -> Int64
```

The type of `bits` a buffer holds `kind` in: no buffer holds a `Bool`.

## Module.held

```vyrn
fn Module.held(modify self: Module, kind: Kind) -> Int64
```

The type a function holds `kind` in.

## Module.answers

```vyrn
fn Module.answers(modify self: Module, result: Option<Kind>) -> Int64
```

The type a function of `result` answers.

## Module.bool

```vyrn
fn Module.bool(modify self: Module) -> Int64
```

## Module.pointer

```vyrn
fn Module.pointer(modify self: Module, class: Int64, to: Int64) -> Int64
```

## Module.constant

```vyrn
fn Module.constant(modify self: Module, kind: Kind, n: Int64) -> Int64
```

The constant of `kind` with the low bits of `n`.

## Module.index

```vyrn
fn Module.index(modify self: Module, n: Int64) -> Int64
```

The constant `n` of what counts lanes, elements and slots.

## Module.buffer

```vyrn
fn Module.buffer(modify self: Module, block: Int64, binding: Int64, writes: Bool) -> Int64
```

## Module.block

```vyrn
fn Module.block(modify self: Module, members: Array<Int64>) -> Int64
```

The block of `members`, 8 bytes each, decorated once.

## Module.array

```vyrn
fn Module.array(modify self: Module, kind: Kind) -> Int64
```

## Module.failure

```vyrn
fn Module.failure(modify self: Module) -> Int64
```

The `Bool` of an invocation that a failed check makes true.

## Module.close

```vyrn
fn Module.close(modify self: Module, f: Frame, result: Int64, types: Array<Int64>, params: Array<Int64>) -> Int64
```

Writes a function of `types` whose first block is `f`.

## Frame.ins

```vyrn
fn Frame.ins(modify self: Frame, op: Int64, operands: Array<Int64>) -> Unit
```

## Frame.value

```vyrn
fn Frame.value(modify self: Frame, m: modify Module, op: Int64, ty: Int64, operands: Array<Int64>) -> Int64
```

## Frame.slot

```vyrn
fn Frame.slot(modify self: Frame, m: modify Module, slot: Int64, kind: Kind) -> Int64
```

What `slot` of the slots holds.

## Frame.element

```vyrn
fn Frame.element(modify self: Frame, m: modify Module, var: Int64, kind: Kind, at: Int64) -> Int64
```

The address of element `at` of the array block `var`.

## Frame.truth

```vyrn
fn Frame.truth(modify self: Frame, m: modify Module, v: Int64) -> Int64
```

## Frame.narrowed

```vyrn
fn Frame.narrowed(modify self: Frame, m: modify Module, v: Int64, kind: Kind) -> Int64
```

`v` put back in the range of a narrow `kind`.

## Frame.resized

```vyrn
fn Frame.resized(modify self: Frame, m: modify Module, v: Int64, sign: Bool, bits: Int64) -> Int64
```

## Frame.converted

```vyrn
fn Frame.converted(modify self: Frame, m: modify Module, v: Int64, from: Kind, to: Kind) -> Int64
```

## Frame.local

```vyrn
fn Frame.local(modify self: Frame, m: modify Module, kind: Kind) -> Int64
```

## Frame.variable

```vyrn
fn Frame.variable(modify self: Frame, m: modify Module, v: Int64) -> Int64
```

The variable of value `v`, which more than one row makes.

## Frame.read

```vyrn
fn Frame.read(modify self: Frame, m: modify Module, v: Int64) -> Int64
```

What value `v` is here.

## Frame.place

```vyrn
fn Frame.place(modify self: Frame, m: modify Module, v: Int64) -> Int64
```

Element number `v`, an `Int64`, as an index.

## Frame.make

```vyrn
fn Frame.make(modify self: Frame, m: modify Module, to: Int64, id: Int64) -> Unit
```

Makes value `to` of `id`.

## Frame.leave

```vyrn
fn Frame.leave(modify self: Frame, m: modify Module) -> Unit
```

Leaves the function after a failed check.

## Frame.failed

```vyrn
fn Frame.failed(modify self: Frame, m: modify Module) -> Int64
```

Opens a block that only an invocation whose check failed runs, and answers the one after it.

## Frame.order

```vyrn
fn Frame.order(modify self: Frame, m: modify Module, v: Int64) -> (Int64, Int64)
```

`v` as an integer that orders as the float does, and whether it is a number: a device may
take a subnormal operand of a float comparison as zero.

## Frame.flipped

```vyrn
fn Frame.flipped(modify self: Frame, m: modify Module, ty: Int64, v: Int64, by: Int64) -> Int64
```

`v`, negated where the mask `by` is all ones.

## Frame.remainder

```vyrn
fn Frame.remainder(modify self: Frame, m: modify Module, a: Int64, b: Int64, kind: Kind) -> Int64
```

`a % b` with the sign of `a`, over the magnitudes: Vulkan leaves a remainder undefined
where an operand is negative.

## Frame.compared

```vyrn
fn Frame.compared(modify self: Frame, m: modify Module, op: Codes, kind: Kind, a: Int64, b: Int64) -> Int64
```

## Frame.binary

```vyrn
fn Frame.binary(modify self: Frame, m: modify Module, op: Codes, kind: Kind, a: Int64, b: Int64) -> Int64
```

## Frame.unary

```vyrn
fn Frame.unary(modify self: Frame, m: modify Module, op: UnaryOp, kind: Kind, a: Int64) -> Int64
```

## Frame.load

```vyrn
fn Frame.load(modify self: Frame, m: modify Module, b: Buffer, at: Int64) -> Int64
```

## Frame.store

```vyrn
fn Frame.store(modify self: Frame, m: modify Module, var: Int64, kind: Kind, at: Int64, value: Int64) -> Unit
```

## Frame.word

```vyrn
fn Frame.word(modify self: Frame, m: modify Module, b: Buffer, op: Int64, at: Int64, v: Int64) -> Int64
```

Word `at` of the total `b` joined with `v` by the atomic `op`, and what it was.

## Frame.join

```vyrn
fn Frame.join(modify self: Frame, m: modify Module, b: Buffer, op: Int64, at: Int64, v: Int64) -> Unit
```

Joins `v` to element `at` of the total `b` by the atomic `op`, in one step no lane sees
between.

## Frame.call

```vyrn
fn Frame.call(modify self: Frame, m: modify Module, code: CheckedCode, callee: Int64, given: Array<Int64>) -> Int64
```

Calls the function `callee` of `code` with `given`, a value or an array per parameter.

## Frame.meet

```vyrn
fn Frame.meet(modify self: Frame, end: Int64, goes: Bool) -> Bool
```

Opens `end`, where the paths of a block meet, if one goes there, and says so.

## Frame.step

```vyrn
fn Frame.step(modify self: Frame, m: modify Module, code: CheckedCode, does: Action) -> Bool
```

Writes `does` and says whether control goes past it.

## Frame.rows

```vyrn
fn Frame.rows(modify self: Frame, m: modify Module, code: CheckedCode, rows: Array<Row>) -> Bool
```

Writes `rows` and says whether control leaves their end.

## spirv

```vyrn
fn spirv(code: CheckedCode) -> Translation
```

The module of a kernel of integers and `Bool`. One with a `Float32` is refused.

## floatSpirv

```vyrn
fn floatSpirv(code: CheckedCode) -> Translation
```

The module of a kernel that may compute `Float32`. A device runs it if it keeps subnormals
and signed zeros and rounds to nearest even. Under `--set native-float` any device may.
