---
title: "Field"
description: "A label, a hint and an error message around a control of your own."
group: "Forms"
order: 21
---

## Example {#example}

[PaintField](../../demos/PaintField.vyx)

1. `name="paint" hint=` The field makes the ids of its hint and its error from this name.
2. `id="paint"` The control needs the same id.
3. `aria-describedby="paint-hint"` A screen reader reads the hint with the control. The id of an error is `paint-error`.

## Props {#props}

In your own component, `noted` from [std/uikit](/docs/std/uikit.html) returns the complete value for `aria-describedby`.

[Field](../../../std/uikit/Field.vyx)

## A field of several controls {#group}

`<Group>` is the same for a set of controls. The [radio group](/vyx/radio-group.html) and the [checkbox group](/vyx/checkbox-group.html) use it.

`<Notes>` renders the hint and the error without a label.

[Group](../../../std/uikit/Group.vyx)

[Notes](../../../std/uikit/Notes.vyx)
