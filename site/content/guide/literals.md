---
title: "Literals for your types"
description: "Create your types from a text in quotes, a list in brackets or a tagged text with values in it."
group: "Abstractions"
order: 6
---

## From a text {#text}

With `FromString`, a text in quotes can stand where your type is expected:

[fromtext](../../guide/fromtext.vyrn)

1. `impl FromString for Topic` Receives the text from the source.
2. `open("News")` The parameter is a `Topic`, so the compiler calls `fromString`.
3. `["Sport", "Weather"]` Each element is converted.

Only literals are converted. For a `String` in a variable, call `Topic.fromString(s)`.

## From a list {#list}

`FromItems` does the same for brackets:

[fromlist](../../guide/fromlist.vyrn)

1. `type Item = T` The type of the elements.
2. `N: UInt32` The number of elements, which the compiler knows.
3. `["wash", "dry"]` Becomes a `Stack<String>` because of the type before it.

`Set` and `SmallArray` can be written in brackets for the same reason.

## A text with values {#tags}

A function name directly before a text receives the text and the values in it separately:

[tags](../../guide/tags.vyrn)

1. `parts: Array<String>` The fixed pieces: `/files/` and `/page/`, and an empty one at the end.
2. `holes: Array<Value>` The inserted values: a text, a number or a `Bool`.
3. `s.replace("/", "%2F")` Only inserted text is escaped, not the fixed pieces.
4. `path"/files/` Calls `path`.

If the second parameter is an array of your own type, each value passes through the function `hole` of that type, which decides what is accepted.

The SQL functions use this to keep values out of the statement. [Databases](/guide/databases.html) shows one.
