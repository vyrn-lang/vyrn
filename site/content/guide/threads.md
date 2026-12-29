---
title: "Work on every CPU"
description: "Run a function for each element of an array on all CPU threads."
group: "Speed"
order: 2
---

## Map over threads {#map}

[threads](../../guide/threads.vyrn)

```console
$ vyrn run site/guide/threads.vyrn
primes below 100000: 9592
```

`parMap` calls `primesFrom` once for each start, on several threads, and returns the counts in the order of `starts`. `parReduce` adds them up.

[std/par](/docs/std/par.html) also has `parFilter`, `parRuns`, which passes a whole slice to each call, and `par(a, b)` for two different calls.

## What a job may do {#pure}

The function passed to `parMap` can compute, allocate and trap. A function that prints, reads a file or changes module state is a compile error, and the message names the call. The results do not depend on the number of threads.

If several jobs trap, the program ends with the trap of the first one in the order of the elements.

## When it helps {#cost}

The arguments of a job are copied to its thread, and the result is copied back. A job has to take longer than that copy to be worth a thread. In the example, each job tests a thousand numbers. Adding up an array takes less time in a plain loop.

`workers()` returns the number of threads, and the environment variable `VYRN_WORKERS` sets it. In a browser it is 1, and the jobs run one after another.
