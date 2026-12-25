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

## lengthSnoc

```vyrn
theorem lengthSnoc<V>(xs: List<V>, v: V) where lengthOf(snoc(xs, v)) == Succ(lengthOf(xs))
```

A push adds one element.

## elementSnoc

```vyrn
theorem elementSnoc<V>(xs: List<V>, v: V, d: V) where elementAt(snoc(xs, v), lengthOf(xs), d) == v
```

The element at the old lengthOf after a push is the pushed value.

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

## lastFrom

```vyrn
fn lastFrom<V>(h: V, t: List<V>) -> V
```

The last of `h` and the elements of `t` after it.

## lastOf

```vyrn
fn lastOf<V>(d: V, xs: List<V>) -> V
```

The last element of `xs`, or `d` where it is empty.

## atMostOne

```vyrn
fn atMostOne<V>(xs: List<V>) -> Prop
```

At most one element: every order holds of it.

## precedes

```vyrn
fn precedes<V>(r: fn(V, V) -> Bool, a: V, b: V) -> Prop
```

`a` is before `b` under `r`.

## notAfter

```vyrn
fn notAfter<V>(r: fn(V, V) -> Bool, a: V, b: V) -> Prop
```

`a` is not after `b` under `r`.

## flipped

```vyrn
fn flipped<V>(r: fn(V, V) -> Bool) -> fn(V, V) -> Bool
```

`r` with its operands swapped: the order reversed.

## keysBefore

```vyrn
fn keysBefore<V>(ks: List<fn(V, V) -> Bool>, a: V, b: V) -> Bool
```

Whether `a` is before `b` by `ks` in turn: the first key on which they
differ decides.

## lexicographic

```vyrn
fn lexicographic<V>(ks: List<fn(V, V) -> Bool>) -> fn(V, V) -> Bool
```

The order that compares by `ks` in turn.

## intBefore

```vyrn
fn intBefore(x: Int, y: Int) -> Bool
```

Whether `x < y`, by sign and then by the natural number each holds.

## intKey

```vyrn
fn intKey<V>(g: fn(V) -> Int) -> fn(V, V) -> Bool
```

An integer key: `a` before `b` where `g(a) < g(b)`.

## boolBefore

```vyrn
fn boolBefore(x: Bool, y: Bool) -> Bool
```

Whether `x` is before `y` where `false` is before `true`.

## boolKey

```vyrn
fn boolKey<V>(g: fn(V) -> Bool) -> fn(V, V) -> Bool
```

A Bool key: `false` before `true`.

## bytesBefore

```vyrn
fn bytesBefore(xs: List<Nat>, ys: List<Nat>) -> Bool
```

Whether the bytes `xs` are before `ys`: the first byte on which they
differ decides, and a prefix is before what extends it.

## bytesKey

```vyrn
fn bytesKey<V>(g: fn(V) -> List<Nat>) -> fn(V, V) -> Bool
```

A byte-string key, compared bytewise.
