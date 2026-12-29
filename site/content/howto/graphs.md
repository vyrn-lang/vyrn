---
title: "Graphs and linked data"
description: "Find the shortest path in a graph, and store values that refer to each other."
group: "Text and data"
order: 4
---

## The shortest way {#shortest}

[howgraph](../../guide/howgraph.vyrn)

`roads` maps each place to its neighbours. The search visits places in the order of their distance from the start. `queue` holds the places to visit, `next` is the position reached in it, and `cameFrom` records from where each place was reached first. `path` follows `cameFrom` back from the goal.

This finds the path with the fewest steps. It does not handle roads of different lengths.

## Values that point at each other {#slots}

A value has one owner, and two records cannot contain each other. A `Slots` owns all records of a structure, and the records refer to each other by handle:

[howlinked](../../guide/howlinked.vyrn)

`insert` returns the handle, and `get` looks it up. After a `remove`, `get` returns `None` for the old handle, also when a new record has been stored in the same slot.

[linkedlist](https://github.com/vyrn-lang/vyrn/blob/main/examples/linkedlist.vyrn) and [tree](https://github.com/vyrn-lang/vyrn/blob/main/examples/tree.vyrn) build a list and a tree this way.
