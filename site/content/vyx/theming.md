---
title: "Theming"
description: "Change the colours, sizes and radii of the component kit in one JSON file."
group: "The component kit"
order: 2
---

## One file {#file}

`std/uikit/ui.json` contains the values used by all components, such as the radius `--ui-radius`, and three axes: `color`, `variant` and `size`. [std/theme](/docs/std/theme.html) generates the stylesheet from this file, and one type for each axis, which is why an unknown colour in a template does not compile.

## Change the colours {#change}

Copy the folder `std/uikit` into your project, edit its `ui.json`, and pass the copy as the kit:

```vyrn
import { signUp } from componentsWith("./components", "./uikit")
```

After you add a value `brand` to `color`, all components accept it, as in `<Button color="brand">`.

## Contrast {#contrast}

`ui.json` lists pairs of text and background colours with the lowest contrast each pair may have. The contrast is computed at compile time for all combinations of colour and variant, in the light and in the dark scheme. If one is too low, the build stops with the name of the combination.

## Light and dark {#dark}

Colours written with CSS `light-dark()` follow the setting of the operating system. `data-theme="light"` or `data-theme="dark"` on `<html>` sets one of them. The [theme button](/vyx/theme-button.html) changes this attribute.
