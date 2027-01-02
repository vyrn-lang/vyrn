# std/codekit

What the components in `std/codekit` share, and the folder itself: code, a diff, Markdown and
a tree of files.

```vyrn
import { components } from "std/vyx"
import { review } from components("./components", "std/codekit")
```

Each component reads its colours from the palettes in `std/codekit/code.json`, through
`std/theme`, which refuses a palette whose text is hard to read. An element with
`data-palette="orchard"` gives that palette to all that stands in it.

`filesIn("std/codekit/files.json")` writes the icons of files and folders. The file names
each icon's strokes, and which file names, endings and folders it stands for, so a project
that wants others writes a file of its own.

## Stroke

```vyrn
type Stroke = { ink: String, line: String }
```

A stroke of an icon in a square of 16 by 16: its colour, one of the palette's such as `key`,
and its path.

## filesIn

```vyrn
fn filesIn(path: String) -> Code
```

Writes `iconOfFile(path)` and `iconOfFolder(path, open)` from the icons in the file at `path`.

## iconName

```vyrn
fn iconName(path: String, named: fn(String) -> String, ended: fn(String) -> String) -> String
```

The name of the icon of the file at `path`: the one `named` has for its name, the one `ended`
has for its longest ending, or `file`. For generated code.

## svgAddress

```vyrn
fn svgAddress(text: String) -> String
```

The address of the svg `text` as an image. A page that shows it runs no script of it and
loads nothing it names, so the svg may be anyone's.

## inTextColour

```vyrn
fn inTextColour(text: String) -> Bool
```

Whether the svg `text` asks for the colour of the text around it, by `currentColor`. An image
has no text around it, so such an icon is drawn as a mask.

## codeMarkup

```vyrn
fn codeMarkup(code: String, lang: String) -> Markup
```

`code` in the colours of the language `lang`, a name such as `rust`, or plain for one that is
not known. Each line is a `<span class="line">`, so a sheet can number them.

## codeLook

```vyrn
fn codeLook() -> MarkdownLook
```

`plainLook`, with code in the colours of its language.

## MarkdownPart

```vyrn
type MarkdownPart = { at: Int64, html: Markup }
```

A block of a Markdown text, by its place in it.

## markdownParts

```vyrn
fn markdownParts(text: String, look: MarkdownLook, open: Bool) -> Array<MarkdownPart>
```

The blocks of `text`. With `open`, more of it is still to come.

## diffMarkup

```vyrn
fn diffMarkup(d: FileDiff, split: Bool, undo: String) -> Markup
```

The changed lines of `d` as rows for `<Diff>`, in one column or `split` in two. A file's
colours come from its name. With `undo`, each hunk has a button of that label, whose
`data-undo` is the hunk's place in the file.

## diffId

```vyrn
fn diffId(path: String) -> String
```

The id of the diff of the file at `path`, for a link to it.

## countIn

```vyrn
fn countIn(files: Array<FileDiff>, sign: UInt8) -> Int64
```

How many lines of `files` have the sign `sign`.

## counted

```vyrn
fn counted(n: Int64, one: String) -> String
```

`n` things, such as `1 file` and `2 files`.

## FileNode

```vyrn
type FileNode = { path: String, label: String, folder: Bool, open: Bool, change: String, children: Array<FileNode> }
```

A row of a tree of files. A folder that holds one folder and nothing else is one row with
it, as `app/routes`.

### `change: String`

What became of the file, or "" for a folder and a file that is as it was. A folder says
`modified` if a file in it is not.

## fileTree

```vyrn
fn fileTree(files: Array<String>, folders: Array<String> = [..], shut: Array<String> = [..], changes: Map<String, String> = [..:..]) -> Array<FileNode>
```

The tree over the paths `files` and over `folders`, which may be empty. The folders in `shut`
start closed. `changes` says what became of a file.

## patchTree

```vyrn
fn patchTree(files: Array<FileDiff>) -> Array<FileNode>
```

The tree of the files of a patch. A file that the patch changes twice has one row, with what
became of it last.

## fileHref

```vyrn
fn fileHref(to: String, path: String) -> String
```

Where the row of the file at `path` leads: its diff on the page for "#", or `to` and the path
with each of its names encoded. It stays below `to`: a path that starts with a `/` names no
other site, and one with a `..` in it is one encoded name, which a browser does not resolve.
