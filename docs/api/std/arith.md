# std/arith

Arithmetic on the logic's naturals, proved in Vyrn: the theorems the `ring` and `omega` tactics rest on.

## Term

```vyrn
type Term = enum { Num(Nat), Atom(Nat), Plus(Term, Term), Times(Term, Term) }
```

An arithmetic expression: a number, an atom by its place in a context,
a sum or a product.

## atomAt

```vyrn
fn atomAt(ctx: List<Nat>, i: Nat) -> Nat
```

The atom at `i` of the context `ctx`, zero past its end.

## denote

```vyrn
fn denote(ctx: List<Nat>, t: Term) -> Nat
```

The number `t` denotes, its atoms read from `ctx`.

## Facts

```vyrn
type Facts = enum { NoFacts, Fact(Term, Term, Facts) }
```

Orders a certificate may use, each a side at most the other.

## holds

```vyrn
fn holds(ctx: List<Nat>, fs: Facts) -> Prop
```

That each order of `fs` holds of the atoms of `ctx`.

## Cert

```vyrn
type Cert = enum { Sum(List<Nat>, Nat, Term), Cut(List<Nat>, Nat, Nat, Term, Term, Term, Cert) }
```

`omega`'s certificate of an order from others.
