---
title: "Templates"
description: "Values, attributes, conditions, lists and raw HTML in a template."
group: "Writing components"
order: 2
---

## Values {#values}

```vyx
<a class="card" :href="hrefPostsId(post.id)">{{ post.title }}</a>
```

| Written | Meaning |
| --- | --- |
| `{{ post.title }}` | the value of an expression as text, escaped |
| `class="card"` | plain text |
| `:href="…"` | the value of an expression. If it is `None`, the attribute is left out |
| `class="card" :class="…"` | both lists of classes |

Text is escaped, so a character stands there as itself: `&nbsp;` is an error.

Expressions are Vyrn code, and their types are checked. Attributes without a value, such as `disabled`, take a `Bool`.

## Conditions {#if}

```vyx
<p v-if="posts.length == 0">Nothing here yet.</p>
<p v-else-if="posts.length == 1">One post.</p>
<p v-else>{{ posts.length }} posts.</p>
```

The elements have to follow each other directly. The first one whose condition is true is rendered.

## Lists {#for}

`v-for` repeats an element for each item of an array:

```vyx
<li v-for="post in posts" :key="post.id">{{ post.title }}</li>
```

`:key` is required and has to be different for each item. When the order of the list changes, the elements are matched by key, and each row keeps its focus and its [state](/vyx/state.html).

Write `v-for` on the element that repeats. On a `<template>` it is a compile error, because browsers do not display its content.

## Markup {#markup}

`v-html` inserts HTML without escaping:

```vyx
<div v-html="article"></div>
```

A `String` is a compile error here. The value has to be a `Markup`:

- `toMarkup(view)` converts a view.
- `TrustedMarkup("..")` marks a string as safe. Do not use it for text from users.

## Spaces and comments {#spaces}

Line breaks between tags are removed, and several spaces in a line are reduced to one. HTML comments are not part of the output.

## Translations {#translations}

A message of `std/i18n` is a tag in a template, and its links and icons are the children of that tag: [Translations in a template](/web/translations.html#templates).
