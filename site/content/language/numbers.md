---
title: "Numbers"
description: "Number types, arithmetic, conversions, bit operations, comparisons and the precedence of operators in Vyrn."
group: "Values"
order: 2
---

## Types {#types}

| Type | Values |
| --- | --- |
| `Int8`, `Int16`, `Int32`, `Int64` | whole numbers with a sign |
| `UInt8`, `UInt16`, `UInt32`, `UInt64` | whole numbers from 0 |
| `Float32`, `Float64` | IEEE 754 numbers. `Float32` rounds at every step. |
| `Int<N>`, `UInt<N>` | the integer of `N` bits: 8, 16, 32 or 64 |
| `Bool` | `true` and `false`. It is no number. |

`Int<64>` and `Int64` are the same type. With a size parameter, one function serves all sizes:

```vyrn
fn highBit<N: UInt32>(x: UInt<N>) -> Bool {
    return x >> UInt<N>(N - 1) == 1
}
```

A literal of the type `UInt<N>` has to fit 8 bits, the smallest size. `UInt<N>(300)` keeps the low bits.

## Arithmetic {#arithmetic}

- Both sides of an operator have the same type. `Int32 + Int64` is refused.
- Integers wrap at their width: the largest `Int64` plus one is the smallest.
- An integer division by zero stops the program.
- `%` has the sign of the left side, so `a == (a / b) * b + a % b`.
- A literal has to fit its type: `let b: UInt8 = -1` is refused.
- `x.sqrt()` is the correctly rounded root of a float. [std/math](/docs/std/math.html) has the other functions.
- The parts of an expression run from left to right: operands, arguments, fields, elements and indexes.
- In `m + inc(m)`, where `inc` changes `m`, the first `m` is the value from before the call.
- For a value that owns memory, such a change is refused unless the part is a `.copy()`.

## Assign with an operator {#compound}

- `total += x` is short for `total = total + x`.
- The other forms are `-= *= /= %= &= |= ^= <<= >>=`.
- The left side is a name, a field or an element. Calls in its index run once, before the right side.
- The right side is one operand: `n *= a + b` is `n = n * (a + b)`.
- It is a statement without a value, so `let y = x += 1` is refused.
- A type with an `impl Add` has `+=` too, and `impl AddAssign` runs it in place.

## Conversions {#conversions}

A conversion is a call with the name of the type:

| Call | Result |
| --- | --- |
| `Int64(x)` of a smaller integer | the same number |
| `UInt8(300)` | `44`, the low 8 bits |
| `Int64(2.9)` | `2`, without the fraction |
| `Float64(n)` | the nearest float |

- Nothing is converted without such a call.
- The bits of a float are in `float64Bits` and `float64FromBits` of [std/numbers](/docs/std/numbers.html), which keep every bit, and there is a pair for `Float32`.

## Bits {#bits}

| Operation | Meaning |
| --- | --- |
| `a & b`, `a \| b`, `a ^ b`, `~a` | and, or, exclusive or, all bits flipped |
| `a << n`, `a >> n` | shift. `>>` keeps the sign of a signed integer. |
| `x.clz()`, `x.ctz()` | zeros before the highest set bit, and after the lowest |
| `x.popcount()` | number of set bits |

A shift by less than 0 or by the width or more stops the program, and is refused if it is a constant. `clz` and `ctz` of zero are the width.

## Comparisons {#comparisons}

- `==`, `!=`, `<`, `<=`, `>` and `>=` return a `Bool`.
- They can be chained in one direction:
- `0 <= i < n` means `0 <= i && i < n`, with `i` computed once.

## Precedence {#precedence}

From the loosest to the tightest:

| Level | Operators |
| --- | --- |
| 1 | `\|\|` |
| 2 | `&&` |
| 3 | `==`, `!=`, `=~` |
| 4 | `<`, `<=`, `>`, `>=` |
| 5 | `??`, from right to left |
| 6 | `\|` |
| 7 | `^` |
| 8 | `&` |
| 9 | `<<`, `>>` |
| 10 | `+`, `-` |
| 11 | `*`, `/`, `%` |
| 12 | `-x`, `!x`, `~x` |

Bit operators bind more tightly than comparisons: `flags & mask == mask` is `(flags & mask) == mask`.

## Printed form {#print}

- `print` writes the shortest text that reads back as the same float:
- `0.1 + 0.2` prints `0.30000000000000004`, and `1.0` prints `1.0`.
- From 10^16 up and below 10^-4, the text has an exponent, as in `1.0e-9`.
- `toFixed(x, 2)` of `std/numbers` writes a fixed number of decimals.
