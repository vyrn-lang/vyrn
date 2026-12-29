---
title: "Tests and benchmarks"
description: "Write tests next to the code, control time in tests, and measure functions with benchmarks."
group: "Commands"
order: 2
---

## Write a test {#tests}

[tests](../../guide/tests.vyrn)

1. `test "clamp holds` A test is a block with a name. It stands beside the code it tests.
2. `assertEq(clamp(5, 0, 10), 5)` If the two values differ, the test fails and prints both.

```console
$ vyrn test site/guide/tests.vyrn
test "clamp holds the bounds" ... ok
test "clamp leaves a value inside them alone" ... ok

2 passed, 0 failed
```

Tests are not part of a program that is run or built.

## Run some or all {#run}

| Command | Runs |
| --- | --- |
| `vyrn test file.vyrn` | the tests of one file |
| `vyrn test file.vyrn --name bounds` | the tests with `bounds` in their name |
| `vyrn test` | the tests of all files, in a project |

The exit code is 1 if a test fails.

## Code that waits {#time}

In a test, `sleep` does not take real time. When all tasks wait, the clock moves to the next timer. A test of a one-hour timeout ends immediately, and events happen in the same order in each run.

To test a server, call its `handle` with a `Request`, as the [guest book](/howto/guestbook.html#server) does.

## Test a rule for all values {#laws}

A test covers the values you list. To cover all values, state a [theorem](/guide/theorems.html). To require a property from all implementations of a protocol, put a [law](/guide/laws.html) into the protocol.

## Time a function {#bench}

[benches](../../guide/benches.vyrn)

1. `bench "hash to 1000"` This block is timed.
2. `blackBox(hashTo(blackBox(1000)))` `blackBox` hides a value from the optimizer. Without the inner one, the result could be computed at compile time. Without the outer one, the unused call could be removed.

`vyrn bench` compiles the program natively, runs each block many times and prints the time of one run:

```text
bench "hash to 1000"   min 4.03 µs   median 4.06 µs   mean 4.08 µs
```

## Benchmarks in CI {#compare}

- `--check` runs each block once, to test that it works.
- `--json` prints the times as JSON.
- `--compare old.json` fails if a block takes more than 1.5 times as long as in the saved file. `--threshold 1.2` sets a different limit.

To find out why a function is slow, use the [profiler](/guide/profiling.html).
