---
title: "A .vyx file"
description: "A component in one file: a script, a template and its styles, compiled to a function."
group: "Writing components"
order: 1
---

## Three sections {#sections}

[PriceTag](../../demos/PriceTag.vyx)

The `<template>` is required and has one root element. The `<script>` and the `<style>` can be left out. The sections are in this order.

The script contains imports, types and functions in Vyrn. They are private to the file. The `props` block lists the values a caller passes. The template is compiled to a function that returns the HTML tree.

## Use it in a template {#use}

A tag that starts with a capital letter is a component:

[PriceList](../../demos/PriceList.vyx)

`<PriceTag>` is the file `PriceTag.vyx` in the same folder. If there is none, the folders passed to the generator are searched, such as a [kit](/vyx/using.html).

## Use it from Vyrn {#call}

[std/vyx](/docs/std/vyx.html) generates one function for each file of a folder, named after the file with a lower-case first letter:

```vyrn
import { components } from "std/vyx"
import { priceTag } from components("./components")
import { toHtmlString } from "std/html"

fn page() -> String {
    return toHtmlString(priceTag(249, false))
}
```

The arguments are the props in the order of the `props` block. All of them are required here, including those with a default.

## Pages and layouts {#pages}

In a folder of routes, each `.vyx` file is a page. `layout.vyx` surrounds the pages of its folder and the folders below, and `error.vyx` is shown if a page fails. A page can export `head()` for its title and `data()` for data loaded on the server. See [Pages and routes](/web/pages.html).

## When something is wrong {#errors}

Errors are reported at their line in the `.vyx` file. Examples are a tag without a component, a missing prop and a value of the wrong type. `vyrn emit-gen` prints the Vyrn code generated from the components.
