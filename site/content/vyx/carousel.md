---
title: "Carousel"
description: "A row of slides that the reader swipes or steps through. It never moves on its own."
group: "Content"
order: 11
---

## Example {#example}

Each element in the slot is a slide as wide as the row.

[ProjectTour](../../demos/ProjectTour.vyx)

## What it does {#behaviour}

The row is an element that scrolls and stops at each slide, so a finger, a wheel and the arrow keys move it with no script. With `vyrn-ui.js` there are buttons too, and the text between them, which a screen reader hears when it changes. If the reader has asked for less motion, the slides change without an animation.

## When to use it {#when}

Many readers see the first slide alone. Put nothing in the others that they need, and prefer a list when the slides are few.

## Props {#props}

The texts a reader meets are props, so a page in another language sets its own.

[Carousel](../../../std/uikit/Carousel.vyx)

## Without styles {#base}

The same row for your own styles.

[Carousel](../../../std/components/Carousel.vyx)
