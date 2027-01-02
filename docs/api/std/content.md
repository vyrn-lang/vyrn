# std/content

Data files and Markdown pages as typed values, read while a program compiles.

```vyrn
import { content, von } from "std/content"
import { document } from von("./site.von")
import { pages } from content("./content", "./site", "PageHeader")
```

`von` loads one VON document as a value of the record type its header names.

`content` reads every `.md` file under the directory. A file starts with
its header, the fields of the record type `PageHeader`, each on a line of its
own and each value a literal as `std/von` reads it. A value may take more
lines, and a comment may follow it:

```markdown
---
title: "Values and types"
order: 3
---

## Numbers {#numbers}

Every number type states its width.

[numbers](../../guide/numbers.vyrn)
```

The compiler checks the header against its type, so a missing field and a
value a `where` clause refuses are errors in the `.md` file. A `##` line
starts a section. A blank line ends a block, and a block that is one link to
a file, by a path from the page, embeds that file: the program decides how.

## Prose

```vyrn
type Prose = { value: String }
```

## Embed

```vyrn
type Embed = { label: String, target: String }
```

## ContentBlock

```vyrn
type ContentBlock = Prose | Embed
```

A block of a section: Markdown text, or an embedded file by the link's label
and its target as the page writes it.

## Section

```vyrn
type Section = { anchor: String, heading: String, blocks: Array<ContentBlock> }
```

A `##` heading, the fragment that names it, and what stands under it. The blocks
before the first heading are a section without a heading and without a fragment.

## ContentPage

```vyrn
type ContentPage<H> = { path: String, header: H, sections: Array<Section> }
```

A page whose header is an `H`: its path, its header, and its sections in order.
`path` is the file's from the directory read, without `.md`: `/guide/values`.

## von

```vyrn
fn von(path: String) -> Code
```

The document at `path` as `export fn document() -> T`, where `T` is the record
type its value names. The compiler checks the text of the document itself,
so a wrong field and a value a `where` clause refuses are errors in the
`.von` file. The document's header imports every type its text names.

## vonFault

```vyrn
fn vonFault(path: String, why: String) -> Code
```

`why`, which starts `line N, col M: `, as an error at that place of `path`.

## content

```vyrn
fn content(dir: String, from: String, header: String) -> Code
```

The pages under the directory `dir`, sorted by path. `header` is the record
type of a page's header, which the module `from` exports. The generated
module exports `pages() -> Array<ContentPage<header>>`.
