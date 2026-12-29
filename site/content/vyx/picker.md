---
title: "Picker"
description: "A field with a search over a long list of choices, for one or several answers."
group: "Forms"
order: 9
---

## Example {#example}

[CityPicker](../../demos/CityPicker.vyx)

The search ignores case and accents: `reykjavik` finds "Reykjavík".

## Keyboard {#keyboard}

When the panel opens, the focus is in the search field. Enter chooses the first match, and the arrow keys move through the matches. With `several`, the panel stays open until Escape is pressed. A screen reader reads the number of matches.

## Without a script {#script}

The choices are radio buttons or checkboxes, and the form sends them as such. The search and the text on the button need `vyrn-ui.js`. Without it, the choices are displayed as a list in the page.

## When to use it {#when}

For a short list, use a [select](/vyx/select.html). If text that is not in the list is allowed, use a [combobox](/vyx/combobox.html).

A picker has no `required`. The server has to check that a choice was made.

## Props {#props}

All texts of the component are props and can be translated.

[Picker](../../../std/uikit/Picker.vyx)

## Without styles {#base}

For your own CSS, use `Picker` from `std/components`.

[Picker](../../../std/components/Picker.vyx)
