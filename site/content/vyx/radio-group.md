---
title: "Radio group"
description: "A question with several answers, of which one can be chosen."
group: "Forms"
order: 13
---

## Example {#example}

[ViewChoice](../../demos/ViewChoice.vyx)

The question is the `<legend>` of a `<fieldset>`, and a screen reader reads it with the answers. The arrow keys move between the answers.

## Props {#props}

The choices are the same records as for a [select](/vyx/select.html). `look` displays them as a list, as a row, or with `segments` as one connected bar.

[RadioGroup](../../../std/uikit/RadioGroup.vyx)

## Without styles {#base}

For your own CSS, use `RadioGroup` from `std/components`. This group has only the styles of the browser:

[SizeChoice](../../demos/SizeChoice.vyx)

[RadioGroup](../../../std/components/RadioGroup.vyx)
