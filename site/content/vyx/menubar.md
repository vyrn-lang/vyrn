---
title: "Menu bar"
description: "A bar of menus as a desktop program has one, for an editor or another tool that fills the page."
group: "Actions"
order: 4
---

## Example {#example}

The bar holds the `<Submenu>` and `<MenuItem>` of a [menu](/vyx/menu.html).

[EditorBar](../../demos/EditorBar.vyx)

## Keyboard {#keyboard}

The bar is one stop of the Tab key. The left and right arrow keys move along it, and the down arrow opens a list. In an open list they go on to the next one. Once a list is open, the mouse opens another by moving to its item.

## When to use it {#when}

A screen reader treats the bar as part of an application. For the links of a website, take the [navigation menu](/vyx/nav-menu.html).

## Props {#props}

The bar needs a name, since a page can hold two.

[Menubar](../../../std/uikit/Menubar.vyx)

## Without styles {#base}

The same bar for your own styles.

[Menubar](../../../std/components/Menubar.vyx)
