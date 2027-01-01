# std/graphics/paragraph

Measures a text once and breaks it into lines at any width. `lines` is arithmetic
on what the measuring gave.

A line may end after spaces, after a hyphen or a dash between letters, and between
Chinese, Japanese and Korean characters, but not before a closing mark or after an
opening one. A word wider than the line is cut between characters. This is the part of
Unicode's line breaking that most text needs: Thai, which has no spaces, is cut only
where a line is full.

## Paragraph

```vyrn
type Paragraph = { at: Array<Int64>, starts: Array<Int64>, ends: Array<Int64>, joined: Array<Bool>, breaks: Array<Break>, perEm: Int64 }
```

A measured text. Its numbers are whole units of the font, so one paragraph serves every
width and every size.

## Line

```vyrn
type Line = { from: Int64, to: Int64, width: Float64 }
```

The bytes from `from` up to `to` of the text, and how wide they are in pixels. The spaces
a line ends with are left out.

## Paragraph.of

```vyrn
fn Paragraph.of(text: String, font: Font) -> Paragraph
```

Measures `text` in `font`.

## Paragraph.widest

```vyrn
fn Paragraph.widest(self: Paragraph, size: Float64) -> Float64
```

How wide the widest piece is that a narrower line would cut inside, in pixels where `size`
are an em.

## Paragraph.lines

```vyrn
fn Paragraph.lines(self: Paragraph, width: Float64, size: Float64) -> Array<Line>
```

The lines of the text where each is at most `width` pixels wide and `size` pixels are
an em. A text has at least one, and an empty one after a line end that ends it. A size
that is not above 0 gives none.
