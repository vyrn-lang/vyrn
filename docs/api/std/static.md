# std/static

## FileBody

```vyrn
type FileBody = enum { FileText(String), FileCopy(String) }
```

What a file holds: the text, or the bytes of the file at a path.

## StaticFile

```vyrn
type StaticFile = { name: String, body: FileBody }
```

A file of the site that is no page.

## StaticSite

```vyrn
type StaticSite = { route: fn(Request) -> Response, paths: Array<String>, origin: Option<String>, files: Array<StaticFile>, stateful: Array<String> }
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

Writes every page of `site`, its data and its files under `dir`, with the
directories they need, and returns what is wrong: a page that does not answer
200, a path no file can have, two outputs of one name, a link that leads
nowhere, a page without a title or a description or with another page's, a file
that is empty or not written.
