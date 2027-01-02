# std/http

An HTTP request and response: what `vyrn serve` hands `handle`, what
`handle` answers, and what `fetch` answers. A body is bytes.

```vyrn
import { Request, Response } from "std/http"
import { readFileBytes } from "std/files"

fn handle(req: Request) -> Response {
    if req.path == "/logo.png" {
        return match readFileBytes("logo.png") {
            Ok(png) => Response.bytes(200, "image/png", png),
            Err(_) => Response.text(404, "text/plain", "no logo"),
        }
    }
    return Response.text(200, "text/plain", "hello").with("Cache-Control", "no-store")
}
```

## HeaderName

```vyrn
type HeaderName = String where isToken(..)
```

A header's name: an RFC 9110 token.

## HeaderValue

```vyrn
type HeaderValue = String where isLine(..)
```

A header's value: no control character but a tab, so no value ends its line
and starts a header of its own.

## Header

```vyrn
type Header = { name: HeaderName, value: HeaderValue }
```

One header line of a response.

## headerOf

```vyrn
fn headerOf(name: String, value: String) -> Option<Header>
```

The header line `name: value`, or `None` if either is not one, as in
text read off the wire.

## Request

```vyrn
type Request = { method: String, path: String, query: String, headers: Map<String, String>, body: Array<UInt8> }
```

A request. For `/search?q=tea`, `path` is `/search` and `query` is `q=tea`, or
`""` if there is none. A `path` starts with `/`, but for the `*` of `OPTIONS *`.

The host gives one path one spelling, so a program compares `path` as text: an
escape of a letter, a digit or `-._~` is that character, and any other escape
has upper-case digits. `/%61dmin` is `/admin`, and `/caf%c3%a9` is
`/caf%C3%A9`. Slashes stay: `/admin/` and `//admin` are other paths than
`/admin`. ASCII punctuation stays as the client wrote it, as `+` or as `%2B`.

The host writes header names lower-case, one entry per name, and joins the
values of a repeated name with `, `, and those of `Cookie` with `; ` (RFC 9110,
section 5.3). A `Request` that a program builds follows the same rules.

## Response

```vyrn
type Response = { status: Int64, contentType: HeaderValue, headers: Array<Header>, body: Array<UInt8> }
```

A response. `headers` holds every header line but `Content-Type`, in the
order the host writes them; a name may repeat, as `Set-Cookie` does. An
empty `contentType` writes no line. A server writes `Content-Length`,
`Transfer-Encoding` and, outside an upgrade, `Connection` from the body it
sends: it leaves a line of these names, or a second `Content-Type`, out.
So a handler may answer with what `fetch` gave it. A `status` below 200 or above 999
ends no request, so the server answers 500 for it, but for the 101 of a socket.

## FailureStatus

```vyrn
type FailureStatus = Int64 where 400 <= value && value <= 599
```

The status of an answer that failed: the caller's fault below 500, the server's from there.

## Failing

```vyrn
protocol Failing { fn status(self) -> FailureStatus }
```

An error that says which status its answer has. `std/web/rpc` and `std/web/connect-rpc`
send an `Err` with it:

```vyrn
export type BookError = "no such book" | "already lent"

impl Failing for BookError {
    fn status(self) -> FailureStatus {
        return match self {
            "no such book" => 404,
            "already lent" => 409,
        }
    }
}
```

## Request.header

```vyrn
fn Request.header(self: Request, name: String) -> Option<String>
```

The value of header `name`, in any case.

## Request.bodyText

```vyrn
fn Request.bodyText(self: Request) -> Result<String, String>
```

The body as text, or why it is not UTF-8.

## Response.text

```vyrn
fn Response.text(code: Int64, contentType: HeaderValue, body: String) -> Response
```

A response whose body is the UTF-8 bytes of `body`. `text/plain` is written as
`text/plain; charset=utf-8`, because plain text cannot name its encoding itself,
and a browser then guesses another one.

## Response.bytes

```vyrn
fn Response.bytes(code: Int64, contentType: HeaderValue, body: consume Array<UInt8>) -> Response
```

A response whose body is `body`, such as a file's bytes.

## Response.with

```vyrn
fn Response.with(consume self: Response, name: HeaderName, value: HeaderValue) -> Response
```

This response with one more header line after the ones it has.

## Response.set

```vyrn
fn Response.set(consume self: Response, name: HeaderName, value: HeaderValue) -> Response
```

This response with `value` as the one header line `name`, in any case.

## Response.header

```vyrn
fn Response.header(self: Response, name: String) -> Option<String>
```

The value of the first header line `name`, in any case.

## Response.bodyText

```vyrn
fn Response.bodyText(self: Response) -> Result<String, String>
```

The body as text, or why it is not UTF-8.
