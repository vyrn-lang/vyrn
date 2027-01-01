---
title: "Waiting and tasks"
description: "Wait with `await`, start calls with `fork`, and join, race, time out or limit tasks."
group: "Programs"
order: 7
---

## await and fork {#await}

`await` stands before a call that waits. `fork` starts such a call as a task, and the caller continues in the meantime.

[tasks](../../guide/tasks.vyrn)

1. `await sleep` Another task can run during the wait.
2. `fork fetchPart("user"` Starts a task. It runs until its first wait, and then `main` continues.
3. `await join(user)` Waits for the task and returns its result.
4. `both(` Waits for two tasks.
5. `timeout(Duration.millis(5)` Cancels the task after 5 ms and returns `None`.

[The two calls take 20 ms together, not 25](../../pictures.von#two-tasks)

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

- A function that waits has no `async` marker in its signature. `await` at a call that cannot wait is an error.
- All tasks run on one thread, and the code between two waits is not interrupted. For work on several cores, see [Work on every CPU](/guide/threads.html).

## Who owns a task {#ownership}

The arguments of `fork` move into the task, and the caller owns the `Task` value:

| Action | The task |
| --- | --- |
| `await join(t)` | ends, and its result is returned |
| `cancel(t)` | stops at its current wait |
| dropping `t` | runs to its end, and the result is discarded |
| `main` returns | the program waits for it |

## Many tasks {#many}

An array holds tasks that all run at once, and a `Group` limits how many do:

[groups](../../guide/groups.vyrn)

1. `joinAll(all)` Waits for all of them. The results have the order of the array.
2. `Group.atMost(2)` At most two tasks at a time.
3. `g.room()` Waits until fewer than two are running.

```console
$ vyrn run site/guide/groups.vyrn
300 bytes
100 bytes
200 bytes
1300 bytes in all
```

[std/task](/docs/std/task.html) has more ways to wait:

| Function | Use |
| --- | --- |
| `race` | wait for the first of two tasks, and cancel the other |
| `g.cancel()` | stop all tasks of a group |
| `joinOr` | clean up when the function that waits is cancelled itself |
