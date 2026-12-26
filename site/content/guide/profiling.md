---
title: "Find what is slow"
description: "Run a program with the profiler, read which function and line cost the most, and compare two runs."
group: "Speed"
order: 1
---

## Measure a run {#run}

This program counts the different words of a text, and it is slower than it should be.

[slowwords](../../guide/slowwords.vyrn)

Run it with `--profile`. The program runs as usual, and a report follows. This is the start of it:

```console
$ vyrn run --profile site/guide/slowwords.vyrn
...
 operations   self  with callees             calls  blocks    bytes  function
208,081,856  76.7%   208,081,856  76.7%  2,250,000       0        0  runtime$strCmp
 58,542,000  21.6%   266,623,856  98.3%      3,000       0        0  Array.includes
...
```

`self` is the function's own work, and `with callees` adds what it called. Here 98% of the work is in `includes`, which compares each word with every word seen before it. A `Map` finds a word in one step: `seen[w] = true` in place of the search.

These are counts, not times. They are the same in every run with the same input, so a small change shows. Below this table the report lists the lines that allocate, and the tree of calls.

## Measure time {#time}

`--profile=time` takes a sample each millisecond instead. Use it when the program waits for files or the network, because a count does not see that.

## Ask about the last run {#ask}

`vyrn profile` answers from the saved run, without running again:

- `vyrn profile app.vyrn --function different` shows one function: who calls it, what it calls, and its lines.
- `--by bytes` sorts by memory. `--rows 30` shows more.
- `--json` prints all of it, for a script or an AI agent. `--compare before.json` says what changed since.
- `-o app.cpuprofile` writes a flame graph that VS Code and Chrome open.

## Profile a server {#server}

`vyrn serve --profile=time app.vyrn` measures while it answers. Ask with `vyrn profile app.vyrn` in another terminal. `vyrn test --profile` measures each test.

## Without running {#cost}

`vyrn why --cost app.vyrn` reads the code and lists the lines that allocate, copy, grow an array or keep a run-time check, and says what would remove the check. After a profiled run each line also shows how much it allocated.

To time one function, write a [bench block](/tooling/testing.html#bench).
