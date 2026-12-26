---
title: "Numbers, bytes and encodings"
description: "Read a number from text, move between text and bytes, and use hex, base64, URL encoding and SHA-1."
group: "Text and data"
order: 2
---

## Convert a value {#convert}

A conversion that can fail returns an `Option` or a `Result`. `??` sets the value to use if it fails.

[howconvert](../../guide/howconvert.vyrn)

`"\{n}"` puts any value with `Show` into text. [std/codecs](/docs/std/codecs.html) has the encodings, and [std/num](/docs/std/num.html) reads floats and numbers of a given range.

SHA-1 is not secure. Use it only for old formats that require it.
