# std/static

## FileText

```vyrn
type FileText = { value: String }
```

## FileBytes

```vyrn
type FileBytes = { value: Array<UInt8> }
```

## FileCopy

```vyrn
type FileCopy = { value: String }
```

## FileBody

```vyrn
type FileBody = FileText | FileBytes | FileCopy
```

What a file holds: the text, the bytes, or the bytes of the file at a path.

## StaticFile

```vyrn
type StaticFile = { name: String, body: FileBody }
```

A file of the site that is not a page.

## Moved

```vyrn
type Moved = { from: String, to: String }
```

An address that moved: a reader of `from` is sent to the page `to`.

## StaticSite

```vyrn
type StaticSite = { route: fn(Request) -> Response, paths: Array<String>, origin: Option<String>, files: Array<StaticFile>, assets: Array<StaticFile>, moved: Array<Moved>, stateful: Array<String> }
```

What [`writeStatic`](#writestatic) writes.

## staticName

```vyrn
fn staticName(path: String) -> String
```

The address of the page at `path` from the site's root, without its first `/`.
The file on disk has the decoded name.

## staticHref

```vyrn
fn staticHref(path: String) -> String
```

The address of the page at `path` from the site's root.

## staticRoot

```vyrn
fn staticRoot(path: String) -> String
```

The way from the page at `path` back to the site's root: `""` for a page at
the root, `"../"` for one a directory down.

## staticProblems

```vyrn
fn staticProblems(site: StaticSite) -> Array<String>
```

What [`writeStatic`](#writestatic) finds wrong with `site`, with nothing written.

## writeStatic

```vyrn
fn writeStatic(site: StaticSite, dir: String) -> Array<String>
```

Writes every page of `site`, its data, its files, what else its route serves to
them and a document at each address that moved under `dir`, with the directories
they need, and returns what is wrong: a page that does not answer 200, a path no
file can have, two outputs of one name, a link that leads nowhere, a page without its
own title or description, a move whose old address is a page or whose new address is
not, a file
that is empty or not written.
