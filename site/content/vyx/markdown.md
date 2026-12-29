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

HTML in the text is shown as text. A link keeps its address if the address is relative, or starts with `http`, `https`, `mailto` or `tel`.

## Text that is still arriving {#open}

Set `open` while a text comes in parts, such as the answer of a language model. Bold text, a link or a code block that has begun is then shown as if it were closed. Each block of the text is one element with a key, and a page that renders the component again replaces only the blocks that changed.

```html
<Markdown :text="answer" open/>
```

## Links and headings {#look}

`look` is a `MarkdownLook` of [std/markdown](/docs/std/markdown.html). `address` maps the target of each link, `code` writes a code block, and `under` moves headings down: with `under: 1`, `#` becomes an `h2`.

## Props {#props}

`<Markdown>` takes the text as `text`. All other props are optional.

[Markdown](../../../std/codekit/Markdown.vyx)
