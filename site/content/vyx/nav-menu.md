---
title: "Navigation menu"
description: "The main links of a website, with panels for groups of links."
group: "Navigation"
order: 7
---

## Example {#example}

[ShopNav](../../demos/ShopNav.vyx)

A `<small>` inside a link is displayed as a second line.

## What it does {#behaviour}

The navigation is a list of links and buttons, operated with Tab and Enter. A button opens a panel with more links. The browser closes it on Escape, on a click outside and when another panel opens. None of this needs a script.

`vyrn-ui.js` closes a panel after a click on one of its links. This is needed for links to a section of the same page.

Panels open on a click and not on hover, which is the same on a phone.

## Props {#props}

`current` marks the link to the current page.

[NavMenu](../../../std/uikit/NavMenu.vyx)

[NavMenuLink](../../../std/uikit/NavMenuLink.vyx)

[NavMenuPanel](../../../std/uikit/NavMenuPanel.vyx)

## Without styles {#base}

For your own CSS, use `NavMenu`, `NavMenuLink` and `NavMenuPanel` from `std/components`.

[NavMenu](../../../std/components/NavMenu.vyx)

[NavMenuLink](../../../std/components/NavMenuLink.vyx)

[NavMenuPanel](../../../std/components/NavMenuPanel.vyx)
