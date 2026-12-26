---
title: "Operators on your types"
description: "`+`, `*`, `<` and the others work on your own types. Each is a method, and the operand's type picks which one runs."
group: "Abstractions"
order: 2
---

## Add an operator {#add}

[operators](../../guide/operators.vyrn)

`a + b` calls `a.add(b)`. The operand and the result may each have another type, as in `coffee * 3`.

With `Ord` you write `less`, and `<`, `>`, `<=` and `>=` all follow from it.

## Which protocol for which operator {#list}

- `+ - * / %` are `Add`, `Sub`, `Mul`, `Div` and `Rem`, and `-a` is `Neg`.
- `== !=` are `Eq`, and `< > <= >=` are `Ord`.
- `& | ^ << >>` are `BitAnd`, `BitOr`, `BitXor`, `Shl` and `Shr`, and `~a` is `BitNot`.
- `x[i]` is `Index`, and `x[i] = v` is `IndexStore`.

`&&`, `||` and `??` cannot be changed, because they do not always run their right side.

## Several operands {#several}

A type may have several `impl`s of one operator, each for another operand: a matrix times a matrix, and a matrix times a vector. `2.0 * v` works too, with `impl Mul for Float64` beside your vector type.

If two of them fit a literal equally well, the call is refused, and the message names both.

## Large values {#assign}

`a + b` makes a new value. For a type with a big buffer, add `AddAssign`. The compiler then adds in place wherever nobody needs the old value, and `total = total + x` allocates nothing. Your code does not change.

## Keep it honest {#honest}

Readers expect `+` to act like addition. For anything else, a method with a name is clearer.
