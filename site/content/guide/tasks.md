---
title: "Waiting and tasks"
description: "`await` waits, `fork` starts a call in a task of its own, and `std/task` joins tasks, races them, and limits how many run at once."
group: "Programs"
order: 7
---

## await and fork {#await}

A function waits when it calls `sleep`, `fetch`, or another function that waits. The compiler infers this, so no signature says `async`. `await` marks every call that waits.

`fork f(x)` starts the call in a task and gives you a `Task<T>`. The task runs to its first wait, then the caller goes on. `join` waits for the task and returns its result.

[tasks](../../guide/tasks.vyrn)

```console
$ vyrn run site/guide/tasks.vyrn
start user
start settings
end settings
settings after 5 ms
end user
user after 20 ms
start posts
start likes
end likes
end posts
posts after 10 ms, likes after 5 ms
start report
gave up on the report
```

`end report` is missing from the output. `timeout` cancelled that task while it waited, and its values were released.

A call that waits needs `await` or `fork`, and `await` on a call that does not wait is an error. Other code can therefore run only at one of these two words.

## Who owns a task {#ownership}

A `Task<T>` is an owned value, and so are the arguments you fork with: they move into the task. Dropping the handle gives up the result, and the task still runs to its end. Only `cancel(t)` ends a task early.

`main` exits after every task has ended.

## Many tasks {#many}

`joinAll` waits for an array of tasks and returns the results in the order you forked them, whichever finished first. A `Group` adds a limit: `await room(g)` waits until a place is free.

[groups](../../guide/groups.vyrn)

```console
$ vyrn run site/guide/groups.vyrn
300 bytes
100 bytes
200 bytes
1300 bytes in all
```

[std/task](/docs/std/task.html) has the rest: `race`, `cancelGroup`, and `joinOr` for a task that must clean up when it is cancelled.
