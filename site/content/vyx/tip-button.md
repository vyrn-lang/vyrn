---
title: "Button with a tip"
description: "A button with a short text that is shown while the pointer or the focus is on it."
group: "Actions"
order: 8
---

## Example {#example}

[DraftTip](../../demos/DraftTip.vyx)

A screen reader reads the text after the name of the button.

## What it does {#behaviour}

The text is shown without a script. `vyrn-ui.js` adds Escape to close it. On a phone, there is no pointer to hold over the button. Do not put information that is needed into the tip.

## Props {#props}

If the button contains an icon and no text, set its name with `label`.

[TipButton](../../../std/uikit/TipButton.vyx)

## Without styles {#base}

In the unstyled version, the slot `button` takes a button of your own. It needs `aria-describedby` with the id of the tip.

[TipButton](../../../std/components/TipButton.vyx)
