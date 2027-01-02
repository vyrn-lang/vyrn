---
title: "Text"
description: "Strings, positions in bytes, interpolation, tagged text and regular expression matches in Vyrn."
group: "Values"
order: 3
---

## Strings {#strings}

A `String` is valid UTF-8.

| Expression | Result |
| --- | --- |
| `s.byteLength` | the length in bytes, without a walk over the text |
| `s.charCount()` | the number of Unicode characters, counted |
| `s[i]` | the byte at position `i`, a `UInt8` |
| `s.bytes()` | all bytes as an `Array<UInt8>` |
| `a + b` | both texts joined |
| `a == b`, `a < b` | compares the bytes |
| `x.toString()` | the text of a number, a `Bool` or a type with `Show` |

- Every position in a string function is a byte position.
- `for b in s` visits the bytes, not the characters.
- `stringFromBytes(b)` of [std/text](/docs/std/text.html) returns a `Result`, because bytes can be invalid UTF-8.

[std/strings](/docs/std/strings.html) lists the methods, such as `split` and `trim`.

## Insert values {#interpolation}

`\{x}` inside a string inserts the text of `x`. Plain braces are ordinary characters:

```vyrn
fn area(w: Int64, h: Int64) -> String {
    return "{\{w} by \{h}} is \{w * h}"
}
```

- A value can be inserted if it is a number, a `Bool`, a `String` or a type with [`Show`](/language/protocols.html#implied).
- `print` takes the same values.

## Tagged text {#tags}

A function name directly before a string is a tag. `tag"a \{x} b"` calls `tag(["a ", " b"], [x])`:

- The fixed parts arrive as an `Array<String>`. There is one more part than values.
- The values arrive as an `Array<Value>`, where `Value` is `IntVal | StrVal | BoolVal`.
- An integer that fits an `Int64` is an `IntVal`. A float or another type is the `StrVal` of its text.

If the second parameter is an array of your own type, a function `hole` of that type converts each value. Its signature decides which values are accepted:

```vyrn
type Cell = { text: String }

impl Cell {
    fn hole(n: Int64) -> Cell {
        return Cell { text: n.toString() }
    }
}

fn row(parts: Array<String>, cells: Array<Cell>) -> Int64 {
    return cells.length
}
```

- `template"..."` is built in and returns a `Template` with `parts` and `values`.
- ``vyrn"..."`` is [code](/language/generators.html#quotes).

## Regular expressions {#regex}

`s =~ "pattern"` is true if the whole string matches. The pattern is a literal and is compiled with the program:

```vyrn
fn isSlug(s: String) -> Bool {
    return s =~ "[a-z]+(-[a-z]+)*"
}
```

| Feature | Notes |
| --- | --- |
| `^`, `$` | the ends of the string, or of a line with `(?m)` |
| `\A`, `\z`, `\Z` | the ends of the string |
| `\b`, `\B`, `\<`, `\>` | word boundaries for ASCII letters |
| `(?=..)`, `(?!..)`, `(?<=..)`, `(?<!..)` | look ahead and behind, nested to any depth |
| `\1`, `(?>..)`, `a++` | work, with a slower search that stops the program after too many steps |

- A mistake in the pattern is reported at its place in the literal.
- A repeat after an assertion, and a capturing group inside a lookaround, are refused.
- A rule with a pattern of the last row is checked at run time, for constants too.

[std/regex](/docs/std/regex.html) searches, counts and replaces.
