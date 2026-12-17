# std/lawful

Lawful equality: the protocol whose impls prove `==` is equality, and
its proofs for the logic's numbers and each run-time integer width.

The logic decides `a == b` on a type with a `LawfulEq` impl by its `eq`,
and a fact about a map's key reads the impl's laws.

## LawfulEq

```vyrn
protocol LawfulEq
```

An `Eq` whose `==` is equality: a value equals itself, and two values
it calls equal are the same value. A fact about a map's key reads it.
