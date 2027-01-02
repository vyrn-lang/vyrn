---
title: "Built-in protocols"
description: "The protocols behind operators, literals, loops, copies and release in Vyrn, with the method each one requires."
group: "Abstraction"
order: 3
---

## Names that need no import {#names}

These protocols connect a type to the language. An `impl` needs no import. If a program declares a protocol with one of these names, its own is used.

## Operators {#operators}

| Expression | Protocol | Method |
| --- | --- | --- |
| `a == b`, `a != b` | `Eq` | `fn eq(self, other: Self) -> Bool` |
| `a < b`, `a > b`, `a <= b`, `a >= b` | `Ord`, requires `Eq` | `fn less(self, other: Self) -> Bool` |
| `a + b`, `a - b`, `a * b` | `Add`, `Sub`, `Mul` | `fn add(self, other: Other) -> Output`, `sub`, `mul` |
| `a / b`, `a % b` | `Div`, `Rem` | `div`, `rem` |
| `a & b`, `a \| b`, `a ^ b` | `BitAnd`, `BitOr`, `BitXor` | `bitAnd`, `bitOr`, `bitXor` |
| `a << b`, `a >> b` | `Shl`, `Shr` | `shl`, `shr` |
| `-a`, `~a` | `Neg`, `BitNot` | `fn neg(self) -> Output`, `bitNot` |

- `Other` and `Output` are `Self`, unless the `impl` names another type.
- `a > b` is computed as `b < a`, and `a <= b` as `!(b < a)`.
- `Num` joins `Ord`, `Add`, `Sub`, `Mul`, `Div` and `Neg`. Every number has it. `impl Num for Ratio {}` is enough for a type with these operators. `%` is not part of it, because floats have none.

## Operators in place {#assign}

- `AddAssign` has `fn addAssign(modify self, other: Other)`.
- There is one such protocol for each operator, such as `MulAssign` and `NegAssign`, and it requires the plain one.
- It is used where nothing reads the left side again: in `total = total + x`, and for the intermediate value of `a + b + c`.
- Everywhere else, and in a `region`, `add` is called.
- Both have to give the same result.

## Containers {#containers}

| Expression | Protocol | Method |
| --- | --- | --- |
| `x[k]` | `Index` | `fn at(read self, k: Key) -> read Item` |
| `x[k] = v` | `IndexStore` | `fn atSet(modify self, k: Key) -> modify Item` |
| `for v in x` | `Iterate` | `fn size(self) -> Int64`, `fn nth(read self, i: Int64) -> read Item` |
| `x.length` | `Length` | `fn length(self) -> Int64` |
| `x.has(k)` | `Contains` | `fn has(self, k: Key) -> Bool` |
| `x.getOrInsert(k, v)` | `GetOrInsert` | `fn getOrInsert(modify self, k: Key, missing: consume Item) -> modify Item` |
| a key of a map | `Hashable`, requires `Eq` | `fn hash(self) -> UInt64` |

- A type with `Length` has no field named `length`.
- [Places](/language/places.html) has the rules for results such as `read Item`.

## Literals {#literals}

| Literal | Protocol | Method |
| --- | --- | --- |
| `"text"` | `FromString` | `fn fromString(s: consume String) -> Self` |
| `[a, b]` | `FromItems` | `fn fromItems<N: UInt32>(items: consume Array<Item, N>) -> Self` |
| `3`, in a proof | `FromNat` | `fn fromNat(n: Nat) -> Self` |

- They apply where the type is expected: a `let` with the type, an argument, a field, an element, a result. A type parameter with the limit works too.
- An operand of `+` and a text with `\{..}` stay a `String`.

## Life of a value {#life}

| Protocol | Method | Effect |
| --- | --- | --- |
| `Copy` | `fn copy(self) -> Self` | what `x.copy()` does, also inside other values |
| `Owned` | `fn release(consume self)` | runs when a value is released. Parts that it does not take are released after it. |
| `MustUse` | none | a value has to be used up by name. Forgetting it is refused. |

- `T: Copy` holds for each type with a `.copy()`, without an `impl`.
- A type with `Owned` needs an `impl Copy` for it.

## Text and failures {#other}

| Protocol | Method | Effect |
| --- | --- | --- |
| `Show` | `fn toString(self) -> String` | `print` and `\{x}` |
| `Bytes` | `fn bytes(self) -> Array<UInt8>`, `fn byteLength(self) -> Int64` | the bytes of a `String` |
| `Fallible` | `isSuccess`, `success`, `failure`, `fail` | [`?`](/language/failures.html#question) |

The protocols for containers with an open element type, such as `Mappable`, are in [Type parameters](/language/generics.html#holes).
