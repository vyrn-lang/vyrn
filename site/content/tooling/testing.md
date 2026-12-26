---
title: "Tests and benchmarks"
description: "Write a test beside the code, run one or all, and time a function."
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

`assertEq` prints both sides when they differ. A test is not part of the program you ship: `vyrn run` and `vyrn build` leave it out.

## Run some or all {#run}

- `vyrn test file.vyrn --name bounds` runs the tests with that word in their name.
- `vyrn test` in a project runs every file that has a test.

A failed test makes the command exit with 1, so CI needs nothing more.

## Code that waits {#time}

In a test the clock jumps to the next timer. A test of a one-hour timeout ends at once, and the order of events is the same in every run.

A server needs no network in a test: [call `handle`](/web/server.html#hello) with a request.

## Test a rule for all values {#laws}

A test tries a few values. A [theorem](/guide/theorems.html) covers all of them, and a [law](/guide/laws.html) states what every implementation of a protocol must do.

## Time a function {#bench}

[benches](../../guide/benches.vyrn)

`vyrn bench file.vyrn` runs the native build many times and prints the fastest, middle and average time:

```console
bench "hash to 1000"   min 4.03 µs   median 4.06 µs   mean 4.08 µs
```

`blackBox` keeps the compiler from working the answer out in advance, and from removing a calculation if its result is not used.

## Benchmarks in CI {#compare}

- `--check` runs each once and times nothing.
- `--json` prints the numbers. Save them and pass them later with `--compare old.json`, which fails if one takes more than 1.5 times as long. `--threshold 1.2` is stricter.

To find out why something is slow, use the [profiler](/guide/profiling.html).
