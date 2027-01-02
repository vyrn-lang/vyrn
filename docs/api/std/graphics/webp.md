# std/graphics/webp

WebP pictures, lossy and lossless, with and without transparency, read into pixels.

The pixels are those that Google's own decoder gives. An animated WebP is not read.

## readWebp

```vyrn
fn readWebp(data: Array<UInt8>, most: Int64 where value >= 0 = 67108864) -> Result<Image, ImageError>
```

Reads a WebP of at most `most` pixels. A small file can hold a large picture, so choose `most` for
files from outside.
