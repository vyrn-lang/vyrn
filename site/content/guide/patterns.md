---
title: "Regular expressions"
description: "Match a whole string with `=~`, and search, capture and replace with `std/regex`."
group: "Programs"
order: 5
---

## Match a whole string {#match}

`text =~ "[a-z]+"` is true if the whole string matches. The pattern has to be a literal. It is compiled together with the program, and a mistake in it is a compile error at its position in the string.

As the rule of a type, a pattern is checked at compile time for literals. `Slug("first-post")` in the program below contains no check at run time.

## Search and replace {#search}

[patterns](../../guide/patterns.vyrn)

```console
$ vyrn run site/guide/patterns.vyrn
first-post
2026
2 gaps: too many spaces
```

`compile` from `std/regex` takes a pattern at run time and returns a `Result`. The compiled pattern can be used for many searches. `captures` returns the first match with its groups. `year.at` and `year.end` are byte positions, as `substring` expects.

## Time {#time}

The time of a search grows linearly with the length of the text. Three constructs are exceptions: a backreference such as `\1`, an atomic group `(?>..)`, and a possessive repeat such as `a++`. A pattern with one of them is matched by backtracking, and the program stops if the search exceeds a limit of steps. Avoid them in patterns that run on input from users.

[std/regex](/docs/std/regex.html) lists the syntax.
