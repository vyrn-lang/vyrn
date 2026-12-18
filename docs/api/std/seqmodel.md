# std/seqmodel

The logic's model of an array: a list of its elements, and the
theorems the fact judgment's certificates read about a push, a store,
a prefix and a suffix of one.

## lengthOf

```vyrn
fn lengthOf<V>(xs: List<V>) -> Nat
```

The number of elements of `xs`.

## elementAt

```vyrn
fn elementAt<V>(xs: List<V>, i: Nat, d: V) -> V
```

Element `i` of `xs`, or `d` where `i` is past its end.

## snoc

```vyrn
fn snoc<V>(xs: List<V>, v: V) -> List<V>
```

`xs` followed by `v`: a push.

## takeN

```vyrn
fn takeN<V>(xs: List<V>, n: Nat) -> List<V>
```

The first `n` elements of `xs`, or all of them where it has fewer.

## dropN

```vyrn
fn dropN<V>(xs: List<V>, n: Nat) -> List<V>
```

`xs` without its first `n` elements.

## replaceAt

```vyrn
fn replaceAt<V>(xs: List<V>, i: Nat, v: V) -> List<V>
```

`xs` with element `i` replaced by `v`; `xs` itself where `i` is past its end.

## below

```vyrn
fn below(i: Nat, n: Nat) -> Bool
```

Whether `i < n`, decided by recursion on both.
