---
title: "Fields, columns and slugs"
description: "Split a line into fields, line up a table, and turn a title into an address."
group: "Text and data"
order: 1
---

## Work on lines {#lines}

`split`, `map` and `String.join` do most text jobs. This program reads lines with a comma, prints them in even columns, and makes a slug.

[howtext](../../guide/howtext.vyrn)

- `padEnd` and `padStart` count bytes, so a column of non-English text can be uneven.
- `replace` replaces every occurrence.
- To find a pattern in place of a fixed text, see [Regular expressions](/guide/patterns.html).
- To put many parts together, collect them in an array and join them once.
