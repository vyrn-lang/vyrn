# std/collections/ring

`Ring<T>`, the last values of a stream: at a fixed size, each new value replaces the oldest.

## Ring

```vyrn
type Ring<T> = { items: Array<T>, first: Int64, size: Int64 }
```

At most `size` values, the oldest first. A push into a full ring writes over the oldest
value, so after the first `size` pushes a ring allocates nothing. Use a `Deque` for a queue,
whose values wait until they are taken.

```vyrn
import { Ring } from "std/collections/ring"

fn lastLines(lines: Array<String>) -> Array<String> {
    let mut kept: Ring<String> = Ring.of(100)
    for line in lines {
        kept.push(line.copy())
    }
    return kept.toArray()
}
```

The values are those of `items` from `first` to its end, then those before `first`.

## Ring.of

```vyrn
fn Ring.of<T>(size: Int64 where value > 0) -> Ring<T>
```

An empty ring that holds `size` values.

## Ring.push

```vyrn
fn Ring.push<T>(modify self: Ring<T>, v: consume T) -> Option<T>
```

Adds `v` as the newest value. Returns the oldest if the ring was full, otherwise `None`.

## Ring.toArray

```vyrn
fn Ring.toArray<T>(self: Ring<T>) -> Array<T>
```

Copies the values into an array, from the oldest.

## Ring.clear

```vyrn
fn Ring.clear<T>(modify self: Ring<T>) -> Unit
```

Removes every value. The size stays.
