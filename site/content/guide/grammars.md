---
title: "Larger languages"
description: "Grammars with quoted text, comments, several mistakes at once, your own checks and one language inside another."
group: "Programs"
order: 11
---

## Words and characters {#levels}

[Your own languages](/guide/languages.html) explains a first grammar. This larger one reads a list of songs. Titles contain spaces, and comments stand between the songs:

[playlist](../../guide/playlist.syntax)

1. `trivia = (ws / comment)*` Comments are skipped in the same way as spaces.
2. `token = title` The words of the language. An error message quotes one of them.
3. `many songs:Song until eof` Songs until the end of the text.
4. `fail ^NoTitle` The mistake to report if the rule does not match.
5. `title = '"'` A quoted text, with the spaces in it.

The first letter of a rule decides how it reads:

| | `Song`, with a capital | `title`, in small letters |
| --- | --- | --- |
| Reads | words | characters |
| Between two parts | skips `trivia` | skips nothing |
| If a later part fails | reports a mistake | goes back and tries the next alternative |
| Result | a record with the labels as fields | a `Lexeme` with the text |

The spaces in the title are still there after reading:

[playlist](../../guide/playlist.vyrn)

A grammar without a `trivia` rule skips nothing, so each space counts.

## Go back in a structure {#back}

A rule with a capital letter has decided for an alternative as soon as its first word matches. Two marks change this:

| Notation | Meaning |
| --- | --- |
| `&(name '(') Call / Name` | Look ahead first, and choose `Call` only if a parenthesis follows. |
| `@(params:Params '=>') body:Expr` | Try all of the group. If a part fails, go back to its start. |

## Several mistakes at once {#recover}

Reading normally stops at the first mistake. With `recover decl 'play'`, it continues at the next song:

[playlistbad](../../guide/playlistbad.vyrn)

1. `NoTitle(found)` Each `^Name(..)` of the grammar is a record, and its parts are fields.
2. `match row` The compiler checks that each mistake has a sentence.
3. `play Naima` The first mistake. The second song has the other one.

These marks follow a mistake in a grammar:

| Notation | Meaning |
| --- | --- |
| `^OpenTitle` | Report the mistake here. |
| `^OpenTitle@q` | Report it where the label `q` starts, such as at the opening quote. |
| `~^MissingSemi` | Report it and continue as if nothing was missing. |
| `^TopLevel!` | Report it and skip the word. |

## Check the meaning {#checks}

A grammar cannot compare two names. Your program does that with the tree, and `row` declares the mistake next to the others:

[playlisttwice](../../guide/playlisttwice.vyrn)

1. `PlayedTwice` From the line `row PlayedTwice(title)` of the grammar.
2. `list: Playlist` The tree that the parser returns.
3. `seen.add(title.copy())` `false` if the set has the title already.

## A language inside another {#embed}

`embed` reads a part of the text with a different rule. Here a text contains sums in braces:

[letter](../../guide/letter.syntax)

1. `embed(inside, Sum)` `inside` finds where the part ends, and `Sum` reads it.
2. `inside = [^}]*` All characters up to the closing brace.
3. `numbers:number (` The same label twice makes an array.

[letter](../../guide/letter.vyrn)

1. `PartWords(w)` The text between the sums, with its spaces.
2. `h.sum.numbers` The tree of the inner rule.

A mistake in the sum has its position in the whole text. `.vyx` files use `embed` for the Vyrn code in a template.

## The type of each label {#types}

A label becomes a field, and its type follows from what it stands before:

| In the grammar | In Vyrn |
| --- | --- |
| `name:Rule` | a field with the type of `Rule` |
| `name:rule`, `name:'word'` or a label on a group | a `Lexeme` |
| a label on `*`, `+`, `many` or `list`, or used twice | an `Array` |
| a label on `?`, or in only some alternatives | an `Option` |
| `A = B / C` without labels | a union of `AB` and `AC`, each with a `value` |
| `A = climb B {..}` | a union of `AB` and `AOp`, as in [Operators](/guide/languages.html#operators) |
| a rule without labels or other rules | a record with only `start` and `end` |

## If a grammar has a mistake {#refused}

The program does not compile, and the message names the line of the grammar. In this one, a label would need two types:

```syntax
Pair = left:Name ',' left:number
```

```console
$ vyrn check site/refused/pair.vyrn
site/refused/pair.syntax:5:1: rule `Pair`: label `left` holds two types
...
```
