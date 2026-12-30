---
title: "Work on every CPU"
description: "Run a function for each element of an array on all CPU threads."
group: "Speed"
order: 2
---

## Map over threads {#map}

[threads](../../guide/threads.vyrn)

1. `fn primesFrom` Counts the primes among a thousand numbers.
2. `starts.push` One element for each job.
3. `parMap(starts, primesFrom)` Calls the function for each element, on several threads. The results have the order of `starts`.
4. `parReduce(` Adds them up.

[The elements are divided between the threads](../../pictures.von#par-map)

```console
$ vyrn run site/guide/threads.vyrn
primes below 100000: 9592
```

[std/par](/docs/std/par.html) has three more forms:

| Function | Use |
| --- | --- |
| `parFilter` | keep some of the elements |
| `parRuns` | pass a whole slice to each call |
| `par(a, b)` | two different calls |

## What a job may do {#pure}

The compiler checks what a job does:

| A job can | A compile error |
| --- | --- |
| compute | print |
| allocate | read a file |
| trap | change module state |

The message names the call that is not allowed. The results do not depend on the number of threads.

If several jobs trap, the program ends with the trap of the first one in the order of the elements.

## When it helps {#cost}

The arguments of a job are copied to its thread, and the result is copied back. A job has to take longer than that copy to be worth a thread. Adding up an array takes less time in a plain loop.

- `workers()` returns the number of threads.
- The environment variable `VYRN_WORKERS` sets it.
- In a browser it is 1, and the jobs run one after another.
