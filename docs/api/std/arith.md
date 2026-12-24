# std/arith

Arithmetic in the logic, proved in Vyrn: the laws a number type states, and the theorems the `ring` and `omega` tactics rest on.

## Semiring

```vyrn
protocol Semiring
```

A type with a sum, a product and the natural numbers in it, which `ring`
proves equations over.

## Ordered

```vyrn
protocol Ordered
```

A [`Semiring`](#semiring) with an order that its sum keeps and that has nothing
between a value and the next, which `omega` proves orders over.

## Ring

```vyrn
protocol Ring
```

A [`Semiring`](#semiring) whose sums can be undone, so `ring` and `omega` also read
`-` over it.

## Natural

```vyrn
protocol Natural
```

An [`Ordered`](#ordered) type with nothing below zero, which `omega` then uses of
every value.
