---
title: "Graphs and linked data"
description: "Find the shortest path through a graph or a maze, put tasks in order, and store values that refer to each other."
group: "Text and data"
order: 4
---

## The shortest path {#shortest}

A `Graph` holds places and the links between them. A link leads both ways:

[howpath](../../guide/howpath.vyrn)

1. `Graph<String>` A place can be of any type that a map takes as a key.
2. `roads.connect("Kyiv", "Lviv"` Adds a link and its cost, and each place that is new.
3. `roads.shortestPath(` The path with the lowest sum of costs, or `None` if no links lead there.

The cost of a link is 1.0 if the call leaves it out. The shortest path is then the one with the fewest links.

`roads.distances("Odesa")` is a map with the cost to each place that can be reached.

`roads.connectedGroups()` and `roads.minimumSpanningTree()` answer questions about the whole graph.

## Search with a condition {#condition}

`nearest` goes to the closest place that meets a condition.

`filterLinks` and `filterPlaces` give a smaller graph, and every search works on it:

[hownearest](../../guide/hownearest.vyrn)

1. `roads.nearest(` The path to the closest city that has a port.
2. `roads.filterLinks(` A graph with the short roads only.
3. `roads.filterPlaces(` A graph without Lviv and its roads.

## What comes first {#order}

The links of a `DirectedGraph` lead one way. `acyclic` checks that no places lead to each other in a circle, and only such a graph has an order:

[howorder](../../guide/howorder.vyrn)

1. `tasks.connect("plan", "walls", 2.0)` Walls come after the plan, which takes 2 days.
2. `tasks.acyclic()` An `AcyclicGraph`, or one circle, such as `a -> b -> a`.
3. `plan.topologicalOrder()` Each place before the places it leads to.
4. `plan.longestPath(` The tasks that decide how long the whole work takes.

## A board or a maze {#board}

`findPath` takes a function in place of a graph. It calls the function for each place it comes to:

[howboard](../../guide/howboard.vyrn)

1. `type Spot` The record is the place.
2. `fn steps(` The free spots beside a spot, each with the cost to go there.
3. `at -> at == goal` The search ends at the first place where this holds.

A fourth argument guesses the cost that is left, here with `abs` of `std/math`. The search then looks in the direction of the goal first:

```vyrn
findPath(start, steps, at -> at == goal, at -> Float64(abs(goal.x - at.x) + abs(goal.y - at.y)))
```

The guess must not be above the true cost. Otherwise the path can be longer than the shortest one.

## Values that point at each other {#slots}

A value has one owner, and two records cannot contain each other. A `Slots` owns all records of a structure, and the records refer to each other by handle:

[howlinked](../../guide/howlinked.vyrn)

1. `after: Option<Handle<Job>>` A handle takes the place of the record.
2. `let fetch = jobs.insert(` `insert` returns the handle.
3. `jobs.get(before)` `get` looks a handle up.
4. `jobs.alive(fetch)` The handle of a removed record stays invalid, even if a new record uses its slot.

[linkedlist](https://github.com/vyrn-lang/vyrn/blob/main/examples/linkedlist.vyrn) and [tree](https://github.com/vyrn-lang/vyrn/blob/main/examples/tree.vyrn) build a list and a tree this way.
