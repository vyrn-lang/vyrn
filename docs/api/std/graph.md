# std/graph

Graphs: places with links between them, the order they depend on each other, and the shortest
path from one to another.

## Cost

```vyrn
type Cost = Float64 where value >= 0
```

What a link costs to take: a distance, a time, a price. It is 0 or more, and a cost below 0
stops the program.

## DirectedGraph

```vyrn
type DirectedGraph<K: Hashable> = { places: Map<K, Int64>, out: Array<Array<Out>> }
```

Places with links that each lead one way: tasks that wait for others, pages that link to pages.
A place is of any type a `Map` takes as a key.

A place has the number of its turn in `places`, and `out` holds the links of each number.

## AcyclicGraph

```vyrn
type AcyclicGraph<K: Hashable> = { graph: DirectedGraph<K>, order: Array<Int64> }
```

A `DirectedGraph` with no circle, as its `acyclic` makes it: tasks in an order that works.
Nothing can be added to it, so it stays without one.

`order` holds each number before those it leads to.

## Graph

```vyrn
type Graph<K: Hashable> = { both: DirectedGraph<K> }
```

Places with links that lead both ways: roads, cables, friends. A place is of any type a `Map`
takes as a key.

```vyrn
import { Graph, Path } from "std/graph"

fn trip() -> Option<Path<String>> {
    let mut roads: Graph<String> = Graph.new()
    roads.connect("Kyiv", "Lviv", 540.0)
    roads.connect("Kyiv", "Odesa", 475.0)
    roads.connect("Lviv", "Krakow", 330.0)
    return roads.shortestPath("Odesa", "Krakow")  // Odesa, Kyiv, Lviv, Krakow: 1345.0
}
```

`both` holds each link twice, once for each way.

## Link

```vyrn
type Link<K> = { from: K, to: K, cost: Float64 }
```

A link of a graph with its two ends. In a `Graph` either end can be `from`.

## Path

```vyrn
type Path<K> = { places: Array<K>, cost: Float64 }
```

A path from one place to another: every place on it, both ends with it, and the sum of the
costs.

## Cycle

```vyrn
type Cycle<K> = { places: Array<K> }
```

Places that lead to each other in a circle, each to the next and the last to the first.

## Step

```vyrn
type Step<K> = { to: K, cost: Cost }
```

A step from one place to the next, as `findPath` asks for them.

## DirectedGraph.new

```vyrn
fn DirectedGraph.new<K: Hashable>() -> DirectedGraph<K>
```

A graph with no places.

## DirectedGraph.add

```vyrn
fn DirectedGraph.add<K: Hashable>(modify self: DirectedGraph<K>, k: K) -> Unit
```

Adds the place `k` if the graph has none like it. `connect` adds both its ends, so only a
place with no links needs this.

## DirectedGraph.connect

```vyrn
fn DirectedGraph.connect<K: Hashable>(modify self: DirectedGraph<K>, from: K, to: K, cost: Cost = 1) -> Unit
```

Adds a link that leads from `from` to `to`.

## DirectedGraph.neighbors

```vyrn
fn DirectedGraph.neighbors<K: Hashable>(self: DirectedGraph<K>, k: K) -> Array<K>
```

The places that one link leads to from `k`, in the order the links were added.

## DirectedGraph.links

```vyrn
fn DirectedGraph.links<K: Hashable>(self: DirectedGraph<K>) -> Array<Link<K>>
```

Every link, grouped by the place it leads from.

## DirectedGraph.breadthFirst

```vyrn
fn DirectedGraph.breadthFirst<K: Hashable>(self: DirectedGraph<K>, from: K) -> Array<K>
```

Every place that can be reached from `from`: itself, then the places one link away, then
those two links away. It is empty if the graph has no such place.

## DirectedGraph.depthFirst

```vyrn
fn DirectedGraph.depthFirst<K: Hashable>(self: DirectedGraph<K>, from: K) -> Array<K>
```

Every place that can be reached from `from`, where each link is followed to its end before
the next one is tried. It is empty if the graph has no such place.

## DirectedGraph.acyclic

```vyrn
fn DirectedGraph.acyclic<K: Hashable>(consume self: DirectedGraph<K>) -> Result<AcyclicGraph<K>, Cycle<K>>
```

