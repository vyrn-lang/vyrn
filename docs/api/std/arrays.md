# std/arrays

Higher-order array helpers such as `map`, `filter` and `fold`, in Vyrn.

## Array.map

```vyrn
fn Array.map<T, U>(self: Array<T>, f: fn(T) -> U) -> Array<U> where value.length == self.length
```

Applies `f` to every element, collecting the results into a new array.

## Array.filter

```vyrn
fn Array.filter<T>(self: Array<T>, pred: fn(T) -> Bool) -> Array<T>
```

Keeps only the elements for which `pred` returns `true`.

## Array.fold

```vyrn
fn Array.fold<T, A>(self: Array<T>, init: A, f: fn(A, T) -> A) -> A
```

Left fold: threads `acc` through `f` for every element, starting from `init`.

## Array.any

```vyrn
fn Array.any<T>(self: Array<T>, pred: fn(T) -> Bool) -> Bool
```

Whether `pred` holds for at least one element.

## Array.all

```vyrn
fn Array.all<T>(self: Array<T>, pred: fn(T) -> Bool) -> Bool
```

Whether `pred` holds for every element; true when empty.

## Array.sortWith

```vyrn
fn Array.sortWith<T>(self: Array<T>, cmp: fn(T, T) -> Int64) -> Array<T>
```

A stable sorted copy, ordered by a comparator: negative puts `a` before `b`,
positive after, zero keeps arrival order. Insertion sort.

## Array.sortBy

```vyrn
fn Array.sortBy<T>(self: Array<T>, key: fn(T) -> Int64) -> Array<T>
```

A stable sorted copy, ascending by an `Int64` key. Insertion sort.

## Array.includes

```vyrn
fn Array.includes(self: Array<String>, x: String) -> Bool
```

Whether `self` holds the string `x`.
