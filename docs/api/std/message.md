# std/message

An HTTP request and response: what `vyrn serve` hands `handle`, what
`handle` answers, and what `fetch` answers. A body is bytes.

```vyrn
import { Request, Response } from "std/message"
import { readFileBytes } from "std/fs"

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

The header line `name: value`, or `None` where either is not one, as in
text read off the wire.

## Request

```vyrn
type Request = { method: String, path: String, headers: Map<String, String>, body: Array<UInt8> }
```

A request. The host writes header names lower-case, one entry per name, and
joins the values of a repeated name with `, ` (RFC 9110, section 5.3). A
`Request` a program builds writes them lower-case too.

## Response

```vyrn
type Response = { status: Int64, contentType: HeaderValue, headers: Array<Header>, body: Array<UInt8> }
```

A response. `headers` holds every header line but `Content-Type`, in the
order the host writes them; a name may repeat, as `Set-Cookie` does. An
empty `contentType` writes no line. A server writes `Content-Length`,
`Transfer-Encoding` and, outside an upgrade, `Connection` from the body it
sends: it leaves a line of these names, or a second `Content-Type`, out.
So a handler may answer with what `fetch` gave it.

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

A response whose body is the UTF-8 bytes of `body`.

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
