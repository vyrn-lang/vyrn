---
title: "Test and bench blocks"
description: "Rules of test and bench blocks in Vyrn: assertions, mocks, marks that skip or repeat a test, and measured code."
group: "Programs"
order: 6
---

## Tests {#tests}

```vyrn
import { assert, assertEq } from "std/assert"

fn clamp(x: Int64, low: Int64, high: Int64) -> Int64 {
    return if x < low { low } else if x > high { high } else { x }
}

test "clamp stays in the range" {
    assertEq(clamp(99, 0, 10), 10)
    assert(clamp(7, 0, 10) == 7)
}
```

- `vyrn test` runs the blocks of one file. `--name <text>` chooses by name.
- `vyrn run` and `vyrn build` check the blocks and leave them out. An imported module's blocks are not read.
- Each name is used once in a file.
- `assert` and `assertEq` are allowed only in tests.
- `mock(f, with)` of `std/test` replaces a function in a test, and `calls(f)` counts its calls.
- `f` is the name of a function or a method, such as `Users.find`.
- It cannot be generic or take a function.

## Marks {#marks}

| Before a test | Effect |
| --- | --- |
| `@Skip`, `@SkipIf`, `@Todo` | does not run it |
| `@Only` | runs only the tests with this mark |
| `@Fails` | expects it to fail |
| `@Retry` | repeats it after a failure, up to a number of times |
| `@Repeat` | runs it several times |
| `@Timeout` | limits its time |
| `@BeforeAll`, `@BeforeEach`, `@AfterEach`, `@AfterAll` | runs the block around the tests |

- They are records of `std/test`, and their fields can be computed:
- `@SkipIf { when: appOs() == "windows", reason: ".." }`.
- A record of your own with `impl TestMark` is a mark too.

## Benchmarks {#benchmarks}

```vyrn
fn sumTo(n: Int64) -> Int64 {
    let mut sum = 0
    for i in 0..n {
        sum += i
    }
    return sum
}

bench "sum to 1000" {
    blackBox(sumTo(blackBox(1000)))
}
```

- `vyrn bench` measures each block many times as a native program. It reports the minimum, the median and the mean.
- `--check` runs each block once.
- `blackBox(x)` hides a value from the optimizer, which could otherwise remove the work.
