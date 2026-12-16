# std/arrays

Higher-order array helpers such as `any` and `sortBy`, and std's impls of
the prelude's constructor protocols (`Mappable`, `Filterable`, `Foldable`,
`Zip`, `Chain`, `Traverse`) for `Array`, `SmallArray` and `Validation`,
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
`Option` yields `None` where any result is `None`, and one into
`Validation` gathers every `Issue`. A lambda reads its arguments, so
each step copies the results so far: quadratic in the length.

## Mappable for SmallArray<_, N>

```vyrn
impl<N: UInt32> Mappable for SmallArray<_, N>
```

### `fn map<N: UInt32, A, B>(self: SmallArray<A, N>, f: fn(A) -> B) -> SmallArray<B, N> where value.length == self.length`

Applies `f` to every element, collecting the results into a new array.

## Filterable for SmallArray<_, N>

```vyrn
impl<N: UInt32> Filterable for SmallArray<_, N>
```

### `fn filter<N: UInt32, A>(self: SmallArray<A, N>, keep: fn(A) -> Bool) -> SmallArray<A, N>`

Keeps only the elements for which `keep` returns `true`.

## Foldable for SmallArray<_, N>

```vyrn
impl<N: UInt32> Foldable for SmallArray<_, N>
```

### `fn fold<N: UInt32, A, B>(self: SmallArray<A, N>, init: B, f: fn(B, A) -> B) -> B`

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

`Valid(f(a, b))` where both are `Valid`; otherwise every issue of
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

## Array.reserve

```vyrn
fn Array.reserve<T>(self: Array<T>, n: Int64) -> Array<T> where value.length == self.length && all(k in 0..self.length, value[k] == self[k])
```

Makes room for `n` more elements: the array the call hands back is `self`.

## Array.clear

```vyrn
fn Array.clear<T>(self: Array<T>) -> Array<T> where value.length == 0
```

Releases every element and keeps the buffer: the array the call hands
back is empty.

## Array.copyFrom

```vyrn
fn Array.copyFrom<T>(self: Array<T>, ys: Array<T>) -> Array<T> where value.length == ys.length && all(k in 0..ys.length, value[k] == ys[k])
```

Releases the elements and refills the buffer with copies of `ys`'s: the
array the call hands back is `ys`.

## Array.append

```vyrn
fn Array.append<T>(self: Array<T>, ys: consume Array<T>) -> Array<T> where value.length == self.length + ys.length && all(k in 0..self.length, value[k] == self[k]) && all(k in 0..ys.length, value[self.length + k] == ys[k])
```

Moves every element of `ys` on, in order: the array the call hands back
is `self` followed by `ys`.

## SmallArray.toArray

```vyrn
fn SmallArray.toArray<T, N: UInt32>(self: SmallArray<T, N>) -> Array<T>
```

Copies the elements out to a growable `Array`.

## Array.pop

```vyrn
fn Array.pop<T>(modify self: Array<T>) -> Option<T> where self.length == old(..) - 1 || old(..) == 0 && self.length == old(..) && value == Some(..) ==> self.length == old(..) - 1 && all(k in 0..self.length, self[k] == old(..)[k]) && y == old(..)[self.length] && value == None ==> self.length == 0
```

Removes the last element and returns it, or `None` on an empty array, which
stays empty.

## Array.push

```vyrn
fn Array.push<T>(self: Array<T>, v: consume T) -> Array<T> where value.length == self.length + 1 && all(k in 0..self.length, value[k] == self[k]) && value[self.length] == v
```

Appends `v`: the array the call hands back is `self` followed by `v`.

## Array.replace

```vyrn
fn Array.replace<T>(modify self: Array<T>, i: Int64, v: consume T) -> T where self.length == old(..) && self[i] == v && all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) && value == old(..)[i]
```

Stores `v` at `i` and returns the element `i` held. An index out of range
traps.

## Array.swapRemove

```vyrn
fn Array.swapRemove<T>(modify self: Array<T>, i: Int64) -> T where self.length == old(..) - 1 && all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) && i < self.length ==> self[i] == old(..)[self.length] && value == old(..)[i]
```

Moves the last element into slot `i` and returns the element `i` held. An
index out of range traps, so a call that returns removed one.

## ArrayN.replace

```vyrn
fn ArrayN.replace<T, N: UInt32>(modify self: Array<T, N>, i: Int64, v: consume T) -> T where self.length == old(..) && self[i] == v && all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) && value == old(..)[i]
```

Stores `v` at `i` and returns the element `i` held. An index out of range
traps.

## SmallArray.pop

```vyrn
fn SmallArray.pop<T, N: UInt32>(modify self: SmallArray<T, N>) -> Option<T> where self.length == old(..) - 1 || old(..) == 0 && self.length == old(..) && value == Some(..) ==> self.length == old(..) - 1 && all(k in 0..self.length, self[k] == old(..)[k]) && y == old(..)[self.length] && value == None ==> self.length == 0
```

Removes the last element and returns it, or `None` on an empty array, which
stays empty.

## SmallArray.push

```vyrn
fn SmallArray.push<T, N: UInt32>(self: SmallArray<T, N>, v: consume T) -> SmallArray<T, N> where value.length == self.length + 1 && all(k in 0..self.length, value[k] == self[k]) && value[self.length] == v
```

Appends `v`: the array the call hands back is `self` followed by `v`.

## SmallArray.replace

```vyrn
fn SmallArray.replace<T, N: UInt32>(modify self: SmallArray<T, N>, i: Int64, v: consume T) -> T where self.length == old(..) && self[i] == v && all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) && value == old(..)[i]
```

Stores `v` at `i` and returns the element `i` held. An index out of range
traps.

## SmallArray.swapRemove

```vyrn
fn SmallArray.swapRemove<T, N: UInt32>(modify self: SmallArray<T, N>, i: Int64) -> T where self.length == old(..) - 1 && all(k in 0..self.length, k != i ==> self[k] == old(..)[k]) && i < self.length ==> self[i] == old(..)[self.length] && value == old(..)[i]
```

Moves the last element into slot `i` and returns the element `i` held. An
index out of range traps, so a call that returns removed one.
