# std/task/permits

Permits: a limit on how many tasks do one thing at the same time, such as
calls to a slow service or connections to a database.

```vyrn
import { Permits, permits } from "std/task/permits"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"

let calls: Permits = permits(4)

fn ask(n: Int64) -> Int64 {
    let held = await calls.take()
    await sleep(Duration.millis(10))
    return n * 2
}

fn main() -> Int64 {
    return if await ask(1) == 2 { 0 } else { 1 }
}
```

## Permits

```vyrn
type Permits = { gate: Int64 }
```

A number of permits that tasks share. It is a plain value, so module state
and a forked task may hold it.

## Permit

```vyrn
type Permit = { gate: Int64, number: Int64, undo: Undo }
```

One permit, or a place in the queue for it: `number` is the place's, and 0 for a permit that
was free. Its release gives the permit back or leaves the queue, and so does a trap of the
task that took it. So a task that is cancelled or traps while a permit is handed to it loses none.

## permits

```vyrn
fn permits(n: Int64 where value >= 1) -> Permits
```

`n` permits.

## Permits.take

```vyrn
fn Permits.take(self: Permits) -> Permit
```

Waits for a permit. The tasks that wait get one in the order they asked.
