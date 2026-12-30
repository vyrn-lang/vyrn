---
title: "Operators on your types"
description: "Define `+`, `*`, `<`, `[]` and other operators for your own types."
group: "Abstractions"
order: 2
---

## Add an operator {#add}

[operators](../../guide/operators.vyrn)

1. `impl Add for Money` Called for `a + b`.
2. `fn mul(self, times: Int64)` The right side can have a different type from the left.
3. `impl Ord for Money` Requires `less`. The operators `>`, `<=` and `>=` are derived from it.
4. `coffee * 3` Calls `coffee.mul(3)`.

## Which protocol for which operator {#list}

| Operator | Protocol |
| --- | --- |
| `+` `-` `*` `/` `%` | `Add`, `Sub`, `Mul`, `Div`, `Rem` |
| `-a` | `Neg` |
| `==` `!=` | `Eq` |
| `<` `>` `<=` `>=` | `Ord` |
| `&` `\|` `^` `<<` `>>` | `BitAnd`, `BitOr`, `BitXor`, `Shl`, `Shr` |
| `~a` | `BitNot` |
| `x[i]` | `Index` |
| `x[i] = v` | `IndexStore` |

The logical operators and `??` have no protocol. They skip their right side in some cases, and a method call evaluates all its arguments.

## Several operands {#several}

One type can have several `impl`s of an operator with different right sides:

| Expression | Write |
| --- | --- |
| `matrix * matrix` | `impl Mul for Matrix` with `other: Matrix` |
| `matrix * vector` | `impl Mul for Matrix` with `other: Vector` |
| `2.0 * vector` | `impl Mul for Float64`, in the module of the vector type |

If a literal fits two of them, the call is a compile error that names both.

## Large values {#assign}

`a + b` creates a new value. For a type that owns a large buffer, also implement `AddAssign`, which adds into the existing buffer. It is used when the left side is not needed afterwards:

```vyrn
total = total + x
```

## Keep it honest {#honest}

A reader who sees `a + b` assumes an addition. Use a named method for an operation that is something else.
