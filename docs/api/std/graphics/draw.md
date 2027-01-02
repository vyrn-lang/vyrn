# std/graphics/draw

Draws boxes, outlines, shadows, pictures and text into pixels, by a GPU or by threads.

```vyrn
import { print } from "std/io"
import { Area, Canvas, Color } from "std/graphics/draw"
import { Cpu } from "std/gpu/kernels"

fn main() -> Int64 {
    let mut page = Canvas.of()
    page.begin(320.0, 200.0, 1.0, Color.of(0xf3f4f8))
    let card = Area { x: 20.0, y: 20.0, wide: 280.0, high: 60.0 }
    page.shadow(card, Color.of(0x000000).faded(0.2), 12.0, 10.0)
    page.fill(card, Color.of(0xffffff), 10.0)
    let pixels = page.paint(Cpu.threads())
    print("\{pixels.length} pixels, the first \{pixels[0]}")
    return 0
}
```

Each length is in units, of which `begin` says how many pixels they take, so a page is sharp
on every screen. One Vyrn function computes each pixel from the shapes that touch it, with
integers alone, so every device gives the same pixels.

## Color

```vyrn
type Color = { red: UInt8, green: UInt8, blue: UInt8, alpha: UInt8 }
```

A color of 8 bits a channel. An `alpha` of 0 is not seen, and one of 255 hides what is under it.

## Color.of

```vyrn
fn Color.of(hex: Int64) -> Color
```

The color `0xRRGGBB`.

## Color.faded

```vyrn
fn Color.faded(self: Color, part: Float64) -> Color
```

The color with `part` of its alpha, 0 to 1.

## Color.word

```vyrn
fn Color.word(self: Color) -> UInt32
```

## Area

```vyrn
type Area = { x: Float64, y: Float64, wide: Float64, high: Float64 }
```

A rectangle: its left and top, and how wide and high it is.

## Face

```vyrn
type Face = { n: Int64 }
```

A font of a canvas, as `font` gives it.

## Canvas

```vyrn
type Canvas = { wide: Int64, high: Int64, scale: Float64, back: UInt32, inside: Sides, outer: Array<Sides>, shapes: Array<Shape>, ink: Array<UInt8>, texels: Array<UInt32>, fonts: Array<Font>, glyphs: Map<Int64, Glyph> }
```

A page to draw on. It keeps its fonts and the glyphs it drew from one `begin` to the next, and
has no pixels before the first. `outer` holds the clips that hold again after `inside`.

## Canvas.of

```vyrn
fn Canvas.of() -> Canvas
```

A canvas with no fonts and no size.

## Canvas.begin

```vyrn
fn Canvas.begin(modify self: Canvas, wide: Float64, high: Float64, scale: Float64, back: Color) -> Unit
```

Clears the canvas to `back` and gives it a size in units, each `scale` pixels. A window
has both: `window.size()` and `window.scale()`.

## Canvas.font

```vyrn
fn Canvas.font(modify self: Canvas, font: consume Font) -> Face
```

Takes a font to write with.

## Canvas.sides

```vyrn
fn Canvas.sides(self: Canvas, a: Area) -> Sides
```

## Canvas.put

```vyrn
fn Canvas.put(modify self: Canvas, kind: Int32, box: Sides, radius: Int32, by: Int32, color: UInt32, at: Int64, across: Int64, down: Int64) -> Unit
```

## Canvas.fill

```vyrn
fn Canvas.fill(modify self: Canvas, area: Area, color: Color, radius: Float64 = 0) -> Unit
```

A box of `color`, whose corners are rounded by `radius`.

## Canvas.outline

```vyrn
fn Canvas.outline(modify self: Canvas, area: Area, color: Color, by: Float64, radius: Float64 = 0) -> Unit
```

The edge of a box, `by` wide and inside it.

## Canvas.shadow

```vyrn
fn Canvas.shadow(modify self: Canvas, area: Area, color: Color, blur: Float64, radius: Float64 = 0) -> Unit
```

The shadow of a box, which fades over `blur` around its edge.

## Canvas.picture

```vyrn
fn Canvas.picture(modify self: Canvas, area: Area, pixels: Array<UInt32>, across: Int64 where value > 0, radius: Float64 = 0, opacity: Float64 = 1) -> Unit
```

A picture of `0xAARRGGBB` pixels in rows of `across`, stretched over `area`. Its corners are
rounded by `radius`, and `opacity` is how much of it is seen.

## Canvas.clip

```vyrn
fn Canvas.clip(modify self: Canvas, area: Area) -> Unit
```

Draws only inside `area` from here on, until `unclip`.

## Canvas.unclip

```vyrn
fn Canvas.unclip(modify self: Canvas) -> Unit
```

Ends the last `clip`.

## Canvas.text

```vyrn
fn Canvas.text(modify self: Canvas, face: Face, text: String, x: Float64, y: Float64, size: Float64, color: Color) -> Float64
```

Writes `text` in one line from `x` on, with its baseline at `y` and `size` units an em.
It answers where the pen ends.

## Canvas.glyph

```vyrn
fn Canvas.glyph(modify self: Canvas, face: Face, g: Int64, sixteenths: Int64, quarter: Int64) -> Glyph
```

Glyph `g`, moved right by `quarter` of a pixel.

## Canvas.span

```vyrn
fn Canvas.span(self: Canvas, face: Face, text: String, size: Float64) -> Float64
```

How far `text` moves the pen, its last spaces included.

## Canvas.measured

```vyrn
fn Canvas.measured(self: Canvas, face: Face, text: String) -> Paragraph
```

`text` measured in a font, to break it into lines.

## Canvas.reach

```vyrn
fn Canvas.reach(self: Canvas, face: Face, size: Float64) -> (Float64, Float64)
```

How far a line of `face` reaches above its baseline and below it, at `size`.

## Canvas.paint

```vyrn
fn Canvas.paint<D: Kernels>(self: Canvas, dev: D) -> Array<UInt32>
```

The pixels, each `0xRRGGBB`, in rows of `wide`: a kernel of `dev` computes them.
