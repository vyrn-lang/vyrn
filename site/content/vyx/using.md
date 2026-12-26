---
title: "Using the components"
description: "Point a router or a components folder at `std/uikit`, write its tags, and link the one script that adds keyboard support."
group: "The component kit"
order: 1
---

## Give a folder a kit {#kit}

A kit is a folder of `.vyx` files, and a generator takes it by its path. `componentsWith` compiles your components with it:

```vyrn
import { componentsWith } from "std/vyx"
import { signUp, vyxCss } from componentsWith("./components", "std/uikit")
```

A router takes it the same way. The second argument is a folder of your own components, or `""` for none:

```vyrn
import { pagesWith } from "std/ui"
import { route } from pagesWith("./routes", "./parts", "std/uikit")
```

A template then writes `<Button>Save</Button>`. A tag means the file of that name in your own folder first, then the kit's.

## Load the styles and the script {#assets}

The router serves the rules of the components at `/vyx.css` and links them. Without a router, `vyxCss()` returns them for your page to write.

Copy `web/vyrn-ui.js` from the repository and link it as a module. It adds the arrow keys of tabs and menus, the context menu, the keys that press a button, Escape for a tip, the search of a picker and a command palette, the calendar, the tags of a tags input, the buttons of a carousel, the bar of a splitter, the groups of a checkbox tree, the time and the voice of a toast, the copy button, the theme button and the mark on the current section. The other parts of a component need no script, and with no script the copy and theme buttons are hidden.

## Use both kits on one page {#both}

`std/components` holds the parts that have behaviour and no styles, and `std/uikit` puts styles on them. Both have a `Tabs`, so a script names the folder a tag comes from:

```vyrn
import { components } from "std/vyx"
import * as base from components("std/components")
```

The template writes `<base.Tabs>` for the one without styles. Give it a class, and your own `<style>` block sets how it looks.

## What the compiler refuses {#checks}

A prop that has no default is required, so a field without a label does not compile. A colour or a size that the theme does not state is a compile error at the attribute. [std/vyx-hints](/docs/std/vyx-hints.html) reads each page with its components put in place. It reports an element that HTML does not allow where it stands, and an id used twice, in the file that joins the two.
