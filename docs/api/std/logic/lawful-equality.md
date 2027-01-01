# std/logic/lawful-equality

Lawful equality and hashing: the protocols whose impls prove `==` is
equality and `hash` respects it, with proofs for each integer width.

The logic decides `a == b` on a type with a `LawfulEq` impl by its `eq`,
and a fact about a map's key reads the laws of both protocols.

## foldStop

```vyrn
theorem foldStop(p: Bool, rest: Bool) where (if !p { p } else { rest }) == (p && rest)
```

The law of a fold that stops at the first `false`, as a derived `Eq`
does: stopping at `p` or going on to `rest` is `p && rest`.

## LawfulEq

```vyrn
protocol LawfulEq
```

An `Eq` whose `==` is equality: a value equals itself, and two values
it calls equal are the same value. A fact about a map's key reads it.

An impl that writes no proof is given these: they hold for an `==` that
`Eq`'s derivation wrote over fields whose own `==` is lawful, by
`foldStop`.

### `theorem reflexive(a: Self) where a.eq(a) == true`

### `theorem sound(a: Self) where forall b: Self, a.eq(b) == true ==> a == b`

## LawfulHash

```vyrn
protocol LawfulHash
```

A `Hashable` whose `hash` gives values `==` calls equal the same hash,
so a map finds a key by any value equal to it.

An impl that writes no proof is given one: `==` is equality by
`LawfulEq`, so equal values are one value, with one hash.

### `theorem respects(a: Self) where forall b: Self, a.eq(b) == true ==> a.hash() == b.hash()`
