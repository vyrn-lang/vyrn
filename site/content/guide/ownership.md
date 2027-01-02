---
title: "Ownership"
description: "When memory is freed, and how a function reads, changes or takes over a value passed to it."
group: "The memory model"
order: 1
---

## One owner {#owner}

Each string, array and map belongs to one variable, its **owner**. The memory is freed at the end of the owner's block, without a garbage collector.

[moves](../../guide/moves.vyrn)

1. `= list` The array moves to `shopping` without a copy. Using `list` after this line is a compile error.
2. `shopping.copy()` A second array, with an owner of its own.
3. `push` Only the array of `shopping` grows.

[Each array has one owner at a time](../../pictures.von#one-owner)

Numbers are copied on assignment, and so are records that contain only numbers. [Copies, moves and storage](/guide/copies.html) has the rule for each type.

## Pass a value to a function {#capabilities}

The word before a parameter's type states what the function does with the value:

| Parameter | The function | The caller afterwards |
| --- | --- | --- |
| `list: Array<String>` | reads it | still owns it |
| `list: modify Array<String>` | changes it | still owns it, changed |
| `list: consume Array<String>` | becomes the owner | cannot use it |

[capabilities](../../guide/capabilities.vyrn)

1. `let mut list` A value passed to `modify` has to be declared with `let mut`.
2. `finish(list))` The last use of `list` in `main`.

## Use after a move {#refused}

This program reads the length of a list after `finish` has consumed it:

```console
$ vyrn check site/refused/usedafter.vyrn
site/refused/usedafter.vyrn:8:0: `list.length` is used here but was already consumed by `finish(..)` on line 7
  (a `consume` parameter takes ownership; the value can't be used afterward)
```

Three changes fix it:

- Read `list.length` before the call.
- Pass `list.copy()` if the list is needed later.
- Remove `consume` from the parameter, because `finish` does not keep the list.

## Loops {#loops}

A loop reads the elements or takes them over:

| Loop | Owner of an element | To store it elsewhere |
| --- | --- | --- |
| `for x in xs` | `xs` | `x.copy()` |
| `for x in consume xs` | `x` | `x`; `xs` is gone after the loop |

## Clean up {#release}

A type that holds something to close or unlock implements `Owned`:

[owned](../../guide/owned.vyrn)

1. `fn release` Called when the owner's block ends.
2. `return` An early `return` ends the block too, and the door is closed.

A record, an array or a [union](/guide/unions.html) that holds such a value releases it as well.

## A value you must not forget {#must-use}

A transfer that is never committed is probably a bug. With `MustUse`, the compiler refuses a program that drops one silently:

[mustclose](../../guide/mustclose.vyrn)

1. `impl MustUse for Transfer {}` Has no methods.
2. `fn commit(consume self)` Takes the value over.

Without the call to `commit`, the program does not compile:

```console
$ vyrn check site/refused/forgotten.vyrn
site/refused/forgotten.vyrn:6:9: `t` is a `Transfer` and is never disposed
...
```

`drop t` ends the value on purpose.

## Free many values at once {#regions}

The strings and arrays created inside a `region` are freed together at its closing brace, not one at a time:

[regions](../../guide/regions.vyrn)

1. `region {` Suits a loop that builds many short strings.
2. `let row` One of 1,000 strings. Storing it in a variable outside the region is a compile error.

## Limit the memory of a block {#limit}

`region in` takes the memory of a block from an allocator of a fixed size. The `else` runs if that memory is used up:

[regionlimit](../../guide/regionlimit.vyrn)

1. `Bump.of(units(4000))` An allocator of 4,000 bytes that frees everything at the end of the region.
2. `names.copy()` A change inside the region is made to a copy.
3. `names = more` Takes effect only if the region ends without running out.
4. `else {` Finds every outside variable as it was before the region.

Without an `else`, the program ends with an error when the memory is used up. A region with an `else` cannot print or write files, because that cannot be undone.

[std/allocators](/docs/std/allocators.html) has a second allocator, which reuses freed memory, and the protocol `Places` for writing one.

## See what is copied {#see}

`vyrn why --cost` lists each line that allocates or copies:

```console
$ vyrn why --cost site/guide/moves.vyrn
site/guide/moves.vyrn
fn main() -> Int64
    4           allocates `Array<String>`
    6           copies `Array<String>`
...
```
