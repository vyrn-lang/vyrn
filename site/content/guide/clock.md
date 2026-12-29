---
title: "Time, random numbers and settings"
description: "Dates, random numbers and environment variables."
group: "Programs"
order: 8
---

## Dates {#dates}

[clock](../../guide/clock.vyrn)

A moment is stored as milliseconds since the start of 1970. `now()` returns the current one. `civil` returns its year, month and day, and `format` and `formatIso` write it as text. All of these use UTC, and there are no functions for other time zones.

To add a day, add its milliseconds: `fromMillis(toMillis(t) + 86400000)`.

To measure how long something took, subtract two results of `monotonic()`, which are in nanoseconds. `now()` can jump when the system clock is adjusted.

## Random numbers {#random}

`seededRng(42)` creates a generator, and each draw returns a number together with the next generator. A given seed produces the same numbers on every machine, which makes tests repeatable. Use `randomSeed()` as the seed for different numbers in each run.

These numbers can be predicted from earlier ones. For tokens and keys, use `randomBytes` from [std/crypto](/docs/std/crypto.html).

## Environment variables {#env}

`env(name)` from [std/env](/docs/std/env.html) returns `None` if the variable is not set:

```vyrn
import { env } from "std/env"

fn port() -> Int64 {
    return Int64.parse(env("PORT") ?? "") ?? 8080
}
```

Reading a variable in a program built for the browser is a compile error. [std/dotenv](/docs/std/dotenv.html) reads a `.env` file.
