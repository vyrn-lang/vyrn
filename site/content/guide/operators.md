---
title: "Operators on your types"
description: "Define `+`, `*`, `<`, `[]` and other operators for your own types."
group: "Abstractions"
order: 2
---

## Add an operator {#add}

[operators](../../guide/operators.vyrn)

`coffee * 3` calls `coffee.mul(3)`, and `+` calls `add`. The right side can have a different type from the left, as in `Money * Int64`.

`Ord` has one required method, `less`. `>`, `<=` and `>=` are derived from it.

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

`&&`, `||` and `??` have no protocol. They skip their right side in some cases, and a method call evaluates all its arguments.

## Several operands {#several}

One type can have several `impl`s of an operator with different right sides, for example `Matrix * Matrix` and `Matrix * Vector`. For `2.0 * v`, write `impl Mul for Float64` in the module of the vector type.

If a literal fits two of the `impl`s, the call is a compile error that names both.

## Large values {#assign}

`a + b` creates a new value. For a type that owns a large buffer, also implement `AddAssign`. It is used when the left side is not needed afterwards, as in `total = total + x`, and adds into the existing buffer.

## Keep it honest {#honest}

A reader who sees `a + b` assumes an addition. Use a named method for an operation that is something else.
