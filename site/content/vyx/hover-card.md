---
title: "Hover card"
description: "A link with a preview that is shown while the pointer or the focus is on it."
group: "Content"
order: 10
---

## Example {#example}

Move the pointer to the link to see the card:

[AuthorCard](../../demos/AuthorCard.vyx)

## What it does {#behaviour}

The card appears after a fifth of a second. The pointer and the focus can move into it, and links inside can be used. This works without a script. `vyrn-ui.js` adds Escape to close the card.

On a phone, a tap follows the link, and the card is not shown. Do not put information into it that is missing elsewhere.

## What it may hold {#content}

The link is part of a line of text, and HTML allows text, links and images there. A `<p>` or a `<div>` in the card is reported by [std/vyx/hints](/docs/std/vyx/hints.html).

## Props {#props}

The slot is the content of the card.

[HoverCard](../../../std/uikit/HoverCard.vyx)

## Without styles {#base}

For your own CSS, use `HoverCard` from `std/components`.

[HoverCard](../../../std/components/HoverCard.vyx)
