---
title: "Regular expressions"
description: "Match a whole string with `=~`, and search, capture and replace with `std/regex`."
group: "Programs"
order: 5
---

## Match a whole string {#match}

`text =~ "[a-z]+"` is true if the whole string matches. The pattern has to be a literal. It is compiled together with the program, and a mistake in it is a compile error at its position in the string.

A pattern can be the rule of a type:

```vyrn
type Slug = String where value =~ "[a-z]+(-[a-z]+)*"
```

`Slug("first-post")` is checked at compile time.

## Search and replace {#search}

[patterns](../../guide/patterns.vyrn)

1. `Regex.compile("(?<year>` Takes a pattern at run time. The result can be used for many searches.
2. `date.captures(text)` The first match with its groups.
3. `found.named("year")` One group, by its name.
4. `year.at, year.end` Byte positions in the text.
5. `gaps.replaceAll(` Replaces each match.

```console
$ vyrn run site/guide/patterns.vyrn
first-post
2026
2 gaps: too many spaces
```

## Time {#time}

The time of a `find` grows linearly with the length of the text.

`count` and `replaceAll` search once for each match, and a search can read far past its match.

In a text of many letters a, the pattern `a*b|a` makes each search read all of them.

Patterns with one of these constructs take longer:

| Construct | Example |
| --- | --- |
| backreference | `(a+)\1` |
| atomic group | `(?>a+)` |
| possessive repeat | `a++` |

They are matched by backtracking, and the program stops if the search exceeds a limit of steps. Avoid them in patterns that run on input from users.

[std/regex](/docs/std/regex.html) lists the syntax.
