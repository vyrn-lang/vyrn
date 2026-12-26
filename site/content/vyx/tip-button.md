---
title: "Button with a tip"
description: "A button that shows a short text while the pointer or the focus is on it."
group: "Actions"
order: 8
---

## Example {#example}

The tip is read after the name of the button, also while it is not shown.

[DraftTip](../../demos/DraftTip.vyx)

## What it does {#behaviour}

The tip shows with no script. With `vyrn-ui.js`, Escape closes it. A phone has no pointer to hold over a button, so put nothing in a tip that the reader needs.

## Props {#props}

A button that shows an icon alone takes its name as `label`.

[TipButton](../../../std/uikit/TipButton.vyx)

## Without styles {#base}

The slot `button` takes a button of your own, which names the tip in `aria-describedby`.

[TipButton](../../../std/components/TipButton.vyx)
