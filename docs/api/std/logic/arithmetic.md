# std/logic/arithmetic

Arithmetic in the logic, proved in Vyrn: the laws a number type states, and the theorems the `ring` and `omega` tactics rest on.

## Semiring

```vyrn
protocol Semiring
```

A type with a sum, a product and the natural numbers in it, which `ring`
proves equations over.

### `theorem sumSwap(a: Self, b: Self) where a + b == b + a`

### `theorem sumGroup(a: Self, b: Self, c: Self) where (a + b) + c == a + (b + c)`

### `theorem sumZero(a: Self) where Self.fromNat(Zero) + a == a`

### `theorem timesSwap(a: Self, b: Self) where a * b == b * a`

### `theorem timesGroup(a: Self, b: Self, c: Self) where (a * b) * c == a * (b * c)`

### `theorem timesSum(a: Self, b: Self, c: Self) where a * (b + c) == a * b + a * c`

### `theorem timesZero(a: Self) where Self.fromNat(Zero) * a == Self.fromNat(Zero)`

### `theorem timesOne(a: Self) where Self.fromNat(Succ(Zero)) * a == a`

### `theorem numberNext(n: Nat) where Self.fromNat(Succ(n)) == Self.fromNat(n) + Self.fromNat(Succ(Zero))`

## Ordered

```vyrn
protocol Ordered
```

A [`Semiring`](#semiring) with an order that its sum keeps and that has nothing
between a value and the next, which `omega` proves orders over.

### `theorem loose(a: Self, b: Self) where a < b ==> a <= b`

### `theorem reach(a: Self, b: Self, c: Self) where a <= b ==> b <= c ==> a <= c`

### `theorem shift(a: Self, b: Self, c: Self) where a <= b ==> a + c <= b + c`

### `theorem next(a: Self, b: Self) where a < b ==> a + Self.fromNat(Succ(Zero)) <= b`

### `theorem rise(a: Self) where a < a + Self.fromNat(Succ(Zero))`

### `theorem meet(a: Self, b: Self) where a <= b ==> b <= a ==> a == b`

## Ring

```vyrn
protocol Ring
```

A [`Semiring`](#semiring) whose sums can be undone, so `ring` and `omega` also read
`-` over it.

### `theorem restore(a: Self, b: Self) where (a - b) + b == a`

### `theorem undo(a: Self, b: Self) where (a + b) - b == a`

## Natural

```vyrn
protocol Natural
```

An [`Ordered`](#ordered) type with nothing below zero, which `omega` then uses of
every value.

### `theorem floor(a: Self) where Self.fromNat(Zero) <= a`

## falseOf

```vyrn
theorem falseOf(p: Bool) where p != true ==> p == false
```
