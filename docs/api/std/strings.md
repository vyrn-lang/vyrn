# std/strings

## toHex

```vyrn
fn toHex(n: UInt64) -> String
```

The lowercase 16-digit hex of `n`.

## String.fromBytesOr

```vyrn
fn String.fromBytesOr(b: Array<UInt8>, fallback: String) -> String
```

`stringFromBytes(b)` for bytes known to be valid UTF-8, such as an ASCII
transform of valid text. `fallback` exists only to keep the function total.
Decode a fallible byte source with `stringFromBytes` and handle the `Err`.

## String.repeat

```vyrn
fn String.repeat(self: String, n: Int64) -> String
```

`self` repeated `n` times ("" for n <= 0).

## String.join

```vyrn
fn String.join(parts: Array<String>, sep: String) -> String
```

The elements of `parts` joined with `sep` between them.

## String.substring

```vyrn
fn String.substring(self: String, start: Int64, end: Int64) -> String
```

A byte-range substring. An out-of-range offset or a cut inside a multi-byte
character panics, naming the offset. The one place in `std/` that turns a
`SliceError` into a crash; a caller that can receive a bad range calls
`slice` and matches.

## String.indexOf

```vyrn
fn String.indexOf(self: String, needle: String) -> Option<Int64>
```

The byte offset of the first occurrence of `needle` in `self`, or `None`. An
empty needle matches at 0.

## String.lastIndexOf

```vyrn
fn String.lastIndexOf(self: String, needle: String) -> Option<Int64>
```

The byte offset of the last occurrence of `needle` in `self`, or `None`. An
empty needle matches at `self.byteLength`.

## String.split

```vyrn
fn String.split(self: String, sep: String) -> Array<String>
```

Splits `self` on every occurrence of `sep`. Adjacent, leading and trailing
separators yield empty segments. An empty `sep` returns `[self]` unsplit, because
per-byte splitting would cut multi-byte characters.

## String.lines

```vyrn
fn String.lines(self: String) -> Array<String>
```

Splits `self` into lines on `\n`, stripping a trailing `\r` from each, as
`readLine()` does. A trailing newline makes no final empty line.

## String.splitWhitespace

```vyrn
fn String.splitWhitespace(self: String) -> Array<String>
```

Splits `self` on runs of ASCII whitespace, with no empty segments.

## String.trimStart

```vyrn
fn String.trimStart(self: String) -> String
```

`self` with leading ASCII whitespace removed.

## String.trimEnd

```vyrn
fn String.trimEnd(self: String) -> String
```

`self` with trailing ASCII whitespace removed.

## String.trim

```vyrn
fn String.trim(self: String) -> String
```

`self` with leading and trailing ASCII whitespace removed.

## String.toLower

```vyrn
fn String.toLower(self: String) -> String
```

`self` lowercased over ASCII `A`-`Z`.

## String.toUpper

```vyrn
fn String.toUpper(self: String) -> String
```

`self` uppercased over ASCII `a`-`z`.

## String.replace

```vyrn
fn String.replace(self: String, from: String, to: String) -> String
```

Every non-overlapping occurrence of `from` in `self` replaced with `to`. An empty
`from` returns `self` unchanged.

## String.padStart

```vyrn
fn String.padStart(self: String, len: Int64, fill: String) -> String
```

`self` left-padded with copies of `fill` to `len` bytes; unchanged when it is
that long or `fill` is empty. A multi-byte `fill` that does not tile the width
stays whole, so the result runs past `len` by less than `fill.byteLength`.

## String.padEnd

```vyrn
fn String.padEnd(self: String, len: Int64, fill: String) -> String
```

`self` right-padded as `padStart` pads on the left.

## String.editDistance

```vyrn
fn String.editDistance(self: String, b: String) -> Int64
```

The optimal-string-alignment edit distance between `self` and `b`, in bytes:
insertions, deletions, substitutions and adjacent transpositions, each
costing 1.

## String.charCount

```vyrn
fn String.charCount(self: String) -> Int64
```

The number of Unicode scalar values in `self`: a byte scan that counts every byte
that is not a continuation (`0b10xxxxxx`), with no allocation. O(n).

## String.bytes

```vyrn
fn String.bytes(self: String) -> Array<UInt8> where value.length == self.byteLength
```

Copies the bytes of `self` into a new array, one element per byte; the
builtin `bytes(s)` is the call. The three-operand call copies a range
and states nothing.
