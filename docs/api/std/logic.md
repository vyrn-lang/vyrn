# std/logic

The logic's own types and the definitions theorems read: a value of a
type declared here exists only in proofs. The logic kernel takes each
type and impl member from the declaration here.

## Nat

```vyrn
type Nat = enum { Zero, Succ(Nat) }
```

A natural number: zero, or the successor of one. An integer literal
expected as a `Nat` builds one.

## Int

```vyrn
type Int = enum { OfNat(Nat), NegSucc(Nat) }
```

An integer: a natural number, or the negative successor of one, so
`NegSucc(n)` is `-(n + 1)` and every integer has one form.

## List

```vyrn
type List = enum { Nil, Cons(T, List<T>) }
```

A list: empty, or a head before a list.

## append

```vyrn
fn append<T>(xs: List<T>, ys: List<T>) -> List<T>
```

The elements of `xs`, then those of `ys`.

## reverse

```vyrn
fn reverse<T>(xs: List<T>) -> List<T>
```

The elements of `xs` in reverse order.
