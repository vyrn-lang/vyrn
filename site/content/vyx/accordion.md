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

Each one is a `<details>`, and it opens without a script. If the browser supports it, its text search also looks in closed ones.

## Props {#props}

Leave out `group` to let several be open at once.

[Accordion](../../../std/uikit/Accordion.vyx)

[Collapsible](../../../std/uikit/Collapsible.vyx)

## Without styles {#base}

The slot `label` takes markup in place of the text.

[Collapsible](../../../std/components/Collapsible.vyx)
