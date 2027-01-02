# std/desktop/components

The `.vyx` components of a desktop app, checked while the program is built.

[`views`](#views) makes what `components` of `std/vyx` does. What a window cannot show in the
`<style>` or `<template>` of a component is an error at its line:

```vyrn ignore
import { app, readFonts } from "std/desktop"
import { views } from "std/desktop/components"
import { tasks, vyxCss } from views("./ui")

fn main() -> Int64 {
    return await app("Tasks", () -> tasks("Tasks"), vyxCss(), readFonts(["fonts/Inter.otf"]))
}
```

The components of a kit and of other folders that these call are checked too. A value through
`var(..)` is checked by `app` when an element uses it.

## views

```vyrn
fn views(dir: String, kit: String = "", theme: String = "") -> Code
```

The components of the folder `dir` for a desktop app. `kit` and `theme` are those of
`components` of `std/vyx`.
