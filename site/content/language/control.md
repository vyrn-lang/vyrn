---
title: "Control flow and patterns"
description: "If, while, for, match, if let and let else in Vyrn, and every kind of pattern with its rules."
group: "Values"
order: 4
---

## If {#if}

```vyrn
fn size(n: Int64) -> String {
    return if n > 9 { "big" } else { "small" }
}
```

- The condition is a `Bool`.
- As a value, each branch is one expression in braces, and `else` is required.

## Loops {#loops}

| Form | Runs |
| --- | --- |
| `while cond { .. }` | as long as `cond` is true |
| `for x in xs { .. }` | for each element of an array, a stream, a `String` (its bytes), a map (its keys) or a type with `Iterate` |
| `for i in a..b { .. }` | for each integer from `a` to the one before `b` |
| `while let pattern = value { .. }` | as long as the pattern matches. The value is computed once per turn. |

- `break` and `continue` apply to the innermost loop. They take no label.
- Both ends of `a..b` have one integer type and are read once, `a` first. If `b` is not above `a`, the body does not run.
- In the body, the compiler knows `a <= i < b`, so `xs[i]` needs no check while `xs` keeps its length.
- `a..b` is no value. It stands in a `for`, in a pattern and in a [quantifier](/language/facts.html#quantifiers).
- An endless loop is `while true`.

## Match {#match}

`match` chooses the first arm that fits, and has to cover every value:

```vyrn
type Circle = { r: Int64 }
type Rect = { w: Int64, h: Int64 }
type Dot = {}
type Shape = Circle | Rect | Dot

fn name(s: Shape) -> String {
    return match s {
        Circle(r) => "circle of radius \{r}",
        Rect(w, h) => "\{w} by \{h}",
        Dot => "a point",
    }
}
```

- A missing case is refused with its name, and so is an arm that no value can reach.
- All arms have one type, or [types with a rule](/language/where.html#joins) over one scalar type. An arm that calls `panic` fits any type.
- As a statement, an arm can be a block: `Rect(w, h) => { .. }`. A block arm has no value.
- `match consume s { .. }` moves the contents out of `s`.

## Patterns {#patterns}

| Pattern | Matches |
| --- | --- |
| `Circle(r)` | this case, and binds its fields in order |
| `Circle { r }`, `User { name, age: 0 }` | this case, and the named fields. The others can have any value. |
| `_` | any value |
| `n` | any value, and binds it |
| `0`, `'a'`, `"GET"`, `true` | this value of an integer, a `String` or a `Bool` |
| `0..10`, `'0'..='9'` | the integers in the range, without and with its end |
| `A \| B` | one of them. Each side binds the same names with the same types. |
| `(a, b)` | a [tuple](/language/records.html#tuples) |
| `Some(Circle(r))` | nested patterns, to any depth |

- On a field, a name with a capital letter is a case without fields, and any other name is a new binding.
- A binding with the name of a case of the field's own union is refused. To match a case written in small letters, add parentheses: `Some(red())`.
- A field whose type is a single literal is left out of a pattern.
- Floats and arrays have no literal patterns. A literal that the type cannot hold is refused.
- A pattern binds each name once, and no private field of another module.
- One `match` can stand for at most 1024 combinations of alternatives.

## When a wildcard is needed {#wildcard}

| Type | Needs `_` |
| --- | --- |
| a union, a `Bool`, a type such as `"GET" \| "POST"` | no, if each value has an arm |
| an integer | no, if the ranges cover every value of the type |
| another `String` | yes |

- `_` and a binding inside a case do not stand for cases that have no arm.
- After `Some(Red) => ..`, write `Some(Green | Blue) => ..` instead of `Some(_) => ..`.

## If let and let else {#iflet}

```vyrn
fn firstWord(text: String) -> String {
    let Some(at) = text.indexOf(" ") else {
        return text.copy()
    }
    if let Ok(word) = text.slice(0, at) {
        return word
    }
    return ""
}
```

- `if let` tests one pattern. Its `else` runs for every other value.
- `let pattern = value else { .. }` binds for the rest of the block. The `else` has to leave the block.
- Without `else`, a `let` whose pattern does not match stops the program with the file and the line. A pattern with alternatives is refused there.

## Patterns in other places {#places}

A record or a tuple always has the same form, so its pattern can stand in a `let`, a `for` or a lambda:

```vyrn
type User = { name: String, age: Int64 }

fn names(users: Array<User>) -> Array<String> {
    let mut out: Array<String> = []
    for User { name } in users {
        out.push(name.copy())
    }
    return out
}
```

- `(a, b) -> ..` is a lambda with two parameters. For one tuple, write `((a, b)) -> ..`.
- `let User { name } = consume u` moves `name` out of `u` and frees the rest. Without `consume`, the binding refers to the field of `u`.
- `match (x, y) { .. }` looks at two values at once and builds no tuple.
