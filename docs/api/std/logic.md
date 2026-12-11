# std/logic

The logic's own types and the definitions theorems read: a value of a
type declared here exists only in proofs. Each type is the inductive of
the same name in the logic kernel's export of std/logic, and each impl
member is the export's definition of the same name, which the kernel
checks against the body here.

## Nat

```vyrn
type Nat = enum { Zero, Succ(Nat) }
```

A natural number: zero, or the successor of one. An integer literal
expected as a `Nat` builds one.
