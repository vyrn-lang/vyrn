---
title: "Field"
description: "The label, the hint and the error around a control of your own, for a field this kit does not have."
group: "Forms"
order: 15
---

## Example {#example}

Give the control the id that `name` states. Its hint has the id `<name>-hint` and its error `<name>-error`.

[PaintField](../../demos/PaintField.vyx)

## Props {#props}

[hintId and errorId](/docs/std/uikit.html) give those two ids, and `noted` the whole `aria-describedby`.

[Field](../../../std/uikit/Field.vyx)

## A field of several controls {#group}

`<Group>` lays out a `<fieldset>` of your own as the [radio group](/vyx/radio-group.html) and the [checkbox group](/vyx/checkbox-group.html) stand. `<Notes>` writes the hint and the error alone.

[Group](../../../std/uikit/Group.vyx)

[Notes](../../../std/uikit/Notes.vyx)
