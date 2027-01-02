---
title: "Failures"
description: "Option, Result, the ? and ?? operators, Validation, panic and what stops a program in Vyrn."
group: "Functions"
order: 3
---

## Option and Result {#types}

There is no null and no exception. A failure is an ordinary value:

| Type | Values |
| --- | --- |
| `Option<T>` | `Some(value)` or `None` |
| `Result<T, E>` | `Ok(value)` or `Err(error)` |
| `Validation<T>` | `Valid(value)` or `Invalid(issues)` |

All three are [unions](/language/unions.html) of records and need no import.

## Pass a failure on {#question}

`x?` is the value of a success. For a failure, the function returns it at once:

```vyrn
fn doubled(text: String) -> Result<Int64, String> {
    let Some(n) = Int64.parse(text) else {
        return Err("`\{text}` is no number")
    }
    return Ok(n * 2)
}

fn quadrupled(text: String) -> Result<Int64, String> {
    let twice = doubled(text)?
    return Ok(twice * 2)
}
```

- The error type has to fit the error type of the function. `?` does not convert it.
- `?` on an `Option` in a function that returns a `Result` is refused, because `None` has no error to return.
- `x??` is the operator below, so two `?` in a row are written `(x?)?`.
- Your own type supports `?` with an [`impl Fallible`](/guide/errors.html#fallible).

## Use another value {#default}

- `a ?? b` is the value of `a`, or `b` if `a` is a failure.
- It works for `Option` and `Result`, and `b` can be a `panic(..)`.

## Ignore a failure {#ignored}

A call is refused if nobody reads its `Result`. Use `?`, or say that it does not matter:

```vyrn
import { removeFile } from "std/files"

fn clean() {
    let _ = removeFile("old.txt")
}
```

An `Option` carries no error, so a call such as `xs.pop()` can stand alone.

## Several problems at once {#validation}

An `Invalid` holds an array of `Issue`:

| Field | Contains |
| --- | --- |
| `path` | the field with the problem |
| `rule` | the rule that failed, such as `SignUp.age.adult` |
| `values` | the numbers in the rule: `["min": 18]` |
| `text` | a sentence, if your program wrote the issue itself |

- `issue.message()` is an English text for a log.
- `fromJson`, `validate<T>` and `std/cli` return this type.
- [Errors](/guide/errors.html#validation) has an example.

## Stop the program {#panic}

| Cause | Message on standard error |
| --- | --- |
| `panic("why")` from `std/assert` | `error: why`, with the file and the line |
| a wrong index, a division by zero, a broken rule | `error:` and the reason |
| a recursion deeper than the stack | `call stack exhausted` |

The exit code is 1. Nothing can catch it, and no code of the program runs afterwards. The depth of recursion depends on the machine and on the size of the functions.

## Names of your own {#names}

- Each module knows `Valid`, `Issue`, `Value` and the other built-in types without an import.
- A module that declares or imports a type of the same name means its own.
- Other modules are not affected.
- Names of the grammar, such as `Float64` and `Task`, cannot be declared.
