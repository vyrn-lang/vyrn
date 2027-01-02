# std/graphics/jpeg

JPEG pictures, in which photographs and the surfaces of most 3D models are stored, read into pixels.

A pixel is `0xAARRGGBB` with an alpha of 255, as `std/graphics/png` gives it. Both common kinds are
read, the plain one and the one that gets sharper in passes, in gray or three colors. The kinds
with 12 bits, with four inks, without loss or with arithmetic codes are refused.

## readJpeg

```vyrn
fn readJpeg(b: Array<UInt8>, most: Int64 where value >= 0 = 67108864) -> Result<Image, ImageError>
```

Reads a JPEG of at most `most` pixels. A small file can state a large size, so choose `most` for
files from outside.
