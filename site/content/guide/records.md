---
title: "Records and methods"
description: "Group values in a record, add methods to its type, and derive one record type from another."
group: "First steps"
order: 5
---

## Records {#records}

[records](../../guide/records.vyrn)

`User("Ada", 36)` builds the same value as `User { name: "Ada", age: 36 }`, with the fields in the order of the declaration.

`greet` takes a `Named`, and `user` is a `User`. The call compiles because a `User` has a `name` of the right type. Extra fields are accepted, and the two types need no declared relation. Inside an array or another record the fields have to be the same: an `Array<User>` is not an `Array<Named>`.

## Change a field {#change}

A field is assigned like a variable, and the record has to be declared with `let mut`. The example changes a copy. `let mut older = user` would move the record to `older`, and `user.age` in the last line would not compile. [Ownership](/guide/ownership.html) covers moves and copies.

## Methods {#methods}

[methods](../../guide/methods.vyrn)

The first parameter of a method is `self`. `modify self` is for a method that changes the record, and it can be called on a `let mut` variable. `consume self` is for one that takes the record over. The caller cannot use the record after that call.

A function without `self` is called on the type. `Account.forOwner("Ada")` is a constructor written this way.

Fields are private to their file unless `export` stands before them. [Modules](/guide/modules.html#export) shows how a type is used from another file.

## A type from another type {#utility}

[derivedrecords](../../guide/derivedrecords.vyrn)

`Omit` removes fields from a record type, and `Pick` keeps the ones you name. When a field of `User` changes its type, `Public` and `Login` change with it. `Merge<A, B>` has the fields of both records. In `Partial<T>` every field is an `Option`.

## Compare records {#equality}

`==` compares two records field by field, `print` writes one as `User { name: Ada }`, and a record can be a key of a `Map`. None of them needs an `impl`. A function has no `==`, so a record that holds one has none either. [Protocols](/guide/protocols.html#derive) shows how to choose your own.

## Values without a name {#tuples}

A tuple groups values by position. It suits a function that returns two results:

[tuples](../../guide/tuples.vyrn)

`let (boxes, left)` takes a tuple apart, and `both.1` reads the second value. Tuples compare with `==`, print as `(1, one)` and work as map keys. They have no JSON form. For more than two or three values, a record with named fields is easier to read.

## A field worked out on demand {#lazy}

A `lazy` field stores a function, and reading the field calls it. This suits a part of a record that is slow to compute and rarely read.

[lazyfield](../../guide/lazyfield.vyrn)

The text is loaded after the title is printed, when `page.body` is read. The value is not stored in the record. If you need it twice, read it into a `let` once.
