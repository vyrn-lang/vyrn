# std/random

Deterministic pseudo-randomness with a host-seeded escape.

```vyrn
import { print } from "std/io"
import { Rng } from "std/random"

fn main() -> Int64 {
    let mut rng = Rng.seeded(42)
    let mut cards = ["ace", "king", "queen"]
    rng.shuffle(cards)
    print("\{rng.between(1, 6)} \{cards}")
    return 0
}
```

A generator is a value, so a seeded run reproduces on every engine. There is
no ambient `random()`; `randomSeed` is the one host effect. The algorithm is
SplitMix64. It is not cryptographic: use it for shuffles, sampling and
tests, not for secrets.

## Rng

```vyrn
type Rng = { state: UInt64 }
```

A generator of numbers. A copy of it gives the same numbers again.

## randomSeed

```vyrn
fn randomSeed() -> Int64
```

A seed for `Rng` from the host CSPRNG. `VYRN_FIXED_SEED` in the environment
makes every call answer that one number, so a run can repeat. Take a secret,
or a name that must be new, from `randomBytes` of `std/crypto`. A host effect,
so generators and comptime code cannot call it.

## Rng.seeded

```vyrn
fn Rng.seeded(seed: Int64) -> Rng
```

A generator that gives the same numbers for the same `seed`. SplitMix64 has
no bad states, so the seed's bit pattern is the initial state.

## Rng.next

```vyrn
fn Rng.next(modify self: Rng) -> Int64
```

The next number, any `Int64`.

## Rng.between

```vyrn
fn Rng.between(modify self: Rng, lo: Int64, hi: Int64) -> Int64
```

A number from `lo` to `hi`, both included, or `lo` if `hi` is below it.
Each is as likely as the next.

## Rng.shuffle

```vyrn
fn Rng.shuffle<T>(modify self: Rng, xs: modify Array<T>) -> Unit
```

Puts the elements of `xs` in a random order.