The same graph as a type that has an order, or one circle if places lead to each other in
one.

```vyrn
import { Cycle, DirectedGraph } from "std/graph"

fn steps() -> Result<Array<String>, Cycle<String>> {
    let mut before: DirectedGraph<String> = DirectedGraph.new()
    before.connect("mix", "bake")
    before.connect("heat the oven", "bake")
    before.connect("bake", "eat")
    return Ok(before.acyclic()?.topologicalOrder())  // mix, heat the oven, bake, eat
}
```

## DirectedGraph.stronglyConnectedGroups

```vyrn
fn DirectedGraph.stronglyConnectedGroups<K: Hashable>(self: DirectedGraph<K>) -> Array<Array<K>>
```

The places in groups: two places are in one group if each can be reached from the other. A
group comes before the groups it leads to. This is Tarjan's algorithm.

## DirectedGraph.shortestPath

```vyrn
fn DirectedGraph.shortestPath<K: Hashable>(self: DirectedGraph<K>, from: K, to: K, guess: fn(K) -> Float64 = |_| ..) -> Option<Path<K>>
```

The path from `from` to `to` with the lowest sum of costs, or `None` if no links lead there.
This is Dijkstra's algorithm, and A* with a `guess`.

`guess` says what the rest of the way from a place may cost, as the straight distance does
on a map. A good guess makes the search look at fewer places. A guess above the true cost
can give a path that is not the shortest.

## DirectedGraph.nearest

```vyrn
fn DirectedGraph.nearest<K: Hashable>(self: DirectedGraph<K>, from: K, found: fn(K) -> Bool) -> Option<Path<K>>
```

The shortest path from `from` to the closest place where `found` holds, which can be `from`
itself, or `None` if it holds for no place that links lead to.

## DirectedGraph.filterLinks

```vyrn
fn DirectedGraph.filterLinks<K: Hashable>(self: DirectedGraph<K>, keep: fn(Link<K>) -> Bool) -> DirectedGraph<K>
```

The graph with only the links where `keep` holds. Every place stays.

## DirectedGraph.filterPlaces

```vyrn
fn DirectedGraph.filterPlaces<K: Hashable>(self: DirectedGraph<K>, keep: fn(K) -> Bool) -> DirectedGraph<K>
```

The graph with only the places where `keep` holds, and the links between them.

## DirectedGraph.distances

```vyrn
fn DirectedGraph.distances<K: Hashable>(self: DirectedGraph<K>, from: K) -> Map<K, Float64>
```

What the shortest path from `from` costs to every place it leads to.

## AcyclicGraph.topologicalOrder

```vyrn
fn AcyclicGraph.topologicalOrder<K: Hashable>(self: AcyclicGraph<K>) -> Array<K>
```

Every place, each before the places it leads to.

## AcyclicGraph.longestPath

```vyrn
fn AcyclicGraph.longestPath<K: Hashable>(self: AcyclicGraph<K>, from: K, to: K) -> Option<Path<K>>
```

The path from `from` to `to` with the highest sum of costs, or `None` if no links lead
there. If a cost is the time a task takes, this is how long the whole work takes at least.

## AcyclicGraph.directed

```vyrn
fn AcyclicGraph.directed<K: Hashable>(consume self: AcyclicGraph<K>) -> DirectedGraph<K>
```

Gives the graph back as one that can be searched in every way and added to.

## Graph.new

```vyrn
fn Graph.new<K: Hashable>() -> Graph<K>
```

A graph with no places.

## Graph.add

```vyrn
fn Graph.add<K: Hashable>(modify self: Graph<K>, k: K) -> Unit
```

Adds the place `k` if the graph has none like it. `connect` adds both its ends, so only a
place with no links needs this.

## Graph.connect

```vyrn
fn Graph.connect<K: Hashable>(modify self: Graph<K>, a: K, b: K, cost: Cost = 1) -> Unit
```

Adds a link between `a` and `b`.

## Graph.neighbors

```vyrn
fn Graph.neighbors<K: Hashable>(self: Graph<K>, k: K) -> Array<K>
```

The places that have a link with `k`, in the order the links were added.

## Graph.links

```vyrn
fn Graph.links<K: Hashable>(self: Graph<K>) -> Array<Link<K>>
```

