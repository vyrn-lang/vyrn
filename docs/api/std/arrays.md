# std/arrays

Higher-order array helpers such as `any` and `sortBy`, and std's impls of
the prelude's constructor protocols (`Mappable`, `Filterable`, `Foldable`,
`Zip`, `Chain`, `Traverse`) for `Array`, `BoundedArray` and `Validation`,
in Vyrn.

## Mappable for Array<_>

```vyrn
impl Mappable for Array<_>
```

### `fn map<A, B>(self: Array<A>, f: fn(A) -> B) -> Array<B> where value.length == self.length`

Applies `f` to every element, collecting the results into a new array.

## Filterable for Array<_>

```vyrn
impl Filterable for Array<_>
```

### `fn filter<A>(self: Array<A>, keep: fn(A) -> Bool) -> Array<A>`

Keeps only the elements for which `keep` returns `true`.

## Foldable for Array<_>

```vyrn
impl Foldable for Array<_>
```

### `fn fold<A, B>(self: Array<A>, init: B, f: fn(B, A) -> B) -> B`

Left fold: threads `acc` through `f` for every element, starting from `init`.

## Zip for Array<_>

```vyrn
impl Zip for Array<_>
```

### `fn wrap<A>(x: consume A) -> Array<A>`

The one-element array `[x]`.

### `fn zipWith<A, B, C>(self: Array<A>, other: Array<B>, f: fn(A, B) -> C) -> Array<C>`

Pairs the elements at each index with `f`, up to the shorter length.

## Chain for Array<_>

```vyrn
impl Chain for Array<_>
```

### `fn andThen<A, B>(self: Array<A>, f: fn(A) -> Array<B>) -> Array<B>`

Concatenates the arrays `f` builds from each element, in order.

## Traverse for Array<_>

```vyrn
impl Traverse for Array<_>
```

### `fn traverse<G<_>, A, B>(self: Array<A>, f: fn(A) -> G<B>) -> G<Array<B>>`

Applies `f` to every element and collects the results inside `G`:
`G.zipWith` decides how two results combine, so a traverse into
`Option` yields `None` if any result is `None`, and one into
`Validation` gathers every `Issue`. `f` runs once for each element, in
order. The results are copied about `log2 n` times.

## Mappable for BoundedArray<_, N>

```vyrn
impl<N: UInt32> Mappable for BoundedArray<_, N>
```

### `fn map<N: UInt32, A, B>(self: BoundedArray<A, N>, f: fn(A) -> B) -> BoundedArray<B, N> where value.length == self.length`

Applies `f` to every element, collecting the results into a new array.

## Filterable for BoundedArray<_, N>

```vyrn
impl<N: UInt32> Filterable for BoundedArray<_, N>
```

### `fn filter<N: UInt32, A>(self: BoundedArray<A, N>, keep: fn(A) -> Bool) -> BoundedArray<A, N>`

Keeps only the elements for which `keep` returns `true`.

## Foldable for BoundedArray<_, N>

```vyrn
impl<N: UInt32> Foldable for BoundedArray<_, N>
```

### `fn fold<N: UInt32, A, B>(self: BoundedArray<A, N>, init: B, f: fn(B, A) -> B) -> B`

Left fold: threads `acc` through `f` for every element, starting from `init`.

## Mappable for Validation<_>

```vyrn
impl Mappable for Validation<_>
```

### `fn map<A, B>(consume self: Validation<A>, f: fn(A) -> B) -> Validation<B>`

`Valid(f(x))` for `Valid(x)`; the issues of `Invalid` pass through.

## Zip for Validation<_>

```vyrn
impl Zip for Validation<_>
```

### `fn wrap<A>(x: consume A) -> Validation<A>`

`Valid(x)`.

### `fn zipWith<A, B, C>(consume self: Validation<A>, other: consume Validation<B>, f: fn(A, B) -> C) -> Validation<C>`

`Valid(f(a, b))` if both are `Valid`; otherwise every issue of
both, `self`'s first.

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
positive after, zero keeps arrival order. Compare with `<` and answer -1, 0 or
1: a difference `a - b` wraps for numbers far apart and then has the wrong sign.
A merge sort: about `n log2 n` calls of `cmp`, and `n - 1` if `self` is in order.

## Array.sortBy

```vyrn
fn Array.sortBy<T, K>(self: Array<T>, key: fn(T) -> K) -> Array<T>
```

A stable sorted copy, ascending by a key of any ordered type. `key`
runs once per element; the sort is `sortWith`'s. For the largest first, call
`reversed` on the result: a key `-x` is wrong for the smallest `Int64`, which has
no opposite.

## Array.slice

```vyrn
fn Array.slice<T>(self: Array<T>, start: Int64 where 0 <= value && value <= self.length, end: Int64 where start <= value && value <= self.length = self.length) -> Array<T> where value.length == end - start
```

Copies of the elements from `start` up to `end`, which is not included.
Without `end`, the rest of `self`.

## Array.filled

```vyrn
fn Array.filled<T>(n: Int64 where value >= 0, v: T) -> Array<T> where value.length == n
```

`n` copies of `v`. Past the first 256 it copies them a block at a time.

## Array.insertAt

```vyrn
fn Array.insertAt<T>(modify self: Array<T>, at: Int64 where 0 <= value && value <= self.length, v: consume T) -> Unit where self.length == old(..) + 1
```

Inserts `v` before the element at `at`, or at the end if `at` is the
length. The elements after it move up one place and keep their order.

## Array.removeAt

