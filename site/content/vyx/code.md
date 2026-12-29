---
title: "Highlighted code"
description: "A block of code coloured by its language on the server, with four palettes, line numbers and no script."
group: "Code and files"
order: 1
---

## Example {#example}

`lang` names the language. The colours are part of the HTML, and no script runs in the page.

[ShopCode](../../demos/ShopCode.vyx)

The tag starts with `code.` because the file imports the folder under that name. If all of your components use the folder, make it their kit instead, and write `<Code>`:

```vyrn
import { shop } from componentsWith("./components", "std/codekit")
```

## Languages {#languages}

`std/highlight` holds one JSON file per language, and `lang` takes each name in them, such as `ts`, `python` or `diff`. A block in another language is shown without colours.

To add a language, copy the folder `std/highlight` into your project and add a file to it. [std/highlight](/docs/std/highlight.html) describes the format and colours a text without a component.

## Palettes {#palettes}

`palette` takes `harbor`, `orchard`, `violet` or `graphite`. Each has a light and a dark version.

[OrchardCode](../../demos/OrchardCode.vyx)

`data-palette` on any element sets the palette of all the components inside it. The palettes are one file, `std/codekit/code.json`, and the build stops if a colour in it is too faint to read on its background. [Theming](/vyx/theming.html#contrast) describes that check.

## Props {#props}

`<Code>` takes the text as `code`. All other props are optional.

[Code](../../../std/codekit/Code.vyx)

The colours come from `<Inks>`, which wraps each component of the folder. Your own component can use it for the same colours.

[Inks](../../../std/codekit/Inks.vyx)
