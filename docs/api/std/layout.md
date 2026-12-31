# std/layout

Places the elements of a view in a window: blocks, rows and columns of flexbox, and lines
of text, by the styles `std/style` gives them.

`std/desktop` shows what this module places. A length is in units (`std/window`).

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
type Box = { tag: String, style: Style, attrs: Array<(String, String)>, path: Array<Int64>, kids: Array<Int64>, text: String, lines: Array<Line>, face: Face, area: Area, content: Float64, base: Float64, measured: Int64 }
```

An element, a text or a row of them as it stands in the window. `path` are the child indexes
that lead to the element, or to the one a text is in. `content` is how high what it holds is, and in
a text how wide a space is. A padding in parts is measured by `base`, the width of the box around.

## Seen

```vyrn
type Seen = { box: Int64, clip: Area, opacity: Float64 }
```

A box in the order of drawing: what of the window it may color, and how much of it is seen.

## Layout

```vyrn
type Layout = { boxes: Array<Box>, order: Array<Seen>, scrolled: Map<String, Float64>, spread: Array<Int64>, paragraphs: Array<Paragraph>, known: Map<String, Int64> }
```

The boxes of a view. `scrolled` says how far each element is scrolled, by its path.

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

## Layout.of

```vyrn
fn Layout.of() -> Layout
```

## Layout.show

```vyrn
fn Layout.show(modify self: Layout, view: Html, sheet: Sheet, screen: Screen, at: Pointed, fonts: Array<Weighted>, page: Canvas) -> Unit
```

Places `view` in a window of the size of `screen`.

## Layout.gather

```vyrn
fn Layout.gather(modify self: Layout, page: Canvas) -> Unit
```

Gives each element whose words stand in the row around it the area of those words.

## Layout.build

```vyrn
fn Layout.build(modify self: Layout, node: Html, sheet: Sheet, around: Style, path: modify Array<Element>, place: modify Array<Int64>, index: Int64, count: Int64, screen: Screen, at: Pointed, fonts: Array<Weighted>, page: Canvas) -> Int64
```

The box of `node`, or -1 if it shows nothing. `place` leads to it, and `path` to its parent.

## Layout.worded

```vyrn
fn Layout.worded(modify self: Layout, said: String, around: Style, face: Face, place: Array<Int64>, page: Canvas) -> Int64
```

The box of a text in an element of `style`.

## Layout.blank

```vyrn
fn Layout.blank(self: Layout, k: Int64) -> Bool
```

## Layout.grouped

```vyrn
fn Layout.grouped(modify self: Layout, inside: Array<Int64>, style: Style, face: Face, place: Array<Int64>, page: Canvas) -> Array<Int64>
```

`inside` with each run of texts and inline elements in a row of its own, as a block holds
them. In a flexbox each stands by itself, and white space between them is nothing.

## Layout.flowing

```vyrn
fn Layout.flowing(modify self: Layout, k: Int64, out: modify Array<Int64>, page: Canvas) -> Unit
```

Adds box `k` of a row to `out`: a text and plain inline elements word by word, so that a
line may end in them.

## Layout.flows

```vyrn
fn Layout.flows(self: Layout, i: Int64) -> Array<Int64>
```

## Layout.natural

```vyrn
fn Layout.natural(self: Layout, i: Int64, most: Bool) -> Float64
```

How wide box `i` is by what it holds: on one line if `most`, else with each line as
short as it goes.

## Layout.ends

```vyrn
fn Layout.ends(self: Layout, i: Int64) -> Float64
```

How wide the spaces at the ends of a text are.

## Layout.fit

```vyrn
fn Layout.fit(modify self: Layout, i: Int64, wide: Float64, high: Float64, whole: Float64, page: Canvas) -> Unit
```

Gives box `i` the width `wide` and places what is in it. `high` is its height, or -1 if what
it holds says so. `whole` is the height a part is measured against, or -1.

## Layout.corner

```vyrn
fn Layout.corner(self: Layout, i: Int64) -> (Float64, Float64)
```

Where the content of box `i` starts.

## Layout.across

```vyrn
fn Layout.across(self: Layout, k: Int64, inner: Float64, stretch: Bool) -> Float64
```

The width of box `k` in a column `inner` wide: all of it if `stretch`.

## Layout.aside

```vyrn
fn Layout.aside(modify self: Layout, k: Int64, x: Float64, free: Float64, inner: Float64, how: String) -> Unit
```

Moves box `k` to `x`, where margins of `auto` share the `free` units beside it.

## Layout.stack

```vyrn
fn Layout.stack(modify self: Layout, i: Int64, inner: Float64, tall: Float64, page: Canvas) -> Float64
```

Places the boxes in `i` one below the other. The margins between two are one: the larger.

## Layout.column

```vyrn
fn Layout.column(modify self: Layout, i: Int64, inner: Float64, tall: Float64, page: Canvas) -> Float64
```

## Layout.share

```vyrn
fn Layout.share(self: Layout, kids: Array<Int64>, lengths: modify Array<Float64>, least: Array<Float64>, room: Float64, a: Int64, b: Int64, whole: Float64) -> Unit
```

Lets each of `kids` grow into `free` units of room, or shrink out of them.

## Layout.row

```vyrn
fn Layout.row(modify self: Layout, i: Int64, inner: Float64, tall: Float64, page: Canvas) -> Float64
```

## Layout.leans

```vyrn
fn Layout.leans(self: Layout, k: Int64, items: String) -> String
```

## Layout.baseline

```vyrn
fn Layout.baseline(self: Layout, i: Int64, page: Canvas) -> Float64
```

How far below its top the first line of box `i` stands.

## Layout.settle

```vyrn
fn Layout.settle(modify self: Layout, i: Int64, x: Float64, y: Float64, clip: Area, held: Area, opacity: Float64, page: Canvas) -> Unit
```

Moves box `i` and all in it to their places in the window, and puts them in order. `held` is
the box that those with a place of their own in it are measured by.

## Layout.pinned

```vyrn
fn Layout.pinned(modify self: Layout, k: Int64, held: Area, page: Canvas) -> Unit
```

Gives box `k` its place in `held` by its `inset`.

## Layout.hit

```vyrn
fn Layout.hit(self: Layout, x: Float64, y: Float64) -> Int64
```

The topmost box at a place, or -1.

## lineReach

```vyrn
fn lineReach(page: Canvas, face: Face, size: Float64) -> (Float64, Float64)
```

How far a line reaches above its baseline and below it, in whole units as in Chrome.
