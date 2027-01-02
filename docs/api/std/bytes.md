# std/bytes

Whole numbers in an array of bytes, at any offset and in either byte order.

A number of `N` bits is `UInt<N>`, and `N` comes from the call or from the type the
result goes to. The clause on `at` asks for all `N / 8` bytes to be in the array: a call
the prover can settle runs no check, and any other call checks it and stops the program
if it fails.

## Damaged

```vyrn
type Damaged = {  }
```

The bytes are not what their format says: cut off, changed, or never of that format.

## TooLarge

```vyrn
type TooLarge = {  }
```

The answer would take more than the caller allows.

## Unsupported

```vyrn
type Unsupported = { what: String }
```

The bytes are whole, but of a kind that is not read. `what` names it, such as `12 bits a color`.

## readUInt

```vyrn
fn readUInt<N: UInt32>(b: Array<UInt8>, at: Int64 where value >= 0 && value + N / 8 <= b.length) -> UInt<N>
```

The number of `N` bits at byte `at`, its lowest byte first.

## readUIntBig

```vyrn
fn readUIntBig<N: UInt32>(b: Array<UInt8>, at: Int64 where value >= 0 && value + N / 8 <= b.length) -> UInt<N>
```

The number of `N` bits at byte `at`, its highest byte first, as network formats write it.

## swapped

```vyrn
fn swapped<N: UInt32>(n: UInt<N>) -> UInt<N>
```

`n` with its bytes in the opposite order.

## writeUInt

```vyrn
fn writeUInt<N: UInt32>(b: modify Array<UInt8>, at: Int64 where value >= 0 && value + N / 8 <= b.length, n: UInt<N>) -> Unit where b.length == old(..)
```

Writes the bytes of `n` from byte `at` on, its lowest byte first.

## writeUIntBig

```vyrn
fn writeUIntBig<N: UInt32>(b: modify Array<UInt8>, at: Int64 where value >= 0 && value + N / 8 <= b.length, n: UInt<N>) -> Unit where b.length == old(..)
```

Writes the bytes of `n` from byte `at` on, its highest byte first.
