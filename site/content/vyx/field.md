---
title: "Field"
description: "A label, a hint and an error message around a control of your own."
group: "Forms"
order: 21
---

## Example {#example}

The control inside needs the id given in `name`. The hint has the id `<name>-hint`, and the error has `<name>-error`.

[PaintField](../../demos/PaintField.vyx)

## Props {#props}

`hintId` and `errorId` from [std/uikit](/docs/std/uikit.html) return the two ids. `noted` returns the complete value for `aria-describedby`.

[Field](../../../std/uikit/Field.vyx)

## A field of several controls {#group}

`<Group>` is the same for a `<fieldset>` with several controls, and is used by the [radio group](/vyx/radio-group.html) and the [checkbox group](/vyx/checkbox-group.html). `<Notes>` renders the hint and the error without a label.

[Group](../../../std/uikit/Group.vyx)

[Notes](../../../std/uikit/Notes.vyx)
