---
title: "Markdown"
description: "Markdown as HTML with coloured code blocks, safe for text from users and for text that is still arriving."
group: "Code and files"
order: 3
---

## Example {#example}

The text may hold what CommonMark has, and the tables, task lists and struck text of GitHub.

[ReleaseNotes](../../demos/ReleaseNotes.vyx)

## Text from users {#safe}

HTML in the text is shown as text. A link keeps its address only if one of these is true:

- It is relative.
- It starts with `http`, `https`, `mailto` or `tel`.

## Text that is still arriving {#open}

Set `open` while a text comes in parts, such as the answer of a language model:

```vyx
<Markdown :text="answer" open/>
```

[Unfinished Markdown is shown as if it were closed](../../pictures.von#open-text)

After each new part, only the blocks that changed are replaced in the page.

## Links and headings {#look}

A `MarkdownLook` of [std/markdown](/docs/std/markdown.html), passed as `look`, changes the output:

| Field | Effect |
| --- | --- |
| `address` | maps the target of each link |
| `code` | writes a code block |
| `under` | moves headings down. With `under: 1`, a `#` becomes an `h2` |

## Props {#props}

`<Markdown>` takes the text as `text`. All other props are optional.

[Markdown](../../../std/codekit/Markdown.vyx)
