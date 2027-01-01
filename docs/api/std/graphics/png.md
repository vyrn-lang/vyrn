# std/graphics/png

PNG pictures, read into pixels and written from them.

A pixel is `0xAARRGGBB`, as `std/graphics/draw` and `std/graphics/scene` take it. Every PNG is read: gray, colors
and palettes of 1 to 16 bits, with and without alpha, in one pass or seven. Of 16 bits the upper
8 stay. Profiles of color, times and texts are skipped.

## Png

```vyrn
type Png = { wide: Int64, high: Int64, pixels: Array<UInt32> }
```

A picture: `high` rows of `wide` pixels `0xAARRGGBB`, from the top.

## readPng

```vyrn
fn readPng(data: Array<UInt8>, most: Int64 where value >= 0 = 67108864) -> Result<Png, InflateError>
```

Reads a PNG of at most `most` pixels. A small file can hold a large picture, so choose `most` for
files from outside.

## png

```vyrn
fn png(pixels: Array<UInt32>, across: Int64 where value > 0) -> Array<UInt8>
```

The bytes of a PNG file of the pixels `0xAARRGGBB` in rows of `across`. What is left after the
last whole row is not in it.
