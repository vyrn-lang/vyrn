# std/desktop/style

Reads the part of CSS a desktop app draws, and gives each element of a view its style.

```vyrn
import { print } from "std/io"
import { Screen, Sheet, Style, elementOf } from "std/desktop/style"

fn main() -> Int64 {
    let mut sheet = Sheet.read([".card { padding: 0.5rem 1rem; color: #4f46e5 } .card:hover { opacity: 0.5 }"])
    let card = elementOf("div", [("class", "card")])
    let style = sheet.styleOf([card], Style.of(), Screen { wide: 800.0, high: 600.0, dark: false })
    print("\{style.padding[3].px} units at the left, opacity \{style.opacity}")
    return 0
}
```

A property, a value or a selector outside that part is never skipped in silence:
`sheet.refused` has a line for each. A value that comes through `var(..)` is read when an element
uses it, so its line is there after `styleOf`.

## Length

```vyrn
type Length = { px: Float64, part: Float64 }
```

A length: `px` units and `part` of the length it is measured against, 1 for `100%`.

## Length.within

```vyrn
fn Length.within(self: Length, whole: Float64) -> Float64
```

The length in units, measured against `whole`.

## Shadow

```vyrn
type Shadow = { x: Float64, y: Float64, blur: Float64, grown: Float64, color: Color }
```

A shadow: how far it is moved, how wide it fades, how much it is grown, and its color.

## Screen

```vyrn
type Screen = { wide: Float64, high: Float64, dark: Bool }
```

What a view is shown on, for `@media`, `vw` and `vh`.

## Style

```vyrn
type Style = { display: String, direction: String, wrap: Bool, grow: Float64, shrink: Float64, basis: Option<Length>, rowGap: Length, columnGap: Length, items: String, own: String, justify: String, width: Option<Length>, height: Option<Length>, minWidth: Option<Length>, minHeight: Option<Length>, maxWidth: Option<Length>, maxHeight: Option<Length>, borderBox: Bool, margin: Array<Option<Length>>, padding: Array<Length>, border: Array<Float64>, borderColor: Color, radius: Length, position: String, inset: Array<Option<Length>>, overflow: String, back: Color, ink: Color, opacity: Float64, shadows: Array<Shadow>, visible: Bool, outline: Float64, outlineColor: Color, outlineOffset: Float64, size: Float64, weight: Int64, family: String, line: Float64, align: String, underline: Bool, strike: Bool, nowrap: Bool, cursor: String, touchable: Bool, fit: String, variables: Map<String, String> }
```

The style of an element. The four sides are the top, the right, the bottom and the left. A
size of `None` is `auto`, and as a greatest size `none`.

## Style.of

```vyrn
fn Style.of() -> Style
```

The style an element starts from: a box with text of 16 units in black.

## Style.settle

```vyrn
fn Style.settle(modify self: Style) -> Unit
```

Drops what only the elements below need, once they have their styles.

## Style.below

```vyrn
fn Style.below(self: Style) -> Style
```

What a child of an element of this style starts from.

## Styled

```vyrn
type Styled = { tag: String, classes: Array<String>, attrs: Array<(String, String)>, states: Array<String> }
```

An element as selectors see it. `states` are the pseudo-classes it has now, such as
`"hover"`.

## elementOf

```vyrn
fn elementOf(tag: String, attrs: Array<(String, String)>) -> Styled
```

The element `tag` with `attrs`, whose `class` gives its classes.

## Sheet

```vyrn
type Sheet = { rules: Array<Rule>, refused: Array<String> }
```

The rules of an app.

## Sheet.read

```vyrn
fn Sheet.read(chunks: Array<String>) -> Sheet
```

The rules of `chunks` in order, such as the `vyxCss()` of a components module.

## Sheet.refuse

```vyrn
fn Sheet.refuse(modify self: Sheet, what: String) -> Unit
```

Adds a line to `refused`, once.

## Sheet.block

```vyrn
fn Sheet.block(modify self: Sheet, css: String, only: Array<String>) -> Unit
```

The rules in `css`, which hold where every query of `only` does.

## Sheet.rule

```vyrn
fn Sheet.rule(modify self: Sheet, head: String, body: String, only: Array<String>) -> Unit
```

## Sheet.styleOf

```vyrn
fn Sheet.styleOf(modify self: Sheet, path: Array<Styled>, around: Style, screen: Screen) -> Style
```

The style of the last element of `path`, which leads to it from the root. `around` is its
parent's. A declaration whose variables make no value of its property sets nothing, and
`refused` gains a line for it.
