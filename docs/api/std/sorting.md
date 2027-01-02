# std/sorting

Orders, the comparison under one, and the functions that sort by one.
`Asc`, `Desc`, `Then`, `Elem`, `Order`, `before`, `sorted` and `strict`
are compiler-known: an order is a type, never a value, and only `Asc`,
`Desc` and `Then` make one.

## Asc

```vyrn
type Asc<T> = Never
```

The ascending order of `T`: by each named field in turn, or by `T`'s own
value with no field. `Asc<Person, age>` orders people by age. A key is
an integer, a `Bool` or a `String`; `String`s compare bytewise.

## Desc

```vyrn
type Desc<O> = Never
```

The order `O` reversed.

## Then

```vyrn
type Then<A, B> = Never
```

The order `A`, then `B` among the values `A` ties. `A` and `B` order one
type.

## Elem

```vyrn
type Elem<O> = Never
```

The type the order `O` compares: `Elem<Asc<Person, age>>` is `Person`.

## Order

```vyrn
protocol Order
```

The bound of a type parameter that stands for an order. `Asc`, `Desc` and
`Then` satisfy it, and nothing else does.

## before

```vyrn
fn before<O: Order>(a: Elem<O>, b: Elem<O>) -> Bool
```

Whether `a` is strictly before `b` under `O`. Two values tie under `O`
when neither is before the other.

## sorted

```vyrn
fn sorted<O: Order>(xs: Array<Elem<O>>) -> Bool where value ==> all(k in 1..xs.length, !before<O>(xs[k], xs[k - 1])) where !value ==> any(k in 1..xs.length, before<O>(xs[k], xs[k - 1]))
```

Whether no value of `xs` is before the one ahead of it under `O`. In a
clause it states a fact the prover tracks and nothing checks at run time.

## strict

```vyrn
fn strict<O: Order>(xs: Array<Elem<O>>) -> Bool where value ==> all(k in 1..xs.length, before<O>(xs[k - 1], xs[k])) where !value ==> any(k in 1..xs.length, !before<O>(xs[k - 1], xs[k]))
```

Whether each value of `xs` is before the next under `O`: sorted, with no
two values that tie.

## sort

```vyrn
fn sort<O: Order>(xs: consume Array<Elem<O>>) -> Array<Elem<O>> where sorted<O>(value)
```

`xs` sorted by `O`, stably: values that tie keep their order. A merge
sort: about `n log2 n` comparisons, and `n - 1` if `xs` is sorted.

## insertSorted

```vyrn
fn insertSorted<O: Order>(xs: consume Array<Elem<O>> where sorted<O>(value), v: consume Elem<O>) -> Array<Elem<O>> where sorted<O>(value)
```

The sorted `xs` with `v` inserted after every value it is not before.

## mergeSorted

```vyrn
fn mergeSorted<O: Order>(a: consume Array<Elem<O>> where sorted<O>(value), b: consume Array<Elem<O>> where sorted<O>(value)) -> Array<Elem<O>> where sorted<O>(value)
```

The sorted `a` and `b` as one sorted array. Of two values that tie, `a`'s
comes first.

## dedupSorted

```vyrn
fn dedupSorted<O: Order>(xs: consume Array<Elem<O>> where sorted<O>(value)) -> Array<Elem<O>> where strict<O>(value)
```

The sorted `xs` with each run of values that tie under `O` cut to its
first.

## lowerBound

```vyrn
fn lowerBound<O: Order>(xs: Array<Elem<O>> where sorted<O>(value), v: Elem<O>) -> Int64 where 0 <= value && value <= xs.length
```

The first position in the sorted `xs` whose value `v` is not after: the
count of values before `v`. Binary search.
