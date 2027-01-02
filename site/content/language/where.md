---
title: "Conditions"
description: "Every rule of where in Vyrn: on types, parameters, results and let, when it is checked, and types with a value."
group: "Conditions"
order: 1
---

## Types with a rule {#types}

A `where` after a type adds a rule about `value`. [Conditions with where](/guide/where.html) explains it with complete programs.

```vyrn
type Port = Int64 where 1 <= value <= 65535
type Slug = String where value =~ "[a-z]+(-[a-z]+)*"
type User = {
    name: String where value.byteLength >= 3,
    from: Int64,
    until: Int64,
} where inOrder: from < until
```

| A rule can use | Notes |
| --- | --- |
| comparisons, `&&`, `\|\|`, arithmetic | |
| `value.byteLength`, `=~` | for text |
| a function of the same module | It returns a `Bool` and does nothing else, and each value is checked at run time. |
| the fields by name | in a rule after the closing brace |

- `where` can be repeated. All rules have to hold.
- `where adult: value >= 18` names a rule. The name appears in messages as `User.age.adult`. Two rules of a type, or a rule and a field, cannot share a name.
- A record with type parameters can have a rule over its fields. `type Small<T> = Array<T> where ..` is refused.
- A `String` type whose pattern matches no text is refused.

## When a rule is checked {#checks}

| Situation | Result |
| --- | --- |
| a constant that keeps the rule | no check |
| a constant that breaks it | refused |
| a value that is known to keep it, from an `if` or from another rule | no check |
| any other value | checked where it enters the type. The program stops if it fails. |
| `Port(n)` | a `Port`. The program stops if the rule fails. |
| `Port?(n)` | an `Option<Port>`, `None` if the rule fails |

A value enters a type at a `let` with the type, an assignment, an argument, a return, a field, an element and an insert into a map. A comparison with a constant that the type can never hold is refused.

## The type below {#base}

- A `Port` can be used as an `Int64`. `let mut n: Int64 = port` has no rule.
- It has the methods and protocols of `Int64`. Its own methods come first.
- It is read through the type below, but not changed through it. A `modify` parameter of the type below is refused, unless the function promises the rule in its result.
- A store into an element, or a removal such as `pop`, is refused. `s.push(v)` has to keep the rule.
- In a generic function, `v + v` for a `T` is checked if `T` has a rule.

## Change several fields {#groups}

Statements directly after each other that change fields of one record form a group. The rule after the closing brace is checked once, after the last of them:

```vyrn
type Columns = { a: Array<Int64>, b: Array<Int64> } where a.length == b.length

fn add(c: modify Columns, x: Int64, y: Int64) {
    c.a.push(x)
    c.b.push(y)
}
```

- Any other statement ends the group. A branch of an `if` or a `match` continues it.
- No statement inside the group may read the whole record.
- For a `modify` parameter, the group calls no function of the program and has no `?`.
- A group that always breaks the rule is refused.
- `c.a[i] = v` needs no check if the rule reads only the length.
- For a field of module state, or of a record inside another, build the record again instead.

## Values as types {#literal-types}

A literal is the type of that one value:

```vyrn
type Method = "GET" | "POST"
type Missing = 404 | 410

fn isGet(m: Method) -> Bool {
    return m == "GET"
}
```

- Text, integers and `Bool`s can be types.
- A `Method` can be used as a `String`. Another `String` is checked where it enters.
- As a type argument, one integer is a size: `Array<Int64, 8>`.

## Join types with a rule {#joins}

`Port | Age` is a number that keeps at least one of the two rules.

- All members have the same scalar type below. `Port | Int64` is `Int64`.
- An `if` whose branches are a `Port` and an `Age` has this type.
- It has no constructor and takes no `where` of its own.
- Where a `Port` is needed, such a value is checked again.

## Parameters {#parameters}

```vyrn
fn at(xs: Array<Int64>, i: Int64 where 0 <= value < xs.length) -> Int64 {
    return xs[i]
}
```

A call has to keep the condition. If the compiler cannot prove it, the call checks it, and the function can rely on it.

| One side of a comparison | |
| --- | --- |
| a sum of integers, `value` and parameters before it | `value + 1` |
| a length: `.length`, `.byteLength` | `b.length`, `t.shape.length` |
| a term times a fixed number | `2 * value` |
| a size parameter of the function | `value + N / 8 <= b.length` |

