---
title: "Hover card"
description: "A link that shows a preview of where it leads while the pointer or the focus is on it."
group: "Content"
order: 10
---

## Example {#example}

The link works as any link, and the card is an extra.

[AuthorCard](../../demos/AuthorCard.vyx)

## What it does {#behaviour}

The card waits a fifth of a second, so it does not flash as the pointer passes. The pointer and the Tab key can go into it, and it may hold links. It shows with no script, and with `vyrn-ui.js` Escape closes it.

A phone follows the link and never shows the card. If something is only in the card, a reader on a phone misses it.

## What it may hold {#content}

The link stands in a line of text, so the card holds text, links and pictures. The markup check of `std/vyx-hints` reports a `<p>` or a `<div>` in it, because HTML does not allow one there.

## Props {#props}

The slot is the content of the card.

[HoverCard](../../../std/uikit/HoverCard.vyx)

## Without styles {#base}

The same card for your own styles.

[HoverCard](../../../std/components/HoverCard.vyx)
