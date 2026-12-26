---
title: "Templates"
description: "What a template can say: values, attributes, conditions, lists and markup. Every expression in it is Vyrn, checked with the types of your program."
group: "Writing components"
order: 2
---

## Values {#values}

`{{ name }}` puts a value into the text, escaped. Any type with a text form will do. An attribute takes text as it stands, and an expression after a colon:

```html
<a class="card" :href="hrefPostsId(post.id)">{{ post.title }}</a>
```

An attribute whose value is `None` is left out. One that HTML reads by its presence, such as `disabled` or `checked`, takes a `Bool`.

## Conditions {#if}

`v-if`, `v-else-if` and `v-else` stand on elements that follow each other, and one of them is written.

```html
<p v-if="posts.length == 0">Nothing here yet.</p>
<p v-else-if="posts.length == 1">One post.</p>
<p v-else>{{ posts.length }} posts.</p>
```

## Lists {#for}

`v-for` repeats an element over an array. It needs a `:key`, a value that tells one item from another, so a row that moves keeps its element, its focus and its [state](/vyx/state.html). Put it on the element that repeats: on a `<template>` it does not compile, since a browser shows nothing a `<template>` holds.

```html
<li v-for="post in posts" :key="post.id">{{ post.title }}</li>
```

## Markup {#markup}

`v-html` puts markup into an element without escaping it. It takes a `Markup`, never a `String`, so text a user typed cannot become a tag by mistake. `toMarkup(view)` makes one from a view, and `TrustedMarkup("..")` marks text you wrote yourself.

## Spaces and comments {#spaces}

A line break between two tags leaves no space, and a run of spaces inside a line becomes one. An HTML comment stays in the source and does not reach the page.
