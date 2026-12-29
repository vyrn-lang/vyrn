---
title: "Errors"
description: "`Option` for a value that may be absent, `Result` for a call that can fail, and the short forms for handling both."
group: "Programs"
order: 1
---

## Option and Result {#option}

An `Option<T>` is `Some(value)` or `None`. A `Result<T, E>` is `Ok(value)` or `Err(error)`. Neither can be used as a `T` directly. The value has to be taken out first, with `match` or one of the forms below.

[options](../../guide/options.vyrn)

In `double`, `number(text)?` is the number if `number` returned `Ok`. If it returned `Err`, `double` returns that `Err` at this point.

## Pick the shortest form {#forms}

| Form | Effect |
| --- | --- |
| `value ?? 3` | the value, or 3 if there is none |
| `value?` | the value, or the function returns the failure |
| `let Some(x) = value else { return 0 }` | binds `x`, or runs the block, which has to leave |
| `if let Some(x) = value { .. }` | runs the block if there is a value |
| `value.map(f)` | applies `f` to the value and keeps a failure as it is |
| `match value { .. }` | one arm for each case |

[chain](../../guide/chain.vyrn)

`?` requires that the function returns the same error type. It does not turn a `None` into an `Err`. `number` does that with `let .. else` and a message.

## A failure you ignore {#ignored}

A call whose `Result` is not used is a compile error. To ignore a failure, assign it to `_`:

```vyrn
let _ = removeFile("old.txt")
```

## Many problems at once {#validation}

`?` stops at the first failure. For a form or a config file, a list of all problems is more useful. `Validation<T>` has the cases `Valid(value)` and `Invalid(issues)`, and each issue has the path of the field and a message. `fromJson` returns one, as shown in [JSON and validation](/guide/json.html).

## Panic {#panic}

`panic("why")` prints the message and ends the program with exit code 1. It cannot be caught. Use it for a state that means the program itself is wrong. For bad input, return a `Result`.

An index outside an array, a division by zero and a rule that fails at run time end the program the same way. In a server, they end the request with status 500, and the server continues.

## ? on your own type {#fallible}

`?` works on every type with an `impl Fallible`. `Reply` is a union of a body and a failed status:

[fallible](../../guide/fallible.vyrn)

`isSuccess` selects between `success`, whose result is the value of the `?` expression, and `failure`, whose result is passed to `fail` to build the value the function returns.
