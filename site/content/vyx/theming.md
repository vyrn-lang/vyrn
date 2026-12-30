---
title: "Theming"
description: "Change the colours, sizes and radii of the component kit in one JSON file."
group: "The component kit"
order: 2
---

## One file {#file}

The file `std/uikit/ui.json` contains the values of all components: sizes such as the corner radius, and three axes.

[One file gives the styles and the allowed values](../../pictures.von#theme)

[std/theme](/docs/std/theme.html) generates both. An unknown colour in a template does not compile, because each axis is a type.

## Change the colours {#change}

Copy the folder `std/uikit` into your project, edit its `ui.json`, and pass the copy as the kit:

```vyrn
import { signUp } from componentsWith("./components", "./uikit")
```

After you add a colour named `brand`, all components accept it:

```vyx
<Button color="brand">Order</Button>
```

## Contrast {#contrast}

`ui.json` lists pairs of text and background colours with the lowest contrast each pair may have.

At compile time, the contrast is computed for all combinations of colour and variant, in light and in dark. If one is too low, the build stops with the name of the combination.

## Light and dark {#dark}

Colours written with CSS `light-dark()` follow the setting of the operating system. To set one of them, write `data-theme="dark"` on the root element of the page. The [theme button](/vyx/theme-button.html) changes this attribute.
