---
title: "Your own languages"
description: "A `.syntax` file describes a small language, and Vyrn writes the parser, its types and its error positions."
group: "Programs"
order: 10
---

## Describe the language {#grammar}

This file describes a language for payments, such as `pay rent 1200`:

[ledger](../../guide/ledger.syntax)

1. `trivia` What may stand between two words and is skipped: spaces and line ends.
2. `payments:Payment*` Any number of payments. `payments` is the name of the field that holds them.
3. `'pay'` This exact word.
4. `name = [a-z]+` One or more letters from a to z.

Rules with a capital letter describe the structure. Rules in small letters describe single words.

## Read a text {#read}

`syntax` reads the file when the program compiles. It writes a parser and one type for each rule with a capital letter:

[ledger](../../guide/ledger.vyrn)

1. `syntax("./ledger.syntax")` Runs the generator and imports from the module it returns.
2. `parseLedger(text)` Named after `Ledger`, the rule that no other rule uses.
3. `p.account.text` The fields have the names from the grammar.

The generated parser is ordinary Vyrn code. To print it, run `vyrn emit-gen ledger.vyrn`.

| In the grammar | In Vyrn |
| --- | --- |
| `account:name` | a field of the type `Lexeme`, with `text`, `start` and `end` |
| `to:Account` | a field of the type `Account` |
| `payments:Payment*` | an `Array<Payment>` |
| `note:Note?` | an `Option<Note>` |
| `Value = Num / Paren` | a union of `ValueNum` and `ValueParen` |

`start` and `end` are byte positions in the text. Every record of the tree has them.

## Report a mistake {#errors}

`parseLedger` returns a `Result`. Each error has a line and a column:

[ledgerbad](../../guide/ledgerbad.vyrn)

1. `e.row` Which mistake it is.
2. `cannot read` The message is written in your program, not in the grammar.

`Expected` comes from the line `expect ^Expected(found=found)` of the grammar.

A rule can name a mistake of its own: `(number / ^NoAmount)` reports `NoAmount` if no number follows.

## Check a text while compiling {#literals}

`LedgerText` is a `String` that the grammar accepts:

[ledgertext](../../guide/ledgertext.vyrn)

1. `text: LedgerText` Only text that is a valid ledger.
2. `parsedLedger(text)` Returns the tree without a `Result`, because this text cannot fail.

The compiler reads a literal with the grammar. Here the last payment has its two words the wrong way round:

```console
$ vyrn check site/refused/ledgerline.vyrn
site/refused/ledgerline.vyrn:10:39: a payment cannot hold `85` here
```

The column points into the string. Text from a file is checked when the program runs, and `isLedger(text)` tests it first.

The sentence comes from a JSON file, `ledger.errors/en.json`, next to the grammar:

```json
{ "expected": "a payment cannot hold `{$found}` here" }
```

## Operators {#operators}

`climb` reads expressions with operators. Each line binds more strongly than the line above it:

[sums](../../guide/sums.syntax)

1. `climb Value` The operators stand between two values.
2. `left '+' '-'` `5 - 2 - 1` is read from the left, as `(5 - 2) - 1`. For the other direction, write `right`.
3. `inner:Sum` A rule can use itself.

[sums](../../guide/sums.vyrn)

1. `SumValue(value)` A single value.
2. `SumOp(op)` An operator with a `left` and a `right` side.

## Check your files {#files}

`languages` in `vyrn.von` connects a file ending with the module that reads it:

```vyrn
import type { Project } from "std/project"

Project {
    languages: [Language { files: "*.ledger", module: "./ledger" }],
}
```

The [editor](/tooling/editors.html) then colours each `.ledger` file with the grammar and marks mistakes in it, in the sentences of `ledger.errors/en.json`.

`vyrn check may.ledger` prints the same mistakes, so a script or CI can check your files too.

A file `ledger.editor.vyrn` next to the module adds hover texts, completion and checks that a grammar cannot express, such as an unknown account. The example [dsl](https://github.com/vyrn-lang/vyrn/tree/main/examples/dsl) has one.

## Write a grammar {#notation}

These forms are enough for most languages:

| Notation | Matches |
| --- | --- |
| `'pay'` | this text |
| `[a-z_]` | one of these characters |
| `.` | any character |
| `A B` | `A`, then `B` |
| `A / B` | `A`. If it does not match, `B` |
| `A?` `A*` `A+` | `A` at most once, any number of times, at least once |
| `&A` `!A` | nothing, but `A` must follow, or must not follow |
| `list A sep ',' until ')'` | `A` any number of times, with commas between |
| `eof` | the end of the text |

[Larger languages](/guide/grammars.html) covers comments, quoted text, several mistakes at once and one language inside another.

`std/generator/syntax.syntax` describes the format itself. The grammars of Vyrn, [GraphQL](https://github.com/vyrn-lang/vyrn/blob/main/std/web/graphql.syntax) and `.vyx` files are longer examples.
