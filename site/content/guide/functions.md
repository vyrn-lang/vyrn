---
title: "Function values and closures"
description: "Pass a function to another function, store one in a field, and what a closure copies."
group: "Abstractions"
order: 4
---

## Pass a function {#lambdas}

[lambdas](../../guide/lambdas.vyrn)

`map` takes a parameter of type `fn(Int64) -> Int64`. The argument is the name of a function, or a lambda such as `x -> x * 2`.

A lambda with two parameters, or with none, needs brackets: `(a, b) -> a + b` and `() -> 1`. A body with several statements goes in braces and uses `return`:

```vyrn
let scaled = nums.map(x -> {
    let y = x * 10
    return y + 1
})
```

The types of a lambda's parameters come from the call it is passed to.

## Keep a function {#closures}

A function type can be the type of a variable, a field, an array element or a map value.

[closures](../../guide/closures.vyrn)

The lambda in `makeAdder` uses `n`, a variable from outside. Its value is copied into the closure when the closure is created, and a later assignment to that variable has no effect on the closure. For a large record, copy the field you need into a variable first and use that in the lambda.

## Default arguments {#defaults}

A parameter can have a default value, and a call can leave out its last arguments:

[defaults](../../guide/defaults.vyrn)

The default is computed at each call that uses it.

## Limit what a function may do {#effects}

A function type can list the effects it accepts:

```vyrn
fn each<T, R>(xs: Array<T>, f: fn(T) -> R effects alloc + trap) -> Array<R>
```

A function that prints or reads a file has other effects, and passing it to `each` is a compile error. The functions of [std/par](/docs/std/par.html) use this for the jobs they run on several threads.

A function can also list its own effects. `pure` means that it has none:

```vyrn
fn dot(a: Array<Float64>, b: Array<Float64>) -> Float64 effects pure
```

If `dot`, or a function that it calls, allocates memory, the program does not compile, and the error names the line. This helps in code that runs often, where an allocation would slow it down.

## What it costs {#cost}

Function values are compiled to direct calls. The compiler finds every function that can reach a parameter, and the program contains no function pointers.
