## Vyrn

```vyrn
fn seatCount(t: read Ticket) -> Int64 { return t.seats }
fn addSeat(t: modify Ticket) { t.seats = t.seats + 1 }
fn redeem(t: consume Ticket) -> Int64 { return t.id }

// No lifetime, no borrow annotation, no collector. The word is the contract.
```

## Rust

```rust
fn seat_count(t: &Ticket) -> i64 { t.seats }
fn add_seat(t: &mut Ticket) { t.seats += 1 }
fn redeem(t: Ticket) -> i64 { t.id }

// The same three intents, spelled as reference kinds. A lifetime appears the
// moment a reference is stored or returned.
```

## TypeScript

```ts
function seatCount(t: Readonly<Ticket>): number { return t.seats; }
function addSeat(t: Ticket): void { t.seats += 1; }
function redeem(t: Ticket): number { return t.id; }

// Readonly is erased before the program runs, so nothing enforces it then. The
// collector decides when the object goes.
```

## Go

```go
func seatCount(t Ticket) int64 { return t.seats }
func addSeat(t *Ticket) { t.seats++ }
func redeem(t Ticket) int64 { return t.id }

// A pointer says "may change it" and "may escape to the heap" with one symbol.
// The collector decides the rest.
```
