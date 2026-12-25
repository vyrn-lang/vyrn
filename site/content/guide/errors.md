---
title: "Errors: panic, Fallible, ?"
description: "There is no null and no exception. An absent value is `Option`, a failure is `Result`, and `?` sends a failure to the caller unchanged."
group: "Programs"
order: 2
---

## Option, Result, and ? {#option}

`Option<T>` is `Some` or `None`. `Result<T, E>` is `Ok` or `Err`. Both are ordinary unions, so `match` covers them and the compiler counts the arms.

`?` after an expression unwraps the success and returns the failure to the caller. The function's result must fail with the same type: a `Result<T, E>` may go into any `Result<U, E>`, and no error is converted on the way out.

[options](../../guide/options.vyrn)

## Fallible {#fallible}

`?` works through the `Fallible` protocol, which `Option` and `Result` implement in std. Implement it for a type you declare: say whether a value is a success, how to read the success and the failure, and how `fail` builds a failed value.

The failure reaches the caller with its payload intact: `failure` reads it out of the operand, and the result type's `fail` takes it.

`panic(msg)` ends the program with a message. It is for a case that cannot happen — an arm the operator never calls — and not for a failure a caller could handle. There is no unwinding anywhere in the language, so a panic does not become a catch somewhere up the stack.

[fallible](../../guide/fallible.vyrn)
