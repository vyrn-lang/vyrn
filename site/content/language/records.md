---
title: "Records and tuples"
description: "Declare, build, compare and change records in Vyrn, derive one record type from another, and use tuples."
group: "Data"
order: 2
---

## Declare and build {#records}

```vyrn
import { print } from "std/io"

type User = { name: String, age: Int64 }

fn main() -> Int64 {
    let ada = User { name: "Ada", age: 36 }
    let bob = User("Bob", 20)
    let mut older = ada.copy()
    older.age += 1
    print("\{older.age} \{bob.name}")
    return 0
}
```

- A record is built with the names of the fields, or by position in parentheses.
- `User(name: "Ada", age: 36)` is refused. Names go in braces.
- A type without fields, `type Nil = {}`, is built with its name alone.
- A field whose type is one literal, such as `kind: "circle"`, is left out of both forms.
- A field of a `let mut` record can be assigned.
- A field can have the name of a keyword, such as `type`. A pattern gives it another name, `{ type: kind }`, and a `where` of the whole record cannot read it.

## Defaults {#defaults}

A field can have a default. It stands for the field if a record leaves it out:

```vyrn
import { print } from "std/io"

type Page = { title: String, width: Int64 where value >= 1 = 100 }

fn main() -> Int64 {
    let home = Page { title: "Home" }
    print("\{home.title}: \{home.width}")
    return 0
}
```

- A default is a constant: a literal, or an array, a map or a record of constants. It reads no variable and calls no function.
- It is checked where the type is declared, its rule included.
- A record built by position gives every field, and `fromJson` asks for every field.
- `Pick`, `Omit`, `Merge` and `Partial` leave defaults out.

## Which record fits where {#shape}

Records are compared by their fields, not by their name:

| Value | Expected type | Accepted |
| --- | --- | --- |
| a record with the same fields and another name | a record | yes |
| a record with more fields | a record with fewer | yes, for the value itself |
| an array, `Option`, map or field of such records | the same of the smaller record | no. Convert each with `map`. |
| `Handle<Order>` | `Handle<Person>` | no, even if no field uses the parameter |

Inside a [union](/language/unions.html), the name counts as well.

## Recursive types {#recursive}

- A record can contain itself through an array, an `Option` or a union:
- `type Tree<T> = { v: T, kids: Array<Tree<T>> }`.
- A type that contains itself with an ever larger argument, such as `Tree<(T, T)>` inside `Tree<T>`, is refused.

## Types made from a record {#derive}

| Type | Fields |
| --- | --- |
| `Pick<T, a, b>` | only `a` and `b` |
| `Omit<T, a>` | all except `a` |
| `Merge<A, B>` | the fields of both. `B` wins if both have one. |
| `Partial<T>` | each field as an `Option` |

## Compare and print {#compare}

`==`, `print` and use as a map key work if all fields support them. [Implied impls](/language/protocols.html#implied) has the rules.

## Lazy fields {#lazy}

A field of the type `lazy T` stores a function and runs it at each read:

```vyrn
import { print } from "std/io"

type Book = { title: String, body: lazy String }

fn main() -> Int64 {
    let b = Book { title: "Dune", body: () -> "text of the book" }
    print(b.body)
    return 0
}
```

The result is not stored, so two reads run the function twice. `toJson` reads each lazy field. `lazy` stands only before the type of a field.

## Tuples {#tuples}

A tuple is a record whose fields are positions:

```vyrn
import { print } from "std/io"

fn divide(a: Int64, b: Int64 where value > 0) -> (Int64, Int64) {
    return (a / b, a % b)
}

fn main() -> Int64 {
    let (whole, rest) = divide(17, 5)
    let pair = (1, "one")
    print("\{whole} \{rest} \{pair.1}")
    return 0
}
```

- A tuple has at least two parts. `(a)` is `a` in parentheses, and `()` is refused: the empty type is `Unit`.
- `t.0` is the first part, and `t.1.0` a part of a part. A part of a `let mut` tuple can be assigned.
- A tuple fits only a tuple with the same number of parts.
- A tuple is compared, printed and used as a map key if its parts can be.
- A tuple has no `where`, no `Merge` and no JSON form. Use a record if a reader needs names.
- For an `impl`, give it a name first: `type Pair = (Int64, String)`.
