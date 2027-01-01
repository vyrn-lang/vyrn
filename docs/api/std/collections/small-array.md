# std/collections/small-array

`SmallArray<T, N>`, an array that keeps its first `N` elements in the value
itself and moves them all to the heap when one more is pushed. A program
that mostly holds a few elements allocates nothing for them.

## SmallArray

```vyrn
type SmallArray<T, N: UInt32> = { near: BoundedArray<T, N>, far: Array<T> }
```

`N` is how many elements the value holds before it uses the heap. The
elements are all in `near` or all in `far`, and `far` is empty while they
are in `near`.

## Mappable for SmallArray<_, N>

```vyrn
impl<N: UInt32> Mappable for SmallArray<_, N>
```

### `fn map<N: UInt32, A, B>(self: SmallArray<A, N>, f: fn(A) -> B) -> SmallArray<B, N>`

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

## SmallArray.push

```vyrn
fn SmallArray.push<T, N: UInt32>(modify self: SmallArray<T, N>, v: consume T) -> Unit
```

Appends `v`. The push past `N` elements moves them all to the heap.

## SmallArray.spill

```vyrn
fn SmallArray.spill<T, N: UInt32>(modify self: SmallArray<T, N>, v: consume T) -> Unit
```

Moves every element to `far` and appends `v` there.

## SmallArray.pop

```vyrn
fn SmallArray.pop<T, N: UInt32>(modify self: SmallArray<T, N>) -> Option<T>
```

Removes the last element and returns it, or `None` on an empty array.

## SmallArray.swapRemove

```vyrn
fn SmallArray.swapRemove<T, N: UInt32>(modify self: SmallArray<T, N>, i: Int64) -> T
```

Moves the last element into slot `i` and returns the element `i` held.

## SmallArray.replace

```vyrn
fn SmallArray.replace<T, N: UInt32>(modify self: SmallArray<T, N>, i: Int64, v: consume T) -> T
```

Stores `v` at `i` and returns the element `i` held.

## SmallArray.intoArray

```vyrn
fn SmallArray.intoArray<T, N: UInt32>(consume self: SmallArray<T, N>) -> Array<T>
```

Hands the elements on as an `Array`. `for x in xs.intoArray()` takes
each of them.

## SmallArray.toArray

```vyrn
fn SmallArray.toArray<T, N: UInt32>(self: SmallArray<T, N>) -> Array<T>
```

Copies the elements out to an `Array`.
