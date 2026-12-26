---
title: "A .vyx file"
description: "One component in one file: a script of ordinary Vyrn, a template of markup, and styles that reach nothing else. The compiler checks all three while your program builds."
group: "Writing components"
order: 1
---

## Three sections {#sections}

A `.vyx` file has a `<script>`, a `<template>` and a `<style>`, in this order. Only the template is required, and it has one root element.

[PriceTag](../../demos/PriceTag.vyx)

The script holds imports, types, constants and functions, and they stay private to the file. The `props` block says what a caller passes. The template becomes a function that returns a view, so calling a component costs what a function call costs.

## Use it in a template {#use}

A tag with a capital letter is a component. It names a `.vyx` file in the same folder, then one in the folders the page was given, such as a [kit](/vyx/using.html).

[PriceList](../../demos/PriceList.vyx)

## Use it from Vyrn {#call}

[std/vyx](/docs/std/vyx.html) reads a folder while the program builds and writes one function per file. The name of the function is the name of the file with a small first letter.

```vyrn
import { components } from "std/vyx"
import { priceTag } from components("./components")
import { toHtmlString } from "std/html"

fn page() -> String {
    return toHtmlString(priceTag(249, false))
}
```

A call from Vyrn passes every prop, in the order of the block.

## Pages and layouts {#pages}

In a folder of routes each `.vyx` file is a page, `layout.vyx` wraps the pages beside and under it, and `error.vyx` is shown when a page fails. A page can export `head()` for its title and `data()` for what it needs before it renders. [Routes](/web/server.html) has the rest.

## When something is wrong {#errors}

A fault is reported at its line of the `.vyx` file: a tag that names no component, a missing prop, a value of the wrong type. `vyrn emit-gen` prints the module a program gets from its components.
