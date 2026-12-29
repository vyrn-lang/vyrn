---
title: "Time, random numbers and settings"
description: "Dates, time zones, random numbers and environment variables."
group: "Programs"
order: 8
---

## Dates {#dates}

[clock](../../guide/clock.vyrn)

A moment is stored as milliseconds since the start of 1970. `now()` returns the current one. `civil` returns its year, month and day, and `format` and `formatIso` write it as text. All of these use UTC.

To measure how long something took, subtract two results of `monotonic()`, which are in nanoseconds. `now()` can jump when the system clock is adjusted.

## Calendar dates {#calendar}

A date without a time, such as a birthday, is a `Civil`:

[dates](../../guide/dates.vyrn)

One month after 31 January is 28 February, because `addMonths` returns the last day of a month that is too short. `addDays` and `weekday` are in [std/time](/docs/std/time.html) as well.

## Time zones {#zones}

A meeting is at 10:00 in Kyiv. This program prints when that is in UTC and in Tokyo:

[zones](../../guide/zones.vyrn)

`parseDateTime` reads a date and time without a zone. `kyiv.instantOf` converts it to a moment, including summer time. `zone` takes the names of the IANA database and returns `None` for an unknown one. The table of zones adds about 120 KB to a program that imports [std/zone](/docs/std/zone.html).

## Random numbers {#random}

[dice](../../guide/dice.vyrn)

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
