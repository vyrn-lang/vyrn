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
type Box = { tag: String, style: Style, attrs: Array<(String, String)>, path: Array<Int64>, kids: Array<Int64>, text: String, lines: Array<Line>, face: Face, area: Area, content: Float64, base: Float64, space: Float64, measured: Int64, picture: Option<(Float64, Float64)>, choices: Array<Offered>, own: Float64, longest: Option<Float64>, shortest: Option<Float64>, fits: Array<Fitted>, wanted: Room, stands: Room, open: Bool, leaves: Leaves, flow: Flow }
```

An element, a text or a row of them as it stands in the window. `path` are the child indexes
that lead to the element, or to the one a text is in. `content` is how high what it holds is,
and `space` how wide a space of a text is. A padding in parts is measured by `base`, the width of the box around.

### `picture: Option<(Float64, Float64)>`

How wide and high the picture in the box is by itself, or `None` if the box holds none.

### `choices: Array<Offered>`

What a `select` offers.

### `own: Float64`

How wide a field is if its style does not say.

### `longest: Option<Float64>`

How wide the box is by what it holds: on one line, and on lines as short as they go.

### `fits: Array<Fitted>`

What `fit` answered for each room it was asked about.

### `wanted: Room`

The room the box ends in, and the one its children stand for.

### `open: Bool`

Whether the box is a block in a block, which margins may leave.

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
type PlacedView = { boxes: Array<Box>, order: Array<Shown>, scrolled: Map<String, Float64>, paragraphs: Array<Paragraph>, known: Map<String, Int64>, kept: Int64, pictures: Map<String, (Int64, Int64)> }
```

The boxes of a view. `scrolled` says how far each element is scrolled, by its path.

### `kept: Int64`

How many paragraphs the view had when they were last measured afresh.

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

## PlacedView.measured

```vyrn
fn PlacedView.measured(modify self: PlacedView, face: Face, words: String, page: Canvas) -> Int64
```

The paragraph of `words`, which each show finds again.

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

`inside` with each run of texts and inline elements in a box of lines, as a block holds
them. In a flexbox each stands by itself, and white space between them is nothing.

## PlacedView.flowing

```vyrn
fn PlacedView.flowing(modify self: PlacedView, k: Int64, line: modify Box, page: Canvas) -> Unit
```

Adds box `k` to the pieces of `line`. A plain inline element adds what it holds, so that a line
may end in it.

## PlacedView.tied

```vyrn
fn PlacedView.tied(self: PlacedView, a: Piece, b: Piece) -> Bool
```

Whether no line ends between the pieces `a` and `b`.

## PlacedView.edges

```vyrn
fn PlacedView.edges(self: PlacedView, flow: Flow, inner: Float64) -> Array<(Float64, Float64)>
```

The edges of the inline elements that start before piece `n` and that end after it, as widths.

## PlacedView.edge

```vyrn
fn PlacedView.edge(self: PlacedView, k: Int64, side: Int64, whole: Float64) -> Float64
```

The margin, the border and the padding of box `k` at `side`.

## PlacedView.reaches

```vyrn
fn PlacedView.reaches(modify self: PlacedView, i: Int64, most: Bool) -> Float64
```

How wide the lines of box `i` are: one line if `most`, else as short as they go.

## PlacedView.flows

```vyrn
fn PlacedView.flows(self: PlacedView, i: Int64) -> Array<Int64>
```

## PlacedView.natural

```vyrn
fn PlacedView.natural(modify self: PlacedView, i: Int64, most: Bool) -> Float64
```

How wide box `i` is beside others: by its style, or else by what it `holds`.

## PlacedView.holds

```vyrn
fn PlacedView.holds(modify self: PlacedView, i: Int64, most: Bool) -> Float64
```

How wide what box `i` holds is: on one line if `most`, else with each line as short as it
goes.

## PlacedView.spanned

```vyrn
fn PlacedView.spanned(modify self: PlacedView, i: Int64, most: Bool) -> Float64
```

## PlacedView.fit

```vyrn
fn PlacedView.fit(modify self: PlacedView, i: Int64, wide: Float64, high: Float64, whole: Float64, page: Canvas) -> Unit
```

Gives box `i` the width `wide` and finds its height. `high` is its height, or -1 if what
it holds says so. `whole` is the height a part is measured against, or -1. An answer that
`fits` has leaves what is in the box where it is, and `settle` places it for the last room.

