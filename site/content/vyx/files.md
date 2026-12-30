---
title: "A .vyx file"
description: "A component in one file: a script, a template and its styles, compiled to a function."
group: "Writing components"
order: 1
---

## Three sections {#sections}

[PriceTag](../../demos/PriceTag.vyx)

1. `props {` The values a caller passes. [Props, slots and events](/vyx/props.html) describes them.
2. `fn shown(` Functions, types and imports are private to the file.
3. `<template>` This section is required and has one root element. It is compiled to a function that returns the HTML tree.
4. `<style>` Applies to the elements of this file.

The script and the style can be left out. The order of the sections is fixed.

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

In a folder of routes, each `.vyx` file is a page. [Pages and routes](/web/pages.html) describes the layout, the error page and the functions that a page can export.

## When something is wrong {#errors}

Errors are reported at their line in the `.vyx` file. Examples are a tag without a component, a missing prop and a value of the wrong type. `vyrn emit-gen` prints the Vyrn code generated from the components.
