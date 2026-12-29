---
title: "Find what is slow"
description: "Find the functions and lines where a program spends its work, and compare two runs."
group: "Speed"
order: 1
---

## Measure a run {#run}

This program counts the different words of a text with a list it searches again for each word:

[slowwords](../../guide/slowwords.vyrn)

`--profile` prints a report after the output of the program:

```console
$ vyrn run --profile site/guide/slowwords.vyrn
...
 operations   self  with callees             calls  blocks    bytes  function
208,081,856  76.7%   208,081,856  76.7%  2,250,000       0        0  runtime$strCmp
 58,542,000  21.6%   266,623,856  98.3%      3,000       0        0  Array.includes
...
```

`self` is the work inside the function, and `with callees` includes the functions it calls. `includes` and the string comparisons it makes are 98% of the work: 3,000 calls compare 2,250,000 pairs of words. With a `Map` in place of the array, each word is found in one lookup.

The numbers are counts of executed operations. They are the same in each run with the same input, and a difference of a few percent between two versions is real. The report continues with the lines that allocate and the tree of calls.

## Measure time {#time}

`--profile=time` samples the running function once per millisecond. Operation counts do not include time spent waiting for a file or the network, and samples do.

## Ask about the last run {#ask}

The last profile is saved. `vyrn profile` reads it without running the program again:

| Command | Output |
| --- | --- |
| `vyrn profile app.vyrn --function different` | the callers, callees and lines of one function |
| `--by bytes` | the functions sorted by allocated memory |
| `--rows 30` | more rows |
| `--compare before.json` | the changes since a saved profile |
| `--json` | all data, for a script or an AI agent |
| `-o app.cpuprofile` | a flame graph for VS Code or Chrome |

## Profile a server {#server}

Start the server with `vyrn serve --profile=time app.vyrn`, send it requests, and run `vyrn profile app.vyrn` in a second terminal. For tests, use `vyrn test --profile`.

## Without running {#cost}

`vyrn why --cost app.vyrn` lists the lines that allocate, copy, grow an array or contain a run-time check, and names the rule that would remove each check. After a profiled run, the list includes the bytes each line allocated.

To measure the time of one function, write a [benchmark](/tooling/testing.html#bench).
