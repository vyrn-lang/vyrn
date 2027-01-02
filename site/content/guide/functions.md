---
title: "Function values and closures"
description: "Pass a function to another function, store one in a field, and what a closure copies."
group: "Abstractions"
order: 4
---

## Pass a function {#lambdas}

[lambdas](../../guide/lambdas.vyrn)

1. `nums.map(double)` Passes a function by its name.
2. `x -> x % 2 == 0` Passes a function without a name, a lambda.
3. `(sum, x) -> sum + x` Two parameters need brackets, and so does none: `() -> 1`.

A body with several statements goes in braces and uses `return`:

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

1. `type Transform` A name for the function type.
2. `return x -> x + n` The value of `n` is copied into the lambda when it is created. A later assignment to `n` has no effect on it.
3. `let steps` Two functions in an array.

A lambda that uses a field of a large record copies the record. To avoid this, store the field in a variable first and use that.

## Default arguments {#defaults}

A parameter can have a default value, and a call can leave out its last arguments:

[defaults](../../guide/defaults.vyrn)

The default is computed at each call that uses it.

## Argument names {#names}

An argument can be written with the name of its parameter:

[argument-names](../../guide/argument-names.vyrn)

1. `path: "/docs"` The port keeps its default. A call can skip any default this way.
2. `port: 8080, host: "localhost"` Arguments with names can be in any order. They run in the order they are written.

Arguments without names come first. A name that the function does not have is a compile error.

## Limit what a function may do {#effects}

A function type can list the effects it accepts:

```vyrn
fn each<T, R>(xs: Array<T>, f: fn(T) -> R effects alloc + trap) -> Array<R>
```

A function that prints or reads a file has other effects, and passing it to `each` is a compile error. [std/parallel](/docs/std/parallel.html) uses this for the jobs it runs on several threads.

A function can also list its own effects. `pure` means that it has none:

```vyrn
fn dot(a: Array<Float64>, b: Array<Float64>) -> Float64 effects pure
```

If `dot`, or a function that it calls, allocates memory, the program does not compile, and the error names the line. This helps in code that runs often, where an allocation would slow it down.

## What it costs {#cost}

Function values are compiled to direct calls. The compiler finds every function that can reach a parameter, and the program contains no function pointers.
