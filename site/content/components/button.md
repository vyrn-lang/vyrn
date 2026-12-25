---
title: "Button"
description: "A button or a link that looks like one, in the colours, variants and sizes of the theme."
group: "Actions"
order: 1
---

## Example {#example}

A button with an `href` is a link, so it opens in a new tab as a link does.

[SaveButton](../../demos/SaveButton.vyx)

## Props {#props}

`color`, `variant` and `size` take the values of the [theme](/components/theming.html), and any other value does not compile.

[Button](../../../std/uikit/Button.vyx)

## Open something {#open}

`popover` names a panel the button opens and closes. `command` and `target` tell another element what to do, such as `command="close" target="terms"` for a dialog. The browser does both without a script.
