# std/strings

## OutOfRange

```vyrn
type OutOfRange = { value: Int64 }
```

## SplitsCharacter

```vyrn
type SplitsCharacter = { value: Int64 }
```

## SliceError

```vyrn
type SliceError = OutOfRange | SplitsCharacter
```

The two ways a byte range fails to name a substring, each carrying the
offset that failed.

## String.toHex

```vyrn
fn String.toHex(n: UInt64) -> String
```

The lowercase 16-digit hex of `n`.

## String.startsWith

```vyrn
fn String.startsWith(self: String, needle: String) -> Bool
```

Does `self` begin with `needle`? An empty needle is a prefix of everything.

## String.endsWith

```vyrn
fn String.endsWith(self: String, needle: String) -> Bool
```

Does `self` end with `needle`? An empty needle is a suffix of everything.

## String.contains

```vyrn
fn String.contains(self: String, needle: String) -> Bool
```

Whether `needle` occurs in `self`; an empty needle occurs everywhere.

## String.slice

```vyrn
fn String.slice(self: String, start: Int64, end: Int64 = self.byteLength) -> Result<String, SliceError>
```

The bytes of `self` from `start` up to `end`, both byte offsets on UTF-8
character boundaries. Without `end`, the rest of `self`.

`OutOfRange(start)` when `start < 0`; `OutOfRange(end)` when
`end > self.byteLength` or `start > end`. `SplitsCharacter(i)` when cut
point `i` lands on a continuation byte. The range is checked before the
boundary, as `examples/strpredbytes.vyrn` pins.

It reads `self[i]` and `self.byteLength`, never `bytes(self)`: `std/scan`
slices once per token, so a whole-string copy per call would be quadratic.

## String.chars

```vyrn
fn String.chars(self: String) -> Array<UInt32>
```

The codepoints of `self`.

The `None` arm is unreachable: every boundary that builds a `String`
validates its UTF-8.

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
fn String.join(parts: Array<String>, sep: String = "") -> String
```

The elements of `parts` joined with `sep` between them.

## String.substring

```vyrn
fn String.substring(self: String, start: Int64, end: Int64 = self.byteLength) -> String
```

A byte-range substring, to the end of `self` without `end`. An out-of-range offset or a cut inside a multi-byte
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

Splits `self` on runs of White_Space scalars, with no empty segments.

## String.trimStart

```vyrn
fn String.trimStart(self: String) -> String
```

`self` with leading White_Space scalars removed.

## String.trimEnd

```vyrn
fn String.trimEnd(self: String) -> String
```

`self` with trailing White_Space scalars removed.

## String.trim

```vyrn
fn String.trim(self: String) -> String
```

`self` with leading and trailing White_Space scalars removed.

## String.toLower

```vyrn
fn String.toLower(self: String) -> String
```

`self` with every scalar replaced by its Unicode lowercase: the
unconditional mapping of SpecialCasing.txt, else the simple one of
UnicodeData.txt. No language's rule applies, so `I` becomes `i` and
`\u{130}` becomes `i` and U+0307. Of the conditional rules only
Final_Sigma applies, without its skip of case-ignorable scalars: a
capital sigma becomes final sigma when the scalar before it has case and
the scalar after it does not.

## String.toUpper

```vyrn
fn String.toUpper(self: String) -> String
```

`self` with every scalar replaced by its Unicode uppercase: the
unconditional mapping of SpecialCasing.txt, else the simple one of
UnicodeData.txt, so `\u{df}` becomes `SS`. No language's rule applies,
so `i` becomes `I`.

## String.toAsciiLower

```vyrn
fn String.toAsciiLower(self: String) -> String
```

`self` with ASCII `A`-`Z` lowercased and every other byte kept, for
protocol text that compares ASCII case-insensitively: an HTTP token, a
MIME type, a URL scheme. `toLower` would also map `\u{212a}` to `k`.

## String.toAsciiUpper

```vyrn
fn String.toAsciiUpper(self: String) -> String
```

`self` with ASCII `a`-`z` uppercased and every other byte kept.

## String.toAsciiUpperFirst

```vyrn
fn String.toAsciiUpperFirst(self: String) -> String
```

`self` with its first byte uppercased when it is ASCII `a`-`z`, for a
name built from an identifier: `getBook` gives `GetBook`. A non-ASCII
first letter stays as it is.

## String.toAsciiLowerFirst

```vyrn
fn String.toAsciiLowerFirst(self: String) -> String
```

`self` with its first byte lowercased when it is ASCII `A`-`Z`:
`ItemRow` gives `itemRow`. A non-ASCII first letter stays as it is.

## String.trimAscii

```vyrn
fn String.trimAscii(self: String) -> String
```

`self` with leading and trailing ASCII whitespace removed: space, tab,
LF, form feed and CR, the set of WHATWG Infra. Use it where a format
names these bytes, as HTTP and HTML do; `trim` also takes `\u{a0}`.

## String.replace

```vyrn
fn String.replace(self: String, from: String, to: String) -> String
```

Every non-overlapping occurrence of `from` in `self` replaced with `to`. An empty
`from` returns `self` unchanged.

## String.padStart

```vyrn
fn String.padStart(self: String, len: Int64, fill: String = " ") -> String
```

`self` left-padded with copies of `fill` to `len` bytes; unchanged when it is
that long or `fill` is empty. A multi-byte `fill` that does not tile the width
stays whole, so the result runs past `len` by less than `fill.byteLength`.

## String.padEnd

```vyrn
fn String.padEnd(self: String, len: Int64, fill: String = " ") -> String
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

## String

```vyrn
type String = Array<UInt8> where validUtf8(..)
```

A sequence of UTF-8 bytes: an `Array<UInt8>` whose bytes are valid UTF-8.
Every program names it without an import.

## validUtf8

```vyrn
fn validUtf8(b: Array<UInt8>) -> Bool
```

Whether `b` is valid UTF-8, as Rust's `String::from_utf8` defines it: the
rule of `String`.
