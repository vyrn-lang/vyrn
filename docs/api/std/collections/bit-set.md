# std/collections/bit-set

`BitSet`, a set of whole numbers from 0 up that takes one bit for each number.

## BitSet

```vyrn
type BitSet = { words: Array<UInt64> }
```

Whole numbers, each held once. It has the members of `Set<Int64>` and is faster, but its
memory grows with the largest number and not with how many there are: a set that holds
8,000,000 takes a megabyte, and one that holds 8,000,000,000 takes a gigabyte. Use `Set`
for numbers that are large and few. Check a number from outside before you add it, or one
number can take all the memory of the program.

Bit `k % 64` of `words[k / 64]` says whether `k` is in the set.

## BitSet.of

```vyrn
fn BitSet.of(xs: Array<Int64>) -> BitSet
```

The numbers of `xs`.

## BitSet.add

```vyrn
fn BitSet.add(modify self: BitSet, k: Int64 where value >= 0) -> Bool
```

Adds `k` and returns whether it was absent. A number of 17,179,869,056 or more stops
the program, because no array has room for its bit.

## BitSet.remove

```vyrn
fn BitSet.remove(modify self: BitSet, k: Int64) -> Bool
```

Removes `k` and returns whether the set held it.

## BitSet.next

```vyrn
fn BitSet.next(self: BitSet, from: Int64) -> Option<Int64>
```

The smallest number of the set that is `from` or more.

```vyrn
import { BitSet } from "std/collections/bit-set"

fn sum(s: BitSet) -> Int64 {
    let mut total = 0
    let mut at = 0
    while let Some(k) = s.next(at) {
        total += k
        at = k + 1
    }
    return total
}
```

## BitSet.toArray

```vyrn
fn BitSet.toArray(self: BitSet) -> Array<Int64>
```

The numbers of the set, the smallest first.

## BitSet.addAll

```vyrn
fn BitSet.addAll(modify self: BitSet, other: BitSet) -> Unit
```

Adds every number of `other`.

## BitSet.keepAll

```vyrn
fn BitSet.keepAll(modify self: BitSet, other: BitSet) -> Unit
```

Removes every number that `other` does not hold.

## BitSet.removeAll

```vyrn
fn BitSet.removeAll(modify self: BitSet, other: BitSet) -> Unit
```

Removes every number of `other`.

## BitSet.union

```vyrn
fn BitSet.union(self: BitSet, other: BitSet) -> BitSet
```

The numbers of either set.

## BitSet.intersection

```vyrn
fn BitSet.intersection(self: BitSet, other: BitSet) -> BitSet
```

The numbers both sets hold.

## BitSet.difference

```vyrn
fn BitSet.difference(self: BitSet, other: BitSet) -> BitSet
```

The numbers of this set that `other` does not hold.

## BitSet.isSubsetOf

```vyrn
fn BitSet.isSubsetOf(self: BitSet, other: BitSet) -> Bool
```

Whether `other` holds every number of this set.

## BitSet.clear

```vyrn
fn BitSet.clear(modify self: BitSet) -> Unit
```

Removes every number and keeps the memory.
