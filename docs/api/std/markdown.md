# std/markdown

Markdown to HTML, whole or while it is still being written.

```vyrn
let page = markdownHtml("# Shop\n\nOpen **today**.", plainLook())
```

It reads CommonMark, and GitHub's tables, task lists, `~~struck~~` text and bare
addresses. The answer is safe to put on a page: HTML in the text is shown as text, and a
link keeps its address only if the address is relative or its scheme is `http`, `https`,
`mailto` or `tel`.

A `MarkdownLook` says how a page shows what Markdown leaves open: where a link leads, how
code looks, and which heading is the first. `markdownBlocks` gives each block by itself. A
page that receives a text in parts calls it for each part and replaces the blocks that
differ. With `open`, it closes what the text has begun, so `**bo` is bold at once.

Of the 588 examples of CommonMark 0.31.2 outside its two sections on HTML, 565 give the
specified HTML. The other 23 hold an HTML tag, a bare address, an address with another scheme
such as `irc:`, an entity in the language of a block of code, or a label with a capital sharp s,
or differ by one newline.

## MarkdownLook

```vyrn
type MarkdownLook = { address: fn(String, Bool) -> String, code: fn(String, String) -> String, under: Int64 where 0 <= value && value <= 5 }
```

How a page shows what Markdown leaves open.

### `address: fn(String, Bool) -> String`

The address of a link's target, or of an image's if the second argument is true. The
target holds characters, `/s?a=1&b=2` for `/s?a=1&amp;b=2`. Entities of characters outside
ASCII stay, here and in the answer, and a `&` before text that would make one is `&amp;`.

### `code: fn(String, String) -> String`

The HTML of a block of code, by its language, which may be "", and its text.

### `under: Int64 where 0 <= value && value <= 5`

How many levels a heading goes down: 1 makes `#` an `h2`, for a page that has an `h1`.

## plainLook

```vyrn
fn plainLook() -> MarkdownLook
```

The look that changes nothing: each address as written, and code with no colours.

## plainCode

```vyrn
fn plainCode(lang: String, text: String) -> String
```

A block of code with no colours.

## markdownHtml

```vyrn
fn markdownHtml(md: String, look: MarkdownLook) -> String
```

The text `md` as HTML.

## markdownLine

```vyrn
fn markdownLine(text: String, look: MarkdownLook) -> String
```

One paragraph's `text` as HTML, without its `<p>`.

## markdownBlocks

```vyrn
fn markdownBlocks(md: String, look: MarkdownLook, open: Bool = false) -> Array<String>
```

The HTML of each block of `md` that stands in no other. With `open`, the text is not at its
end: its last block is shown as if what it has begun were closed, and a last line of marks
alone waits for what follows it.
