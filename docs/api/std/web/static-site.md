# std/web/static-site

A router's pages as files, for a host that only serves files: documents, data, relative links, a sitemap, and a check of every link.

The router answers `/docs/std/json` with a document, and the file is
`docs/std/json.html`; the root is `index.html`. Beside each document goes
`docs/std/json.data.json`, what the page's soft navigation reads. A link, a `srcset`
and a `url(..)` that lead to an output, `/style.css` or a route's path, are written
relative to their document, so the site works under any path and from a disk, and so is
an address in a `.css` file. An address
that starts with the `origin` stays as it is and is checked too.

The `assets` are what the pages load: styles, scripts and what a script loads.
They go to `assets/<version>/`, and the version is a hash of all of them, so a page
and its assets are always of one version, also when a browser keeps some of them.

```vyrn
import { StaticSite, writeStatic } from "std/web/static-site"
import { pagesStatic } from "std/web/pages"
import { print } from "std/io"
import { pagePaths, route } from pagesStatic("./routes")

fn main() -> Int64 {
    let site = StaticSite {
        route: route,
        paths: pagePaths(),
        origin: None,
        files: [],
        assets: [],
        moved: [],
        stateful: [],
    }
    let problems = writeStatic(site, "out")
    for p in problems {
        print(p)
    }
    return if problems.length > 0 { 1 } else { 0 }
}
```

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

What [`writeStatic`](#writestatic) finds wrong with `site`, with nothing written. Each file is read.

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
