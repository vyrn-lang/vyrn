---
title: "Using the components"
description: "Add the component kit to a router or a components folder, and load its styles and script."
group: "The component kit"
order: 1
---

## Give a folder a kit {#kit}

A kit is a folder of `.vyx` files. `std/uikit` is the styled one in the standard library. `componentsWith` compiles the components of your folder together with it:

```vyrn
import { componentsWith } from "std/vyx"
import { signUp, vyxCss } from componentsWith("./components", "std/uikit")
```

For a router, use `pagesWith`. Its second argument is a folder with your own components, or `""`:

```vyrn
import { pagesWith } from "std/ui"
import { route } from pagesWith("./routes", "./parts", "std/uikit")
```

Templates in these folders can then contain `<Button>Save</Button>`. If your folder has a `Button.vyx`, it is used in place of the one from the kit.

## Load the styles and the script {#assets}

The router serves the styles of all components at `/vyx.css` and adds the link to each page. Without a router, `vyxCss()` returns them as text.

Copy `web/vyrn-ui.js` from the repository into your public files and load it as a module:

```vyx
<script type="module" src="/vyrn-ui.js"></script>
```

These parts depend on the script:

- arrow keys in tabs and menus, and keyboard shortcuts of buttons
- the context menu, and Escape in tips and hover cards
- the search in a picker and in the command palette
- the calendar, the tags input, the buttons of a carousel and the bar of a splitter
- the group boxes of a checkbox tree
- the timer and the screen reader announcement of a toast
- the copy button, the theme button and the highlight of the current section

The page of each component describes what works without it. The copy and theme buttons are hidden in that case.

## Use both kits on one page {#both}

`std/components` contains the behaviour of the components without any styles, and `std/uikit` adds the styles. To use an unstyled component next to the kit, import its folder under a name:

```vyrn
import { components } from "std/vyx"
import * as base from components("std/components")
```

`<base.Tabs>` in the template is the unstyled version. Add a class to it, and style it in the `<style>` block of your component.

## What the compiler refuses {#checks}

- a missing prop, if the component gives it no default, such as the label of a field
- a value of `color`, `variant` or `size` that is not in the [theme](/vyx/theming.html)

[std/vyx-hints](/docs/std/vyx-hints.html) also checks the HTML of each page with its components inserted. It reports elements in places where HTML does not allow them, and ids that occur twice.
