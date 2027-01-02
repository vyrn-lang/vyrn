# std/test

How `vyrn test` runs a test: marks that skip, retry or time one, and hooks around each.

A mark is an annotation on a `test` block. A test marked with a hook, such as
`@BeforeEach`, is no test of its own: it runs around the others.

```vyrn
import { assert, assertEq } from "std/assert"
import { BeforeEach, Retry, Skip } from "std/test"
import { refund, statusOf } from "./shop"

let mut cart: Array<String> = []

@BeforeEach
test "an empty cart" {
    cart = []
}

@Retry { times: 3 }
test "the server answers" {
    assertEq(statusOf("/health"), 200)
}

@Skip { reason: "waits for the new API" }
test "a refund" {
    assert(refund(7))
}
```

A mark of your own joins in with one member. It may read the machine it runs on:

```vyrn
type NeedsKey = { name: String }

impl TestMark for NeedsKey {
    fn mark(self, plan: modify TestPlan) {
        if isNone(env(self.name)) {
            plan.skip = Some("\{self.name} is not set")
        }
    }
}
```

## BeforeAll

```vyrn
type BeforeAll = {  }
```

Runs once, before the first test. If it fails, no test runs.

## BeforeEach

```vyrn
type BeforeEach = {  }
```

Runs before each test. If it fails, the test fails without running.

## AfterEach

```vyrn
type AfterEach = {  }
```

Runs after each test, whether the test passed or failed.

## AfterAll

```vyrn
type AfterAll = {  }
```

Runs once, after the last test.

## OwnTest

```vyrn
type OwnTest = {  }
```

A test of its own, which a block without a hook's mark is.

## TestPhase

```vyrn
type TestPhase = OwnTest | BeforeAll | BeforeEach | AfterEach | AfterAll
```

When a `test` block runs.

## TestPlan

```vyrn
type TestPlan = { phase: TestPhase, skip: Option<String>, todo: Bool, fails: Bool, only: Bool, attempts: Int64, runs: Int64, cases: Int64, timeout: Option<Duration> }
```

How `vyrn test` runs one `test` block. Each mark on the block changes it.

### `skip: Option<String>`

Why the test does not run.

### `todo: Bool`

Whether the test is still to be written or fixed. It does not run.

### `fails: Bool`

Whether the test must fail to pass.

### `only: Bool`

Whether the file's tests without this mark are left out.

### `attempts: Int64`

How many times to run it at most, until it passes.

### `runs: Int64`

How many times it must pass in a row.

### `cases: Int64`

How many runs with other values it gets, if it asks for values.

### `timeout: Option<Duration>`

The most real time a run may take; `None` sets no limit.

## TestMark

```vyrn
protocol TestMark { fn mark(self, plan: modify TestPlan) -> Unit }
```

A value that changes how the `test` block it marks runs.

## Skip

```vyrn
type Skip = { reason: String }
```

Leaves the test out and prints why.

## SkipIf

```vyrn
type SkipIf = { when: Bool, reason: String }
```

Leaves the test out where `when` holds.

## Todo

```vyrn
type Todo = {  }
```

Lists the test as still to do, without running it.

## Only

```vyrn
type Only = {  }
```

Runs only the tests of the file that carry this mark.

## Fails

```vyrn
type Fails = {  }
```

Passes when the test fails, such as one that shows a known bug, and fails when it
passes.

## Retry

```vyrn
type Retry = { times: Int64 }
```

Runs a failed test up to `times` more times and passes once a run does.

## Repeat

```vyrn
type Repeat = { times: Int64 }
```

Runs the test `times` times and fails if any run fails.

## Cases

```vyrn
type Cases = { count: Int64 }
```

Runs a test that asks for values (`std/test/values`) with `count` different ones,
instead of 100.

## Timeout

```vyrn
type Timeout = { limit: Duration }
```

Fails a run that takes longer than `limit` of real time.

## planning

```vyrn
fn planning() -> Bool
```

Whether a marked block states its plan and returns. The compiler writes the call.

## planWith

```vyrn
fn planWith<T: TestMark>(m: T) -> Unit
```

Applies the mark `m` to the plan. The compiler writes the call for each mark of a block,
in source order.

## planBegin

```vyrn
fn planBegin() -> Unit
```

Makes the next call of a marked block state its plan. `vyrn test` calls it.

## planText

```vyrn
fn planText() -> String
```

The plan the block stated since [`planBegin`](#planbegin), as JSON.

## mock

```vyrn
fn mock<F>(f: F, with: F) -> Unit
```

Runs `with` in place of `f` until the test ends, whoever calls `f`.

```vyrn
import { assertEq } from "std/assert"
import { calls, mock } from "std/test"
import { sendMail, signUp } from "./mail"

test "a new user gets one mail" {
    mock(sendMail, (to, text) -> Ok(1))
    signUp("ann@example.com")
    assertEq(calls(sendMail).length, 1)
    assertEq(calls(sendMail)[0].0, "ann@example.com")
}
```

`f` is a declared function or a method, `Users.find`, of any module, std's too.
`with` is a lambda or a function of `f`'s types that reads its arguments. A second
`mock` of `f` replaces the first. A mock set in a `@BeforeEach` holds for its test,
and one set in a `@BeforeAll` or `@AfterAll` for that hook alone.

`mock` stands for no function that is generic or takes a function, alone or in a
record: mock one that calls it.

## calls

```vyrn
fn calls<F, C>(f: F) -> Array<C>
```

The arguments of each call of `f` since the test began, mocked or not: a value for
a function of one parameter, a tuple for one of more, and `true` for one of none.
