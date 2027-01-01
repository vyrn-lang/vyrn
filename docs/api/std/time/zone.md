# std/time/zone

Time zones: the clock a place shows at an instant, and the instant a clock
there names.

The table of zones is part of this module, so a program gives one answer on
every machine, in the browser too. A program that imports the module carries
the table, about 120 KB.

## Offset

```vyrn
type Offset = { seconds: Int64, abbreviation: String, daylight: Bool }
```

What a zone's clocks keep for a while: the seconds they are ahead of UTC,
negative west of it, the letters that name it (`CET`, or `+04` if the
place has no letters), and whether it is daylight time.

## Zone

```vyrn
type Zone = { name: String, kinds: Array<Offset>, starts: Array<Int64>, after: Array<Int64>, first: Int64, rule: Option<Rule> }
```

The clocks of a place, from the first ones it kept to a rule for the years
ahead. `zone` gives one by its name.

## Zone.offsetAt

```vyrn
fn Zone.offsetAt(self: Zone, i: Instant) -> Offset
```

What the zone's clocks keep at the instant `i`.

## Zone.dateTime

```vyrn
fn Zone.dateTime(self: Zone, i: Instant) -> DateTime
```

The date and time the zone's clocks show at the instant `i`.

## Zone.instantOf

```vyrn
fn Zone.instantOf(self: Zone, t: DateTime) -> Instant
```

The instant at which the zone's clocks show `t`. A time the clocks show
twice, where they go back, is the first of the two. A time they skip,
where they go forward, is as much later as they skip: 02:30 is 03:30.

## Zone.formatIso

```vyrn
fn Zone.formatIso(self: Zone, i: Instant) -> String
```

The ISO-8601 timestamp with the zone's offset, `2024-07-01T12:00:00+03:00`,
which `parseIso` of `std/time` reads. An offset with seconds, from before
zones were agreed on, is rounded down to its minute.

## Zone.aheadAt

```vyrn
fn Zone.aheadAt(self: Zone, i: Instant) -> Int64
```

The milliseconds the clocks are ahead of UTC at `i`.

## Zone.kindAt

```vyrn
fn Zone.kindAt(self: Zone, at: Int64) -> Int64
```

The index in `kinds` of what holds at the second `at`.

## Zone.ruled

```vyrn
fn Zone.ruled(self: Zone, r: Rule, at: Int64, known: Int64, since: Int64) -> Int64
```

The offset `r` gives at the second `at`, or `known` if it has not
turned since the second `since`.

## zone

```vyrn
fn zone(name: String) -> Option<Zone>
```

The zone of an IANA name such as `Europe/Kyiv`, or of an old name such as
`Europe/Kiev`; `None` for a name the database does not have. Reading one
costs a walk of the table, so keep the `Zone`.

## zoneNames

```vyrn
fn zoneNames() -> Array<String>
```

Every name `zone` takes, in order.
