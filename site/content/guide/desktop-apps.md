---
title: "Desktop apps"
description: "Show a component in a window of its own, without a browser."
group: "Other systems"
order: 5
---

## Show a component in a window {#app}

A component of an app is the same kind of [`.vyx` file](/vyx/files.html) as on a web page:

```vyx
<script>
state {
    note: String = "",
    day: String = "today",
}
</script>

<template>
<main class="page">
  <h1>Reminder</h1>
  <textarea rows="3" placeholder="What is it?" :value="state.note" @input="state.note = event.value.copy()"></textarea>
  <label>Day <select :value="state.day" @change="state.day = event.value.copy()">
    <option value="today">Today</option>
    <option value="tomorrow">Tomorrow</option>
  </select></label>
  <p>{{ state.note }} {{ state.day }}</p>
</main>
</template>

<style>
.page { display: flex; flex-direction: column; gap: 12px; padding: 20px }
.page > h1 { margin: 0; font-size: 20px }
</style>
```

It is the file `reminder/Reminder.vyx`. This program shows it in a window:

[desktopapp](../../guide/desktopapp.vyrn)

1. `views("./reminder")` Makes a function of each file in the folder.
2. `readFonts(["Inter.otf"])` The font to write with, from a file beside the program.
3. `app("Reminder"` Opens the window and shows the component until the user closes it. It answers the exit code.

The window needs SDL 3.4 or later where the app runs, as on the page [Windows and drawing](/guide/windows.html).

## What a window shows {#parts}

| Part | What works |
| --- | --- |
| Layout | blocks, flexbox, absolute and relative places, scrolling |
| Look | colours, borders, rounded corners, shadows, opacity, `:hover`, `:focus-visible`, `@media` |
| Fields | `input` for text, `checkbox` and `radio`, `textarea`, `select`, forms |
| Pictures | `img` with a PNG, JPEG or WebP file, and `object-fit` |
| Keys | Tab between fields, arrows, selection, copy and paste, input methods |

Grid, `::before`, transitions, tables and other picture formats are missing. `views` reports them when you build:

```text
ui/Tasks.vyx:13:35: a window cannot show `rotate: 45deg` in `.page`
```

## Show a picture {#pictures}

`src` is the path of a PNG, JPEG or WebP file, from the folder where the app runs:

```vyx
<img src="pictures/face.png" alt="Your face"/>
```

If the file is missing, the window shows the text of `alt`.

## Test an app {#test}

`AppPage` is the same app without a window. This test types a note:

```vyrn
import { assertEq } from "std/assert"
import { AppPage, readFonts } from "std/desktop"
import { views } from "std/desktop/components"
import { reminder, vyxCss } from views("./reminder")

test "the note is shown with its day" {
    let mut page = AppPage.of(vyxCss(), readFonts(["Inter.otf"]))
    page.resize(360.0, 280.0)
    page.show(reminder())
    page.key("Tab")
    page.write("Water the plants")
    page.show(reminder())
    assertEq(page.words(), "Reminder Day Water the plants today")
}
```

1. `page.show(reminder())` Places the component. Call it again after each click or key.
2. `page.key("Tab")` Gives the focus to the first field.
3. `page.words()` The text on the page, without what stands in fields.

`page.click(x, y)` clicks at a place.

`page.find("name")` returns the area of the element with this class or `id`.
