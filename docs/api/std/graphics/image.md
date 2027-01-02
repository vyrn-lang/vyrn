# std/graphics/image

A picture as its pixels, which is what each reader of a picture format gives: `readPng`, `readJpeg`,
`readWebp` and `readImage`, which finds out the format itself.

## Image

```vyrn
type Image = { wide: Int64, high: Int64, pixels: Array<UInt32> }
```

A picture: `high` rows of `wide` pixels `0xAARRGGBB`, from the top. `std/graphics/draw` and
`std/graphics/scene` take its pixels as they are.

## Unsupported

```vyrn
type Unsupported = { what: String }
```

The file is whole, but of a kind that is not read. `what` names it, such as `12 bits a color`.

## ImageError

```vyrn
type ImageError = Damaged | TooLarge | Unsupported
```

Why a file gave no picture: it is damaged, has more pixels than the caller takes, or is of a kind
that is not read.

## ImageError.reason

```vyrn
fn ImageError.reason(self: ImageError) -> String
```

This failure in words.
