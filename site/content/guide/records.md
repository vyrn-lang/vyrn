---
title: "Records and methods"
description: "Group values in a record, add methods to its type, and derive one record type from another."
group: "First steps"
order: 5
---

## Records {#records}

[records](../../guide/records.vyrn)

1. `fn greet` Takes any record with a `name` that is a `String`.
2. `let user` The same value as `User("Ada", 36)`, with the fields in the order of the declaration.
3. `greet(user)` Compiles although a `User` has one field more. The two types need no declared relation.
4. `user.copy()` Without `copy`, the record would move to `older`, and `user` could not be used again.
5. `older.age += 1` Changing a field requires `let mut`.

Inside an array, the fields have to be the same. An `Array<User>` is not an `Array<Named>`.

[Ownership](/guide/ownership.html) covers moves and copies.

## Fields with a default {#defaults}

[fielddefaults](../../guide/fielddefaults.vyrn)

1. `where value >= 1 = 100` The rule comes first, then the default, which has to keep it.
2. `Page { title: "Home" }` Holds the defaults of the two fields it leaves out.

A default is a constant. It reads no variable and calls no function.

## Methods {#methods}

A method is a function in an `impl` block:

[methods](../../guide/methods.vyrn)

1. `fn forOwner` Has no `self` and is called on the type, here as a constructor.
2. `fn deposit` Changes the account. The variable needs `let mut`.
3. `fn line` Reads the account.

A method with `consume self` takes the record over, and the caller cannot use it afterwards.

Fields are private to their file unless `export` stands before them. [Modules](/guide/modules.html#export) shows how another file uses a type.

## A type from another type {#utility}

[derivedrecords](../../guide/derivedrecords.vyrn)

1. `type Public` All fields except `password`.
2. `type Login` Only these two fields.
3. `card(ada)` A `User` has the fields of a `Public`, and no conversion is needed.

When a field of `User` changes its type, the derived types follow. Two more forms exist:

| Type | Fields |
| --- | --- |
| `Merge<A, B>` | those of both records |
| `Partial<T>` | the same as `T`, each one an `Option` |

## Compare records {#equality}

Records work with these three without an `impl`, if all their fields do:

| Code | Effect |
| --- | --- |
| `a == b` | compares field by field |
| `print(ada)` | prints `User { name: Ada, age: 36 }` |
| `Map<User, String>` | uses the record as a key |

A record that contains a function has none of them. [Protocols](/guide/protocols.html#derive) shows how to choose your own.

## Values without a name {#tuples}

A tuple groups values by position. It suits a function that returns two results:

[tuples](../../guide/tuples.vyrn)

1. `let (boxes, left)` Takes the tuple apart.
2. `both.1` The second value.

Tuples can be compared, printed and used as map keys. They have no JSON form.

For more than two or three values, a record with named fields is easier to read.

## A field worked out on demand {#lazy}

A `lazy` field stores a function, and reading the field calls it. This suits a part of a record that is slow to compute and rarely read.

[lazyfield](../../guide/lazyfield.vyrn)

1. `body: lazy String` Read like any other field.
2. `() -> load(1)` Not called yet.
3. `print(page.body)` Loads the text. A second read would load it again; read it into a `let` to have it twice.
