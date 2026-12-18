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

## popped

```vyrn
fn popped<V>(a: List<V>, b: List<V>, o: Option<V>) -> Prop
```

What a pop states: `o` is `None` and `b` is empty, or `o` holds the last
element of `a` and `b` is the rest.

## extended

```vyrn
fn extended<V>(d: V, t: List<V>, xs: List<V>, v: V) -> Prop
```

What an extension's clauses state of its result `t`: one element
longer than `xs`, `xs` its first elements, and `v` the element after
them.

## truncated

```vyrn
fn truncated<V>(d: V, old: List<V>, xs: List<V>, o: Option<V>) -> Prop
```

What a truncation's clauses state of `xs`, cut from `old`: where it took
`y`, that `old` extends `xs` by `y`; where it took nothing, that `xs` is
empty.

## weak

```vyrn
fn weak<V>(r: fn(V, V) -> Bool) -> Prop
```

`r` is a strict weak order, as a `before` relation: nothing is before
itself, before is transitive, and anything falls before or after a
pair in order.
