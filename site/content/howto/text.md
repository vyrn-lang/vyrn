---
title: "Fields, columns and slugs"
description: "Split lines into fields, print aligned columns, and turn a title into part of a URL."
group: "Text and data"
order: 1
---

## Work on lines {#lines}

[howtext](../../guide/howtext.vyrn)

1. `.splitWhitespace()` Several spaces in a row count as one.
2. `String.join(words, "-")` Also the way to build a long text: push the parts to an array and join them once.
3. `padEnd(6, " ")` Fills up on the right, for names. `padStart` fills up on the left, for numbers.

Padding counts bytes. With letters outside ASCII, the columns are uneven.

`slug` replaces two punctuation characters. For other titles, use a [pattern](/guide/patterns.html#search) that replaces everything except letters and digits.
