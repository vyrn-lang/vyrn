# std/arrays

Higher-order array helpers such as `any` and `sortBy`, and std's impls of
the prelude's constructor protocols (`Mappable`, `Filterable`, `Foldable`,
`Zip`, `Chain`, `Traverse`) for `Array`, `SmallArray`, `Map`, `Option`,
`Result` and `Validation`, in Vyrn.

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

## Mappable for Map<K, _>

```vyrn
impl<K> Mappable for Map<K, _>
```

### `fn map<K, A, B>(self: Map<K, A>, f: fn(A) -> B) -> Map<K, B>`

Applies `f` to every value, keeping each key and the map's order.

## Filterable for Map<K, _>

```vyrn
impl<K> Filterable for Map<K, _>
```

### `fn filter<K, A>(self: Map<K, A>, keep: fn(A) -> Bool) -> Map<K, A>`

Keeps only the entries whose value `keep` admits, in the map's order.

## Foldable for Map<K, _>

```vyrn
impl<K> Foldable for Map<K, _>
```

### `fn fold<K, A, B>(self: Map<K, A>, init: B, f: fn(B, A) -> B) -> B`

Left fold over the values, in the map's order.

## Mappable for Option<_>

```vyrn
impl Mappable for Option<_>
```

### `fn map<A, B>(consume self: Option<A>, f: fn(A) -> B) -> Option<B>`

`Some(f(x))` for `Some(x)`, and `None` for `None`.

## Filterable for Option<_>

```vyrn
impl Filterable for Option<_>
```

### `fn filter<A>(consume self: Option<A>, keep: fn(A) -> Bool) -> Option<A>`

`self` where its value passes `keep`, and `None` otherwise.

## Foldable for Option<_>

```vyrn
impl Foldable for Option<_>
```

### `fn fold<A, B>(consume self: Option<A>, init: consume B, f: fn(B, A) -> B) -> B`

`f(init, x)` for `Some(x)`, and `init` for `None`.

## Zip for Option<_>

```vyrn
impl Zip for Option<_>
```

### `fn wrap<A>(x: consume A) -> Option<A>`

`Some(x)`.

### `fn zipWith<A, B, C>(consume self: Option<A>, other: consume Option<B>, f: fn(A, B) -> C) -> Option<C>`

`Some(f(a, b))` where both are `Some`, and `None` otherwise.

## Chain for Option<_>

```vyrn
impl Chain for Option<_>
```

### `fn andThen<A, B>(consume self: Option<A>, f: fn(A) -> Option<B>) -> Option<B>`

`f(x)` for `Some(x)`, and `None` for `None`.

## Mappable for Result<_, E>

```vyrn
impl<E> Mappable for Result<_, E>
```

### `fn map<E, A, B>(consume self: Result<A, E>, f: fn(A) -> B) -> Result<B, E>`

`Ok(f(x))` for `Ok(x)`; an `Err` passes through.

## Zip for Result<_, E>

```vyrn
impl<E> Zip for Result<_, E>
```

### `fn wrap<E, A>(x: consume A) -> Result<A, E>`

`Ok(x)`.

### `fn zipWith<E, A, B, C>(consume self: Result<A, E>, other: consume Result<B, E>, f: fn(A, B) -> C) -> Result<C, E>`

`Ok(f(a, b))` where both are `Ok`, and otherwise the first `Err`.

## Chain for Result<_, E>

```vyrn
impl<E> Chain for Result<_, E>
```

### `fn andThen<E, A, B>(consume self: Result<A, E>, f: fn(A) -> Result<B, E>) -> Result<B, E>`

`f(x)` for `Ok(x)`; an `Err` passes through.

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

## Array.push

```vyrn
fn Array.push<T>(self: Array<T>, v: consume T) -> Array<T> where value.length == self.length + 1 && prefix(..) == self && value[self.length] == v
```

Appends `v`: the array the call hands back is `self` followed by `v`.

## Array.pop

```vyrn
fn Array.pop<T>(modify self: Array<T>) -> Option<T> where self.length == old(..) - 1 || old(..) == 0 && self.length == old(..) && isSome(..) ==> self.length == old(..) - 1 && self == prefix(..) && payload(..) == old(..)[self.length] && isNone(..) ==> self.length == 0
```

Removes the last element and returns it, or `None` on an empty array, which
stays empty.

## Array.swapRemove

```vyrn
fn Array.swapRemove<T>(modify self: Array<T>, i: Int64) -> T where self.length == old(..) - 1 && self == prefix(..) && value == old(..)[i]
```

Moves the last element into slot `i` and returns the element `i` held. An
index out of range traps, so a call that returns removed one.

## Array.replace

```vyrn
fn Array.replace<T>(modify self: Array<T>, i: Int64, v: consume T) -> T where self.length == old(..) && self == update(..) && value == old(..)[i]
```

Stores `v` at `i` and returns the element `i` held. An index out of range
traps.

## Array.reserve

```vyrn
fn Array.reserve<T>(self: Array<T>, n: Int64) -> Array<T> where value.length == self.length && prefix(..) == self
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
fn Array.copyFrom<T>(self: Array<T>, ys: Array<T>) -> Array<T> where value.length == ys.length && prefix(..) == ys
```

Releases the elements and refills the buffer with copies of `ys`'s: the
array the call hands back is `ys`.

## Array.append

```vyrn
fn Array.append<T>(self: Array<T>, ys: consume Array<T>) -> Array<T> where value.length == self.length + ys.length && prefix(..) == self && suffix(..) == ys
```

Moves every element of `ys` on, in order: the array the call hands back
is `self` followed by `ys`.

## SmallArray.push

```vyrn
fn SmallArray.push<T, N: UInt32>(self: SmallArray<T, N>, v: consume T) -> SmallArray<T, N> where value.length == self.length + 1 && prefix(..) == self && value[self.length] == v
```

Appends `v`: the array the call hands back is `self` followed by `v`.

## SmallArray.pop

```vyrn
fn SmallArray.pop<T, N: UInt32>(modify self: SmallArray<T, N>) -> Option<T> where self.length == old(..) - 1 || old(..) == 0 && self.length == old(..) && isSome(..) ==> self.length == old(..) - 1 && self == prefix(..) && payload(..) == old(..)[self.length] && isNone(..) ==> self.length == 0
```

Removes the last element and returns it, or `None` on an empty array, which
stays empty.

## SmallArray.swapRemove

```vyrn
fn SmallArray.swapRemove<T, N: UInt32>(modify self: SmallArray<T, N>, i: Int64) -> T where self.length == old(..) - 1 && self == prefix(..) && value == old(..)[i]
```

Moves the last element into slot `i` and returns the element `i` held. An
index out of range traps, so a call that returns removed one.

## SmallArray.replace

```vyrn
fn SmallArray.replace<T, N: UInt32>(modify self: SmallArray<T, N>, i: Int64, v: consume T) -> T where self.length == old(..) && self == update(..) && value == old(..)[i]
```

Stores `v` at `i` and returns the element `i` held. An index out of range
traps.

## SmallArray.toArray

```vyrn
fn SmallArray.toArray<T, N: UInt32>(self: SmallArray<T, N>) -> Array<T>
```

Copies the elements out to a growable `Array`.

## ArrayN.replace

```vyrn
fn ArrayN.replace<T, N: UInt32>(modify self: Array<T, N>, i: Int64, v: consume T) -> T where self.length == old(..) && self == update(..) && value == old(..)[i]
```

Stores `v` at `i` and returns the element `i` held. An index out of range
traps.
