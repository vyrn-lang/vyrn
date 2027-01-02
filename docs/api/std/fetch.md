# std/fetch

Outbound HTTP: `fetch` sends a request and waits for its response while the
host runs other tasks, as `sleep` waits for a timer (language.md, Waiting).
A `race` or `timeout` that cancels a fetch aborts its request on the host.

`fetch` follows redirects, as a browser does, and `fetchOnce` hands them out.
`std/web/http-client` speaks HTTP/1.1 and keeps each connection for the next
request to its origin; in a page the browser sends the request.

The whole body is held in memory, so a request takes at most 64 MiB of one, or the
`most` bytes that the call states, and answers `BodyTooLarge` past it:

```vyrn
import { FetchError, FetchRequest, fetch } from "std/fetch"
import { Response } from "std/http"

fn archive(url: String) -> Result<Response, FetchError> {
    let req = FetchRequest { method: "GET", url: url.copy(), headers: [], body: [] }
    return await fetch(req, most: 1 << 30)
}
```

A request waits as long as the server takes. `timeout` sets a limit:

```vyrn
import { FetchError, fetchText } from "std/fetch"
import { Duration } from "std/time/duration"
import { timeout } from "std/task"

fn page() -> Option<Result<String, FetchError>> {
    return await timeout(Duration.seconds(5), fork fetchText("https://example.com/"))
}
```

## FetchRequest

```vyrn
type FetchRequest = { method: String, url: String, headers: Array<Header>, body: Array<UInt8> }
```

An outbound request. `url` is absolute, `http://` or `https://`.

The client alone writes the lines that say where a request goes and where it ends.
It leaves these names out of `headers`, in any case: `Host`, `Connection`,
`Content-Length`, `Transfer-Encoding`, `Keep-Alive`, `Upgrade`, `TE`, `Trailer` and
`Expect`. `Host` is always the host of `url`.

## BadUrl

```vyrn
type BadUrl = {  }
```

## Unreachable

```vyrn
type Unreachable = {  }
```

## Untrusted

```vyrn
type Untrusted = {  }
```

## BadResponse

```vyrn
type BadResponse = {  }
```

## TooManyRedirects

```vyrn
type TooManyRedirects = {  }
```

## BodyTooLarge

```vyrn
type BodyTooLarge = {  }
```

## FetchError

```vyrn
type FetchError = BadUrl | Unreachable | Untrusted | BadResponse | TooManyRedirects | BodyTooLarge
```

Why a request has no response.

`BadUrl`: the URL is not `http://` or `https://` with a host, or its port
is not a number. `Unreachable`: the host is not found, refuses the
connection, or closes it before the response ends. `Untrusted`: the
server's certificate does not verify. `BadResponse`: the reply is not
HTTP/1.x, its length or a chunk is malformed, or a header is not a header
line in UTF-8. `TooManyRedirects`: twenty redirects led to one more.
`BodyTooLarge`: the body has more bytes than the request takes.

## fetch

```vyrn
fn fetch(req: FetchRequest, most: Int64 = bodyLimit(..)) -> Result<Response, FetchError>
```

Sends `req`, follows up to twenty redirects and waits for the whole
response. Header names arrive lower-case and sorted, one line per name with
repeated values joined by `, `; `content-type` fills its own field. Each
cookie is a `set-cookie` line of its own, for the program to send back: no
cookie is kept here, and one that a redirect sets is seen by `fetchOnce`
alone. In a page the browser keeps the cookies and does not show them.

A redirect is followed as the Fetch standard states: 303, and 301 or 302
after a `POST`, go on as a `GET` with no body, and 307 and 308 send the
request again as it was. A redirect to another origin leaves out
`Authorization`, `Cookie` and `Proxy-Authorization`. Every other header goes there
too, such as an `X-Api-Key`, and so does the body after a 307 or a 308: send a
secret of that kind with `fetchOnce`. In a page the browser
follows them itself, and answers one too many with `Unreachable`.

`most` is the limit in bytes of each response's body. A page's browser has the
whole body before it is counted.

## fetchOnce

```vyrn
fn fetchOnce(req: FetchRequest, most: Int64 = bodyLimit(..)) -> Result<Response, FetchError>
```

Sends `req` once and waits for the whole response, a redirect as any other:
for a program that reads the `location` itself. In a page the browser has
followed it by then, because it shows a script no redirect.

## fetchText

```vyrn
fn fetchText(url: String, most: Int64 = bodyLimit(..)) -> Result<String, FetchError>
```

`GET url`: the body of the response as text, whatever its status. A body
that is not UTF-8 is a `BadResponse`; `fetch` answers its bytes.
