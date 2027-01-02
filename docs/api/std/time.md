# std/time

Wall-clock time at the host boundary, the calendar, and dates as text.

`now()` and `monotonic()` are host effects, so generators and comptime code
cannot call them; the parity harness fixes the clock with `VYRN_FIXED_TIME`.
Everything else is pure. The calendar is the Gregorian one, before 1582
too, and it reads UTC: `std/time/zone` gives the clocks of a time zone. No locale.

## Instant

```vyrn
type Instant = Int64 where -8640000000000000 <= value && value <= 8640000000000000
```

Milliseconds since the Unix epoch, UTC, negative before 1970: a hundred
million days either way, as in JavaScript. A distinct type, so a timestamp
does not mix with a plain count.

## Civil

```vyrn
type Civil = { year: Int64, month: Int64, day: Int64 }
```

A calendar date.

## DateTime

```vyrn
type DateTime = { date: Civil, hour: Int64, minute: Int64, second: Int64, millis: Int64 }
```

A date and a time of day, with no time zone: what a wall clock shows.

## now

```vyrn
fn now() -> Instant
```

The current wall-clock instant.

## monotonic

```vyrn
fn monotonic() -> Duration
```

The time since some fixed moment, to measure how long a thing takes:
`monotonic() - start`. `now()` jumps when the wall clock is set.

## toMillis

```vyrn
fn toMillis(i: Instant) -> Int64
```

## fromMillis

```vyrn
fn fromMillis(n: Int64) -> Instant
```

An instant from epoch milliseconds; traps outside the range of `Instant`.

## civilOfDay

```vyrn
fn civilOfDay(n: Int64) -> Civil
```

The date `n` days after 1970-01-01, or before it if `n` is negative, by
Howard Hinnant's `civil_from_days`.

## dayNumber

```vyrn
fn dayNumber(c: Civil) -> Int64
```

The days from 1970-01-01 to `c`, the inverse of `civilOfDay`. The difference
of two dates' numbers is the days between them.

## weekday

```vyrn
fn weekday(c: Civil) -> Int64
```

The day of the week of `c`, 0 for Sunday to 6 for Saturday.

## isLeapYear

```vyrn
fn isLeapYear(year: Int64) -> Bool
```

## daysInMonth

```vyrn
fn daysInMonth(year: Int64, month: Int64) -> Int64
```

The number of days in a month (1..12) of a year.

## addDays

```vyrn
fn addDays(c: Civil, n: Int64) -> Civil
```

The date `n` days after `c`, or before it if `n` is negative.

## addMonths

```vyrn
fn addMonths(c: Civil, n: Int64) -> Civil
```

The date `n` months after `c`, or before it if `n` is negative. A day the
month does not have is its last: a month after January 31 is February 28.

## dateTime

```vyrn
fn dateTime(i: Instant) -> DateTime
```

The UTC date and time of an instant.

## instantOf

```vyrn
fn instantOf(t: DateTime) -> Instant
```

The instant at which a UTC clock shows `t`, the inverse of `dateTime`. A
field past its range carries into the next: hour 24 is the next day's 0.

## civil

```vyrn
fn civil(i: Instant) -> Civil
```

The UTC calendar date (year/month/day) of an instant.

## year

```vyrn
fn year(i: Instant) -> Int64
```

The UTC year of an instant.

## month

```vyrn
fn month(i: Instant) -> Int64
```

The UTC month of an instant (1..12).

## day

```vyrn
fn day(i: Instant) -> Int64
```

The UTC day-of-month of an instant (1..31).

## hour

```vyrn
fn hour(i: Instant) -> Int64
```

The UTC hour of an instant (0..23).

## minute

```vyrn
fn minute(i: Instant) -> Int64
```

The UTC minute of an instant (0..59).

## second

```vyrn
fn second(i: Instant) -> Int64
```

The UTC second of an instant (0..59).

## formatDate

```vyrn
fn formatDate(c: Civil) -> String
```

`YYYY-MM-DD`.

## formatDateTime

```vyrn
fn formatDateTime(t: DateTime) -> String
```

`YYYY-MM-DDTHH:MM:SS`, with `.mmm` if the milliseconds are not zero.

## format

```vyrn
fn format(i: Instant) -> String
```

UTC timestamp `YYYY-MM-DD HH:MM:SS`.

## formatIso

```vyrn
fn formatIso(i: Instant) -> String
```

The ISO-8601 UTC timestamp `parseIso` reads back: `YYYY-MM-DDTHH:MM:SSZ`,
with `.mmm` before the `Z` if the milliseconds are not zero.

## formatHttp

```vyrn
fn formatHttp(i: Instant) -> String
```

The date of an HTTP header, as RFC 9110 writes it:
`Thu, 01 Jan 1970 00:00:00 GMT`. A year there has four digits, so a time
before year 0 or after 9999 is the nearest one that has.

## parseDate

```vyrn
fn parseDate(s: String) -> Option<Civil>
```

The date `YYYY-MM-DD` that `s` writes; `None` for any other text and for a
date the calendar does not have.

## parseDateTime

```vyrn
fn parseDateTime(s: String) -> Option<DateTime>
```

The wall-clock time `YYYY-MM-DDTHH:MM` that `s` writes, with `:SS` and
`.mmm` if it has them, and no zone: what `<input type="datetime-local">`
sends. A `Zone` of `std/time/zone` gives its instant.

## parseIso

```vyrn
fn parseIso(s: String) -> Option<Instant>
```

The instant that an ISO-8601 or RFC 3339 timestamp names:
`2024-02-29T12:30:00Z`, `2024-02-29 12:30:00.250+02:00`, or a date alone,
which is its UTC midnight. A time with no `Z` or offset names no instant, so
it is `None`: `parseDateTime` reads it.

## parseHttp

```vyrn
fn parseHttp(s: String) -> Option<Instant>
```

The instant that the date of an HTTP or mail header names:
`Thu, 01 Jan 1970 00:00:00 GMT`, the weekday optional and not compared, or
an offset such as `+0200` for `GMT`. The two date forms RFC 9110 calls
obsolete are `None`.
