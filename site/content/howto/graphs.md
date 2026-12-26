---
title: "Graphs and linked data"
description: "Find the shortest way through a graph, and keep values that refer to each other."
group: "Text and data"
order: 4
---

## The shortest way {#shortest}

A map from each name to its neighbours is a graph. The queue is an array and the place reached in it.

[howgraph](../../guide/howgraph.vyrn)

## Values that point at each other {#slots}

A value has one owner, so two records cannot hold each other. Put them in a `Slots`, and let each hold a handle to the other.

[howlinked](../../guide/howlinked.vyrn)

If the value was removed, its handle returns `None`, even after another value took its place. The programs [linkedlist](https://github.com/vyrn-lang/vyrn/blob/main/examples/linkedlist.vyrn) and [tree](https://github.com/vyrn-lang/vyrn/blob/main/examples/tree.vyrn) build a list and a tree this way.
