---
title: "Styling and icons"
description: "Utility classes from your own theme, checked when the program is built, and icons as functions."
group: "The page"
order: 4
---

## A theme {#theme}

[std/tw](/docs/std/tw.html) makes utility classes, in the style of Tailwind, from a small JSON file. This is `site/guide/theme.json`:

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

```console
$ vyrn run site/guide/styled.vyrn
<div class="p-4 bg-paper text-ink rounded md:p-2">Order 12</div>
```

`p-4` exists because `spacing` has a `4`. A class the theme does not make is a compile error, and the editor completes the ones it does. `md:` applies a class from that width up.

`css()` from the same import is the stylesheet. Serve it as a file. It holds every class of the theme, used or not, so keep the theme small.

## Your own CSS {#own}

You can write plain CSS instead, or as well. Names in `safelist` count as classes of the theme. A [component](/vyx/styles.html) can carry a style of its own that touches nothing else on the page.

## Icons {#icons}

[std/icons](/docs/std/icons.html) reads an Iconify collection and makes a function for each icon you name:

[iconuse](../../guide/iconuse.vyrn)

If the collection has no icon of that name, the build fails and suggests the nearest name. The icon is an inline SVG as large as the text and in its colour, so nothing is loaded when the page opens.

A collection is a dependency like any other. Add one with its name:

```sh
vyrn add github:iconify/icon-sets@<commit>/json/lucide.json --name icons
```
