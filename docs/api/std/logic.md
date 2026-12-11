# std/logic

The logic's own types: a value of a type declared here exists only in
proofs.

## Nat

```vyrn
type Nat = enum { Zero, Succ(Nat) }
```

A natural number: zero, or the successor of one. An integer literal
expected as a `Nat` builds one.