Every link once, from the end that was added to the graph first.

## Graph.breadthFirst

```vyrn
fn Graph.breadthFirst<K: Hashable>(self: Graph<K>, from: K) -> Array<K>
```

Every place that can be reached from `from`: itself, then the places one link away, then
those two links away. It is empty if the graph has no such place.

## Graph.depthFirst

```vyrn
fn Graph.depthFirst<K: Hashable>(self: Graph<K>, from: K) -> Array<K>
```

Every place that can be reached from `from`, where each link is followed to its end before
the next one is tried. It is empty if the graph has no such place.

## Graph.connectedGroups

```vyrn
fn Graph.connectedGroups<K: Hashable>(self: Graph<K>) -> Array<Array<K>>
```

The places in groups: two places are in one group if links lead from one to the other.

## Graph.minimumSpanningTree

```vyrn
fn Graph.minimumSpanningTree<K: Hashable>(self: Graph<K>) -> Graph<K>
```

The links with the lowest sum of costs that still connect all places, as a graph: the
shortest cable that reaches every house. Each connected group gets a tree of its own. This
is Prim's algorithm.

## Graph.shortestPath

```vyrn
fn Graph.shortestPath<K: Hashable>(self: Graph<K>, from: K, to: K, guess: fn(K) -> Float64 = |_| ..) -> Option<Path<K>>
```

The path from `from` to `to` with the lowest sum of costs, or `None` if no links lead there.
This is Dijkstra's algorithm, and A* with a `guess`.

`guess` says what the rest of the way from a place may cost, as the straight distance does
on a map. A good guess makes the search look at fewer places. A guess above the true cost
can give a path that is not the shortest.

## Graph.nearest

```vyrn
fn Graph.nearest<K: Hashable>(self: Graph<K>, from: K, found: fn(K) -> Bool) -> Option<Path<K>>
```

The shortest path from `from` to the closest place where `found` holds, which can be `from`
itself, or `None` if it holds for no place that links lead to.

```vyrn
import { Set } from "std/collections/set"
import { Graph, Path } from "std/graph"

fn toTheSea(roads: Graph<String>, ports: Set<String>) -> Option<Path<String>> {
    return roads.filterLinks(l -> l.cost < 600.0).nearest("Kyiv", k -> ports.has(k))
}
```

## Graph.filterLinks

```vyrn
fn Graph.filterLinks<K: Hashable>(self: Graph<K>, keep: fn(Link<K>) -> Bool) -> Graph<K>
```

The graph with only the links where `keep` holds. Every place stays. `keep` gets a link as
`links` lists it, so which end is `from` has no meaning.

## Graph.filterPlaces

```vyrn
fn Graph.filterPlaces<K: Hashable>(self: Graph<K>, keep: fn(K) -> Bool) -> Graph<K>
```

The graph with only the places where `keep` holds, and the links between them.

## Graph.distances

```vyrn
fn Graph.distances<K: Hashable>(self: Graph<K>, from: K) -> Map<K, Float64>
```

What the shortest path from `from` costs to every place it leads to.

## findPath

```vyrn
fn findPath<K: Hashable>(from: K, steps: fn(K) -> Array<Step<K>>, done: fn(K) -> Bool, guess: fn(K) -> Float64 = |_| ..) -> Option<Path<K>>
```

The shortest path from `from` to the nearest place where `done` holds, in a graph that is not
stored: `steps` gives the steps from a place when the search comes to it. `None` if no step
leads on. `guess` says what the rest may cost, as in `Graph.shortestPath`.

```vyrn
import { Path, Step, findPath } from "std/graph"

fn knightMoves(at: (Int64, Int64)) -> Array<Step<(Int64, Int64)>> {
    let mut out: Array<Step<(Int64, Int64)>> = []
    for (x, y) in [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)] {
        let (nx, ny) = (at.0 + x, at.1 + y)
        if nx >= 0 && nx < 8 && ny >= 0 && ny < 8 {
            out.push(Step { to: (nx, ny), cost: 1.0 })
        }
    }
    return out
}

fn corner() -> Option<Path<(Int64, Int64)>> {
    return findPath((0, 0), knightMoves, at -> at == (7, 7))
}
```

The search holds every place it came to, so a graph without end needs a `done` it meets.
