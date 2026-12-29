---
title: "Fields, columns and slugs"
description: "Split lines into fields, print aligned columns, and turn a title into part of a URL."
group: "Text and data"
order: 1
---

## Work on lines {#lines}

[howtext](../../guide/howtext.vyrn)

`padEnd` fills up on the right and `padStart` on the left, which aligns names to the left and numbers to the right. Both count bytes. With letters outside ASCII, the columns are uneven.

`slug` replaces two punctuation characters. For other titles, replace everything except letters and digits with a pattern from [std/regex](/guide/patterns.html#search).

To build a long text from many parts, push the parts to an array and call `String.join` once.
