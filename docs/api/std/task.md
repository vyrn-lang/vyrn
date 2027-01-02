# std/task

Waiting for the host: `sleep`, the host's timer, and the run queue.

A function that reaches a wait waits itself, and each call of it is
marked `await` (language.md, Waiting).

## sleep

```vyrn
fn sleep(time: Duration) -> Unit
```

Waits while the host runs other tasks, until `time` after the
deadline of the wake this task runs in, or after the start of the program
or of the request: the time the task computes before it counts against it.

## Both

```vyrn
type Both<A, B> = { first: A, second: B }
```

The results of the two tasks of a `both`, in argument order.

## First

```vyrn
type First<A> = { value: A }
```

## Second

```vyrn
type Second<B> = { value: B }
```

## Race

```vyrn
type Race<A, B> = First<A> | Second<B>
```

The task of a `race` that returned first, and its result.

## Done

```vyrn
type Done<T> = { value: T }
```

## Cancelled

```vyrn
type Cancelled<T> = { value: Task<T> }
```

## Joined

```vyrn
type Joined<T> = Done<T> | Cancelled<T>
```

What `joinOr` answers: the task's result, or its handle when the caller was
cancelled while it waited.

## join

```vyrn
fn join<T>(t: consume Task<T>) -> T
```

Waits for `t` to end and returns its result. If `t` is cancelled, the
caller is cancelled where it waits.

## joinOr

```vyrn
fn joinOr<T>(t: consume Task<T>) -> Joined<T>
```

Waits for `t` as `join` does, but a cancellation of the caller while it
waits here answers `Cancelled(t)`, and the caller runs on: it decides to
cancel, keep or hand on `t`, and returns. Any other wait the caller reaches
after that ends it there. If `t` is cancelled, the caller is cancelled
where it waits.

## settled

```vyrn
fn settled<T>(t: consume Task<T>) -> Option<T>
```

Waits for `t` to end: its result, or `None` when it was cancelled or a trap
ended it. A trap ends one task alone only if the program serves
(`std/web/server`) or a page calls it; elsewhere it ends the program.

## runningTask

```vyrn
fn runningTask() -> Int64
```

The number of the running task, from 1 in start order, 0 outside every
task.

## cancel

```vyrn
fn cancel<T>(t: consume Task<T>) -> Unit
```

Ends `t` where it waits, releasing what it holds, or releases its result
when it returned. Does not wait.

## stopTask

```vyrn
fn stopTask(task: Int64) -> Unit
```

Cancels task `task`, whose number `runningTask` answered there, where it
waits. The running task and one that is starting it with `fork` do not wait:
they go on to their next wait and end there. One that ended is left as it
is. Does not wait.

## Bell

```vyrn
type Bell = { id: Int64 }
```

A bell that tasks wait at until another task rings it. It is a plain value,
so module state and a forked task may hold it; what the bell is about, the
program keeps beside it:

```vyrn
while inbox.length == 0 {
    await news.wait()
}
```

No other task runs between the test and the wait, so no ring is lost there.

## Bell.new

```vyrn
fn Bell.new() -> Bell
```

A bell of its own.

## Bell.wait

```vyrn
fn Bell.wait(self: Bell) -> Unit
```

Waits until the next `ring`.

## Bell.ring

```vyrn
fn Bell.ring(self: Bell) -> Unit
```

Wakes every task that waits at the bell, in the order they came. Does not wait:
they run once the running task waits or ends.

## both

```vyrn
fn both<A, B>(first: consume Task<A>, second: consume Task<B>) -> Both<A, B>
```

Waits for both tasks: their results, in argument order. If one is
cancelled, `both` cancels the other and is cancelled. If the caller is
cancelled while it waits here, `both` cancels both tasks.

## race

```vyrn
fn race<A, B>(first: consume Task<A>, second: consume Task<B>) -> Race<A, B>
```

The first task to return, in argument order once both started, and its
result: `await race(fork f(a), fork sleep(Duration.millis(500)))`. The other is cancelled
where it waits, or released if it returned. If the first to end was
cancelled, `race` is cancelled. If the caller is cancelled while it waits
here, `race` cancels both tasks.

## timeout

```vyrn
fn timeout<T>(limit: Duration, t: consume Task<T>) -> Option<T>
```

`Some` of `t`'s result if it returns within `limit`, else `None`,
and `t` is cancelled where it waits.

## joinAll

```vyrn
fn joinAll<T>(ts: consume Array<Task<T>>) -> Array<T>
```

Waits for every task: the results, in index order. If one is cancelled,
or the caller is cancelled while it waits here, `joinAll` cancels the rest
and is cancelled.

## Group

```vyrn
type Group<T> = { tasks: Array<Task<T>>, ids: Array<Int64>, limit: Int64 }
```

Tasks of one result type, at most `limit` of them running at once, joined
or cancelled together; `ids` holds the run queue ids of those that had not returned
at the last `room`.

## Group.atMost

```vyrn
fn Group.atMost<T>(limit: Int64 where value >= 1) -> Group<T>
```

An empty group whose tasks run at most `limit` at once. A limit below 1
traps at the call, because `room` would wait forever.

## Group.room

```vyrn
fn Group.room<T>(modify self: Group<T>) -> Unit
```

Waits until fewer than the limit of its tasks run: call it before each
`fork` the group will hold. If one was cancelled, or the caller is
cancelled while it waits here, `room` cancels the group's tasks and is
cancelled.

## Group.add

```vyrn
fn Group.add<T>(modify self: Group<T>, t: consume Task<T>) -> Unit
```

Adds `t`.

## Group.join

```vyrn
fn Group.join<T>(consume self: Group<T>) -> Array<T>
```

Waits for every task: the results, in the order they were added.

## Group.cancel

```vyrn
fn Group.cancel<T>(consume self: Group<T>) -> Unit
```

Cancels every task where it waits.
