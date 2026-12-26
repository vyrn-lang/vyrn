---
title: "Time, random numbers and settings"
description: "Read the clock, format a date, draw random numbers you can repeat, and read environment variables."
group: "Programs"
order: 8
---

## Dates {#dates}

[clock](../../guide/clock.vyrn)

`now()` is the current moment, as milliseconds since 1970. `civil` splits a moment into year, month and day, and `format` and `formatIso` write it. All of it is UTC. Time zones are not supported.

`monotonic()` is for measuring how long something took. It never goes back, even when the clock is set.

A duration is a number of milliseconds, so a day later is `fromMillis(toMillis(t) + 86400000)`.

## Random numbers {#random}

A generator is a value. A draw gives the number and the next generator, so the same seed gives the same numbers on every machine. That makes a test repeatable. For different numbers in each run, start from `randomSeed()`.

Do not use it for passwords or tokens: a reader who sees a few numbers can work out the rest.

## Environment variables {#env}

`env(name)` from [std/env](/docs/std/env.html) returns `None` if the variable is not set:

```vyrn
import { env } from "std/env"

fn port() -> Int64 {
    return Int64.parse(env("PORT") ?? "") ?? 8080
}
```

A program for the browser that reads one is refused when it is built.
