---
title: "Ownership"
description: "Who frees a value, and what a function may do with the values you pass it."
group: "The memory model"
order: 1
---

## One owner {#owner}

Vyrn has no garbage collector and no `free`. Each string, array and map has one owner, and it is freed when the owner's block ends.

[moves](../../guide/moves.vyrn)

`let mut shopping = list` copies nothing. The array moves to `shopping`, and using `list` after that line is an error. `copy()` makes a second array.

Numbers and `Bool` have no owner. Assigning one copies it.

## Pass a value to a function {#capabilities}

A word before the type says what the function does with the value:

[capabilities](../../guide/capabilities.vyrn)

- `count` has no word, so it only reads the list.
- `modify` lets `addMilk` change the caller's list. The caller needs `let mut`.
- `consume` gives the list to `finish`. The caller cannot use it afterwards.

Start without a word. Add `modify` if the function changes the value. Add `consume` if it stores the value, for example in a record it returns.

## When the compiler refuses {#refused}

You cannot use a value after you gave it away:

```console
$ vyrn check site/refused/usedafter.vyrn
site/refused/usedafter.vyrn:8:0: `list.length` is used here but was already consumed by `finish(..)` on line 7
  (a `consume` parameter takes ownership; the value can't be used afterward)
```

There are three ways to fix it:

- Read `list.length` before the call.
- Pass `list.copy()`.
- Remove `consume` from `finish`, if it only reads the list.

## Loops {#loops}

`for x in xs` reads the elements, and `xs` is still there afterwards. To store an element somewhere else, write `x.copy()`. If you no longer need `xs`, `for x in consume xs` gives you the elements without a copy.

## Clean up {#release}

Give a type a `release` function to close or unlock something. The compiler calls it when the value's owner ends, also after an early `return`:

[owned](../../guide/owned.vyrn)

## Free many values at once {#regions}

A loop that builds many short strings frees them one by one. Inside a `region` they are all freed together at the closing brace:

[regions](../../guide/regions.vyrn)

A string or an array made in a region cannot leave it. The compiler refuses that.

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
