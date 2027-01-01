# std/graphics/font

Reads TrueType and OpenType fonts and draws their glyphs.

`Font.read(bytes)` reads a `.ttf`, an `.otf` or one font of a `.ttc`. `glyph`
gives the glyph of a character, `draw` its coverage of each pixel, and
`advance` and `kern` say how far apart two glyphs stand. A font file may hold
anything: a read past its end gives 0, and a budget bounds what one glyph may do.

Left out: hinting, colour glyphs, the axes of a variable font (its default is
drawn) and the shaping that Arabic or Devanagari needs.

## Font

```vyrn
type Font = { tables: Tables, perEm: Int64, glyphs: Int64, ascent: Int64, descent: Int64 }
```

A font that was read. A glyph is a number below `glyphs`, and 0 is the box a font shows
for a character it lacks. `ascent` and `descent` are how far letters reach above and,
negative, below the baseline, in units of which `perEm` are an em.

## Drawn

```vyrn
type Drawn = { w: Int64, h: Int64, left: Int64, top: Int64, step: Float64, ink: Array<UInt8> }
```

A drawn glyph: `w` by `h` bytes of coverage, its left and top from the pen and the
baseline, and how far the pen moves, in pixels.

## Font.read

```vyrn
fn Font.read(data: consume Array<UInt8>, index: Int64 where value >= 0 = 0) -> Option<Font>
```

The font in `data`, or `None` if this module cannot read it. A `.ttc` holds more
than one font, and `index` picks one.

## Font.glyph

```vyrn
fn Font.glyph(self: Font, ch: Int64) -> Int64
```

The glyph of a character, or 0.

## Font.advance

```vyrn
fn Font.advance(self: Font, g: Int64) -> Int64
```

How far the pen moves after glyph `g`, in units of the font.

## Font.kern

```vyrn
fn Font.kern(self: Font, a: Int64, b: Int64) -> Int64
```

How much farther apart than their advances glyphs `a` and `b` stand, in units of the
font: negative where they move closer, as in `AV`.

## Font.draw

```vyrn
fn Font.draw(self: Font, g: Int64, size: Float64, shift: Float64 = 0) -> Drawn
```

Glyph `g` at `size` pixels an em, moved right by `shift`, a part of a pixel. A glyph
more than 32 ems wide or high, or of more than 16,777,216 pixels, has no ink, and so has
one where `size` is not above 0 and at most 65,536 or `shift` is farther than that.
