---
title: "Navigation menu"
description: "The links at the top of a website, some of them in panels that open under a button."
group: "Navigation"
order: 7
---

## Example {#example}

A `<small>` in a link is a second line under its text.

[ShopNav](../../demos/ShopNav.vyx)

## What it does {#behaviour}

The navigation is a list of links and buttons, so Tab and Enter work it, and a screen reader says how many there are. The browser opens a panel over the page, closes it on Escape or a click outside, and shows one at a time, all with no script. With `vyrn-ui.js`, a link in a panel closes it, which matters when the link leads to a part of the same page.

A panel opens on a click and never under the pointer alone, so it works the same on a phone.

## Props {#props}

`current` marks the page being read.

[NavMenu](../../../std/uikit/NavMenu.vyx)

[NavMenuLink](../../../std/uikit/NavMenuLink.vyx)

[NavMenuPanel](../../../std/uikit/NavMenuPanel.vyx)

## Without styles {#base}

The same navigation for your own styles.

[NavMenu](../../../std/components/NavMenu.vyx)

[NavMenuLink](../../../std/components/NavMenuLink.vyx)

[NavMenuPanel](../../../std/components/NavMenuPanel.vyx)
