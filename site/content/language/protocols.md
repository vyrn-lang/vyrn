---
title: "Protocols and impls"
description: "Declare and implement protocols in Vyrn: requirements, associated types, defaults, where an impl may stand, derive rules."
group: "Abstraction"
order: 2
---

## Declare and implement {#protocols}

```vyrn
protocol Pretty {
    fn pretty(self) -> String
}

impl Pretty for Bool {
    fn pretty(self) -> String {
        return if self { "yes" } else { "no" }
    }
}

fn label<T: Pretty>(x: T) -> String {
    return "[" + x.pretty() + "]"
}
```

- The compiler chooses the method for each type. No search happens at run time.
- An `impl` has every method of the protocol, with the same signature, and no others. Other methods go into an `impl T` block.
- A method may demand less than the protocol: `read self` instead of `consume self`. It may not demand more.
- A generic `impl` is written as `impl<T> Pretty for Box<T>`.
- A type has one `impl` of a protocol. A second one for `Option<Int64>` beside `Option<T>` is refused.
- A record uses the `impl` of the type that its place has.

## Requirements {#requires}

- `protocol Ord: Eq` requires `Eq`.
- An `impl Ord` then needs an `impl Eq`, and `<T: Ord>` has the methods of both.
- Several are joined with `+`.

A protocol can also require a [theorem](/guide/laws.html). Each `impl` proves it with `theorem name { .. }`.

## Where an impl may stand {#orphans}

| The impl stands in the package of | Allowed |
| --- | --- |
| the protocol | yes |
| the type | yes |
| the type of the right operand, for an operator | yes |
| none of them | no. Wrap the value in a record of your own. |

- The standard library counts as one package, so an `impl` of a built-in protocol for a built-in type is refused.
- `MustUse`, `Owned` and `Copy` are implemented only in the module that declares the type.

## Call a method {#calls}

| Call | Meaning |
| --- | --- |
| `x.m()` | The method of a protocol that the module declares or imports, that is built in, or that limits the type. |
| `x::P.m()` | The method of the protocol `P`. Needed if two protocols have an `m`. |
| `T.make(3)` | A method without `self`, on a type or on a type parameter. |
| `m(x)` | A plain function. It never conflicts with a method. |

## Self and types left open {#associated}

```vyrn
protocol Source {
    type Item
    let SIZE: Int64

    fn next(modify self) -> Option<Item>
    fn fresh() -> Self
}

type Count = { at: Int64 }

impl Source for Count {
    type Item = Int64
    let SIZE: Int64 = 3

    fn next(modify self) -> Option<Int64> {
        self.at += 1
        return if self.at > 3 { None } else { Some(self.at) }
    }

    fn fresh() -> Count {
        return Count { at: 0 }
    }
}
```

| Part | Rule |
| --- | --- |
| `Self` | the type with the `impl` |
| `type Item` | Each `impl` chooses it once. A method that names a type for it is enough. |
| `type Output = Self` | a default, used if the `impl` does not say otherwise |
| `let SIZE: Int64` | Each `impl` gives an integer. `B.SIZE` is a number that a type can use: `Array<UInt8, B.SIZE>`. |

- A limit can fix such a type:
- `fn scale<V: Mul<Other = K, Output = V>, K>(v: V, k: K) -> V`.
- A parameter that only a limit mentions is found from it: in `fn first<S: Source<Item = T>, T>(s: modify S)`, `T` follows from `S`.

## Several impls for one operator {#operands}

A type can implement a protocol several times if the right operand has different types, such as `Matrix * Matrix` and `Matrix * Vector`.

- The type of the operand chooses the `impl`, in `m * v` and in `m.mul(v)`.
- A literal takes the one operand type that can hold it. If two can, the call is refused.
- Two `impl`s with the same operand are refused, and so is one with a type parameter as the operand beside another.

## Promises of a method {#clauses}

- A method of a protocol can have a `where` about `value`, `self` and its parameters.
- Each `impl` has to keep it, by a proof or a check, and a caller can rely on it.
- It can also limit its [`effects`](/language/effects.html#protocols).

## Types with a rule {#refined}

- A type with a rule uses the `impl`s of the type below, unless it has its own.
- In a generic function, this is refused if a method could break the rule: one with `modify`, or one with `Self` inside another type.
- A result of the type `Self` is checked.

## Without an impl {#implied}

Values can be compared, printed and used as keys without any `impl` if all their fields can:

```vyrn
import { print } from "std/io"

type Point = { x: Int64, name: String }

fn main() -> Int64 {
    let p = Point { x: 1, name: "a" }
    print(p)
    print(p == Point { x: 1, name: "a" })
    return 0
}
```

| Value | Compared and printed |
| --- | --- |
| a record, a tuple | by its fields |
| a union | by its case, then the fields |
| an array, a map, an `Option` | by their elements. The order of a map does not matter for `==`. |
| a function, an `any P`, a type of a C library | not without an `impl` |

- An `impl` in the program replaces the implied one.
- If a member of a union has its own `impl`, the union needs one too.
- A type with its own `Eq` needs its own `Hashable`.
- Arrays and maps have no `Hashable`, so a key cannot contain them.
- A record with private fields has the implied `impl` only in its own module. An `impl` there makes it available to others.
- `==` compares two values of one type. For a `Circle` and a `Shape`, give the first the type `Shape`.

## Your own derive rule {#derive}

A protocol of your own can be implied in the same way. Each method says how it is built from the fields:

```vyrn
protocol Cost {
    fn cost(self) -> Int64

    derive cost {
        start => 0
        field(sum, x) => sum + x.cost()
    }
}
```

| Line | Meaning |
| --- | --- |
| `start`, `start(name)` | The value before the first field. `name` is the name of the type. |
| `field(sum, x, ..)` | Called for each field. More parameters are the field of a second value, the field's name and its position. |
| `stop if ..` | Ends before the next field. |
| `apart(a, b)` | The result for two different cases of a union, by their position. |
| `finish(sum)` | Changes the result at the end. |

[examples/derived.vyrn](https://github.com/vyrn-lang/vyrn/blob/main/examples/derived.vyrn) uses each line. A protocol with a theorem is never implied.
