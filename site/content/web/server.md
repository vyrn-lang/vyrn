---
title: "A web server"
description: "One function from a request to a response. Run it, test it without a network, and build it as one file."
group: "The server"
order: 1
---

## Hello {#hello}

[webhello](../../guide/webhello.vyrn)

A file with a `handle` function is a server. Start it:

```sh
vyrn serve site/guide/webhello.vyrn
```

It listens on `http://localhost:8080`, and `--port 3000` changes that. `handle` is an ordinary function, so a test calls it with a `Request` and needs no network. `demo` above does that.

## The request {#request}

- `req.method` and `req.path` are text. The part after `?` belongs to the path.
- `req.headers["accept"]` reads a header. The names are in lower case.
- `req.body` is bytes, and `req.bodyText()` is `None` when they are not text.

## The response {#response}

`Response.text(status, type, body)` answers with text and `Response.bytes` with anything else. `.with(name, value)` adds a header. A header value that would break the response, such as one with a line end in it, is refused.

## JSON in and out {#json}

[webnotes](../../guide/webnotes.vyrn)

The rules are in the type of the body, and `fromJson` checks every one. A bad request gets status 422 and a list of problems with the field each belongs to.

`notes` is module state, which lives as long as the server. One instance answers every request, so it needs no lock.

## Cookies {#cookies}

[websession](../../guide/websession.vyrn)

By default, scripts cannot read a cookie made with `cookie`, and it is sent over HTTPS only. To change that, set the fields. They are listed in [std/cookies](/docs/std/cookies.html).

## Waiting {#waiting}

A handler can wait for a timer or for another server with `await`, and other requests are answered meanwhile. Module state may change during the wait. [Waiting and tasks](/guide/tasks.html) has the rules.

```vyrn
import { fetchText } from "std/fetch"

fn handle(req: Request) -> Response {
    return match await fetchText("https://example.com/") {
        Ok(page) => Response.text(200, "text/html", page),
        Err(_) => Response.text(502, "text/plain", "no answer"),
    }
}
```

If a handler traps, that request gets a 500 and the server runs on.

## Ship it {#ship}

`vyrn build app.vyrn -o app` makes one native file, with nothing to install beside it. The server above is about 220 KB. Start it with the address it should listen on:

```sh
./app --port 8080 --host 0.0.0.0
```

Without `--host` it answers this machine only. To start the server from your own `main`, call `await serve(handle, Listen { host: "0.0.0.0", port: 8080 })` from [std/serve](/docs/std/serve.html).

It speaks plain HTTP/1.1. Put a proxy such as Caddy or nginx in front for HTTPS.
