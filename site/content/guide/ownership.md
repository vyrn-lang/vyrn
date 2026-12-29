---
title: "Ownership"
description: "When memory is freed, and how a function reads, changes or takes over a value passed to it."
group: "The memory model"
order: 1
---

## One owner {#owner}

Each string, array and map belongs to one variable, its owner. The memory is freed at the end of the block that declares the owner. There is no garbage collector, and no `free` to call.

[moves](../../guide/moves.vyrn)

`let mut shopping = list` moves the array to `shopping` without copying it. `list` has no value after that line, and using it is a compile error. `copy()` creates a second array with its own owner.

Numbers and `Bool` values are copied on assignment, and both variables stay usable.

## Pass a value to a function {#capabilities}

A parameter is read-only unless the word `modify` or `consume` stands before its type:

[capabilities](../../guide/capabilities.vyrn)

- `count` reads the list.
- `addMilk` changes the caller's list, which has to be declared with `let mut`.
- `finish` becomes the owner of the list. The caller cannot use the list after the call.

Use `modify` when the function changes the value, and `consume` when it keeps the value, for example in a record it returns. All other parameters need no word.

## Use after a move {#refused}

This program reads the length of a list that `finish` has already taken over:

```console
$ vyrn check site/refused/usedafter.vyrn
site/refused/usedafter.vyrn:8:0: `list.length` is used here but was already consumed by `finish(..)` on line 7
  (a `consume` parameter takes ownership; the value can't be used afterward)
```

Reading `list.length` before the call fixes the error without a copy. If the list is needed later as well, pass `list.copy()`. In this program `finish` does not keep the list, and removing `consume` from its parameter works too.

## Loops {#loops}

In `for x in xs`, the elements still belong to `xs`, and storing one elsewhere takes a `x.copy()`. `for x in consume xs` moves each element into `x` instead. Use it when `xs` is not needed after the loop.

## Clean up {#release}

A type that holds something to close or unlock implements `Owned`. Its `release` function is called at the end of the owner's block, and also on an early `return`:

[owned](../../guide/owned.vyrn)

## Free many values at once {#regions}

The strings and arrays created inside a `region` are freed together at its closing brace. This suits a loop that builds many short strings, which would otherwise be freed one at a time:

[regions](../../guide/regions.vyrn)

Returning such a string from the region, or storing it in a variable outside, is a compile error.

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
