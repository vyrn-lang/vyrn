---
title: "Theming"
description: "The colours, sizes and radii of the styled components are one JSON file. A new colour is one line, and its contrast is checked when you build."
group: "The component kit"
order: 2
---

## One file {#file}

`std/uikit/ui.json` states the tokens, such as `--ui-radius`, and the axes: `color`, `variant` and `size`. Each value of an axis sets the same properties, and a component states its rules once in terms of them. [std/theme](/docs/std/theme.html) writes the style sheet and one type per axis from this file.

## Change the colours {#change}

Copy the folder `std/uikit` into your project, edit its `ui.json`, and name your copy as the kit:

```vyrn
import { signUp } from componentsWith("./components", "./uikit")
```

A value you add to `color`, such as `brand`, is accepted by every component at once: `<Button color="brand">`.

## Contrast {#contrast}

The file lists the pairs of colours that must stay readable, each with the lowest contrast it may have. The build computes every pair for every combination of values, in the light scheme and in the dark one. A pair under its limit stops the build and names the combination.

## Light and dark {#dark}

A colour written with `light-dark()` follows the system of the reader. `data-theme="light"` or `data-theme="dark"` on `<html>` overrides it, which is what the [theme button](/vyx/theme-button.html) sets.
