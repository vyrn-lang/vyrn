# std/deflate

Compression: DEFLATE (RFC 1951) and its gzip form (RFC 1952), which
browsers, archives and `gzip` read.

```vyrn
import { compressed } from "std/deflate"
import { Request, Response } from "std/message"

fn handle(req: Request) -> Response {
    return compressed(req, Response.text(200, "text/plain", "hello".repeat(1000)))
}
```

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

## deflate

```vyrn
fn deflate(data: Array<UInt8>) -> Array<UInt8>
```

Compresses `data` with no header.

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

## compressed

```vyrn
fn compressed(req: Request, r: consume Response) -> Response
```

`r` with its body compressed where that helps: the client of `req` takes
gzip, the body is text of at least 1 KiB, and no coding is stated yet.

Leave a page alone that repeats what the request sent beside a secret, such
as a token: its size then tells an attacker about the secret (BREACH).
