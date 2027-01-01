---
title: "Copies, moves and storage"
description: "Which values an assignment copies and which it moves, and what each type stores on the heap."
group: "The memory model"
order: 2
---

## Copied or moved {#rule}

The type decides what `let b = a` does. If a value owns heap memory, it moves. Otherwise it is copied:

| Type | `let b = a` |
| --- | --- |
| numbers, `Bool` | copies, and both stay usable |
| `String`, `Array<T>`, `SmallArray<T, N>`, `Map<K, V>` | moves, and `a` cannot be used afterwards |
| a function value | moves |
| a type that contains itself, such as a tree | moves |
| a record, union, `Option` or `Array<T, N>` | moves if a part of it moves, otherwise copies |

A variable never holds a reference to another variable's value. A name for a part of a value, such as `users[0]`, [reads it in place](#parts). A function can [borrow a value](/guide/ownership.html#capabilities) for the length of a call.

## Values that copy {#copied}

A record of numbers, an `Option` of such a record and a fixed array of numbers own no heap memory:

[copies](../../guide/copies.vyrn)

1. `end = start` Copies both numbers.
2. `end.x = 9` Changes `end` only.
3. `other = row` Copies the three elements.

## A new field can change the rule {#field}

This `Place` has the same two numbers and a `String`. Assigning it is a move:

```console
$ vyrn check site/refused/newfield.vyrn
site/refused/newfield.vyrn:5:15: `start` was moved here into the binding `end`
line 6: ... and `start` is used again here
  fix: `start.copy()` if both sides need a value
```

After such a field is added, the compiler reports each place that relied on the copy.

## Where the parts are stored {#storage}

The fields of a record are stored inside the variable. Text and the elements of a growing array are stored on the heap, and the variable holds their address:

[An assignment copies or moves only the cells in the variable](../../pictures.von#storage)

- An array of records stores the records next to each other, not an address for each.
- `SmallArray<T, N>` stores its first `N` elements inside the variable. It moves even while all of them fit.
- Each node of a tree has a heap block of its own.

## Elements and fields {#parts}

Reading an element or a field does not take it out of its owner:

[parts](../../guide/parts.vyrn)

1. `first = guests[0]` A second name for the element. Nothing is copied.
2. `guests[0].seat` A number is copied.
3. `guests[0].copy()` A guest with an owner of its own. It stays valid after the element is replaced.
4. `consume last.name` Takes the field out. `last` needs a new `name` before it is used as a whole.

Three uses of a second name such as `first` are compile errors, and `.copy()` fixes each:

- storing it in another array
- using it after the element has been replaced
- changing it, as in `first.seat = 14`. To change the element itself, write `guests[0].seat = 14`

## What a copy contains {#copy}

`.copy()` copies a value with everything it owns, at any depth:

- the text of each field and each element of an array
- each node of a tree or a list
- a part with an `impl Copy` of its own, by calling that `impl`

A type with a [release](/guide/ownership.html#release) and no `impl Copy` cannot be copied, because both copies would release the same thing. The compiler refuses `.copy()` on every value that contains one.

## Functions that capture {#captures}

A lambda stores a copy of each variable it reads, made where the lambda is written:

[captures](../../guide/captures.vyrn)

1. `greet = () ->` Copies `name` into `greet`.
2. `name = "Bo"` Does not change the copy.

## Find the copies {#find}

`vyrn why --cost` lists every line that copies or allocates:

```console
$ vyrn why --cost site/guide/parts.vyrn
...
   12           copies `Guest`
...
```

Values of different types in one `Array<any Widget>` are stored in another way. [Unions](/guide/unions.html#any-storage) shows it.
