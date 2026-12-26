---
title: "Regular expressions"
description: "`=~` matches a whole string against a pattern checked at build time. `std/regex` searches, captures and replaces, in linear time."
group: "Programs"
order: 5
---

## Match a whole string {#match}

`text =~ "pattern"` asks whether the whole string matches. The pattern is a literal, so a mistake in it is a compile error at its place in the string.

In a type, `=~` is a rule like any other. The compiler proves `Slug("first-post")` while it compiles.

## Search and replace {#search}

`std/regex` takes a pattern the program builds while it runs, so `compile` returns a `Result`. Compile once and reuse the value. An offset is a count of bytes, the unit `substring` takes.

[patterns](../../guide/patterns.vyrn)

```console
$ vyrn run site/guide/patterns.vyrn
first-post
2026
2 gaps: too many spaces
```

## Time {#time}

A search takes time in proportion to the pattern and the text, so no input makes it hang. The exceptions are a backreference such as `\1`, an atomic group and a possessive repeat. A pattern with one of those backtracks, and it traps when it passes its step limit.

[std/regex](/docs/std/regex.html) lists the syntax.
