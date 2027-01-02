---
title: "Tasks"
description: "Rules of await, fork, join, cancel, race and groups in Vyrn, and what other tasks may do during a wait."
group: "At the same time"
order: 1
---

## Wait {#await}

```vyrn
import { sleep } from "std/task"
import { Duration } from "std/time/duration"

fn pause(ms: Int64) -> Int64 {
    await sleep(Duration.millis(ms))
    return ms
}

fn twice(ms: Int64) -> Int64 {
    return await pause(ms) + await pause(ms)
}
```

- A function that reaches a wait of the system waits itself. Nothing declares it.
- `await` stands before each call that waits. Without it, or before a call that never waits, the program is refused.
- A call through a function value, a type parameter's method or an `any P` takes `await` if one of the possible functions waits. If the actual one does not, the call simply returns.
- `await f(x)?` means `(await f(x))?`.
- A `gen fn`, a `where` and the first value of module state cannot wait.
- `await` and `fork` are no reserved words: `let await = 1` is a name.

The hover in an editor and `vyrn why --cost` say whether a function waits.

## What may change during a wait {#state}

Other tasks run while one waits. After an `await`:

- each `let mut` of a module may have changed. What was known about it no longer holds, and a borrow of it has ended.
- a `let` without `mut` is as before.

State that is lent to a call is refused if the callee reads it after its first wait, or takes it as `modify`.

## Waits of the standard library {#waits}

| Call | Module | Waits for |
| --- | --- | --- |
| `sleep(time)` | `std/task` | a time, counted from the previous wake of the task, so that a loop keeps its rate |
| `fetch(req)`, `fetchText(url)` | `std/fetch` | an HTTP response |
| `c.read(n)`, `c.write(bytes)`, `l.accept()` | `std/sockets` | a connection |
| `connectWebSocket(url, headers)` | `std/web/websocket-client` | a handshake |
| `runCommand(c)` | `std/process` | the end of another program |
| `stopSignal()` | `std/process` | Ctrl+C or a request to end |

## Start a task {#fork}

```vyrn
import { cancel, join, sleep } from "std/task"
import { Duration } from "std/time/duration"

fn pause(ms: Int64) -> Int64 {
    await sleep(Duration.millis(ms))
    return ms
}

fn main() -> Int64 {
    let slow = fork pause(30)
    let fast = fork pause(10)
    let ms = await join(fast)
    cancel(slow)
    return ms
}
```

`fork f(x)` runs the call up to its first wait, then the caller goes on. It gives a `Task<T>`.

| On a task | Effect |
| --- | --- |
| `await join(t)` | waits for the result |
| `cancel(t)` | ends it where it waits, and releases what it holds |
| `drop t`, the end of its scope | gives up the result. The task runs on. |
| `await joinOr(t)` | `Done(result)`. If the caller is cancelled during the wait, `Cancelled(t)`, and the caller decides about `t`. |

- The task owns its arguments, as with `consume`. A `modify` argument is refused.
- Refused too: a call that does not wait, a call through a function value or with one as an argument, a `fork` in a `region`, and a result that holds a stream or a task.
- A `Task` cannot be copied or stored in module state.

## Several at once {#several}

| Call | Result |
| --- | --- |
| `both(a, b)` | `Both` with `first` and `second` |
| `race(a, b)` | `First(x)` or `Second(y)`. The other task is cancelled. |
| `timeout(limit, t)` | `Some(result)`, or `None` after the time. `t` is then cancelled. |
| `joinAll(tasks)` | the results of an array of tasks, in its order |

```vyrn
import { joinAll, sleep } from "std/task"
import { Duration } from "std/time/duration"

fn load(id: Int64) -> String {
    await sleep(Duration.millis(5))
    return "page \{id}"
}

fn loadAll(ids: Array<Int64>) -> Array<String> {
    let mut tasks: Array<Task<String>> = []
    for id in ids {
        tasks.push(fork load(id))
    }
    return await joinAll(tasks)
}
```

- A `Group` limits how many run together: with `Group.atMost(4)`, `await g.room()` waits for a free place, and `g.add(fork f(x))` uses it.
- `await g.join()` waits for the rest, and `g.cancel()` ends them.

## When a task ends early {#cancelled}

- A cancelled task releases what each of its functions holds, as a `return` would.
- A caller that waits for a cancelled task is cancelled too. A cancelled `main` ends with the code 1.
- If a caller is cancelled in `both`, `race`, `timeout`, `joinAll` or `room`, their tasks are cancelled as well.
- A failed check ends the whole program. In a server, in `vyrn dev` and in `vyrn test` it ends only its task.
- The program ends after `main` and all tasks have ended.

Tasks go on in the order in which their waits end. The same order gives the same output on every system.
