---
title: "Views"
description: "Build HTML as a tree of values, on the server and in the browser."
group: "The page"
order: 1
---

## Build a tree {#html}

[html](../../guide/html.vyrn)

1. `el("li", [cls("row")]` A tag, its attributes and its children.
2. `row("Gadget & Co")` `text` escapes its argument. The output contains `&amp;`.

Most pages are written as [.vyx files](/vyx/files.html), which look like HTML and are compiled to these calls.

## Lists and conditions {#lists}

[viewlist](../../guide/viewlist.vyrn)

1. `if t.done { "done" }` Conditions are ordinary code.
2. `Key("\{t.id}")` Identifies the row. If the order changes, the browser moves the existing elements, and text typed into a row is kept.
3. `tasks.map(row)` One `li` for each task.

## HTML you trust {#raw}

To insert HTML from a string, such as the output of a Markdown converter, mark it with `TrustedMarkup` and pass it to `Raw`. The string is not escaped. Do not use it for text from users.

## On the server and in the browser {#twice}

The server renders a view to a complete HTML document, which is readable before any script has loaded. In the browser, the same function is called again after each event, and the changed parts of the page are updated.

The browser program exports three functions for this:

```vyrn
import { fireEvent, mountedView, patchView } from "std/web/dom"

export extern fn vyrnPatch() -> String { return patchView(view()) }
export extern fn vyrnView() -> String { return mountedView() }
export extern fn vyrnEvent(event: String) -> Bool { return fireEvent(event) }
```

They are called by `web/vyrn-dom.js`. `vyrn dev` compiles the browser program and serves both files. [State](/vyx/state.html) shows a component that changes.
