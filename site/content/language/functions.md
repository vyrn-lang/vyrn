---
title: "Functions"
description: "Parameters, defaults, named arguments, methods, read, modify and consume, lambdas and function types in Vyrn."
group: "Functions"
order: 1
---

## Declare a function {#functions}

```vyrn
/// Returns the area of a rectangle.
fn area(width: Int64, height: Int64) -> Int64 {
    return width * height
}
```

- Each parameter has a type. The result type follows `->`, and a function without one returns `Unit`.
- A function with a result has to return on every path.
- For a private function, the compiler finds out what its result is known to satisfy. An exported function states it in a [`where`](/language/where.html#results).
- `mut fn` marks a function that changes state. The compiler does not check it. `std/web/graphql` uses it to tell a mutation from a query.

## Arguments {#arguments}

```vyrn
import { print } from "std/io"

fn connect(host: String, port: Int64 where value > 0 = 80, path: String = "/\{port}") -> String {
    return host + path
}

fn main() -> Int64 {
    print(connect("a"))
    print(connect("a", path: "/x"))
    return 0
}
```

| Rule | |
| --- | --- |
| named arguments | stand after those without a name, in any order |
| order of evaluation | as written |
| a default | runs at each call without the argument, and may read the parameters before it |
| parameters after a default | need a default as well |
| a default between two given arguments | may be left out if it is a number or a `Bool` |

- A `modify` parameter, an `extern fn` and a method of a protocol or of its `impl` have no defaults.
- For a method of a protocol, the names are those of the protocol.
- A function value, a constructor and an annotation take no names.
- A function used as a value takes all its arguments.

If a call leaves out an argument, an implication or an `all(..)` in the promise of the function is known to the caller only if the default is a number or a `Bool`.

## Methods {#methods}

Functions of a type stand in an `impl` block in the module that declares the type:

```vyrn
import { print } from "std/io"

type Point = { x: Int64, y: Int64 }

impl Point {
    fn origin() -> Point {
        return Point { x: 0, y: 0 }
    }

    fn sum(self) -> Int64 {
        return self.x + self.y
    }
}

fn main() -> Int64 {
    print(Point.origin().sum())
    return 0
}
```

| Call | Calls |
| --- | --- |
| `p.sum()` | a function whose first parameter is `self` |
| `Point.origin()` | any function of the block |
| `p::Point.sum()` | the function of this block, if several have the name |
| `Row<Int64, 4>.width()` | a function whose arguments do not show the type |

- Neither form needs an import.
- `p.f(a)` finds methods only. A plain function is called as `f(p, a)`.
- On a value of a type parameter, only the methods of its limits exist.
- Two functions of one name in the blocks of a type are refused, and so is a method with the name of a field.

## Type arguments {#type-arguments}

- `f<T>(..)` gives type arguments explicitly.
- A shorter list is allowed, and the rest is inferred.
- `x.f<T>(..)` gives those that the type of `x` does not.
- A protocol's method and a built-in one take none.

## Read, modify, consume {#capabilities}

| Word | The function | The caller |
| --- | --- | --- |
| `read`, the default | looks at the value | keeps it |
| `modify` | changes it in place | sees the change |
| `consume` | takes it over | cannot use it again |

```vyrn
type Ticket = { id: Int64, seats: Int64 }

fn addSeat(t: modify Ticket) {
    t.seats += 1
}

fn redeem(t: consume Ticket) -> Int64 {
    return t.id
}
```

- A receiver takes the same words: `self`, `modify self`, `consume self`.
- A `modify` argument is a `let mut` binding, a field or an element: `up(p.pos)`, `up(xs[i])`.
- An entry of a map and a byte of a `String` are no such places. Use [`m[k] ?? d`](/language/collections.html#entries) for a map.
- An index in such an argument runs once, before the call.

No other argument of the call may overlap with a `modify` or `consume` argument:

| Call | Accepted |
| --- | --- |
| `f(p.a, p.b)` | yes |
| `f(p, p.a)` | no |
| `f(xs[0], xs[1])` | no. All elements of an array count as one place. |
| `f(g)` with state `g` of the module | only if `f` does not use `g` by its name |

## Move and release {#move}

| Statement | Effect |
| --- | --- |
| `consume p.name` | moves a value out of a binding or a field |
| `drop x` | releases a value now |
| `region { .. }` | frees all memory from inside at the closing brace |
| `region in a { .. }` | takes the memory from the allocator `a` |
| `region in a { .. } else { .. }` | runs the `else` if the allocator has no room. Values from outside are as before. |

A value with memory from a region cannot be stored in a binding that outlives it. A region with an `else` may assign outside names, but it may not:

- change a value from outside that owns memory in place, or read one after assigning it
- move such a value or pass it as a `modify` argument
- jump out of the region
- do anything other than allocate, read, loop or stop the program

[Ownership](/guide/ownership.html) and [docs/memory.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/memory.md) say when values are released.

## Lambdas {#lambdas}

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    let nums: Array<Int64> = [1, 2, 3, 4]
    let evens = nums.filter(x -> x % 2 == 0)
    let total = nums.fold(0, (acc, x) -> acc + x)
    let inc = (x: Int64) -> x + 1
    print("\{evens} \{total} \{inc(1)}")
    return 0
}
```

- The forms are `x -> value`, `(a, b) -> value`, `() -> value` and `x -> { .. }` with `return`.
- A parameter's type comes from the place of the lambda, or is written. A written type has to be the expected one.
- A local from outside is copied when the lambda is created. Later assignments do not change the copy.
- If the body reads only fields that own no memory, such as `book.id`, only these are copied.
- State of the module is not copied. The lambda reads the current value.

## Function types {#types}

`fn(A, B) -> R` is the type of a function value. It can be stored in a binding, a field, an array, a map, an `Option` or module state:

```vyrn
type Transform = fn(Int64) -> Int64

fn makeAdder(n: Int64) -> Transform {
    return x -> x + n
}
```

- A function with a `consume` or `modify` parameter is no value of such a type.
- The name of a function is a value: `xs.map(twice)`. A generic function needs a place that gives its types, such as `let f: fn(Int64) -> Int64 = same`.
- A function type can return a function, but cannot take one as a parameter.
- A function passed to a parameter is called directly. A stored one is called through a `match` over the functions stored in the program. There are no function pointers.
- If one stored function of a type waits, each call through that type needs [`await`](/language/tasks.html).
