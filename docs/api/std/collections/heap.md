# std/collections/heap

`Heap<T>`, a priority queue: the smallest value is always the next one out.

## Heap

```vyrn
type Heap<T: Ord> = { items: Array<T> }
```

Values of any type with `Ord`, the smallest first. A type that orders by
one field, or largest first, says so in the `less` of its `impl Ord`.

`items` is a binary tree in one array: the children of position `i` are at
`2 * i + 1` and `2 * i + 2`, and neither is less than its parent. Counted
from 1, the parent of `m` is `m / 2`.

## Heap.of

```vyrn
fn Heap.of<T: Ord>(xs: consume Array<T>) -> Heap<T>
```

A heap of the values of `xs`.

## Heap.push

```vyrn
fn Heap.push<T: Ord>(modify self: Heap<T>, v: consume T) -> Unit
```

Adds `v`, in at most `log2 n` steps.

## Heap.peek

```vyrn
fn Heap.peek<T: Ord>(self: Heap<T>) -> Option<T>
```

A copy of the smallest value, or `None` if the heap is empty.

## Heap.pop

```vyrn
fn Heap.pop<T: Ord>(modify self: Heap<T>) -> Option<T>
```

Removes the smallest value and returns it, in at most `2 * log2 n`
comparisons, or `None` if the heap is empty. Values that tie leave in
any order.

## Heap.clear

```vyrn
fn Heap.clear<T: Ord>(modify self: Heap<T>) -> Unit
```

Removes every value.
