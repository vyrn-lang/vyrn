---
title: "Context menu"
description: "A menu for one area of the page, opened with a right click, a long press or the menu key."
group: "Actions"
order: 3
---

## Example {#example}

[InvoiceMenu](../../demos/InvoiceMenu.vyx)

The slot `area` contains the part of the page the menu belongs to. The items are those of a [menu](/vyx/menu.html).

## Keyboard {#keyboard}

The menu key and Shift+F10 open the menu if the focus is inside the area. The area therefore needs a link or a button. Inside the menu, the keys are the same as for a menu.

## Offer another way {#other-way}

Safari on a phone does not report a long press, and without the script the menu of the browser opens. Offer the same actions in another place too, for example with a menu button in the row.

## Props {#props}

`label` is the name of the list for a screen reader.

[ContextMenu](../../../std/uikit/ContextMenu.vyx)

## Without styles {#base}

For your own CSS, use `ContextMenu` from `std/components`.

[ContextMenu](../../../std/components/ContextMenu.vyx)
