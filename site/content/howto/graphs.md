---
title: "Graphs and linked data"
description: "Find the shortest path in a graph, and store values that refer to each other."
group: "Text and data"
order: 4
---

## The shortest way {#shortest}

The search visits places in the order of their distance from the start. The first way it finds is the one with the fewest steps.

[howgraph](../../guide/howgraph.vyrn)

1. `let mut cameFrom` From where each place was reached first.
2. `let mut queue` The places to visit, in order.
3. `let here = queue[next].copy()` The next place in the queue.
4. `if !cameFrom.has(there)` A place that was reached before is not added again.
5. `at = match cameFrom[at]` `path` goes back from the goal, one step at a time.

Roads of different lengths need another algorithm.

## Values that point at each other {#slots}

A value has one owner, and two records cannot contain each other. A `Slots` owns all records of a structure, and the records refer to each other by handle:

[howlinked](../../guide/howlinked.vyrn)

1. `after: Option<Handle<Job>>` A handle takes the place of the record.
2. `let fetch = jobs.insert(` `insert` returns the handle.
3. `jobs.get(before)` `get` looks a handle up.
4. `jobs.alive(fetch)` The handle of a removed record stays invalid, even if a new record uses its slot.

[linkedlist](https://github.com/vyrn-lang/vyrn/blob/main/examples/linkedlist.vyrn) and [tree](https://github.com/vyrn-lang/vyrn/blob/main/examples/tree.vyrn) build a list and a tree this way.
