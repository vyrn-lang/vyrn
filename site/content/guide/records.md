---
title: "Records and methods"
description: "Group values in a record, give the type its own functions, and make one record type from another."
group: "First steps"
order: 5
---

## Records {#records}

A record type lists its fields. Build a value by name, `User { name: "Ada", age: 36 }`, or by position, `User("Ada", 36)`.

[records](../../guide/records.vyrn)

`greet` wants a record with a `name`, so a `User` fits: it has that field and one more. You declare no relation between the two types. Inside an array or another record the fields must be the same, because the elements are stored that way.

## Change a field {#change}

A field changes in place when the record is a `let mut`. `next = u` would move the record out of `u`, because a `User` owns the memory of its name. `u.copy()` makes a second one. [Ownership](/guide/ownership.html) has the whole story.

## Methods {#methods}

Functions that belong to a type go into its `impl` block. A method takes `self`:

- `self` reads the value.
- `modify self` may change it, so the caller needs a `let mut`.
- `consume self` takes it, and the caller cannot use it again.

A function without `self` is called on the type. `Account.forOwner` is an example, and it is how a type offers a constructor.

[methods](../../guide/methods.vyrn)

The fields of a type are private to its file unless you write `export` before them. Other files then use its functions.

## A type from another type {#utility}

[derivedrecords](../../guide/derivedrecords.vyrn)

`Merge<A, B>` joins two records, and in `Partial<T>` every field is an `Option`. All four are worked out while the program compiles.

## Compare records {#equality}

`==` compares two records field by field, `print` writes one as `User { name: Ada }`, and a record can be the key of a `Map`. You write nothing for any of them. A field that is a function has no `==`, so a record that holds one has none either. [Protocols](/guide/protocols.html#derive) shows how to choose your own.

## A field worked out on demand {#lazy}

A `lazy` field holds a function, and reading the field runs it. Use it for a part that is slow to make and that few readers want.

[lazyfield](../../guide/lazyfield.vyrn)

The answer is not kept, so two reads run the function twice. Read it into a `let` when you need it more than once.
