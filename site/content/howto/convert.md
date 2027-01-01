---
title: "Numbers, bytes and encodings"
description: "Convert between numbers, text, bytes, hex, base64 and URL encoding."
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
