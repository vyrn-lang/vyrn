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
| `vyrn test --bail 1` | the tests up to the first failure |
| `vyrn test --shuffle` | the tests of each file in a random order |

Files run in parallel, one on each core. `--reporter junit=out.xml` writes a report for CI.

The exit code is 1 if a test fails.

## Skip, retry and set up {#marks}

A mark goes in front of a test. Import it from [`std/test`](/docs/std/test.html).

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

- Other hooks: `@BeforeAll`, `@AfterEach` and `@AfterAll`.
- Other marks: `@Only`, `@Todo`, `@Timeout`, `@Fails`, `@Repeat` and `@Cases`.

## Ask for values {#values}

A test can ask for values instead of listing them. `anyValue<T>()` of [`std/test/values`](/docs/std/test/values.html) makes a value of that type, and the value follows the type's rules.

```vyrn
type Order = { id: Int64 where value > 0, tags: Array<String> }

test "no order has a tag" {
    let order = anyValue<Order>()
    assertEq(order.tags.length, 0)
}
```

`vyrn test` runs this test 100 times with different values. If a run fails, it prints the smallest values that still fail:

```text
test "no order has a tag" ... FAILED: assertion failed at line 9: 1 != 0
    line 8: order = Order { id: 1, tags: [""] }
```

- Many values are ones that code forgets: the largest and the smallest number, two numbers whose sum is too large, `NaN`, an empty or a long text, and the numbers your code compares with.
- The values are the same each time you run the tests. `--seed 7` chooses others.
- `anyBetween(1, 6)` makes a number in a range, and `anyOf(["a", "b"])` takes one of a list.
- `assume(from < to)` leaves a run out if its values do not fit the test.
- `@Cases { count: 1000 }` changes the number of runs.

## Test a sequence of calls {#steps}

Ask for an array of steps. Each step calls your code and a simple model, and the test compares them:

```vyrn
type Add = { n: Int64 }
type Take = {}
type Step = Add | Take

test "a queue gives back what it got, in order" {
    let mut queue = Queue { items: [], from: 0 }
    let mut model = Deque<Int64>.of([])
    for step in anyValue<Array<Step>>() {
        match step {
            Add { n } => {
                add(queue, n)
                model.pushBack(n)
            }
            Take => {
                assertEq(take(queue), model.popFront())
            }
        }
    }
}
```

If the two differ, `vyrn test` prints the shortest list of steps that still fails.

## Search for failures {#fuzz}

`vyrn test --fuzz 60` spends 60 seconds on each test that asks for values. It changes the values that reached new lines of your code, so it gets past checks that random values fail.

It also sees what your code compares. If a fault needs `code == checksum(text)`, it tries the right `code`.

It saves what it finds in `cases/` beside the test file. Commit that file: `vyrn test` runs the saved cases first, so a fixed bug stays fixed.

## Replace a function {#mocks}

`mock(sendMail, (to, text) -> Ok(1))` replaces `sendMail` for every caller until the test ends.

The function can be yours or one of std, or a method. `calls(sendMail)` lists the arguments of each call.

## Compare with a saved text {#snapshots}

`assertSnapshot("cart.html", page)` saves the text in a file beside the test on the first run, and compares with it later. `vyrn test --update` accepts the changes.

## Test a page {#screen}

[`std/test/views`](/docs/std/test/views.html) shows a view with no browser:

```vyrn
showView(() -> taskList())
typeInto("input[name=title]", "Milk")
clickOn("button.add")
assertEq(textOf("li"), "Milk")
```

## See what the tests miss {#coverage}

`vyrn test --coverage` prints the percent of lines the tests ran in each file, and the lines they missed. `--min-coverage 80` fails a run below 80%.

## Code that waits {#time}

In a test, `sleep` does not take real time. When all tasks wait, the clock moves to the next timer. A test of a one-hour timeout ends immediately, and events happen in the same order in each run.

To test a server, call its `handle` with a `Request`, as the [guest book](/howto/guestbook.html#server) does.

## Test a rule for all values {#laws}

A test covers the values it lists or asks for. To cover all values, state a [theorem](/guide/theorems.html). To require a property from all implementations of a protocol, put a [law](/guide/laws.html) into the protocol.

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
