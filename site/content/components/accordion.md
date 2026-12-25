---
title: "Accordion"
description: "A list of headings that each open a text. One stays open at a time when they share a group."
group: "Content"
order: 2
---

## Example {#example}

A collapsible works on its own too. The accordion only draws the frame around several.

[ShippingQuestions](../../demos/ShippingQuestions.vyx)

## What the browser does {#native}

Each one is a `<details>`, so it opens with no script, and the search of the browser finds the text in a closed one where the browser supports it.

## Props {#props}

Leave out `group` to let several be open at once.

[Accordion](../../../std/uikit/Accordion.vyx)

[Collapsible](../../../std/uikit/Collapsible.vyx)

## Without styles {#base}

The slot `label` takes markup in place of the text.

[Collapsible](../../../std/components/Collapsible.vyx)
