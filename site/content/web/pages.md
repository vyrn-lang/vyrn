---
title: "Pages and routes"
description: "Turn a directory of files into the pages of a site, with parameters, data and checked links."
group: "The page"
order: 3
---

## A file is a page {#files}

[std/web/pages](/docs/std/web/pages.html) reads a directory at compile time and generates a router from its files:

| File | Address |
|---|---|
| `pages/index.vyx` | `/` |
| `pages/about.vyx` | `/about` |
| `pages/users/index.vyx` | `/users` |
| `pages/users/[id].vyx` | `/users/7` |

```vyrn
import { pages } from "std/web/pages"
import { route } from pages("./pages")
import { Request, Response } from "std/http"

fn handle(req: Request) -> Response {
    return route(req)
}
```

A page is a [.vyx file](/vyx/files.html) or a `.vyrn` module with an exported function `page`.

## Part of the address {#params}

A name in brackets is a parameter. The page declares its type:

```vyrn
export type Params = { id: Int64 }

export fn page(p: Params) -> Html {
    return el("h1", [], [text("User \{p.id}")])
}
```

`/users/seven` is answered with 404, because it does not contain a number.

A parameter can be a number of any size, a truth value or a text. Your own type works too if it implements [Parse](/docs/std/parse.html) and `Show`.

## Data and the title {#data}

A page module can export two more functions:

| Function | Purpose |
| --- | --- |
| `data` | runs on the server before `page`, which receives its result |
| `head` | returns the title and the description |

## Layout and errors {#layout}

Two names in a directory of pages are special:

| File | Purpose |
| --- | --- |
| `layout.vyx` | surrounds all pages of its directory and the directories below |
| `error.vyx` | is shown for a missing page, and for a page whose `data` fails |

## Links {#links}

The router contains one function for each page, such as `hrefUsersId(7)` for `/users/7`. After a file is renamed, links to the old page no longer compile.

`vyrn routes` lists all addresses of the program with their files.

## The dev server {#dev}

`vyrn dev` serves the project and reloads the page after each save. While the code has an error, the page shows it, and the last working version stays available. The command needs these keys in `vyrn.von`:

```vyrn
import type { Project } from "std/project"

Project {
    server: "server.vyrn",
    client: "client/boot.vyrn",
    public: "public",
}
```

[examples/fullstack](https://github.com/vyrn-lang/vyrn/tree/main/examples/fullstack) is a small project with a server and a client.
