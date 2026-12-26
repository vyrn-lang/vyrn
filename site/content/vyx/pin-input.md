---
title: "PIN input"
description: "A field for a short code, drawn as a box for each character and still one field to the browser."
group: "Forms"
order: 18
---

## Example {#example}

A phone offers the code of a message that has just arrived.

[SignInCode](../../demos/SignInCode.vyx)

## One field {#one-field}

The boxes are the background of one text field. So paste, Backspace and the code of a password manager work as they do in any field, a screen reader meets one name and not six, and no script is needed.

## Props {#props}

`length` is a number from 4 to 8, and any other does not compile. With `letters`, the code takes Latin letters too.

[PinInput](../../../std/uikit/PinInput.vyx)
