---
title: "Colour input"
description: "A field that opens the colour picker of the browser."
group: "Forms"
order: 15
---

## Example {#example}

[AccentColor](../../demos/AccentColor.vyx)

The form sends the colour as `#` with six hexadecimal digits.

## Props {#props}

`value` has to be in the same form. Another one, such as `red`, is a compile error, because browsers show black for it.

[ColorInput](../../../std/uikit/ColorInput.vyx)
