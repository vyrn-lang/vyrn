---
title: "Pages and routes"
description: "A directory of files becomes the pages of a site, with typed links and data for each page."
group: "The page"
order: 3
---

## A file is a page {#files}

[std/ui](/docs/std/ui.html) reads a directory when the program is built and writes the router:

| File | Address |
|---|---|
| `pages/index.vyx` | `/` |
| `pages/about.vyx` | `/about` |
| `pages/users/index.vyx` | `/users` |
| `pages/users/[id].vyx` | `/users/7` |

```vyrn
import { pages } from "std/ui"
import { route } from pages("./pages")
import { Request, Response } from "std/message"

fn handle(req: Request) -> Response {
    return route(req)
}
```

A page is a [.vyx file](/vyx/files.html), or a `.vyrn` module that exports `page()`. This site is made this way.

## Part of the address {#params}

A name in brackets is a parameter, and the page gives its type:

```vyrn
export type Params = { id: Int64 }

export fn page(p: Params) -> Html {
    return el("h1", [], [text("User \{p.id}")])
}
```

`/users/seven` is not a number, so it is a 404 before your code runs.

## Data and the title {#data}

A page can also export `data()`, which runs on the server before the page is drawn, and `head()` for the title and the description. The page receives what `data()` returned, with its type.

## Layout and errors {#layout}

`layout.vyx` in a directory wraps every page below it. `error.vyx` is shown when a page is missing or its data fails.

## Links {#links}

The router writes one function for each page, such as `hrefUsersId(7)`. Rename a page and every link to it stops compiling, so a dead link does not reach the site.

`vyrn routes` prints every address of the program and the file behind it. Look there first when an address does not do what you expected.

## The dev server {#dev}

`vyrn dev` builds the program, serves it and reloads the page when you save. When a build fails, the page shows the errors and the last good version keeps running. It needs a `vyrn.json` that names the server and the client:

```json
{
    "server": "server.vyrn",
    "client": "client/boot.vyrn",
    "public": "public"
}
```

[examples/fullstack](https://github.com/vyrn-lang/vyrn/tree/main/examples/fullstack) is a small project with both.
