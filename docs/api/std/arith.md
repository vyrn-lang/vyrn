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

## Term

```vyrn
type Term = enum { Num(Nat), Atom(Nat), Plus(Term, Term), Times(Term, Term) }
```

An arithmetic expression: a number, an atom by its place in a context,
a sum or a product.

## atomAt

```vyrn
fn atomAt<T>(ctx: List<T>, i: Nat) -> T
```

The atom at `i` of the context `ctx`, zero past its end.

## denote

```vyrn
fn denote<T>(ctx: List<T>, t: Term) -> T
```

The number `t` denotes, its atoms read from `ctx`.

## Facts

```vyrn
type Facts = enum { NoFacts, Fact(Term, Term, Facts) }
```

Orders a certificate may use, each a side at most the other.

## holds

```vyrn
fn holds<T>(ctx: List<T>, fs: Facts) -> Prop
```

That each order of `fs` holds of the atoms of `ctx`.

## Cert

```vyrn
type Cert = enum { Sum(List<Nat>, Nat, Nat), Cut(List<Nat>, Nat, Nat, Term, Term, Nat, Cert) }
```

`omega`'s certificate of an order from others: a weighted sum of them, or
a weighted sum of them divided and rounded, which the rest may use.
