---
title: "Accordion"
description: "Headings that each open a text, on their own or in a group where one is open at a time."
group: "Content"
order: 2
---

## Example {#example}

[ShippingQuestions](../../demos/ShippingQuestions.vyx)

`<Collapsible>` is one heading with its text. `<Accordion>` draws the frame around several.

## What the browser does {#native}

Each item is a `<details>` element and opens without a script. The text search of some browsers also finds text in closed items and opens them.

## Props {#props}

Items with the same `group` close each other. Without `group`, several can be open.

[Accordion](../../../std/uikit/Accordion.vyx)

[Collapsible](../../../std/uikit/Collapsible.vyx)

## Without styles {#base}

In the unstyled version, the slot `label` takes markup for the heading.

[Collapsible](../../../std/components/Collapsible.vyx)
