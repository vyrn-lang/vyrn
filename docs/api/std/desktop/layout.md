# std/desktop/layout

Places the elements of a view in a window: blocks, rows and columns of flexbox, and lines
of text, by the styles `std/desktop/style` gives them.

`std/desktop` shows what this module places. A length is in units (`std/graphics/window`).

## Weighted

```vyrn
type Weighted = { family: String, weight: Int64, face: Face }
```

A font of an app: its family, how bold it is as `font-weight` counts, and its place in the canvas.

## Pointed

```vyrn
type Pointed = { over: Option<Array<Int64>>, focus: Option<Array<Int64>>, pressed: Bool, keys: Bool }
```

What the user points at and has chosen: child indexes from the root to an element.

## Box

```vyrn
type Box = { tag: String, style: Style, attrs: Array<(String, String)>, path: Array<Int64>, kids: Array<Int64>, text: String, lines: Array<Line>, face: Face, area: Area, content: Float64, base: Float64, measured: Int64, picture: Option<(Float64, Float64)>, choices: Array<Offered>, own: Float64 }
```

An element, a text or a row of them as it stands in the window. `path` are the child indexes
that lead to the element, or to the one a text is in. `content` is how high what it holds is, and in
a text how wide a space is. A padding in parts is measured by `base`, the width of the box around.

### `picture: Option<(Float64, Float64)>`

How wide and high the picture in the box is by itself, or `None` if the box holds none.

### `choices: Array<Offered>`

What a `select` offers.

### `own: Float64`

How wide a field is if its style does not say.

## Offered

```vyrn
type Offered = { value: String, label: String, off: Bool, chosen: Bool }
```

An `option` of a `select`. One that is `off` cannot be chosen.

## Shown

```vyrn
type Shown = { box: Int64, clip: Area, opacity: Float64 }
```

A box in the order of drawing: what of the window it may color, and how much of it is seen.

## PlacedView

```vyrn
type PlacedView = { boxes: Array<Box>, order: Array<Shown>, scrolled: Map<String, Float64>, spread: Array<Int64>, paragraphs: Array<Paragraph>, known: Map<String, Int64>, pictures: Map<String, (Int64, Int64)> }
```

The boxes of a view. `scrolled` says how far each element is scrolled, by its path.

### `pictures: Map<String, (Int64, Int64)>`

The width and height of each picture that an `img` may name.

## pathName

```vyrn
fn pathName(path: Array<Int64>) -> String
```

A path as one word, such as `0.2`.

## leadsTo

```vyrn
fn leadsTo(path: Array<Int64>, leaf: Array<Int64>) -> Bool
```

Whether the element at `path` is at `leaf` or around it.

## attrsOf

```vyrn
fn attrsOf(attrs: Array<Attr>) -> Array<(String, String)>
```

The attributes of an element as names and values.

## attrOf

```vyrn
fn attrOf(attrs: Array<(String, String)>, name: String) -> Option<String>
```

The value of attribute `name`.

## unshown

```vyrn
fn unshown(tag: String, attrs: Array<(String, String)>) -> Option<String>
```

What to say of an element that a window cannot show.

## PlacedView.of

```vyrn
fn PlacedView.of() -> PlacedView
```

## PlacedView.show

```vyrn
fn PlacedView.show(modify self: PlacedView, view: Html, sheet: modify Sheet, screen: Screen, at: Pointed, fonts: Array<Weighted>, page: Canvas) -> Unit
```

Places `view` in a window of the size of `screen`. `sheet.refused` gains a line for each
thing in it that a window cannot show.

## PlacedView.gather

```vyrn
fn PlacedView.gather(modify self: PlacedView, page: Canvas) -> Unit
```

Gives each element whose words stand in the row around it the area of those words.

## PlacedView.build

```vyrn
fn PlacedView.build(modify self: PlacedView, node: Html, sheet: modify Sheet, around: Style, path: modify Array<Styled>, place: modify Array<Int64>, index: Int64, count: Int64, screen: Screen, at: Pointed, fonts: Array<Weighted>, page: Canvas) -> Int64
```

The box of `node`, or -1 if it shows nothing. `place` leads to it, and `path` to its parent.

## PlacedView.choice

```vyrn
fn PlacedView.choice(modify self: PlacedView, b: Int64, node: Html, sheet: modify Sheet, face: Face, page: Canvas) -> Unit
```

Adds what `node` in the `select` of box `b` offers.

## PlacedView.pictureOf

```vyrn
fn PlacedView.pictureOf(self: PlacedView, attrs: Array<(String, String)>) -> Option<(Float64, Float64)>
```

The size of the picture that an `img` names. Its `width` and `height` count instead of
those of the file, and one of them gives the other.

## PlacedView.pictured

```vyrn
fn PlacedView.pictured(self: PlacedView, i: Int64, wide: Float64, high: Float64) -> Float64
```

How wide box `i` is when its picture has the height the style asks for.

