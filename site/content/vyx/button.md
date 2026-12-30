---
title: "Button"
description: "A button or a link in the colours, variants and sizes of the theme."
group: "Actions"
order: 1
---

## Example {#example}

[SaveButton](../../demos/SaveButton.vyx)

1. `variant="outline" href=` With `href`, the component renders an `<a>`, which can be opened in a new tab. Without it, it renders a `<button>`.
2. `color="error" variant="soft"` The values come from the [theme](/vyx/theming.html).

## Props {#props}

An unknown colour, variant or size is a compile error.

[Button](../../../std/uikit/Button.vyx)

## Open something {#open}

A button can open another element of the page by its id. No script is needed.

```vyx
<Button popover="sizes">Sizes</Button>
<Button command="close" target="terms">Close</Button>
```

The first button opens and closes the popover with the id `sizes`. The second closes the dialog with the id `terms`.
