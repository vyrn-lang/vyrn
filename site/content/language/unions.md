---
title: "Unions and any"
description: "Values of one of several types in Vyrn: unions of records, and any P for a list of types that stays open."
group: "Data"
order: 3
---

## Declare a union {#unions}

`A | B` is a value of one of these record types. Each member is a type of its own, declared separately:

```vyrn
import { print } from "std/io"

type Circle = { r: Int64 }
type Square = { side: Int64 }
type Shape = Circle | Square

fn area(s: Shape) -> Int64 {
    return match s {
        Circle(r) => 3 * r * r,
        Square(side) => side * side,
    }
}

fn main() -> Int64 {
    print(area(Circle(2)))
    return 0
}
```

- A union can be generic and can contain itself: `type List<T> = Nil | Cons<T>`.
- A union with a union inside contains the members of the inner one. The order of members matters only for a derived order.
- Two members with the same name, as in `Some<Int64> | Some<String>`, are refused, and so is a type parameter alone.
- `type Locale = En` with a record `En` is a union of one member.

## Which value fits {#fits}

| Value | Expected | Accepted |
| --- | --- | --- |
| a member | the union | yes, without a conversion |
| a union | a union with all its members | yes |
| a record with equal fields and another name | the union | no |
| `Array<Circle>` | `Array<Shape>` | no, because the elements are stored differently |

- The value moves into the union. A value that is only read needs a `.copy()`, except for a `read` parameter.
- The branches of an `if`, the arms of a `match` and the elements of an array join to a union that a declaration names. If none has both types, write the type.
- With `let mut level = Debug`, a later `level = Info` is refused. Write `let mut level: Level = Debug`.

## Methods {#methods}

- A union can have an `impl`, like a record.
- A member without such a method uses the one of the single union that lists it: `Circle(2).area()` calls the `area` of `impl Shape`.
- This is refused if two unions have the method, or if it takes `modify self`.

## Use the impls of the members {#member-impls}

`impl Run for Device {}` without a body calls the `run` of the member that the value holds. It is refused if:

- a member has no `impl` of the protocol
- the protocol has an associated type, a constant, a method without `self`, a `where` about `self`, or a result inside `self`
- the protocol uses `Self` in another place than as the receiver or as the whole result
- a method only reads or modifies `self`, and a member owns memory

A protocol with a [`derive` rule](/language/protocols.html#derive), such as `Eq`, derives its methods for the union instead.

## Any type with an impl {#any}

`any P` is a value of any type that has an `impl P`. The list of types is open, so other modules can add to it:

```vyrn
import { print } from "std/io"

protocol Area {
    fn area(self) -> Int64
}

type Circle = { r: Int64 }
type Square = { side: Int64 }

impl Area for Circle {
    fn area(self) -> Int64 {
        return 3 * self.r * self.r
    }
}

impl Area for Square {
    fn area(self) -> Int64 {
        return self.side * self.side
    }
}

fn main() -> Int64 {
    let shapes: Array<any Area> = [Circle { r: 1 }, Square { side: 2 }]
    for s in shapes {
        print(s.area())
    }
    return 0
}
```

- A value moves in wherever the type is expected: an argument, a `let` with the type, a field, an element, a result.
- It has the methods of `P` and of each protocol that `P` requires, and it can be used for `<T: P>`.
- An `any P` fits an `any Q` if `P` requires `Q`.
- The compiler builds a union of all types that enter it, so a call costs one `match`. A program without `any` pays nothing.

## A union or any {#choose}

| You need | Use |
| --- | --- |
| `match`, `==`, `print` or JSON | a union |
| types that are not known yet, such as plugins of a library | `any P` |

## Limits of any {#any-limits}

- `==` is refused, because two values can have different types. Compare what a method returns, or write `impl Eq for any Area`.
- `print` needs an `impl Show for any Area`, unless `P` requires `Show`.
- `match` cannot ask for the type inside, and nothing turns the value back into it.
- It has no JSON form, and no union can contain it.
- An `Array<Circle>` is no `Array<any Area>`. Add each element in a loop.
- A value whose type is a parameter, as in `fn f<T: Area>(x: T)`, cannot enter. Take `any Area` there.

A protocol cannot be used with `any` if a call needs the exact type. These members are refused:

- an associated type or constant
- a method without `self`
- a result inside `self`, such as `-> read T`
- a `where` clause
- `Self` in another place than as the receiver or the whole result
- For this reason there is no `any Eq`.
- A method with `modify self` that waits is refused too.
- If a method of one type waits, a call is marked [`await`](/language/tasks.html).
