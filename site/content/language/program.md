---
title: "Programs and names"
description: "Files, comments, names, keywords, declarations and bindings of the Vyrn language, rule by rule."
group: "Values"
order: 1
---

## A program {#program}

A program is a `.vyrn` file with a `main` that returns the exit code:

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    print("hello, world")
    return 0
}
```

- `main` has exactly this signature: `fn main() -> Int64`.
- A single file needs no project. `vyrn run file.vyrn` compiles and runs it, and `vyrn build` makes a native binary.
- The order of declarations does not matter. Only module state is read in order: its first value may use earlier state.

## Lines and comments {#lines}

| Form | Meaning |
| --- | --- |
| end of line | Ends a statement. |
| `;` | Separates two statements on one line. It is optional. |
| `// text` | A comment. Block comments do not exist. |
| `/// text` | Documentation for the declaration or field after it, read by `vyrn doc`, the editor, `jsonSchema` and `@cli`. |

## Names {#names}

- Values and functions start with a small letter: `totalPrice`.
- Types and protocols start with a capital: `OrderLine`.
- These words are keywords everywhere: `fn let mut if else while for in drop protocol import export impl self return true false type where match region break continue`.
- These words are keywords only where the grammar expects them, and are ordinary names elsewhere: `gen extern test bench contract read modify consume await fork lazy parallel as`.

## Literals {#literals}

| Form | Type | Notes |
| --- | --- | --- |
| `42`, `0x2a`, `0b10_1010` | `Int64` | Takes the integer type that its place expects. |
| `2.5`, `1.5e-9` | `Float64` | Becomes a `Float32` where one is expected. |
| `'a'`, `'\n'`, `'\x7f'` | `UInt8` | One byte. Escapes: `\n \t \r \' \\ \0 \xNN`. |
| `true`, `false` | `Bool` | |
| `"text \{x}"` | `String` | Escapes: `\n \t \r \\ \" \u{HEX}`. It may span lines. |
| `"""a "quoted" word"""` | `String` | A single `"` or `""` inside is text. |
| `[1, 2, 3]` | `Array<Int64, 3>` | Becomes an `Array<T>` where its uses need one. |
| `[:]`, `["a": 1]` | `Map<K, V>` | The context gives the types of an empty map. |

- One `_` may stand between two digits.
- The prefixes `0x` and `0b` are in small letters.
- A number of more than 64 bits is refused.

## Declarations {#declarations}

| Form | Declares |
| --- | --- |
| `import` | names from another [module](/language/modules.html) |
| `fn` | a [function](/language/functions.html) |
| `type` | a record, a union, a type with a rule or another name for a type |
| `protocol`, `impl` | a set of methods, and its [implementation](/language/protocols.html) |
| `let`, `let mut` | [state of the module](/language/modules.html#state) |
| `export setting` | a constant that a [build can change](/language/modules.html#settings) |
| `theorem` | a statement with a [proof](/language/proofs.html) |
| `gen fn`, `contract` | a [generator](/language/generators.html), and the exports it requires |
| `extern fn`, `export extern fn` | a function of the [host or of a C library](/language/outside.html) |
| `test "name" { .. }`, `bench "name" { .. }` | a [test or a benchmark](/language/tests.html) |

- `export` before a declaration makes it visible to other modules.
- `intrinsic fn`, `intrinsic type` and `intrinsic theorem` declare what the compiler itself supplies, and only std may write them.

## Bindings {#bindings}

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    let name = "Ada"
    let mut count: Int64 = 0
    count = count + 1
    print("\{name} \{count}")
    return 0
}
```

- `let` binds a value once. An assignment to it is refused.
- `let mut` can be assigned again.
- The type comes from the first value, or is written after the name.
- An inner binding hides an outer one of the same name. This holds for `let`, `for`, patterns and the parameters of a lambda.
- A binding hides a function of the same name. `f(x)` then calls the local `f`, and is refused if that is no function.
- A value that owns memory, such as a `String` or an array, moves: after `let b = a`, `a` cannot be used. `a.copy()` keeps both. Numbers and records of numbers are copied. [Copies, moves and storage](/guide/copies.html) has the details.
