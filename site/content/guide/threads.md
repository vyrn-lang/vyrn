---
title: "Work on every CPU"
description: "Spread a slow, pure function over the CPU's threads. The output is the same as with one thread."
group: "Speed"
order: 2
---

## Map over threads {#map}

`parMap` calls a function for each element, on several threads, and returns the answers in order. `parReduce` folds them.

[threads](../../guide/threads.vyrn)

```console
$ vyrn run site/guide/threads.vyrn
primes below 100000: 9592
```

`parFilter` keeps some elements, `parRuns` calls your function with a whole slice at a time, and `par(a, b)` makes two calls at once. All are in [std/par](/docs/std/par.html).

## What a job may do {#pure}

A job computes and returns. It may not print, read a file or change module state, and the compiler refuses one that does, naming the call that is at fault. So no lock is needed, and two runs give the same answer.

If a job traps, the program reports the same trap as on one thread: the first in the order of the elements.

## When it helps {#cost}

Threads share no memory. What a job reads is copied to its thread and its answer is copied back, so a job must cost more than the copy. Adding up an array is faster in a plain loop. Give each job a large piece, such as a thousand numbers.

`workers()` says how many threads there are. `VYRN_WORKERS=4` sets the number. In a browser there is one thread, and the program runs on it.

Threads are for computing. To wait for several timers or requests at once, use [tasks](/guide/tasks.html).
