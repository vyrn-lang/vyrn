---
title: "Picker"
description: "A field with a search, for one or several of a long list of choices, in groups or not."
group: "Forms"
order: 7
---

## Example {#example}

Type a part of a name. Case and accents do not count, so `reykjavik` finds Reykjavík.

[CityPicker](../../demos/CityPicker.vyx)

## Keyboard {#keyboard}

Focus starts in the search. Enter picks the first match, and the arrow keys move through the matches without picking one. With `several`, the panel stays open until Escape. A screen reader hears how many choices match.

## Without a script {#script}

The choices are radio buttons or checkboxes, so a form sends them as it sends those. The search and the text on the button need `vyrn-ui.js`. Where scripts are off, the choices stand on the page as a plain list.

## When to use it {#when}

A [select](/vyx/select.html) is enough for a short list, and a [combobox](/vyx/combobox.html) takes text that is not on the list. A picker has no `required`, so your server checks that something was chosen.

## Props {#props}

The texts a reader meets are props, so a page in another language sets its own.

[Picker](../../../std/uikit/Picker.vyx)

## Without styles {#base}

The same picker for your own styles.

[Picker](../../../std/components/Picker.vyx)
