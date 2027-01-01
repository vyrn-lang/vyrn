# std/collections/deque

`Deque<T>`, a queue with two ends: values go in and come out at the front or at the back.

## Deque

```vyrn
type Deque<T> = { ends: Array<Array<T>, 2> }
```

Values in order, where a push or a pop at either end takes a constant
number of steps on average, however many values there are. An `Array`
takes them at its end alone.

The values are those of `ends[0]` from its last to its first, then those of
`ends[1]`.

## Deque.of

```vyrn
fn Deque.of<T>(xs: consume Array<T>) -> Deque<T>
```

A deque of the values of `xs`, the first at the front.

## Deque.pushFront

```vyrn
fn Deque.pushFront<T>(modify self: Deque<T>, v: consume T) -> Unit
```

Adds `v` before the first value.

## Deque.pushBack

```vyrn
fn Deque.pushBack<T>(modify self: Deque<T>, v: consume T) -> Unit
```

Adds `v` after the last value.

## Deque.popFront

```vyrn
fn Deque.popFront<T>(modify self: Deque<T>) -> Option<T>
```

Removes the first value and returns it, or `None` if there is none.

## Deque.popBack

```vyrn
fn Deque.popBack<T>(modify self: Deque<T>) -> Option<T>
```

Removes the last value and returns it, or `None` if there is none.

## Deque.toArray

```vyrn
fn Deque.toArray<T>(self: Deque<T>) -> Array<T>
```

Copies the values into an array, from the front.

## Deque.clear

```vyrn
fn Deque.clear<T>(modify self: Deque<T>) -> Unit
```

Removes every value.
