---
title: "Waiting and tasks"
description: "Wait with `await`, start calls with `fork`, and join, race, time out or limit tasks."
group: "Programs"
order: 7
---

## await and fork {#await}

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

`sleep` and `fetch` wait, and so does every function that calls them. `await` is required at a call to such a function, and is an error at any other call. The function's own signature has no `async` marker.

`fork fetchPart("user", 20)` starts the call as a task and returns a `Task<String>`. The task runs until it first waits, and then the caller continues. `join` waits for the result. In the output, "settings" ends first, because both tasks wait at the same time.

`timeout` cancels a task that is still waiting after the given number of milliseconds and returns `None`. `end report` was therefore not printed.

All tasks run on one thread. Another task can run at an `await` or a `fork`, and the code between them is not interrupted. For work on several cores, see [Work on every CPU](/guide/threads.html).

## Who owns a task {#ownership}

The arguments of `fork` are moved into the task. When a `Task` value is dropped, its result is discarded, and the task runs to its end. `cancel(t)` stops it at its current wait. `main` exits after all tasks have ended.

## Many tasks {#many}

[groups](../../guide/groups.vyrn)

```console
$ vyrn run site/guide/groups.vyrn
300 bytes
100 bytes
200 bytes
1300 bytes in all
```

`joinAll` waits for all tasks of an array. The results are in the order of the array. A `Group` limits how many tasks run at a time: `room(g)` waits until fewer than two are running.

[std/task](/docs/std/task.html) also has `race`, `cancelGroup`, and `joinOr` for a task that has to clean up after it is cancelled.