## PlacedView.worded

```vyrn
fn PlacedView.worded(modify self: PlacedView, said: String, around: Style, face: Face, place: Array<Int64>, page: Canvas) -> Int64
```

The box of a text in an element of `style`.

## PlacedView.blank

```vyrn
fn PlacedView.blank(self: PlacedView, k: Int64) -> Bool
```

## PlacedView.grouped

```vyrn
fn PlacedView.grouped(modify self: PlacedView, inside: Array<Int64>, style: Style, face: Face, place: Array<Int64>, page: Canvas) -> Array<Int64>
```

`inside` with each run of texts and inline elements in a row of its own, as a block holds
them. In a flexbox each stands by itself, and white space between them is nothing.

## PlacedView.flowing

```vyrn
fn PlacedView.flowing(modify self: PlacedView, k: Int64, out: modify Array<Int64>, page: Canvas) -> Unit
```

Adds box `k` of a row to `out`: a text and plain inline elements word by word, so that a
line may end in them.

## PlacedView.flows

```vyrn
fn PlacedView.flows(self: PlacedView, i: Int64) -> Array<Int64>
```

## PlacedView.natural

```vyrn
fn PlacedView.natural(self: PlacedView, i: Int64, most: Bool) -> Float64
```

How wide box `i` is by what it holds: on one line if `most`, else with each line as
short as it goes.

## PlacedView.ends

```vyrn
fn PlacedView.ends(self: PlacedView, i: Int64) -> Float64
```

How wide the spaces at the ends of a text are.

## PlacedView.fit

```vyrn
fn PlacedView.fit(modify self: PlacedView, i: Int64, wide: Float64, high: Float64, whole: Float64, page: Canvas) -> Unit
```

Gives box `i` the width `wide` and places what is in it. `high` is its height, or -1 if what
it holds says so. `whole` is the height a part is measured against, or -1.

## PlacedView.corner

```vyrn
fn PlacedView.corner(self: PlacedView, i: Int64) -> (Float64, Float64)
```

Where the content of box `i` starts.

## PlacedView.across

```vyrn
fn PlacedView.across(self: PlacedView, k: Int64, inner: Float64, stretch: Bool) -> Float64
```

The width of box `k` in a column `inner` wide: all of it if `stretch`.

## PlacedView.fills

```vyrn
fn PlacedView.fills(self: PlacedView, k: Int64) -> Bool
```

Whether box `k` is as wide as the block around it when its style gives no width.

## PlacedView.aside

```vyrn
fn PlacedView.aside(modify self: PlacedView, k: Int64, x: Float64, free: Float64, inner: Float64, how: String) -> Unit
```

Moves box `k` to `x`, where margins of `auto` share the `free` units beside it.

## PlacedView.stack

```vyrn
fn PlacedView.stack(modify self: PlacedView, i: Int64, inner: Float64, tall: Float64, page: Canvas) -> Float64
```

Places the boxes in `i` one below the other. The margins between two are one: the larger.

## PlacedView.column

```vyrn
fn PlacedView.column(modify self: PlacedView, i: Int64, inner: Float64, tall: Float64, page: Canvas) -> Float64
```

## PlacedView.share

```vyrn
fn PlacedView.share(self: PlacedView, kids: Array<Int64>, lengths: modify Array<Float64>, least: Array<Float64>, room: Float64, a: Int64, b: Int64, whole: Float64) -> Unit
```

Lets each of `kids` grow into `free` units of room, or shrink out of them.

## PlacedView.row

```vyrn
fn PlacedView.row(modify self: PlacedView, i: Int64, inner: Float64, tall: Float64, page: Canvas) -> Float64
```

## PlacedView.leans

```vyrn
fn PlacedView.leans(self: PlacedView, k: Int64, items: String) -> String
```

## PlacedView.baseline

```vyrn
fn PlacedView.baseline(self: PlacedView, i: Int64, page: Canvas) -> Float64
```

How far below its top the first line of box `i` stands.

## PlacedView.settle

```vyrn
fn PlacedView.settle(modify self: PlacedView, i: Int64, x: Float64, y: Float64, clip: Area, held: Area, opacity: Float64, page: Canvas) -> Unit
```

Moves box `i` and all in it to their places in the window, and puts them in order. `held` is
the box that those with a place of their own in it are measured by.

## PlacedView.pinned

```vyrn
fn PlacedView.pinned(modify self: PlacedView, k: Int64, held: Area, page: Canvas) -> Unit
```

Gives box `k` its place in `held` by its `inset`.

## PlacedView.hit

```vyrn
fn PlacedView.hit(self: PlacedView, x: Float64, y: Float64) -> Int64
```

The topmost box at a place, or -1.

## lineReach

```vyrn
fn lineReach(page: Canvas, face: Face, size: Float64) -> (Float64, Float64)
```

How far a line reaches above its baseline and below it, in whole units as in Chrome.