```vyrn
fn Array.removeAt<T>(modify self: Array<T>, at: Int64 where 0 <= value && value < self.length) -> T
```

Removes the element at `at` and returns it. The elements after it move
down one place and keep their order; `swapRemove` is one step, and
moves the last element into the gap.

## Array.reversed

```vyrn
fn Array.reversed<T>(self: Array<T>) -> Array<T> where value.length == self.length
```

A copy with the elements in the opposite order.

## Array.findIndex

```vyrn
fn Array.findIndex<T>(self: Array<T>, pred: fn(T) -> Bool) -> Option<Int64>
```

The position of the first element for which `pred` holds, or `None`.

## Array.groupBy

```vyrn
fn Array.groupBy<T, K>(self: Array<T>, key: fn(T) -> K) -> Map<K, Array<T>>
```

The elements in groups by `key`. The groups keep the order in which
their keys come, and each group the order of its elements.

## Array.includes

```vyrn
fn Array.includes<T>(self: Array<T>, x: T) -> Bool
```

Whether an element of `self` equals `x`.

## Array.indexOf

```vyrn
fn Array.indexOf<T>(self: Array<T>, x: T) -> Option<Int64>
```

The position of the first element that equals `x`, or `None`.

## Array.reserve

```vyrn
fn Array.reserve<T>(self: Array<T>, n: Int64) -> Array<T> where value.length == self.length where all(k in 0..self.length, value[k] == self[k])
```

Makes room for `n` more elements, so that adding them allocates nothing.

## Array.clear

```vyrn
fn Array.clear<T>(self: Array<T>) -> Array<T> where value.length == 0
```

Removes every element. The array keeps its memory for the elements that
come next.

## Array.copyFrom

```vyrn
fn Array.copyFrom<T>(self: Array<T>, ys: Array<T>) -> Array<T> where value.length == ys.length where all(k in 0..ys.length, value[k] == ys[k])
```

Replaces the elements with copies of the elements of `ys`, in the memory
the array has.

## Array.append

```vyrn
fn Array.append<T>(self: Array<T>, ys: consume Array<T>) -> Array<T> where value.length == self.length + ys.length where all(k in 0..self.length, value[k] == self[k]) where all(k in 0..ys.length, value[self.length + k] == ys[k])
```

Adds every element of `ys` at the end, in order. The elements move, so
`ys` cannot be used after the call.

## Array.pop

```vyrn
fn Array.pop<T>(modify self: Array<T>) -> Option<T> where self.length == old(..) - 1 || old(..) == 0 && self.length == old(..) where value == Some(..) ==> self.length == old(..) - 1 && all(k in 0..self.length, self[k] == old(..)[k]) && y == old(..)[self.length] where value == None ==> self.length == 0
```

Removes the last element and returns it. The result is `None` if the array
is empty.

## Array.push

```vyrn
fn Array.push<T>(self: Array<T>, v: consume T) -> Array<T> where value.length == self.length + 1 where all(k in 0..self.length, value[k] == self[k]) where value[self.length] == v
```

Adds `v` at the end.

## Array.replace

```vyrn
fn Array.replace<T>(modify self: Array<T>, i: Int64, v: consume T) -> T where self.length == old(..) where self[i] == v where all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) where value == old(..)[i]
```

Stores `v` at `i` and returns the element that was there. An index out of
range stops the program.

## Array.swapRemove

```vyrn
fn Array.swapRemove<T>(modify self: Array<T>, i: Int64) -> T where self.length == old(..) - 1 where all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) where i < self.length ==> self[i] == old(..)[self.length] where value == old(..)[i]
```

Removes the element at `i` and returns it. The last element takes its place,
so the order changes. An index out of range stops the program.

## ArrayN.replace

```vyrn
fn ArrayN.replace<T, N: UInt32>(modify self: Array<T, N>, i: Int64, v: consume T) -> T where self.length == old(..) where self[i] == v where all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) where value == old(..)[i]
```

Stores `v` at `i` and returns the element that was there. An index out of
range stops the program.

## BoundedArray.pop

```vyrn
fn BoundedArray.pop<T, N: UInt32>(modify self: BoundedArray<T, N>) -> Option<T> where self.length == old(..) - 1 || old(..) == 0 && self.length == old(..) where value == Some(..) ==> self.length == old(..) - 1 && all(k in 0..self.length, self[k] == old(..)[k]) && y == old(..)[self.length] where value == None ==> self.length == 0
```

Removes the last element and returns it. The result is `None` if the array
is empty.

## BoundedArray.push

```vyrn
fn BoundedArray.push<T, N: UInt32>(self: BoundedArray<T, N>, v: consume T) -> BoundedArray<T, N> where value.length == self.length + 1 where all(k in 0..self.length, value[k] == self[k]) where value[self.length] == v
```

Adds `v` at the end.

## BoundedArray.replace

```vyrn
fn BoundedArray.replace<T, N: UInt32>(modify self: BoundedArray<T, N>, i: Int64, v: consume T) -> T where self.length == old(..) where self[i] == v where all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) where value == old(..)[i]
```

Stores `v` at `i` and returns the element that was there. An index out of
range stops the program.

## BoundedArray.swapRemove

```vyrn
fn BoundedArray.swapRemove<T, N: UInt32>(modify self: BoundedArray<T, N>, i: Int64) -> T where self.length == old(..) - 1 where all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) where i < self.length ==> self[i] == old(..)[self.length] where value == old(..)[i]
```

Removes the element at `i` and returns it. The last element takes its place,
so the order changes. An index out of range stops the program.
