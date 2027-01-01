---
title: "Work on every CPU"
description: "Run a function for each element on all CPU threads, or change an array in place with `parallel`."
group: "Speed"
order: 2
---

## Map over threads {#map}

[threads](../../guide/threads.vyrn)

1. `fn primesFrom` Counts the primes among a thousand numbers.
2. `starts.push` One element for each job.
3. `parallelMap(starts, primesFrom)` Calls the function for each element, on several threads. The results have the order of `starts`.
4. `parallelReduce(` Adds them up.

[The elements are divided between the threads](../../pictures.von#par-map)

```console
$ vyrn run site/guide/threads.vyrn
primes below 100000: 9592
```

[std/parallel](/docs/std/parallel.html) has three more forms:

| Function | Use |
| --- | --- |
| `parallelFilter` | keep some of the elements |
| `parallelRuns` | pass a whole slice to each call |
| `parallelBoth(a, b)` | two different calls |

## Change an array in place {#parallel}

`parallel` is a `for` loop whose turns run on several threads. The array is not copied:

[lanes](../../guide/lanes.vyrn)

1. `Cpu.threads()` All threads of the CPU.
2. `parallel i in` One turn for each place of the array.
3. `place[i] +=` Each turn changes its own element only.

The result is the same as with `for`. A loop that is too short to gain from threads stays on one.

If a turn allocates memory, for example for a `String`, its elements are copied to the thread and back.

## Count and add up {#totals}

Turns can add to the same number:

[tally](../../guide/tally.vyrn)

1. `counts[rolls[i]] += 1` Each thread counts for itself, and the counts are added up after the loop.

This works for integers. The sum of `Float64` values depends on their order, and is refused.

## What a loop may not do {#conflict}

Here each turn reads the element that the next turn writes:

```console
$ vyrn check site/refused/overlap.vyrn
site/refused/overlap.vyrn:5:0: two turns of this loop may meet at one element: a turn has `xs[i]` to itself, and this index may be outside it: it needs the value of line 5 <= i, and the compiler cannot show that here
  fix: index by the loop's variable, read from an array the loop does not write, or only add to its elements
```

`break` and `return` out of the loop are also refused.

| | Use |
| --- | --- |
| `parallelMap` | make a new array, with any element type |
| `parallel` | change large arrays of numbers in place |

The same loop can run on a [GPU](/guide/gpu.html).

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
