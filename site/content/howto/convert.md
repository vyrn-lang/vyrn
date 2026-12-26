---
title: "Numbers, bytes and encodings"
description: "Read a number from text, move between text and bytes, and use hex, base64, URL encoding and SHA-1."
group: "Text and data"
order: 2
---

## Convert a value {#convert}

What can fail returns an `Option` or a `Result`, so `??` gives the value to use then.

[howconvert](../../guide/howconvert.vyrn)

`"\{n}"` puts any value with `Show` into text. [std/codecs](/docs/std/codecs.html) has the encodings, and [std/num](/docs/std/num.html) reads floats and numbers of a given range.

SHA-1 is there for old formats. Do not use it to protect anything.
