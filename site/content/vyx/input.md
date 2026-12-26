---
title: "Input"
description: "A one-line text field with its label, a hint and an error, each tied to the field for assistive technology."
group: "Forms"
order: 1
---

## Example {#example}

The label, the hint and the error belong to the field: a screen reader reads all three with it.

[SignUp](../../demos/SignUp.vyx)

## Props {#props}

`kind` takes the kinds of `<input>` that hold typed text. Any other does not compile. A [number](/vyx/number-input.html), a [date or a time](/vyx/date-and-time.html) has a field of its own, which takes its bounds.

[Input](../../../std/uikit/Input.vyx)

## Events {#events}

An event you write on the tag reaches the field: `<Input label="Name" name="name" @input="rename(event)"/>`.
