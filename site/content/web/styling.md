---
title: "Styling and icons"
description: "Utility classes generated from a theme file, plain CSS, and SVG icons as functions."
group: "The page"
order: 4
---

## A theme {#theme}

[std/web/utility-css](/docs/std/web/utility-css.html) generates utility classes in the style of Tailwind from a JSON file. This is `site/guide/theme.json`:

```json
{
    "colors": { "ink": "#1b1f24", "paper": "#ffffff", "brand": { "500": "#4f46e5" } },
    "spacing": { "0": "0", "2": "0.5rem", "4": "1rem" },
    "radius": { "DEFAULT": "0.5rem" },
    "fontSize": { "sm": "0.875rem", "lg": "1.125rem" },
    "breakpoints": { "md": "768px" }
}
```

[styled](../../guide/styled.vyrn)

1. `import { cls } from utilityCss(` Generates the classes of this theme.
2. `p-4 bg-paper` A padding of `4` from `spacing`, and a background in the colour `paper`. `md:p-2` applies from a width of 768 pixels.

```console
$ vyrn run site/guide/styled.vyrn
<div class="p-4 bg-paper text-ink rounded md:p-2">Order 12</div>
```

A class that the theme does not define, such as `p-3` here, is a compile error. The editor completes the names.

`css()`, imported from the same generator, returns the stylesheet. It contains all classes of the theme, including unused ones. A theme with fewer values gives a smaller file.

## Your own CSS {#own}

Plain CSS files work together with a theme. List their class names under `safelist` in the theme, and `cls` accepts them. A [component](/vyx/styles.html) can contain styles that apply to its own elements.

## Icons {#icons}

[std/icons](/docs/std/icons.html) generates one function for each icon you name, from a collection in the Iconify format:

[iconuse](../../guide/iconuse.vyrn)

1. `icons("bytesize", "search book")` The collection, and the icons to take from it.
2. `icon.search()` One function for each icon.

The icon is an inline SVG with the size and colour of the surrounding text. A name that the collection does not contain is a compile error with the closest existing name.

`bytesize` is a dependency in `vyrn.json`. This command adds another collection:

```sh
vyrn add github:iconify/icon-sets@<commit>/json/lucide.json --name icons
```
