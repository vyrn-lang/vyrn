# std/binary

A reader and a writer for binary files and messages: each keeps its position, so a format is
read and written in the order it is described.

## Little

```vyrn
type Little = {  }
```

The lowest byte of a number comes first, as in most files: GLB, WAV, ZIP, BMP.

## Big

```vyrn
type Big = {  }
```

The highest byte of a number comes first, as in PNG, JPEG and the network's own formats.

## ByteOrder

```vyrn
type ByteOrder = Little | Big
```

The order of the bytes of a number.

## EndOfBytes

```vyrn
type EndOfBytes = { at: Int64, wanted: Int64, left: Int64 }
```

A read asked for more bytes than are left. `at` is where it began.

## ByteReader

```vyrn
type ByteReader = { bytes: Array<UInt8>, order: ByteOrder, at: Int64 }
```

Bytes and the position of the next one to read. The reader owns the bytes: `consume r.bytes`
takes them back.

```vyrn
import { ByteReader, EndOfBytes, Little } from "std/binary"

type Head = { version: UInt32, length: UInt32 }

fn head(file: consume Array<UInt8>) -> Result<Head, EndOfBytes> {
    let mut r = ByteReader.of(file, Little)
    r.skip(4)?
    return Ok(Head { version: r.read<UInt32>()?, length: r.read<UInt32>()? })
}
```

`r.order = Big` changes the byte order of the reads that follow.

## ByteWriter

```vyrn
type ByteWriter = { bytes: Array<UInt8>, order: ByteOrder }
```

Bytes that grow at the end.

```vyrn
import { Big, ByteWriter } from "std/binary"

fn chunk(name: Array<UInt8>, body: Array<UInt8>) -> Array<UInt8> {
    let mut w = ByteWriter.of(Big)
    w.write(UInt32(body.length))
    w.writeBytes(name)
    w.writeBytes(body)
    return consume w.bytes
}
```

A size that is known only at the end goes over its place with `writeUInt` of `std/bytes`.

## Binary

```vyrn
protocol Binary { fn readFrom(r: modify ByteReader) -> Result<Self, EndOfBytes>; fn writeTo(self, w: modify ByteWriter) -> Unit }
```

A type with one form in bytes: every integer, `Float32`, `Float64`, and a type of your own.

```vyrn
import { Binary, ByteReader, ByteWriter, EndOfBytes } from "std/binary"

type Corner = { x: Float32, y: Float32 }

impl Binary for Corner {
    fn readFrom(r: modify ByteReader) -> Result<Corner, EndOfBytes> {
        return Ok(Corner { x: r.read<Float32>()?, y: r.read<Float32>()? })
    }

    fn writeTo(self, w: modify ByteWriter) {
        w.write(self.x)
        w.write(self.y)
    }
}

fn corners(r: modify ByteReader) -> Result<Array<Corner>, EndOfBytes> {
    let n = r.read<UInt16>()?
    return r.readMany<Corner>(Int64(n))
}
```

## ByteReader.of

```vyrn
fn ByteReader.of(bytes: consume Array<UInt8>, order: ByteOrder) -> ByteReader
```

A reader at the first of `bytes`.

## ByteReader.position

```vyrn
fn ByteReader.position(self: ByteReader) -> Int64
```

The position of the next byte, counted from the first.

## ByteReader.left

```vyrn
fn ByteReader.left(self: ByteReader) -> Int64
```

How many bytes are left.

## ByteReader.goTo

```vyrn
fn ByteReader.goTo(modify self: ByteReader, to: Int64) -> Result<Int64, EndOfBytes>
```

Goes to byte `to`, which may be the end, and returns the position it left.

## ByteReader.skip

```vyrn
fn ByteReader.skip(modify self: ByteReader, n: Int64) -> Result<Int64, EndOfBytes>
```

Passes over `n` bytes and returns the position of the first of them.

## ByteReader.read

```vyrn
fn ByteReader.read<T: Binary>(modify self: ByteReader) -> Result<T, EndOfBytes>
```

The next value, of the type written at the call: `r.read<UInt16>()`. If the bytes end
inside it, the position stays at its first byte.

## ByteReader.readMany

```vyrn
fn ByteReader.readMany<T: Binary>(modify self: ByteReader, n: Int64) -> Result<Array<T>, EndOfBytes>
```

The next `n` values, with nothing between them. If the bytes end inside them, the position
stays at the first. An `n` below 0, as a damaged file may hold, is an error too.

## ByteReader.readBytes

```vyrn
fn ByteReader.readBytes(modify self: ByteReader, n: Int64) -> Result<Array<UInt8>, EndOfBytes>
```

The next `n` bytes.

## ByteWriter.of

```vyrn
fn ByteWriter.of(order: ByteOrder) -> ByteWriter
```

A writer with no bytes yet.

## ByteWriter.write

```vyrn
fn ByteWriter.write<T: Binary>(modify self: ByteWriter, x: T) -> Unit
```

Adds the bytes of `x`.

## ByteWriter.writeMany

```vyrn
fn ByteWriter.writeMany<T: Binary>(modify self: ByteWriter, xs: Array<T>) -> Unit
```

Adds the bytes of each of `xs`, with nothing between them.

## ByteWriter.writeBytes

```vyrn
fn ByteWriter.writeBytes(modify self: ByteWriter, b: Array<UInt8>) -> Unit
```

Adds `b`.

## ByteWriter.fillTo

```vyrn
fn ByteWriter.fillTo(modify self: ByteWriter, size: Int64 where value > 0, by: UInt8 = 0) -> Unit
```

Adds bytes `by` until the length is a multiple of `size`.
