---
title: "Type parameters"
description: "Type parameters, size parameters, defaults, limits and inference of generic functions and types in Vyrn."
group: "Abstraction"
order: 1
---

## Type parameters {#types}

```vyrn
type Pair<A, B> = { first: A, second: B }

fn pick<T>(cond: Bool, a: T, b: T) -> T {
    return if cond { a.copy() } else { b.copy() }
}
```

- The arguments are found at each call, or are written: `pick<Int64>(..)`.
- A separate function is compiled for each type, so a generic function costs nothing at run time.
- `<T: Show + Eq>` limits `T` to types with both protocols. A [protocol](/language/protocols.html) grants the methods of those that it requires.
- A type declaration can have limits too: `type Bag<K: Hashable> = { items: Map<K, Bool> }`. `Bag<Float64>` is refused, and so is `Bag<T>` if `T` has no such limit.

## Parameters that are numbers {#constants}

A parameter limited by an integer type is a number that is known while compiling:

```vyrn
import { print } from "std/io"

fn sum<N: UInt32>(xs: Array<Int64, N>) -> Int64 {
    let mut total = 0
    for i in 0..N {
        total += xs[i]
    }
    return total
}

fn main() -> Int64 {
    print(sum([1, 2, 3]))
    return 0
}
```

| Limit | Arguments |
| --- | --- |
| `N: UInt32` or another integer type | numbers in its range |
| `N: Positive`, a type with a rule | numbers that keep the rule. The body can rely on it. |
| `B: Bool` | `true` or `false` |
| `E: Endian`, a union of types without fields | its members: `Codec<Big>` |

- The number comes from the type of an argument, from the expected type, from a default or from the call: `make<8>()`.
- The body reads an integer as an `Int64`.
- A type cannot stand for a number, or a number for a type.

## Calculate with sizes {#arithmetic}

An argument can be a calculation: `fn grow<T, N: UInt32>(xs: Array<T, N>, x: T) -> Array<T, N + 1>`.

- It can use `+ - * / %`, `min`, `max`, parentheses, other parameters, and a `let` of the module with a fixed number.
- All parts have one integer type.
- Two sizes are equal if they are the same after multiplying out: `2 * (N + 1)` is `2 * N + 2`. But `(2 * N) / 2` is not recognized as `N`.
- A parameter that appears only inside a calculation has to be written at the call.
- A result outside the range and a division by zero are refused at the call.
- An instance that is too large for a local value is refused there as well.

## Defaults {#defaults}

```vyrn
type Metres = {}
type Feet = {}
type Distance<U = Metres> = { n: Int64 }

impl<U> Distance<U> {
    fn of(n: Int64) -> Distance<U> {
        return Distance { n: n }
    }
}

fn main() -> Int64 {
    let a = Distance.of(3)
    let b = Distance.of<Feet>(a.n)
    return b.n
}
```

- Here `a` is a `Distance<Metres>`, and `b` a `Distance<Feet>`.
- Parameters after one with a default need a default too. A default may use the parameters before it.
- `type Ring<T, N: UInt32 = 64>` and `type Flag<B: Bool = false>` have defaults for numbers and `Bool`s.
- A record written with its fields takes no default. Write the type: `let d: Distance = Distance { n: 3 }`.
- The default has to keep the limits of its parameter and cannot be the type itself.

## Limit a type {#limits}

A `where` after the fields can limit the parameters:

```vyrn
type Packet<T, N: UInt32> = { items: Array<T, N>, count: Int64 }
    where sizeOf<T>() * N <= 1024 && count >= 0
```

- A part about parameters is decided while compiling. A part about a field is a [rule](/language/where.html#types) of the value. One part cannot mention both.
- `Packet<Float64, 200>` is refused where it is written, also inside another type. In a generic function, the call that chooses the size is refused.
- `sizeOf<T>()` is the number of bytes of one element: 4 for `Float32`, 1 for `Bool`, and 4 for a `String`, whose text is elsewhere. It stands only in such a `where`.
- A second name for a type cannot add a limit.

## Types with a hole {#holes}

`F<_>` is a container whose element type is open, such as `Option`:

```vyrn
import { print } from "std/io"

fn double<F<_>: Mappable>(xs: consume F<Int64>) -> F<Int64> {
    return xs.map(x -> x * 2)
}

fn main() -> Int64 {
    print(double(Some(4)))
    print(double([1, 2]))
    return 0
}
```

| Protocol | Methods |
| --- | --- |
| `Mappable` | `map` |
| `Filterable` | `filter` |
| `Foldable` | `fold` |
| `Zip` | `wrap`, `zipWith` |
| `Chain` | `andThen` |
| `Traverse` | `traverse` |

- They need no import.
- `Array`, `BoundedArray`, `SmallArray`, `Map`, `Stream`, `Option`, `Result` and `Validation` have those that make sense for them.
- `F<_>` needs such a protocol as its limit, and `F<A>` always has one argument.
- `F.wrap(x)` calls a method without `self`.
- An `impl` marks the open place with one `_`: `impl Mappable for Option<_>`, `impl<E> Mappable for Result<_, E>`.
- If a type has an `impl` with another open place for each protocol, the limit chooses: with `impl Mappable for Pair<_, R>`, `map` changes the left side.
- An argument such as a plain record, which has no such form, needs a type.
- A variable of the type `Array<T, N>` has none of these protocols.

A protocol of your own is of this kind if a method uses `Self<A>`:

```vyrn
protocol Pointed {
    fn start<A>(x: consume A) -> Self<A>
}

impl Pointed for Option<_> {
    fn start<A>(x: consume A) -> Option<A> {
        return Some(x)
    }
}
```

Each of its methods has `self: Self<A>` or no `self`.
