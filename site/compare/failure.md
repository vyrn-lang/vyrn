## Vyrn

```vyrn
fn seat(t: read Ticket) -> Option<Int64>

match seat(t) {
    Some(n) => n,
    None => 0,  // there is no null to forget, and no arm to leave out
}
```

## Rust

```rust
match seat(&t) {
    Some(n) => n,
    None => 0,
}

// Exhaustive too, and the closest of the three. `unwrap()` is one call away,
// and it panics.
```

## TypeScript

```ts
const n = seat(t);
if (n === undefined) { return 0; }
return n;

// null and undefined are two different absences, and whether the compiler
// checks either is a flag in a config file.
```

## Go

```go
n, err := seat(t)
if err != nil {
    return 0
}
return n

// Nothing in the type forces the check. Skip it and read n anyway, and the
// zero value is a plausible answer.
```
