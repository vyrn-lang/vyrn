# std/i18n/dates

Dates and times as a language writes them: what a module of `std/i18n` calls for a
`:date`, `:time` or `:datetime` of a message.

The module holds the names and the order of its own languages alone. Every date is
one of the Gregorian calendar.

## Dated

```vyrn
protocol Dated { fn civilDate(self) -> Civil }
```

A date a message can show: `Civil`, `DateTime`, or a type of a program.

An `Instant` is none, because its date depends on the place: pass
`zone.dateTime(at)` (`std/time/zone`), or `dateTime(at)` (`std/time`) for UTC.

## Timed

```vyrn
protocol Timed { fn wallClock(self) -> DateTime }
```

A date and a time of day a message can show.
