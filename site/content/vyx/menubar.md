---
title: "Menu bar"
description: "A row of menus as in a desktop program, for an editor or a similar tool."
group: "Actions"
order: 4
---

## Example {#example}

[EditorBar](../../demos/EditorBar.vyx)

The bar contains the `<Submenu>` and `<MenuItem>` of a [menu](/vyx/menu.html).

## Keyboard {#keyboard}

Tab moves to the bar and then past it. Inside, the left and right arrow keys move from menu to menu, and the down arrow key opens one. While a menu is open, left and right open the next one, and so does moving the pointer.

## When to use it {#when}

A screen reader treats a menu bar as part of an application and changes how its keys work. For the links of a website, use a [navigation menu](/vyx/nav-menu.html).

## Props {#props}

`label` is the name of the bar for a screen reader.

[Menubar](../../../std/uikit/Menubar.vyx)

## Without styles {#base}

For your own CSS, use `Menubar` from `std/components`.

[Menubar](../../../std/components/Menubar.vyx)
