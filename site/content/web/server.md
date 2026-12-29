---
title: "A web server"
description: "A function from a request to a response: run it, read forms and cookies, test it, and build it as one file."
group: "The server"
order: 1
---

## Hello {#hello}

[webhello](../../guide/webhello.vyrn)

`vyrn serve` calls `handle` for each request:

```sh
vyrn serve site/guide/webhello.vyrn
```

The server listens on `http://localhost:8080`. `--port 3000` sets another port.

```console
$ curl localhost:8080/greet/Ada
hello, Ada
```

## The request {#request}

| Expression | Value |
| --- | --- |
| `req.method` | `"GET"`, `"POST"` and so on |
| `req.path` | the path with the query, such as `/search?q=tea` |
| `req.header("accept")` | a header as an `Option<String>` |
| `req.body` | the body as bytes |
| `req.bodyText()` | the body as text, or `None` if it is not UTF-8 |

## The response {#response}

`Response.text(status, type, body)` creates a response with text, and `Response.bytes` one with bytes. `.with(name, value)` adds a header. A header value that contains a line break is refused, because it could add headers of its own.

## JSON in and out {#json}

[webnotes](../../guide/webnotes.vyrn)

`fromJson<NewNote>` checks the length of the text. A request that fails the check is answered with the list of problems:

```console
$ curl localhost:8080/notes -d '{"text":"buy milk"}'
{"id":1,"text":"buy milk"}
$ curl localhost:8080/notes -d '{"text":""}'
[{"key":"validate","path":"text","message":"validation failed for `NewNote.text`"}]
```

`notes` is a variable of the module. It keeps its value between requests and is lost when the server stops.

## Forms and uploads {#forms}

`formOf` from [std/forms](/docs/std/forms.html) reads the fields and files of an HTML form:

[webupload](../../guide/webupload.vyrn)

```console
$ curl -F title=Hello -F photo=@site/guide/first.vyrn localhost:8080/
Hello: 117 bytes
```

`field` and `file` return an `Option`, because a client can leave any field out. `photo.fileName` is text from the client. It can contain `../`, and is not safe to use as a path.

## Cookies {#cookies}

[websession](../../guide/websession.vyrn)

The response contains this header:

```http
Set-Cookie: visits=1; Path=/; Max-Age=3600; HttpOnly; Secure; SameSite=Lax
```

`HttpOnly`, `Secure` and `SameSite=Lax` are the defaults: scripts cannot read the cookie, it is sent over HTTPS, and POST requests from other sites do not carry it. [std/cookies](/docs/std/cookies.html) lists the fields that change them.

A visitor can edit a cookie. Store a random [token](/howto/passwords.html#tokens) in it, and keep the data on the server.

## Waiting {#waiting}

A handler can wait for another server with `await`. Other requests are handled in the meantime:

```vyrn
import { fetchText } from "std/fetch"
import { Request, Response } from "std/message"

fn handle(req: Request) -> Response {
    return match await fetchText("https://example.com/") {
        Ok(page) => Response.text(200, "text/html", page),
        Err(_) => Response.text(502, "text/plain", "no answer"),
    }
}
```

Another request can change a module variable during the wait. Read the variable again after an `await`. See [Waiting and tasks](/guide/tasks.html).

If a handler panics, the client gets status 500, and the server continues with the next request.

## Ship it {#ship}

`vyrn build app.vyrn -o app` creates an executable that contains the server:

```sh
./app --port 8080 --host 0.0.0.0
```

Without `--host`, it accepts connections from the same machine. After Ctrl+C or a SIGTERM, it finishes the requests it has, for up to 10 seconds.

The server speaks HTTP/1.1 without encryption. For HTTPS, put a proxy such as Caddy or nginx in front of it. `compressed` from [std/compress](/docs/std/compress.html) compresses a response, and [std/metrics](/docs/std/metrics.html) counts requests for Prometheus.

To start the server from your own `main`, use [std/serve](/docs/std/serve.html).
