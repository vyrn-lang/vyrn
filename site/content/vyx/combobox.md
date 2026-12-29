---
title: "Combobox"
description: "A text field with suggestions, which also accepts other text."
group: "Forms"
order: 8
---

## Example {#example}

[CityField](../../demos/CityField.vyx)

The browser displays the list and filters it while the reader types.

## When to use it {#when}

Use a combobox if text that is not in the list is allowed. The form sends whatever is in the field, and the server has to check it. If one of the choices is required, use a [select](/vyx/select.html), or a [picker](/vyx/picker.html) for a long list.

## Props {#props}

The options are strings. The form sends the string that is displayed.

[Combobox](../../../std/uikit/Combobox.vyx)
