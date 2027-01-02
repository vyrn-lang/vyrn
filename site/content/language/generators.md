---
title: "Generators"
description: "Rules of gen fn and code quotes in Vyrn: what a generator may read, what a hole means, who the author of code is."
group: "Programs"
order: 3
---

## A function that writes code {#genfn}

A `gen fn` runs while the program is compiled. An `import` can call it:

```vyrn
// gentable.vyrn
import { join } from "std/generator/code"

export gen fn squares() -> Code {
    let mut arms: Array<Code> = []
    for i in 1..10 {
        arms.push(vyrn"if n == \{i} { return \{i * i} }")
    }
    return vyrn"""
        export fn squareOf(n: Int64) -> Int64 {
            \{join(arms, vyrn"\n")}
            return 0
        }
        """
}
```

```vyrn
import { print } from "std/io"
import { squares } from "./gentable"
import { squareOf } from squares()

fn main() -> Int64 {
    print(squareOf(7))
    return 0
}
```

- The arguments are constants. Defaults work as in any function.
- Only another `gen fn`, a test, a benchmark and an `import` can call one.
- It returns `Code` to be used in an `import`.
- The result is stored and used again until an input changes.
- `vyrn emit-gen file.vyrn` prints what it wrote.

## What it may use {#pure}

A generator gives the same result on every machine. So it and all functions that it calls cannot print, write files, wait, call an `extern fn`, or read state, arguments, the clock or random numbers.

| It can read | With |
| --- | --- |
| a file or a directory that the caller named | `readFile`, `readFileBytes`, `listDir` |
| the exports of a module | `moduleInterface(path)` |
| the same, with the types as code | `moduleCode(path)` |
| a [contract](#contracts) | `contractOf(Name)` |
| the path of an input, seen from the project | `appPath(path)` |
| words of Vyrn code | `lex(text)` |
| the syntax tree of Vyrn code | `vyrnModule(text)`, `vyrnType(text)` |
| colours of Vyrn code | `codeRuns(text)` |
| the imports that only tests use | `testImports(text)` |
| the parser of a grammar | `syntaxParser(path)` |

- `fileInfo` and `exists` are refused.
- A type is described by `TypeInfo`, whose `shape` is an array of `TypeNode`s with the root first. A field's `default` is its default as JSON, if it has one.

## Code quotes {#quotes}

- ``vyrn"..."`` and ``vyrn"""..."""`` are code.
- A mistake in a quote is reported in the generator, before it runs.
- A quote holds declarations, statements, an expression, a type, or one item of a list.
- After an opening `"""` and a line break, the indentation of the last line is removed from each line.
- Code of several lines in a hole takes the indentation of the hole.
- A quote has no loops or conditions. These stand in the function around it.

| A hole with | Becomes |
| --- | --- |
| `Code` | its text |
| `Name` | a name, also as a part of one: `get\{n}` |
| `String` | a string literal |
| a number, a `Bool` | a literal |
| `Array<Code>` | refused. Use `join(xs, sep)`. |
| `Option<Code>` | refused. Use `??` with an empty quote. |

In a comment, a hole becomes plain text that stays inside the comment. A hole cannot stand in a string literal of the quote.

| Function | Module | Result |
| --- | --- | --- |
| `a + b` | | both, one after the other |
| `name(s)` | | a `Name`. `s` has to be a valid one. |
| `join(xs, sep)` | `std/generator/code` | all, with `sep` between them |
| `codeAt(path, line, col, text)` | | text copied from an input |
| `at(code, path, line, col)` | | the code, with its errors shown at that place |
| `report(..)`, `reportHere(..)` | `std/generator/diagnostics` | an error or a warning |
| `render(code)` | | a `String`, for tests |

## The author of a text {#authors}

Each part of generated code has an author. It decides which file a relative import starts from, which names are known, and what an [`export to`](/language/modules.html#audience) allows.

| Text | Author |
| --- | --- |
| of a quote | the module with the quote |
| copied by `codeAt` | the input file |
| a `String`, `Name`, number or `Bool` in a hole | the file that called the generator |

## Contracts {#contracts}

A `contract` lists the exports that a module has to have:

```vyrn
type Head = { title: String }

fn noHead() -> Head {
    return Head { title: "" }
}

export contract Page {
    fn head() -> Head = noHead()
    fn view() -> String
    let title: String = ""
}
```

- A member with a default is optional.
- A name can stand there several times, and the module has one of them.
- `fn *(..) -> R` allows any other export with the result `R`. Without it, no other exports are allowed.
- A type parameter stands for any type: `fn data() -> Query<T>`.
- `checkContract` of `std/generator/contract` compares a module with it. The compiler itself does not.

## Parsers {#syntax}

`syntax` of `std/generator/syntax` writes a parser from a grammar:

```vyrn
import { syntax } from "std/generator/syntax"
import { Ledger, parseLedger } from syntax("./ledger.syntax")

fn payments(text: String) -> Int64 {
    return match parseLedger(text) {
        Ok(ledger) => ledger.payments.length,
        Err(_) => 0,
    }
}
```

| For the start rule `Ledger` | |
| --- | --- |
| `parseLedger(text)` | a `Result` of `Ledger`, or an array of `SyntaxError<Row>` |
| `isLedger(text)` | whether the text matches |
| `LedgerText` | the type of a matching text. A literal is checked while compiling. |
| `parsedLedger(text)` | `Ledger`, from a `LedgerText` |

- A start rule is one that no other rule uses, except `trivia`, `token` and `scan`.
- A `SyntaxError` has the `row`, its `line` and `col` from 1, and the `end` of the wrong word, in bytes.
- `Row` has a member for each `^Row` and each `row` line. The program words the messages.
- `group NAME = Rule Rule` names lists for a formatter. The parser ignores it.

[Your own languages](/guide/languages.html) and [Grammars in detail](/guide/grammars.html) explain the notation and the types.
