---
title: "Numbers, bytes and encodings"
description: "Convert between numbers, text, bytes, hex, base64 and URL encoding, and read and write binary files."
group: "Text and data"
order: 2
---

## Convert a value {#convert}

[howconvert](../../guide/howconvert.vyrn)

| From | To | Function |
| --- | --- | --- |
| text | number | `Int64.parse(s)`, an `Option` |
| number | text | `"\{n}"` |
| text | bytes | `bytes(s)` |
| bytes | text | `stringFromBytes(b)`, a `Result` |
| text | hex, base64, URL | `hexEncode`, `base64Encode`, `urlEncode` |

[std/encoding](/docs/std/encoding.html) has the decoders as well. [std/numbers](/docs/std/numbers.html) parses floats.

SHA-1 is included for formats that require it, such as Git object ids. It is not secure. For a checksum of your own, use `sha256` from [std/crypto](/docs/std/crypto.html).

## Binary files {#binary}

A `ByteWriter` adds numbers to the end of its bytes, and a `ByteReader` reads them in the same order:

[howbinary](../../guide/howbinary.vyrn)

1. `ByteWriter.of(Little)` The lowest byte of each number comes first. `Big` puts the highest first.
2. `w.write(s.rate)` Four bytes, because `rate` is a `UInt32`.
3. `r.read<UInt16>()?` The next number. The type says how many bytes it takes.
4. `r.readMany<Int16>(` A number of values, one after the other.

A read past the end returns an `Err` and leaves the position where it was.

`r.skip(n)` passes over bytes, and `r.goTo(at)` goes to a position.

A record is read and written the same way after an `impl Binary` for it: see [std/binary](/docs/std/binary.html). To read a number at a position of your own, use [std/bytes](/docs/std/bytes.html).
