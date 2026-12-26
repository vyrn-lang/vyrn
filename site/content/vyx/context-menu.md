---
title: "Context menu"
description: "The menu of one place on the page, opened by a right click, a long press or the menu key."
group: "Actions"
order: 3
---

## Example {#example}

What the reader clicks goes into the slot `area`, and the items are those of a [menu](/vyx/menu.html).

[InvoiceMenu](../../demos/InvoiceMenu.vyx)

## Keyboard {#keyboard}

The menu key and Shift+F10 open the menu of the element that has focus, so put a link or a button in the area. In the menu, the keys are those of a menu.

## Offer another way {#other-way}

Safari on a phone sends no event for a long press, and without the script the browser shows its own menu. Show the same actions in one more place, such as a menu button in the row.

## Props {#props}

The list takes its name from `label`, since no button names it.

[ContextMenu](../../../std/uikit/ContextMenu.vyx)

## Without styles {#base}

The same menu for your own styles.

[ContextMenu](../../../std/components/ContextMenu.vyx)
