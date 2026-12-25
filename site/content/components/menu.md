---
title: "Menu"
description: "A button that opens a list of links and actions, with the arrow keys and letters a menu has in a desktop program."
group: "Actions"
order: 2
---

## Example {#example}

The list is a popover, so the browser puts it above the page and closes it on a click outside.

[PageMenu](../../demos/PageMenu.vyx)

## Keyboard {#keyboard}

The menu takes focus when it opens. The arrow keys, Home and End move, and a letter goes to the next item that starts with it. Escape closes the menu and puts focus back on the button. Without the script, Tab moves through the items.

## Props {#props}

An item with an `href` is a link.

[Menu](../../../std/uikit/Menu.vyx)

[MenuItem](../../../std/uikit/MenuItem.vyx)

## Without styles {#base}

The same menu for your own styles. The slot `button` takes the whole button, and `label` only what is in it.

[Menu](../../../std/components/Menu.vyx)

[MenuItem](../../../std/components/MenuItem.vyx)