- `&&` joins comparisons. A product of two values is refused outside a [proof](/language/facts.html#body-proofs).
- The sums are over whole numbers without a limit. A check fails if a side leaves the range of `Int64`.
- `.length` of your own type works if its method promises a length: `fn length(self) -> Int64 where value == self.data.length`.
- A condition on a `modify` parameter has to hold after each change as well.
- Conditions that contradict each other are reported as a warning.
- A function with such a condition is no function value, no `gen fn` and no `export extern fn`.

## Results {#results}

```vyrn
fn add(xs: modify Array<Int64>, v: Int64) -> Unit where xs.length == old(xs.length) + 1 {
    xs.push(v)
}
```

- `value` is the result. Each `read` and `modify` parameter can be used.
- A `modify` parameter stands for its value at the return. `old(e)` is the value of `e` at the call.
- `||` and `!` describe up to eight cases, of which one has to hold. The caller leaves out those that it knows to be false.
- Each return is checked, unless it is proved. A caller uses the promise without a check.
- `-> Unit where ..` about parameters alone is a lemma. A call proves the statement for the caller, and costs nothing at run time if it is proved.
- `where K: LawfulHash => ..` applies only for types with that protocol. All `where`s of one result have the same limit, or none has one.

[Facts](/language/facts.html) adds promises about functions, cases and all elements.

## Local values {#let}

`let i: Int64 where 0 <= value < xs.length = 0` keeps its condition until the last use of `i`:

- A change of `i` is checked, unless it is proved.
- A change of `xs` has to be proved. `xs.push(v)` is accepted, and `xs.pop()` is refused while `i` is read later.
- A new `let` without the condition ends the promise. What is known about the value stays.

## Types that take a value {#value-types}

A parameter in small letters is a value. It gives a condition a name:

```vyrn
type Index<xs: Array<T>> = Int64 where 0 <= value < xs.length

fn find(xs: Array<Int64>, x: Int64) -> Option<Index<xs>> {
    for i in 0..xs.length {
        if xs[i] == x {
            return Some(i)
        }
    }
    return None
}

fn at(xs: Array<Int64>, i: Index<xs>) -> Int64 {
    return xs[i]
}
```

| Place | Rule |
| --- | --- |
| a parameter | The argument is a parameter before it, a field of one, its `.length`, or `self`. |
| a result | The argument is a parameter. |
| an `Option` in a result | Each `Some` has to be proved. |
| a `let` | The argument is a local name. A change of it has to keep the condition. |
| a field | The argument is another field: `type Cursor = { xs: Array<Int64>, at: Index<xs> }`. It is always proved, never checked. |

- `Index<xs>(i)` and `Index<xs>?(i)` check a value, as for other types with a rule.
- The parameter can be limited by a protocol: `type Key<m: Contains> = m.Key where m.has(value)`. Such a type has no constructor.
- It is refused in other places, and for an argument that is no name, such as `Index<3>`.
- After `let ys = xs`, the promise is about `ys`. After `consume xs`, it is gone.

## Other names for a type {#aliases}

- `type Id = Int64` is another name, not a new type. `Id(x)` converts as `Int64(x)` does.
- A name can include arguments and take its own: `type Row<N: UInt32> = Array<Float32, N>`.
- Another name of a record also builds it: after `type Names = Bag<String>`, `Names { .. }` works.
- It cannot refer to itself.
- For a new type, use a type with a rule, or a generic record with an argument of its own.

## Text from a fixed set {#finite}

- A pattern such as `"red|blue"` allows a fixed number of texts.
- If each value inserted into a text has such a type, the compiler compares the result with the expected type: it is proved, or refused with a text that does not fit.
- No check runs.

## Read a rule {#schema}

`schemaOf<T>()` returns the name, the limits, the pattern and the documentation of one type with a rule. `jsonSchema<T>()` writes a JSON Schema for any type:

| Type | In the schema |
| --- | --- |
| a union of records | `oneOf` |
| joined types with rules | `anyOf` |
| one literal, several literals | `const`, `enum` |
| documentation with `///` | `description` |

Both are computed while compiling. They are refused for a type parameter and for a rule that calls a function.
