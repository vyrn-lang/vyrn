---
title: "Errors"
description: "An absent value is an `Option` and a failure is a `Result`. Handle one where you can, and hand it on with `?` where you cannot."
group: "Programs"
order: 1
---

## Option and Result {#option}

- `Option<T>` is `Some(value)` or `None`. Use it when there may be nothing, as with a key in a map.
- `Result<T, E>` is `Ok(value)` or `Err(why)`. Use it when something can go wrong and the caller should know why.

The type shows which calls can fail, and you cannot read the value without looking.

[options](../../guide/options.vyrn)

`?` takes the value out of an `Ok`. On an `Err` it leaves the function and returns that `Err`.

## Pick the shortest form {#forms}

- `value ?? 3` gives a default.
- `value?` hands the failure to the caller.
- `let Some(x) = value else { .. }` leaves early.
- `if let Some(x) = value { .. }` does something only when there is a value.
- `value.map(f)` changes a success and leaves a failure alone.
- `match` handles each case.

[chain](../../guide/chain.vyrn)

`?` changes nothing on the way. In a function that returns a `Result`, `?` works on a `Result` with the same error type. For an `Option`, write `let .. else` and say what went wrong.

## A failure you ignore {#ignored}

A `Result` that nothing reads is refused. When you do not care, say so: `let _ = removeFile("old.txt")`.

## Many problems at once {#validation}

`?` stops at the first problem. A form or a config file should report all of them. That is `Validation<T>`: `Valid(value)`, or `Invalid(issues)` with a path and a message for each. [JSON and validation](/guide/json.html) uses it.

## Panic {#panic}

`panic("why")` ends the program with a message and exit code 1. Use it for what cannot happen, never for bad input. Nothing catches it.

An index out of range, a division by zero and a broken rule end the program in the same way. A server is the exception: there only the one request fails, with a 500.

## ? on your own type {#fallible}

`?` works through a protocol, `Fallible`. A type that has it says which values are a success and how to build a failed one.

[fallible](../../guide/fallible.vyrn)
