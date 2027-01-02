# std/theme

A design system as data: tokens, and the values each variant may take.

`theme("./theme.json")` writes, for each axis of the file such as `color`, a type
`Color` that only its values satisfy, `defaultColor()` and `everyColor()`, and one
stylesheet in `vyxCss()`. A `.vyx` component whose script imports `vyxCss` with the types serves the sheet.

```json
{
  "tokens": { "--ui-text": "light-dark(#111, #eee)" },
  "axes": {
    "color": {
      "default": "primary",
      "values": {
        "primary": { "--ui-c": "#1d4ed8", "--ui-on": "#fff" },
        "neutral": { "--ui-c": "var(--ui-text)", "--ui-on": "light-dark(#fff, #111)" }
      }
    }
  }
}
```

An element with `data-color="primary"` carries the properties of that value, and the page
those of each axis's default, so a
component states its rules once in terms of `--ui-c`, and a new colour is one line of
the file. These are refused, each naming its place: a value that leaves out a property
another value of its axis sets, a default that is not one of the values, a `var()` of
a property
the file does not set, a token that reads a property of an axis, a property that two axes
set, and text that would end its declaration.

A property of one axis may read one of another, as `"--ui-face": "var(--ui-c)"`. An
element then names both axes, since without `data-variant` it takes the `--ui-face` of its
parent, with the parent's colour in it.

`"contrast": [{ "text": "--ui-on", "on": "--ui-c", "over": "--ui-page", "least": 4.5 }]`
states that one colour stays readable on another. It is computed for every
combination of values the two depend on, in the light scheme and the dark one, and
a pair below `least` is refused with the combination that breaks it. Such a colour
is `#rrggbb`, `transparent`, `light-dark()` or a `var()` of one.

`light-dark()` follows the reader's system, or `data-theme="light"` or `"dark"` on
`<html>`.

## theme

```vyrn
fn theme(path: String) -> Code
```

Writes the types and the stylesheet of the theme at `path`.
