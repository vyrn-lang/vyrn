---
title: "Tests and benchmarks"
description: "Write tests next to the code, control time in tests, and measure functions with benchmarks."
group: "Commands"
order: 2
---

## Write a test {#tests}

[tests](../../guide/tests.vyrn)

```console
$ vyrn test site/guide/tests.vyrn
test "clamp holds the bounds" ... ok
test "clamp leaves a value inside them alone" ... ok

2 passed, 0 failed
```

A failed `assertEq` prints both values. `vyrn run` and `vyrn build` leave tests out of the program.

## Run some or all {#run}

`vyrn test file.vyrn --name bounds` runs the tests with `bounds` in their name. In a project, `vyrn test` without a file runs the tests of all files. The exit code is 1 if a test fails.

## Code that waits {#time}

In a test, `sleep` does not take real time. When all tasks wait, the clock moves to the next timer. A test of a one-hour timeout ends immediately, and events happen in the same order in each run.

To test a server, call its `handle` with a `Request`, as the [guest book](/howto/guestbook.html#server) does.

## Test a rule for all values {#laws}

A test covers the values you list. To cover all values, state a [theorem](/guide/theorems.html). To require a property from all implementations of a protocol, put a [law](/guide/laws.html) into the protocol.

## Time a function {#bench}

[benches](../../guide/benches.vyrn)

`vyrn bench file.vyrn` compiles the program natively, runs each `bench` block many times and prints the time of one run:

```text
bench "hash to 1000"   min 4.03 µs   median 4.06 µs   mean 4.08 µs
```

`blackBox` hides a value from the optimizer. Without the inner one, the result for the constant 1000 could be computed at compile time. Without the outer one, a call whose result is not used could be removed.

## Benchmarks in CI {#compare}

- `--check` runs each block once, to test that it works.
- `--json` prints the times as JSON.
- `--compare old.json` fails if a block takes more than 1.5 times as long as in the saved file. `--threshold 1.2` sets a different limit.

To find out why a function is slow, use the [profiler](/guide/profiling.html).
