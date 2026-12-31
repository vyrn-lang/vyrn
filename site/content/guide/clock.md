---
title: "Time, random numbers and settings"
description: "Dates, time zones, random numbers and environment variables."
group: "Programs"
order: 8
---

## Dates {#dates}

A moment is stored as milliseconds since the start of 1970, in UTC:

[clock](../../guide/clock.vyrn)

1. `fromMillis(` A fixed moment. `now()` returns the current one.
2. `formatIso(start)` The moment as text.
3. `civil(start)` The year, month and day.

To measure how long something took, subtract two results of `monotonic()`. The difference is a `Duration`, which prints with its unit. `now()` can jump when the system clock is adjusted.

## Calendar dates {#calendar}

A date without a time, such as a birthday, is a `Civil`:

[dates](../../guide/dates.vyrn)

1. `addMonths(paid, 1)` 28 February, because the function returns the last day of a month that is too short.
2. `dayNumber(ended)` The difference of two day numbers is the number of days between them.

[std/time](/docs/std/time.html) has more, such as `addDays` and `weekday`.

## Time zones {#zones}

A meeting is at 10:00 in Kyiv. This program prints when that is in UTC and in Tokyo:

[zones](../../guide/zones.vyrn)

1. `zone("Europe/Kyiv")` A name of the IANA database. An unknown name gives `None`.
2. `parseDateTime(` A date and time without a zone.
3. `kyiv.instantOf(meeting)` The moment, with summer time taken into account.
4. `tokyo.dateTime(moment)` The date and time in Tokyo.

The table of zones adds about 120 KB to a program that imports [std/zone](/docs/std/zone.html).

## Random numbers {#random}

[dice](../../guide/dice.vyrn)

1. `seededRng(42)` The same seed produces the same numbers on every machine, which makes tests repeatable.
2. `nextInRange(rng, 1, 6)` A number together with the next generator.
3. `rng = roll.rng` The next turn draws from the new generator.

| For | Use |
| --- | --- |
| the same numbers in each run | `seededRng(42)` |
| different numbers in each run | `seededRng(randomSeed())` |
| tokens and keys, which nobody may predict | `randomBytes` from [std/crypto](/docs/std/crypto.html) |

## Environment variables {#env}

`env(name)` from [std/env](/docs/std/env.html) returns `None` if the variable is not set:

```vyrn
import { env } from "std/env"

fn port() -> Int64 {
    return Int64.parse(env("PORT") ?? "") ?? 8080
}
```

Reading a variable in a program built for the browser is a compile error. [std/dotenv](/docs/std/dotenv.html) reads a `.env` file.
