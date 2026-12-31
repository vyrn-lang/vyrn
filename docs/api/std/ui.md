# std/ui

File-based routing as a generator: `pages(dir)` scans a
directory of page modules at generation time and returns a router module.

```vyrn
import { pages } from "std/ui"
import { route } from pages("./pages")
import { Request, Response } from "std/message"

fn handle(req: Request) -> Response {
    return route(req)
}
```

| Page module | Route |
|---|---|
| `pages/index.vyrn` | `GET /` |
| `pages/items/index.vyrn` | `GET /items` |
| `pages/items/[id].vyrn` | `GET /items/:id` |

A page module exports what the `Page` contract below allows. A page with
`[bracket]` segments exports `type Params`, whose field names must equal the
segments; a segment that does not parse as its type is a 404 before user
code runs. The router module exports `route(req: Request) -> Response`,
`type RoutePath` (the regex of every route), and a typed URL helper per
route. A Params mismatch, an unsupported param type or a route collision
fails the load with a report at the page module.

## PageError

```vyrn
type PageError = { status: Int64, message: String }
```

A page-load failure. The router renders the nearest `error.vyx`, or a
built-in error body, at `status`.

## pageError

```vyrn
fn pageError(status: Int64, message: String) -> PageError
```

## notFound

```vyrn
fn notFound(message: String) -> PageError
```

## badRequest

```vyrn
fn badRequest(message: String) -> PageError
```

## Loading

```vyrn
type Loading = {  }
```

## Ready

```vyrn
type Ready<T> = { value: T }
```

## PageData

```vyrn
type PageData<T> = Loading | Ready<T>
```

A lazy page's view data. `Loading` exists only on a client soft
nav; the server always renders `Ready`. Defined once here, because each
constructor may register only once.

## Head

```vyrn
type Head = { title: Option<String>, root: Array<Attr>, nodes: Array<Html> }
```

What a page or a layout contributes to the document: its title, attributes
of the `html` element, and the nodes of its `<head>` in order.

```vyrn
export fn head() -> Head {
    return Head { title: Some("Home"), root: [], nodes: [moduleScript("/app.js")] }
}
```

## noHead

```vyrn
fn noHead() -> Head
```

## withTitle

```vyrn
fn withTitle(h: consume Head, title: String) -> Head
```

## stylesheet

```vyrn
fn stylesheet(href: String) -> Html
```

`<link rel="stylesheet" href=..>`.

## moduleScript

```vyrn
fn moduleScript(src: String) -> Html
```

`<script type="module" src=..>`.

## meta

```vyrn
fn meta(name: String, content: String) -> Html
```

`<meta name=.. content=..>`.

## PageAt

```vyrn
type PageAt = { path: String, head: Head }
```

The page a layout wraps: the path of its URL, and the head built so far, the
page's own under those of the layouts inside this one.

## Query

```vyrn
type Query<T> = { run: fn() -> T }
```

A page's data, produced by a deferred call. The page blocks until the data
lands; return a [`Lazy`](#lazy) to render first and fill in later.

```vyrn
export fn data() -> Query<Array<Paste>> {
    return query(() -> listPastes().pastes)
}
```

## Lazy

```vyrn
type Lazy<T> = { run: fn() -> T }
```

A page's data when the page renders lazily: on a client soft nav
the shell paints first and the data region fills in. A distinct type, not a
flag, because laziness decides the view's type (`PageData<T>`), and the
generator reads types, not function bodies.

## ParamQuery

```vyrn
type ParamQuery<P, T> = { run: fn(P) -> T }
```

A page's data when it depends on the route parameters. `P` is the page's own
`Params`, which `std/ui` cannot name.

```vyrn
export fn data() -> ParamQuery<Params, Result<Paste, PageError>> {
    return paramQuery(p -> fetch(p.id))
}
```

## ParamLazy

```vyrn
type ParamLazy<P, T> = { run: fn(P) -> T }
```

## query

```vyrn
fn query<T>(run: consume fn() -> T) -> Query<T>
```

## lazy

```vyrn
fn lazy<T>(q: consume Query<T>) -> Lazy<T>
```

The server always has the data, so SSR is unaffected.

## paramQuery

```vyrn
fn paramQuery<P, T>(run: consume fn(P) -> T) -> ParamQuery<P, T>
```

## paramLazy

```vyrn
fn paramLazy<P, T>(q: consume ParamQuery<P, T>) -> ParamLazy<P, T>
```

## noQuery

```vyrn
fn noQuery() -> Query<Unit>
```

The default for a page without `data`.

## noPaths

```vyrn
fn noPaths() -> Array<Unit>
```

The default for a page without `paths`.

## pagesStatic

```vyrn
fn pagesStatic(dir: String) -> Code
```

The router of [`pages`](#pages) for a site written to files, with `pagePaths()`: the
path of every page, a dynamic page's from its `paths()`. A dynamic page
without one is refused.

## pagesStaticWith

```vyrn
fn pagesStaticWith(dir: String, own: String, kit: String) -> Code
```

[`pagesStatic`](#pagesstatic) with shared components, as [`pagesWith`](#pageswith) takes them.

## pages

```vyrn
fn pages(dir: String) -> Code
```

Scans `dir` for `.vyrn` and `.vyx` pages and returns the router module.

## pagesWith

```vyrn
fn pagesWith(dir: String, own: String, kit: String) -> Code
```

[`pages`](#pages). A `.vyx` page, layout or error page may also call the components of
the folder `own`, then those of the folder `kit`, which the ones in `own` may call
too. `own` is `""` for none. A `theme.json` in the kit checks the classes of them all.

## pagesClient

```vyrn
fn pagesClient(dir: String) -> Code
```

The client page bundle for `dir`.

## pagesClientWith

```vyrn
fn pagesClientWith(dir: String, own: String, kit: String) -> Code
```

[`pagesClient`](#pagesclient) with shared components; the server side is [`pagesWith`](#pageswith).
