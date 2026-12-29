---
title: "Tests and benchmarks"
description: "Write a test beside the code, run one or all, and time a function."
group: "Commands"
order: 2
---

## Write a test {#tests}

[tests](../../guide/tests.vyrn)

```
$ vyrn test site/guide/tests.vyrn
test "clamp holds the bounds" ... ok
test "clamp leaves a value inside them alone" ... ok

2 passed, 0 failed
```

`assertEq` prints both sides when they differ. A test is not part of the program you ship: `vyrn run` and `vyrn build` leave it out.

## Run some or all {#run}

- `vyrn test file.vyrn --name bounds` runs the tests with that word in their name.
- `vyrn test` in a project runs every file that has a test.

- `vyrn test --bail 1` stops at the first failure, and `--shuffle` runs the tests in another order each time.
- `vyrn test --reporter junit=out.xml` writes a report for CI. `json`, `github` and `lcov` are others.

The files run in parallel, one on each core. A failed test makes the command exit with 1, so CI needs nothing more.

## Skip, retry and set up {#marks}

A mark goes in front of a test. Import it from [`std/test`](/api/std/test.html).

```vyrn
@BeforeEach
test "an empty cart" {
    cart = []
}

@Skip { reason: "waits for the new API" }
test "a refund" { .. }

@Retry { times: 2 }
test "it reaches the server" { .. }
```

`@BeforeAll`, `@AfterEach` and `@AfterAll` are hooks too. `@Only`, `@Todo`, `@Timeout`, `@Fails` and `@Repeat` mark a test.

## Replace a function {#mocks}

`mock(sendMail, (to, text) -> Ok(1))` replaces `sendMail` for every caller until the test ends. It works on your functions, std's and methods. `calls(sendMail)` lists the arguments of each call.

## Compare with a saved text {#snapshots}

`assertSnapshot("cart.html", page)` saves the text in a file beside the test on the first run, and compares with it later. `vyrn test --update` accepts the changes.

## Test a page {#screen}

[`std/screen`](/api/std/screen.html) shows a view with no browser:

```vyrn
showView(() -> taskList())
typeInto("input[name=title]", "Milk")
clickOn("button.add")
assertEq(textOf("li"), "Milk")
```

## See what the tests miss {#coverage}

`vyrn test --coverage` prints the percent of lines the tests ran in each file, and the lines they missed. `--min-coverage 80` fails a run below 80%.

## Code that waits {#time}

In a test the clock jumps to the next timer. A test of a one-hour timeout ends at once, and the order of events is the same in every run.

A server needs no network in a test: [call `handle`](/web/server.html#hello) with a request.

## Test a rule for all values {#laws}

A test tries a few values. A [theorem](/guide/theorems.html) covers all of them, and a [law](/guide/laws.html) states what every implementation of a protocol must do.

## Time a function {#bench}

[benches](../../guide/benches.vyrn)

`vyrn bench file.vyrn` runs the native build many times and prints the fastest, middle and average time:

```
bench "hash to 1000"   min 4.03 µs   median 4.06 µs   mean 4.08 µs
```

`blackBox` keeps the compiler from working the answer out in advance, or from dropping work whose answer nobody uses.

## Benchmarks in CI {#compare}

- `--check` runs each once and times nothing.
- `--json` prints the numbers. Save them and pass them later with `--compare old.json`, which fails when one is more than half as slow again. `--threshold 1.2` is stricter.

To find out why something is slow, use the [profiler](/guide/profiling.html).
