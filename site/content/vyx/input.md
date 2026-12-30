---
title: "Input"
description: "A text field on one line, with a label, a hint and an error message."
group: "Forms"
order: 1
---

## Example {#example}

A screen reader reads the label, the hint and the error when the field has focus.

[SignUp](../../demos/SignUp.vyx)

## Props {#props}

The kinds are those for text. There are other components for [numbers](/vyx/number-input.html) and for [dates and times](/vyx/date-and-time.html).

[Input](../../../std/uikit/Input.vyx)

## Events {#events}

Events on the tag are added to the `<input>`:

```vyx
<Input label="Name" name="name" @input="rename(event)"/>
```
