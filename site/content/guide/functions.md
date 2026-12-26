---
title: "Function values and closures"
description: "Pass a function to a function, store one in a field, and see what a closure keeps."
group: "Abstractions"
order: 4
---

## Pass a function {#lambdas}

`x -> x * 2` is a function without a name. Give it, or a function with a name, to a parameter of type `fn(Int64) -> Int64`.

[lambdas](../../guide/lambdas.vyrn)

- Two parameters, or none, need brackets: `(a, b) -> a + b` and `() -> 1`.
- A longer body uses braces and `return`: `x -> { let y = x + 1 return y }`.

The parameter's types come from the place you pass it to.

## Keep a function {#closures}

A function type can stand in a binding, a field, an array or a map. If a function uses a variable from outside, it keeps a copy of the value from the moment the function was created.

[closures](../../guide/closures.vyrn)

A later change to the outer variable does not change the copy, and the function works after `makeAdder` has returned. If the value is large, copy only the field you use, such as `book.id`.

## Limit what a function may do {#effects}

A parameter can say what the function you give it may do: `f: fn(T) -> R effects alloc + trap`. A function that prints or reads a file is then refused at the call. `std/par` uses this to run your function on several threads safely.

## What it costs {#cost}

Every call is a direct call. The compiler knows each function that can reach a parameter, so the program holds no function pointers.
