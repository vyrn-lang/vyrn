---
title: "Ownership"
description: "Every value that owns memory has one owner. One word on a parameter says what a function does with it, and the compiler frees it."
group: "The memory model"
order: 1
---

## One owner {#owner}

A `String`, an array, a map, and a record that holds one of them own memory. Such a value has one owner at a time:

- `let b = a` moves the value to `b`, and `a` is gone.
- `let b = a.copy()` makes a second value, and both stay.
- When the owner's block ends, the memory goes back.

A number, a `Bool`, or a record of them owns no memory. It is copied, and you never think about it.

[moves](../../guide/moves.vyrn)

## Three words {#capabilities}

A parameter says what the function does with the value:

- `read` looks at it. This is the default, so you rarely write it.
- `modify` changes it, and the caller sees the change.
- `consume` takes it. The caller cannot use it again.

[capabilities](../../guide/capabilities.vyrn)

Which one do you need? Start with none. Write `modify` when the function's job is to change the value. Write `consume` when the function stores the value or gives it away, because then the caller decides whether to hand over its own or a copy.

## What the compiler refuses {#refused}

It names the place and the line that took the value:

```
$ vyrn check site/refused/usedafter.vyrn
site/refused/usedafter.vyrn:10:0: `t.id` is used here but was already consumed by `redeem(..)` on line 9
  (a `consume` parameter takes ownership; the value can't be used afterward)
```

There are three ways to fix that. Read what you need before the call, pass `t.copy()`, or let the function take `read`. `vyrn fix` writes the `copy()` for you.

A call also cannot take one value twice when it changes it: `f(p, p.name)` is refused if `f` modifies `p`.

## Loops {#loops}

`for x in xs` lends each element, so `xs` is still there after the loop. To keep an element, copy it. `for x in consume xs` hands each element over, and `xs` is gone.

## Run code when a value goes {#release}

`impl Owned` gives a type a `release`, which the compiler calls once, on every way out. Use it to close, unlock or count.

[owned](../../guide/owned.vyrn)

```
$ vyrn run site/guide/owned.vyrn
refused
unlock account
paid 40
unlock account
total 40
```

## Regions {#regions}

A `region` frees everything made inside it at its closing brace, in one step. It suits a loop that builds many short-lived values.

[regions](../../guide/regions.vyrn)

A value that must live longer cannot be stored outside from inside the block. The compiler refuses it.

## See what it costs {#see}

Move the pointer over a name in the editor, and it shows whether the value is freed and where. `vyrn why --cost file.vyrn` lists every line that allocates or copies.
