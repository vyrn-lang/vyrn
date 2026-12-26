---
title: "Views"
description: "A view is a function that returns a tree of elements. The server writes it as HTML, and the browser updates the page from it."
group: "The page"
order: 1
---

## Build a tree {#html}

[html](../../guide/html.vyrn)

`el` takes a tag, its attributes and its children. `text` is always escaped, so text from a user cannot become markup. Most pages are written as [.vyx files](/vyx/files.html), which look like HTML and compile to these calls.

## Lists and conditions {#lists}

A view is ordinary code, so a list is a `map` and a condition is an `if`.

[viewlist](../../guide/viewlist.vyrn)

`Key` names a row. When the list changes order, the browser moves that row and keeps what the user typed in it.

## HTML you trust {#raw}

A string never becomes markup by accident. `Raw` takes only a `Markup`: a tree you rendered with `toMarkup`, or text you mark with `TrustedMarkup`. Mark only text your program owns.

## On the server and in the browser {#twice}

The same function runs on both sides. The server writes a full document, so the page is there before a script runs, and works without one. In the browser, the program calls the function again after an event and changes only the parts that differ.

A small browser program exports three functions for that:

```vyrn
import { fireEvent, mountedView, patchView } from "std/dom"

export extern fn vyrnPatch() -> String { return patchView(view()) }
export extern fn vyrnView() -> String { return mountedView() }
export extern fn vyrnEvent(event: String) -> Bool { return fireEvent(event) }
```

`web/vyrn-dom.js` calls them. `vyrn dev` builds the browser program and serves both. [State](/vyx/state.html) shows a component that changes.
