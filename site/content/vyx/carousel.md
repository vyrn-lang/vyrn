---
title: "Carousel"
description: "A row of slides that the reader moves by swiping, scrolling or with buttons."
group: "Content"
order: 11
---

## Example {#example}

[ProjectTour](../../demos/ProjectTour.vyx)

Each element in the slot is a slide with the full width of the row.

## What it does {#behaviour}

The row is a scrolling element that stops at each slide. Touch, mouse wheel and arrow keys work without a script. `vyrn-ui.js` adds the buttons and the text with the current position, which a screen reader reads after each change. The slides do not move by themselves.

If the reader has turned on reduced motion, a slide change has no animation.

## When to use it {#when}

Many readers look at the first slide only. Do not put information that everyone needs on the other slides. For a few items, use a list.

## Props {#props}

All texts of the component are props and can be translated.

[Carousel](../../../std/uikit/Carousel.vyx)

## Without styles {#base}

For your own CSS, use `Carousel` from `std/components`.

[Carousel](../../../std/components/Carousel.vyx)
