---
title: "Effects"
description: "Limit what a function or a function argument may do in Vyrn: allocate, print, loop without an end or stop."
group: "Functions"
order: 2
---

## Limit a function {#functions}

`effects` after the result type states the most that a function does:

```vyrn
fn dot(a: Array<Float64>, b: Array<Float64>) -> Float64 effects trap {
    let mut sum = 0.0
    for i in 0..a.length {
        sum += a[i] * b[i]
    }
    return sum
}
```

- `effects pure` allows nothing. Several words are joined with `+`: `effects alloc + trap`.
- Everything that the function runs counts: functions it calls, function values, and the release of values.
- If the body does more, the function is refused. The message shows the shortest chain of calls to the cause.
- Without the word, nothing is checked.

## The words {#words}

| Word | A function with it may |
| --- | --- |
| `alloc` | allocate heap memory |
| `trap` | stop the program on purpose, as `panic` does |
| `unbounded` | run a loop without a known end, or call itself |
| `readInput`, `writeOutput` | read from standard input, print |
| `fsRead`, `fsWrite`, `fsList`, `fsInfo` | read or write files, list a directory, ask about a path |
| `net`, `socket`, `process` | use the network, serve a stream, start another program. Each includes `waits`. |
| `waits` | [wait](/language/tasks.html) while other tasks run |
| `args`, `env`, `clock`, `random` | read the command line, the environment, the time or random numbers |
| `moduleState` | read or change state of a module |
| `device` | start work on a GPU, or on the CPU if there is none |
| `lane` | read what a GPU holds, as `a[i]` of a `DeviceArray` |
| `foreign` | call a C library |
| `extern` | call a function of the host |

- A failed check, such as a wrong index, is no effect.
- A loop is bounded if it counts to an end or states [`decreases`](/language/facts.html#loops).
- `lane` is allowed only in a function for a parameter with that word and in a turn of an `await parallel` loop.

## Limit a function argument {#arguments}

```vyrn
fn twice(f: fn(Int64) -> Int64 effects alloc + trap, x: Int64) -> Int64 {
    return f(f(x))
}
```

- Each call is checked, for a named function, a lambda, a stored value and a parameter that is passed on.
- The release of captured values counts.
- A parameter whose type is a type parameter can have a limit too: `f: A effects trap`.
- A lambda for such a parameter may read state of its own module. The value is read once, at the call.

A call of a function parameter without a limit counts what every function of that type in the program does. A library should therefore state the limit, so that its own `effects` holds in each program.

## Protocols {#protocols}

- A method of a protocol can have the word. It then limits the method in each `impl`. An `impl` may allow less, but not more.
- A protocol can also limit a function argument of its method. An `impl` may then accept more functions, but not fewer.
- A generic function is checked for each type that the program uses.

## What a caller sees {#callers}

- `effects` limits the body and is no promise.
- A caller counts what the body really does, even if the limit allows more.
- A default argument runs at the call, so its effects belong to the caller.
- An `extern fn` of the host takes no `effects`. One of a [library](/language/outside.html#waits) takes only `effects waits`.
