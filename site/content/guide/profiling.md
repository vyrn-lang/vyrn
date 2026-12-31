---
title: "Find what is slow"
description: "Find the functions and lines where a program spends its work, and compare two runs."
group: "Speed"
order: 1
---

## Measure a run {#run}

This program counts the different words of a text with a list it searches again for each word:

[slowwords](../../guide/slowwords.vyrn)

1. `seen.includes(w)` Compares the word with each one in the list.

`--profile` prints a report after the output of the program:

```console
$ vyrn run --profile site/guide/slowwords.vyrn
...
 operations   self  with callees              calls  blocks    bytes  function
148,680,140  44.6%   148,680,140   44.6%  2,250,000       0        0  runtime$commonBytes
122,544,212  36.7%   271,224,352   81.3%  2,250,000       0        0  runtime$strCmp
 58,542,000  17.6%   329,766,352   98.9%      3,000       0        0  Array.includes
...
```

| Column | Meaning |
| --- | --- |
| `self` | the work inside the function |
| `with callees` | the same, plus the functions it calls |
| `calls` | how often it was called |

3,000 calls of `includes` compare 2,250,000 pairs of words, 99% of the work. With a `Map` in place of the array, each word is found in one lookup.

The numbers are counts of executed operations and are the same in each run with the same input. A difference of a few percent between two versions is real.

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

Start the server with the profiler and send it requests:

```sh
vyrn serve --profile=time app.vyrn
```

Then read the profile in a second terminal:

```sh
vyrn profile app.vyrn
```

For tests, use `vyrn test --profile`.

## Without running {#cost}

`vyrn why --cost app.vyrn` lists the lines that can be slow:

- lines that allocate, copy or grow an array
- lines with a run-time check, and the rule that would remove it

After a profiled run, the list includes the bytes each line allocated.

To measure the time of one function, write a [benchmark](/tooling/testing.html#bench).
