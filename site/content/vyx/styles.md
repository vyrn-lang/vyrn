---
title: "Scoped styles"
description: "CSS that applies to the elements of one component file."
group: "Writing components"
order: 5
---

## One file, its own rules {#scope}

A `<style>` block contains plain CSS. Its selectors match elements written in the same file:

[Two components can use the same class name](../../pictures.von#scoped)

The root element of a component also counts as an element of the caller. A caller can set its margin, but not the style of elements inside it. The caller's rules come later in the sheet, so its class wins over the component's own.

## Reach further {#global}

`:global(..)` turns the limit off for a part of a selector. It is needed for HTML inserted with `v-html` and for the elements inside an unstyled component:

```css
.trail > :global(ol) { display: flex; }
```

## What is checked {#checks}

A syntax error in the CSS is a compile error with its line. In a file with a `<style>` block, two things are warnings: a class in the template that no stylesheet defines, and a rule for a class that the template does not use.

## How they reach the page {#sheet}

A router serves the styles of all components at `/vyx.css`. The link to this file comes before the link to your own stylesheet, and your rules win if both have the same specificity. Without a router, `vyxCss()` of the generated module returns the styles.

[Styling and icons](/web/styling.html) describes utility classes.
