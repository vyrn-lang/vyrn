# std/fetch

Outbound HTTP: `fetch` sends a request and waits for its response while the
host runs other tasks, as `sleep` waits for a timer (language.md, Waiting).
A `race` or `timeout` that cancels a fetch aborts its request on the host.

Every host speaks HTTP/1.1 with one request per connection. `fetch` follows
redirects, as a browser does, and `fetchOnce` hands them out. The request and the reply cross the host boundary as packed
fields (compiler.md, Host waits).

## FetchRequest

```vyrn
type FetchRequest = { method: String, url: String, headers: Array<Header>, body: Array<UInt8> }
```

An outbound request. `url` is absolute, `http://` or `https://`.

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

## FetchError

```vyrn
type FetchError = BadUrl | Unreachable | Untrusted | BadResponse | TooManyRedirects
```

Why a request has no response.

`BadUrl`: the URL is not `http://` or `https://` with a host, or its port
is not a number. `Unreachable`: the host is not found, refuses the
connection, or closes it before the response ends. `Untrusted`: the
server's certificate does not verify. `BadResponse`: the reply is not
HTTP/1.x, its length or a chunk is malformed, or a header is not a header
line in UTF-8. `TooManyRedirects`: twenty redirects led to one more.

## fetch

```vyrn
fn fetch(req: FetchRequest) -> Result<Response, FetchError>
```

Sends `req`, follows up to twenty redirects and waits for the whole
response. Header names arrive lower-case and sorted, one line per name with
repeated values joined by `, `; `content-type` fills its own field.

A redirect is followed as the Fetch standard states: 303, and 301 or 302
after a `POST`, go on as a `GET` with no body, and 307 and 308 send the
request again as it was. A redirect to another origin leaves out
`Authorization`, `Cookie` and `Proxy-Authorization`. In a page the browser
follows them itself, and answers one too many with `Unreachable`.

## fetchOnce

```vyrn
fn fetchOnce(req: FetchRequest) -> Result<Response, FetchError>
```

Sends `req` once and waits for the whole response, a redirect as any other:
for a program that reads the `location` itself. In a page the browser has
followed it by then, because it shows a script no redirect.

## fetchText

```vyrn
fn fetchText(url: String) -> Result<String, FetchError>
```

`GET url`: the body of the response as text, whatever its status. A body
that is not UTF-8 is a `BadResponse`; `fetch` answers its bytes.
