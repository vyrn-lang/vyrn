---
title: "Scoped styles"
description: "The rules in a style block apply to the elements of that file alone, and the compiler tells you when a rule matches nothing."
group: "Writing components"
order: 5
---

## One file, its own rules {#scope}

A `<style>` block is plain CSS. Each selector is limited to the elements that the same file writes, so two components can both use `.title`. The block of [PriceTag](/vyx/files.html#sections) colours its own `<b>` and no other.

A component's root element belongs to its caller too. A rule of the caller can set its margin, and it reaches nothing deeper.

## Reach further {#global}

`:global(..)` takes the limit off a part of a selector. Use it for markup from `v-html`, or for the inside of a component without styles:

```css
.trail > :global(ol) { display: flex; }
```

## What is checked {#checks}

A syntax error in the CSS stops the build at its line. In a file with a style block, a class that no style sheet defines is a warning, and so is a rule whose class the template never uses.

## How they reach the page {#sheet}

A router serves the rules of all its components at `/vyx.css` and links that sheet before your own, so your sheet wins a tie. Without a router, `vyxCss()` of the components module returns the rules.

For utility classes instead of rules, see [Styling and icons](/web/styling.html).
