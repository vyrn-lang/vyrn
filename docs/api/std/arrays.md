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

## concat

```vyrn
fn concat<T, N: UInt32, M: UInt32>(a: consume Array<T, N>, b: consume Array<T, M>) -> Array<T, M + N>
```

Moves the elements of `a`, then those of `b`, into one inline array.
Neither is released: their elements live on in the result.

## append

```vyrn
fn append<T, N: UInt32>(a: consume Array<T, N>, x: consume T) -> Array<T, N + 1>
```

Moves the elements of `a`, then `x`, into one inline array.
