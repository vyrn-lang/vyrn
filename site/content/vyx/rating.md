---
title: "Rating"
description: "A row of stars to answer with, which a form and a screen reader see as a group of radio buttons."
group: "Forms"
order: 19
---

## Example {#example}

The arrow keys move between the stars.

[StayRating](../../demos/StayRating.vyx)

## What the stars mean {#labels}

There is a star for each text in `labels`, and a screen reader says that text. Give your own, such as `["Poor", "Fair", "Good"]`, when the words say more than a number. The form sends the place of the star, counted from 1.

## Props {#props}

A rating that starts at 0 has no answer yet.

[Rating](../../../std/uikit/Rating.vyx)
