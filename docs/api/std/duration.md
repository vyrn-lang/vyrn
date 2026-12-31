# std/duration

A length of time: how long `sleep` waits, when `timeout` gives up, how long a
cookie lasts.

  import { Duration } from "std/duration"

  await sleep(Duration.millis(30))
  let limit = Duration.minutes(1) + Duration.seconds(30)
  if monotonic() - start > limit { .. }

## Duration

```vyrn
type Duration = { ns: Int64 }
```

A length of time to the nanosecond, up to 292 years, or as far below zero.

## Duration.nanos

```vyrn
fn Duration.nanos(n: Int64) -> Duration
```

## Duration.micros

```vyrn
fn Duration.micros(n: Int64 where value >= -9223372036854775 && value <= 9223372036854775) -> Duration
```

## Duration.millis

```vyrn
fn Duration.millis(n: Int64 where value >= -9223372036854 && value <= 9223372036854) -> Duration
```

## Duration.seconds

```vyrn
fn Duration.seconds(n: Int64 where value >= -9223372036 && value <= 9223372036) -> Duration
```

## Duration.minutes

```vyrn
fn Duration.minutes(n: Int64 where value >= -153722867 && value <= 153722867) -> Duration
```

## Duration.hours

```vyrn
fn Duration.hours(n: Int64 where value >= -2562047 && value <= 2562047) -> Duration
```

## Duration.days

```vyrn
fn Duration.days(n: Int64 where value >= -106751 && value <= 106751) -> Duration
```

`n` times 24 hours, which is not always the same time tomorrow: a day on
which the clocks change has 23 or 25.

## Duration.toNanos

```vyrn
fn Duration.toNanos(self: Duration) -> Int64
```

## Duration.toMillis

```vyrn
fn Duration.toMillis(self: Duration) -> Int64
```

The whole milliseconds; what is left over is dropped.

## Duration.toSeconds

```vyrn
fn Duration.toSeconds(self: Duration) -> Int64
```

The whole seconds; what is left over is dropped.
