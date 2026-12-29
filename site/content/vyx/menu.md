---
title: "Menu"
description: "A button that opens a list of links and actions, with submenus and keyboard control."
group: "Actions"
order: 2
---

## Example {#example}

The list is a popover. The browser displays it above the page and closes it after a click outside.

[PageMenu](../../demos/PageMenu.vyx)

## A menu inside a menu {#submenu}

`<Submenu>` is an item with a list of its own, which opens beside it:

[FileMenu](../../demos/FileMenu.vyx)

It opens when the pointer rests on the item, or with the right arrow key in a left-to-right language. The left arrow key closes it. Choosing an item closes all lists.

## Keyboard {#keyboard}

| Key | Effect |
| --- | --- |
| up, down, Home, End | move through the items |
| a letter | moves to the next item that starts with it |
| Escape | closes the menu and returns the focus to the button |

Without the script, Tab moves through the items.

## Props {#props}

An item with `href` is a link.

[Menu](../../../std/uikit/Menu.vyx)

[MenuItem](../../../std/uikit/MenuItem.vyx)

[Submenu](../../../std/uikit/Submenu.vyx)

`<MenuLook>` contains the border and the colours of the list. `<Menu>` uses it, and you can put it around a list of your own.

[MenuLook](../../../std/uikit/MenuLook.vyx)

## Without styles {#base}

In the unstyled version, the slot `button` replaces the whole button, and `label` replaces its content.

[Menu](../../../std/components/Menu.vyx)

[MenuItem](../../../std/components/MenuItem.vyx)

[Submenu](../../../std/components/Submenu.vyx)