## PlacedView.arrange

```vyrn
fn PlacedView.arrange(modify self: PlacedView, i: Int64, room: Room, page: Canvas) -> Unit
```

Places what is in box `i` for `room`.

## PlacedView.corner

```vyrn
fn PlacedView.corner(self: PlacedView, i: Int64) -> (Float64, Float64)
```

Where the content of box `i` starts.

## PlacedView.across

```vyrn
fn PlacedView.across(modify self: PlacedView, k: Int64, inner: Float64, stretch: Bool) -> Float64
```

The width of box `k` in a column `inner` wide: all of it if `stretch`. Its parts are measured
by its `base`.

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

Places the boxes in `i` one below the other, and answers how high they are. Margins that meet
are one `Gap`, also those of a block and of the first or the last one in it, which then
leave it.

## PlacedView.flow

```vyrn
fn PlacedView.flow(modify self: PlacedView, i: Int64, inner: Float64, whole: Float64, page: Canvas) -> Float64
```

Places the pieces of box `i` in lines of `inner` units, and answers how high they are.

## PlacedView.cover

```vyrn
fn PlacedView.cover(self: PlacedView, k: Int64, from: Float64, to: Float64, starts: Bool, ends: Bool, whole: Float64, page: Canvas) -> Cover
```

What inline element `k` covers between `from` and `to` of a line, measured from the baseline.

## PlacedView.lay

```vyrn
fn PlacedView.lay(modify self: PlacedView, i: Int64, clip: Area, opacity: Float64) -> Unit
```

Puts the lines of box `i` in order: what its inline elements cover, then its texts.

## PlacedView.flexbox

```vyrn
fn PlacedView.flexbox(modify self: PlacedView, i: Int64, inner: Float64, tall: Float64, whole: Float64, page: Canvas) -> Float64
```

Places the boxes in flexbox `i`, which has `inner` by `tall` units for them, and answers how
high they are. `tall` is -1 if they say so, and `whole` is the height their parts count by,
which a least height does not give.

## PlacedView.column

```vyrn
fn PlacedView.column(modify self: PlacedView, i: Int64, inner: Float64, tall: Float64, whole: Float64, page: Canvas) -> Float64
```

## PlacedView.bounds

```vyrn
fn PlacedView.bounds(self: PlacedView, k: Int64, upright: Bool, whole: Float64, held: Float64) -> (Float64, Float64)
```

The least and the greatest width of box `k` in a flexbox, or its heights if `upright`. Without a
least size it stays as large as it is asked to be, but not larger than what it holds, `held`.

## PlacedView.share

```vyrn
fn PlacedView.share(self: PlacedView, kids: Array<Int64>, lengths: modify Array<Float64>, bounds: Array<(Float64, Float64)>, room: Float64, a: Int64, b: Int64) -> Unit
```

Lets each of `kids` grow into `room`, or shrink into it, from its length in `lengths` and
within its `bounds`. A `room` below 0 is unknown, and each keeps its length. (CSS Flexible
Box Layout, 9.7.)

## PlacedView.row

```vyrn
fn PlacedView.row(modify self: PlacedView, i: Int64, inner: Float64, tall: Float64, whole: Float64, page: Canvas) -> Float64
```

## PlacedView.loose

```vyrn
fn PlacedView.loose(self: PlacedView, k: Int64, a: Int64, b: Int64) -> Bool
```

Whether a margin at one of two sides of box `k` takes the room beside it.

## PlacedView.leans

```vyrn
fn PlacedView.leans(self: PlacedView, k: Int64, items: String) -> String
```

## PlacedView.leaded

```vyrn
fn PlacedView.leaded(self: PlacedView, i: Int64, page: Canvas) -> (Float64, Float64)
```

How far a line of text in box `i` reaches above its baseline and below it, with its leading.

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

## PlacedView.inset

```vyrn
fn PlacedView.inset(self: PlacedView, k: Int64, side: Int64, whole: Float64) -> Option<Float64>
```

How far box `k` is from `side`, or `None` if its style leaves it open. A part of an unknown
`whole` is open too.

## PlacedView.pinned

```vyrn
fn PlacedView.pinned(modify self: PlacedView, k: Int64, i: Int64, up: Float64, held: Area, page: Canvas) -> Unit
```

Gives box `k` its place in `held` by its `inset`. A way with none keeps the place that the box
would have in `i`, which holds it and is scrolled by `up`.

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
