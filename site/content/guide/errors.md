---
title: "Errors"
description: "`Option` for a value that may be absent, `Result` for a call that can fail, and the short forms for handling both."
group: "Programs"
order: 1
---

## Option and Result {#option}

A value that can be absent or can fail has a type that says so:

| Type | Cases |
| --- | --- |
| `Option<T>` | `Some(value)` or `None` |
| `Result<T, E>` | `Ok(value)` or `Err(error)` |

Neither can be used as a `T` directly. The value has to be taken out first:

[options](../../guide/options.vyrn)

1. `Int64.parse(text)` Returns an `Option<Int64>`.
2. `number(text)?` The number after an `Ok`. After an `Err`, `double` returns that error here.
3. `match double(text)` Handles both cases.

## Pick the shortest form {#forms}

| Form | Effect |
| --- | --- |
| `value ?? 3` | the value, or 3 if there is none |
| `value?` | the value, or the function returns the failure |
| `let Some(x) = value else { return 0 }` | binds `x`, or runs the block, which has to leave |
| `if let Some(x) = value { .. }` | runs the block if there is a value |
| `value.map(f)` | applies `f` to the value and keeps a failure as it is |
| `match value { .. }` | one arm for each case |

This program uses four of them:

[chain](../../guide/chain.vyrn)

1. `let Some(n)` Turns a `None` into an `Err` with a message. `?` cannot do that.
2. `number(a)? + number(b)?` The first failure is returned. The function has to return the same error type.
3. `.map(n -> n * 10)` Multiplies a success and keeps a failure.
4. `?? 3` The value if the text is not a number.

## A failure you ignore {#ignored}

A call whose `Result` is not used is a compile error. To ignore a failure, assign it to `_`:

```vyrn
let _ = removeFile("old.txt")
```

## Many problems at once {#validation}

`?` stops at the first failure. For a form or a config file, a list of all problems is more useful, and `Validation<T>` holds one:

| Case | Contents |
| --- | --- |
| `Valid(value)` | the value |
| `Invalid(issues)` | the path of the field and the rule for each problem |

`validate<T>(v)` checks a value against every rule of a type:

[bookingrules](../../guide/bookingrules.vyrn)

1. `where adult: value >= 18` A rule with a name, so a failure can say which one it was.
2. `where inOrder: from < until` A rule over several fields.
3. `type Draft` The same fields without the rules, as a form sends them.
4. `i.rule` The type, the field and the name of the rule.
5. `i.values` The numbers in the rule, for a text about it.

After 1,000 issues, the remaining elements of arrays and maps are not checked. A path shows a map key of more than 64 bytes by its first 64 bytes and `…`.

`checkRules<Booking>(draft)` also lists the rules that hold, as a list of password rules needs. `rulesOf<Booking>()` lists them without a value.

`fromJson` returns the same type, as shown in [JSON and validation](/guide/json.html).

## Panic {#panic}

`panic("why")` prints the message and ends the program with exit code 1. It cannot be caught.

| Situation | Use |
| --- | --- |
| the input is wrong | `Result` |
| the program itself is wrong | `panic` |

These end the program the same way:

- an index outside an array
- an integer division by zero
- a rule that fails at run time

In a server, they end the request with status 500, and the server continues.

## ? on your own type {#fallible}

`?` works on every type with an `impl Fallible`, such as this union of a body and a failed status:

[fallible](../../guide/fallible.vyrn)

1. `type Output` The type that `?` produces.
2. `fn isSuccess` Selects between the next two methods.
3. `fn success` The value of the `?` expression.
4. `fn failure` The part of a failure that is passed on.
5. `fn fail` Builds the value that the function returns after a failure.
6. `load(path)?` The text of the body, or `shout` returns the failed status.
