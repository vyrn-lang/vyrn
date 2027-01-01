# std/generator/text-scanner

One comment- and string-aware cursor over foreign text (CSS, ICU
messages, HTML templates, SDL) for generators.

Offsets are byte offsets. The scanner is a record advanced through its
methods, which keep `line`/`col` in sync. `until`, `untilStr` and
`balanced` skip over quoted strings and line and block comments, so a
delimiter inside one never ends the scan. Block comments do not nest: the
first `blockClose` closes one, as in CSS and C.

## Scanner

```vyrn
type Scanner = { src: String, pos: Int64, line: Int64, col: Int64, lineComment: String, blockOpen: String, blockClose: String, quote1: Int64, quote2: Int64, escape: Int64 }
```

A cursor over `src`, with 1-based `line`/`col` and its lexical config.

## Scanner.new

```vyrn
fn Scanner.new(src: String, lineComment: String = "//", blockOpen: String = "", blockClose: String = "", quote1: Int64 = 34, quote2: Int64 = 39, escape: Int64 = 92) -> Scanner
```

A scanner over `src`. Unless told otherwise it reads as Vyrn does: `//` line
comments, no block comments, `"` and `'` strings and the `\` escape. `""`
turns a kind of comment off, and `-1` a quote or the escape.

## Scanner.css

```vyrn
fn Scanner.css(src: String) -> Scanner
```

A scanner of CSS: `/* */` block comments and no line comments.

## Scanner.atEnd

```vyrn
fn Scanner.atEnd(self: Scanner) -> Bool
```

## Scanner.peek

```vyrn
fn Scanner.peek(self: Scanner, ahead: Int64 = 0) -> Int64
```

The byte `ahead` of the cursor, or `-1` past the end.

## Scanner.looksAt

```vyrn
fn Scanner.looksAt(self: Scanner, s: String) -> Bool
```

Whether the input at the cursor begins with `s`.

## Scanner.advance

```vyrn
fn Scanner.advance(modify self: Scanner) -> Unit
```

Advances one byte, keeping `line`/`col` in sync.

## Scanner.skipWs

```vyrn
fn Scanner.skipWs(modify self: Scanner) -> Unit
```

Skips ASCII whitespace and comments.

## Scanner.ident

```vyrn
fn Scanner.ident(modify self: Scanner) -> String
```

Consumes a `[A-Za-z0-9_]+` run and returns it (empty if none here).

## Scanner.quotedString

```vyrn
fn Scanner.quotedString(modify self: Scanner) -> Option<String>
```

If the cursor is at a quote, consumes the quoted run and returns its inner
text with escapes as written; the caller decodes its own dialect. `None` if
not at a quote. An unterminated string returns the text to end of input.

## Scanner.until

```vyrn
fn Scanner.until(modify self: Scanner, stop: Int64) -> String
```

Consumes up to, not including, the first top-level byte `stop`, skipping
quoted strings and comments, and returns the consumed text. Stops at end of
input if `stop` never appears at the top level.

## Scanner.untilStr

```vyrn
fn Scanner.untilStr(modify self: Scanner, stop: String) -> String
```

Like `until`, but for the multi-byte string `stop`. The cursor is left on
`stop`.

## Scanner.balanced

```vyrn
fn Scanner.balanced(modify self: Scanner, open: Int64, close: Int64) -> String
```

With the cursor at byte `open`, consumes the balanced region through the
matching `close` (nesting, string and comment aware) and returns the text
between them. An unbalanced region returns everything to end of input. Not
at `open`: returns `""` and consumes nothing.
