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

`kind` is the `type` of the `<input>`, limited to the types for text. For numbers, dates and times, use [number input](/vyx/number-input.html) and [date and time input](/vyx/date-and-time.html).

[Input](../../../std/uikit/Input.vyx)

## Events {#events}

Events on the tag are added to the `<input>`: `<Input label="Name" name="name" @input="rename(event)"/>`.
