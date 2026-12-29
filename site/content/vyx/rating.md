---
title: "Rating"
description: "A row of stars to choose from, built from radio buttons."
group: "Forms"
order: 19
---

## Example {#example}

[StayRating](../../demos/StayRating.vyx)

The arrow keys move between the stars.

## What the stars mean {#labels}

There is one star for each text in `labels`, and a screen reader reads the text of the selected one. For words in place of numbers, pass a list such as `["Poor", "Fair", "Good"]`. The form sends the position of the star, starting at 1.

## Props {#props}

With `value` 0, no star is selected.

[Rating](../../../std/uikit/Rating.vyx)
