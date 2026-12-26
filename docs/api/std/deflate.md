# std/deflate

Compression: DEFLATE (RFC 1951) and its gzip form (RFC 1952), which
browsers, archives and `gzip` read. `compressed` of std/compress answers a
request with it.

`gzip` and `gunzip` turn bytes into bytes. `deflate` and `inflate` do the
same without the header and the checksum, as formats that hold compressed
data need them.

## Damaged

```vyrn
type Damaged = {  }
```

The bytes are no compressed data, or were changed or cut.

## TooLarge

```vyrn
type TooLarge = {  }
```

The data holds more bytes than the caller takes.

## InflateError

```vyrn
type InflateError = Damaged | TooLarge
```

Why data did not decompress.

## InflateError.reason

```vyrn
fn InflateError.reason(self: InflateError) -> String
```

This failure in words.

## filled

```vyrn
fn filled(n: Int64, v: Int64) -> Array<Int64>
```

`n` times `v`.

## lengthsOf

```vyrn
fn lengthsOf(counts: Array<Int64>, most: Int64) -> Array<Int64>
```

The lengths of a Huffman code of symbols that occur `counts` times, none
longer than `most` bits.

## BitWriter

```vyrn
type BitWriter = { out: Array<UInt8>, held: Int64, count: Int64 }
```

Bytes under way: the whole ones, and the bits that fill no byte yet.

## BitWriter.after

```vyrn
fn BitWriter.after(out: consume Array<UInt8>) -> BitWriter
```

Writes on after the bytes `out`.

## BitWriter.put

```vyrn
fn BitWriter.put(modify self: BitWriter, v: Int64, n: Int64) -> Unit
```

Writes the lowest `n` bits of `v`, at most 55, the first one lowest.

## BitWriter.flush

```vyrn
fn BitWriter.flush(modify self: BitWriter) -> Unit
```

Fills the last byte with zero bits.

## Matches

```vyrn
type Matches = { heads: Array<Int64>, before: Array<Int64>, least: Int64, most: Int64, tries: Int64 }
```

Where the bytes seen so far started, for the search of matches: the last
place of each hash of the first `least` bytes, and for each place in the
window the one before it with its hash.

## Matches.within

```vyrn
fn Matches.within(window: Int64, least: Int64, most: Int64, tries: Int64) -> Matches
```

Finds matches of `least` to `most` bytes that start at most `window`
bytes back, a power of two. A search looks at `tries` places.

## Matches.hashAt

```vyrn
fn Matches.hashAt(self: Matches, data: Array<UInt8>, i: Int64) -> Int64
```

## Matches.enter

```vyrn
fn Matches.enter(modify self: Matches, data: Array<UInt8>, i: Int64) -> Int64
```

Remembers the place `i`, and answers the one before it with its hash,
or -1.

## Matches.longest

```vyrn
fn Matches.longest(self: Matches, data: Array<UInt8>, i: Int64, from: Int64, than: Int64) -> Int64
```

The longest match for the bytes at `i` among the places from `from`
back that is longer than `than`, as `length << 32 | distance`, or 0 for
none.

## deflate

```vyrn
fn deflate(data: Array<UInt8>) -> Array<UInt8>
```

Compresses `data` with no header.

## BitReader

```vyrn
type BitReader = { at: Int64, held: Int64, count: Int64 }
```

Compressed bytes under way: the next one to take, and the bits taken and
not read.

## BitReader.from

```vyrn
fn BitReader.from(at: Int64) -> BitReader
```

Reads from the byte `at` on.

## BitReader.need

```vyrn
fn BitReader.need(modify self: BitReader, data: Array<UInt8>, n: Int64) -> Bool
```

Takes bytes until `n` bits are held: whether there were enough.

## BitReader.take

```vyrn
fn BitReader.take(modify self: BitReader, data: Array<UInt8>, n: Int64) -> Int64
```

The next `n` bits as a number, at most 55, the first one lowest, or -1
at the end.

## BitReader.align

```vyrn
fn BitReader.align(modify self: BitReader) -> Unit
```

Leaves out the rest of a byte that was read in part.

## inflate

```vyrn
fn inflate(data: Array<UInt8>, most: Int64) -> Result<Array<UInt8>, InflateError>
```

Decompresses `data`, which has no header, to at most `most` bytes. A few
compressed bytes can hold a thousand times as many, so choose `most` for
data from outside.

## crc32

```vyrn
fn crc32(data: Array<UInt8>) -> UInt32
```

The CRC-32 of `data`, which gzip, zip and PNG carry as their checksum. It
finds damage, not an attack.

## gzip

```vyrn
fn gzip(data: Array<UInt8>) -> Array<UInt8>
```

Compresses `data` as `gzip` does, with no name and no time.

## gunzip

```vyrn
fn gunzip(data: Array<UInt8>, most: Int64) -> Result<Array<UInt8>, InflateError>
```

Decompresses a gzip file to at most `most` bytes, its parts joined where it
has several. See `inflate` for `most`.
