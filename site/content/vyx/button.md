---
title: "Button"
description: "A button or a link in the colours, variants and sizes of the theme."
group: "Actions"
order: 1
---

## Example {#example}

With `href`, the component renders an `<a>`, which can be opened in a new tab. Without it, it renders a `<button>`.

[SaveButton](../../demos/SaveButton.vyx)

## Props {#props}

The values of `color`, `variant` and `size` come from the [theme](/vyx/theming.html).

[Button](../../../std/uikit/Button.vyx)

## Open something {#open}

`popover="id"` opens and closes the popover with that id. `command` and `target` send a command to another element, for example `command="close" target="terms"` to close the dialog `terms`. Both are features of the browser and need no script.
