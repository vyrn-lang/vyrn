---
title: "Templates"
description: "Values, attributes, conditions, lists and raw HTML in a template."
group: "Writing components"
order: 2
---

## Values {#values}

`{{ .. }}` inserts the value of an expression as text. The text is escaped. For an attribute, write a colon before the name, and its value is an expression:

```vyx
<a class="card" :href="hrefPostsId(post.id)">{{ post.title }}</a>
```

Without the colon, as in `class="card"`, the value is plain text. An attribute whose expression is `None` is left out. `disabled`, `checked` and other attributes without a value take a `Bool`.

Expressions are Vyrn code, and their types are checked.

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

`v-for` on a `<template>` element is a compile error, because browsers do not display the content of `<template>`.

## Markup {#markup}

`v-html` inserts HTML without escaping. Its type is `Markup`, and a `String` is a compile error. `toMarkup(view)` converts a view to `Markup`. `TrustedMarkup("..")` marks a string as safe, and is meant for HTML that does not contain text from users.

## Spaces and comments {#spaces}

Line breaks between tags are removed, and several spaces in a line are reduced to one. HTML comments are not part of the output.
