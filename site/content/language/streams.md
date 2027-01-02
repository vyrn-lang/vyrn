---
title: "Streams and SIMD"
description: "The rules of Stream, a sequence that is used exactly once, and of Simd, several numbers computed together, in Vyrn."
group: "At the same time"
order: 3
---

## Streams {#streams}

A `Stream<T>` produces values one after another. It has to be used up exactly once on every path:

```vyrn
fn total(s: consume Stream<Int64>) -> Int64 {
    let mut sum = 0
    for v in s {
        sum += v
    }
    return sum
}
```

| Uses it up | Does not |
| --- | --- |
| `for v in s`, also with `break` or `return` inside | a `read` or `modify` parameter |
| a `consume` parameter, a `return` | |
| `close(s)`, `drop s` | |

- A stream that is not used up is refused.
- `std/stream` makes one with `fromArray(xs)` or `unfold(seed, step)`. The second one may never end.
- `take`, `merge`, `s.map(f)` and `s.filter(f)` give a new stream and compute only what is read.
- `impl MustUse for T {}` gives a type of your own the same rule.

## SIMD {#simd}

`Simd<T, N>` holds several numbers, here 4, which one operation computes together:

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    let v = Simd<Float32, 4>.of([1.0, 2.0, 3.0, 4.0])
    let twice = v + v
    let small = v < Simd.splat(2.5)
    let mixed = small.select(v, twice)
    print(mixed.total())
    return 0
}
```

- `T` is an integer or a float, and the numbers fill 16, 32 or 64 bytes: `Simd<Float32, 4>`, `Simd<UInt8, 32>`.
- An instruction computes 16 bytes. A longer vector takes two or four of them.
- It owns no memory on the heap.

| Operation | |
| --- | --- |
| `splat(x)`, `of([..])` | one number in each place, or a list of them |
| `load(xs, i)`, `store(xs, i, v)` | `N` elements of an array, with one check of the index |
| `v.lane(i)`, `v.replaceLane(i, x)` | read one number, or a vector with one changed |
| `+ - *`, `min`, `max` | each number with its partner |
| `/`, `sqrt`, `ceil`, `floor`, `trunc`, `nearest` | floats only |
| `& \| ^` | integers only |
| `==`, `<` and so on | a `SimdMask<N>` |
| `m.anyTrue()`, `m.allTrue()`, `m.lane(i)` | read a mask |
| `m.select(a, b)` | from `a` where the mask is true, otherwise from `b` |
| `v.total()` | the sum, added in order as a loop does |

- A few operations take several instructions:
- `*` on 8-bit integers, `<` on `UInt64`, `min` and `max` on 64-bit integers, and `v.lane(i)` if `i` is not a constant.
- `vyrn why --cost` lists them.
