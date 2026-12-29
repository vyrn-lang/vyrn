---
title: "PIN input"
description: "A field for a short code, displayed as one box for each character."
group: "Forms"
order: 18
---

## Example {#example}

[SignInCode](../../demos/SignInCode.vyx)

Phones suggest the code from a message that has just arrived.

## One field {#one-field}

The boxes are the background of a single text field. Pasting, Backspace and password managers work as in any text field, and a screen reader reads one name. No script is needed.

## Props {#props}

`length` is a number from 4 to 8, and another number is a compile error. The code consists of digits. `letters` also allows Latin letters.

[PinInput](../../../std/uikit/PinInput.vyx)
