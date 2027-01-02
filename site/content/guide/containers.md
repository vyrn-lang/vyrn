---
title: "Containers of your own"
description: "Use `x[i]`, `x[i] = v`, `x.length` and `for` with a type of your own, and change an element in place."
group: "Abstractions"
order: 5
---

## Four protocols {#members}

Four protocols connect a container to the language:

| To write | Implement | Member |
| --- | --- | --- |
| `x[i]` | `Index` | `fn at(self, i: ..) -> read T` |
| `x[i] = v` and `x[i] += v` | `IndexStore` | `fn atSet(modify self, i: ..) -> modify T` |
| `x.length` | `Length` | `fn length(self) -> Int64` |
| `for n in x` | `Iterate` | `fn size` and `fn nth`, shown in [Protocols](/guide/protocols.html#iterate) |

## Read and change an element {#index}

This board stores its fields in one array and is indexed by column and row:

[board](../../guide/board.vyrn)

1. `p: (Int64, Int64)` The index can have any type. Here it is a pair.
2. `-> read Int64` The result is a place inside `self`, not a copy.
3. `-> modify Int64` A place that the caller can change.
4. `board[(2, 1)] += 1` Changes the number in the array.

A member with such a result has one `return`, which names a part of `self`. Large elements are therefore read and changed without a copy.

## Length {#length}

The length can differ from the number of stored elements:

[recents](../../guide/recents.vyrn)

1. `fn length(self)` Called for `log.length`, without parentheses.

A promise on the result, such as `where value == self.titles.length`, allows conditions that use `log.length`. See [Conditions with where](/guide/where.html#functions).

## Close or free something {#release}

A container that owns a file or a connection implements `Owned`, and its `release` runs when the owner's block ends. [Ownership](/guide/ownership.html#release) has an example.
