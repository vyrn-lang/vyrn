# std/graphics/image-files

Reads picture files of any format that std reads: PNG, JPEG and WebP. The format is told by the first
bytes, so the name of a file does not matter.

## readImage

```vyrn
fn readImage(bytes: Array<UInt8>, most: Int64 where value >= 0 = 67108864) -> Result<Image, ImageError>
```

Reads a picture of at most `most` pixels. A small file can state a large size, so choose `most` for
files from outside.

## readImages

```vyrn
fn readImages(files: Array<Array<UInt8>>, most: Int64 where value >= 0 = 67108864) -> Array<Result<Image, ImageError>>
```

Reads many pictures at once, each on a CPU core of its own as far as they go. The answers are in the
order of `files`.
