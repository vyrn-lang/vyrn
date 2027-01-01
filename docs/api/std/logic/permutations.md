# std/logic/permutations

Permutations: `perm(xs, ys)` states in a clause that two arrays hold the
same values, each as many times, so a sort states that it loses none.

## perm

```vyrn
fn perm<V>(xs: List<V>, ys: List<V>) -> Prop
```

Whether `xs` and `ys` hold the same values, each as many times: every
predicate holds of as many elements of one as of the other. An array in a
clause reads as the list of its elements.

## permSelf

```vyrn
theorem permSelf<V>(xs: List<V>) where perm(xs, xs)
```

Every array is a permutation of itself.

## permTrade

```vyrn
theorem permTrade<V>(xs: List<V>, ys: List<V>, i: Nat, j: Nat, d: V) where below(i, lengthOf(xs)) == true ==> below(j, lengthOf(xs)) == true ==> perm(xs, ys) ==> perm(replaceAt(replaceAt(xs, i, elementAt(xs, j, d)), j, elementAt(xs, i, d)), ys)
```

Two stores that trade two elements keep a permutation.
