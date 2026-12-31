# std/http

The REST projection: hand-written routes over the same
procedures the derived RPC surface reflects on. A projection is opt-in,
because a path like `GET /pastes/{id}` is API design that reflection cannot
derive:

```vyrn
// server/api/pastes.http.vyrn -- base path `/pastes`, from the stem.
import { http, Route, GET, POST } from "std/http"
import { recent, byId, create } from http("./pastes")

export fn routes() -> Array<Route> {
    return [GET(recent("/")), GET(byId("/{id}")), POST(create("/"))]
}
```

The chain is value-level: every call takes a `Route` and returns a `Route`,
so the type never widens. The pattern sits in the procedure's own parameter
slot, whose generated type admits only the placeholders the input record has
fields for, so `byId("/{ID}")` is a checker error at the call site. A generic
`GET(pattern, proc)` could not do that: a type parameter cannot name a type to
`fromJson`.

## Handler

```vyrn
type Handler = fn(Request, Map<String, String>) -> Option<Response>
```

What a mounted route runs: the request and the placeholder bindings. `None`
declines, and `mount` tries the next group.

## Surface

```vyrn
type Surface = fn(Request) -> Option<Response>
```

A whole mounted subsystem, such as `rpcHandle` or a page router. A prefix
binds no placeholders, so it takes only the request.

## IsMissing

```vyrn
type IsMissing = fn(String) -> Bool
```

Whether an `Err` payload is the absence this resource is named after. A
`String`, because `Route` erases the procedure's error type.

## Route

```vyrn
type Route = { method: String, pattern: String, prefix: Bool, run: Handler, whole: Surface, derived: String, maxAge: Int64, validator: Bool, modified: String, varyOn: String, ok: Int64, location: String, missing: IsMissing }
```

One route: a method, a full path pattern (base + sub-path), what runs, and
the `derived` policy line the diagnostics quote. `prefix` marks a subsystem
mounted under `pattern` and selects whether `mount` calls `run` or `whole`.
`method` is `""` until a method constructor sets it; `mount` traps on that.

Two fn fields, not one plus an adapting closure: an adapter would allocate a
capture block per subsystem and add a dispatch per request. The policy fields
are flat rather than a nested record, so no `fn` value sits one record deeper.

## GET

```vyrn
fn GET(r: Route) -> Route
```

Sets the route's method; `POST`, `PUT`, `PATCH` and `DELETE` are the same
with their verb. Uppercase, because the five verbs are HTTP's own spelling.

## POST

```vyrn
fn POST(r: Route) -> Route
```

## PUT

```vyrn
fn PUT(r: Route) -> Route
```

## PATCH

```vyrn
fn PATCH(r: Route) -> Route
```

## DELETE

```vyrn
fn DELETE(r: Route) -> Route
```

## surface

```vyrn
fn surface(prefix: String, run: consume Surface) -> Route
```

A whole subsystem mounted under `prefix`, such as the RPC surface or a page
router, in the `handle` shape.

## Policy

```vyrn
protocol Policy { fn cacheFor(self, time: Duration) -> Route; fn etag(self) -> Route; fn lastModified(self, field: String) -> Route; fn vary(self, headers: String) -> Route; fn status(self, code: Int64) -> Route; fn createdAt(self, template: String) -> Route; fn notFoundWhen(self, isMissing: IsMissing) -> Route }
```

The route policy. Every method is `Route -> Route`, so the chain stays one
nominal value to the checker:

```vyrn
GET(byId("/{id}")).cacheFor(Duration.hours(1)).etag().notFoundWhen(|why| why == "no such user")
```

### `fn cacheFor(self, time: Duration) -> Route`

`Cache-Control: max-age=N` on a successful answer. Neither `public`, which
would let a shared cache store a credentialed response (RFC 9111 section
3.5), nor `private`, which would stop a CDN caching the anonymous GET.

### `fn etag(self) -> Route`

A strong `ETag`, and `If-None-Match` answered with 304. The tag is
`FNV-1a-64(contentType + "\n" + body)` in hex: the representation, so two
`Vary` variants differ, and content only, so every process emits the same
tag. A 64-bit collision serves a 304 for content the client lacks.

### `fn lastModified(self, field: String) -> Route`

`Last-Modified` from the named epoch-millis field, and `If-Modified-Since`
answered with 304. A missing field writes no header rather than trapping.

### `fn vary(self, headers: String) -> Route`

The `Vary` header, in place of the handler's.

### `fn status(self, code: Int64) -> Route`

The status a successful answer carries, such as 202. An error keeps its
own status.

### `fn createdAt(self, template: String) -> Route`

`201 Created` with a `Location` built from the response: `"/pastes/{id}"`
takes `{id}` from the created object's `id` field. A template, because a
closure over the output type would make `Route` generic. An unknown
`{name}` stays verbatim in the URL.

### `fn notFoundWhen(self, isMissing: IsMissing) -> Route`

Which `Err` payloads are an absence: `.notFoundWhen(|why| why == "no such
paste")` makes that error a 404, and every other `Err` stays a 200.

## Opens

```vyrn
type Opens = fn(Request, Map<String, String>, Int64)
```

Opens the stream a mounted feed answers with, and hands it to the server.
`std/live` makes one of a feed, so a program that streams nothing loads no
module that does.

## Live

```vyrn
type Live = { pattern: String, opens: Opens, retry: Int64, resume: Bool, derived: String }
```

A mounted event stream. Not a `Route`: every `Policy` option describes a
response that exists all at once, and an option meaningless to a transport is
absent from it.

## httpEvents

```vyrn
fn httpEvents(pattern: String, opens: consume Opens) -> Live
```

An event stream at `pattern`, which `opens` starts; `std/live`'s `sse` is the
one to call. The pattern is an argument: a feed takes the request, not a
record, so there are no fields to check the placeholders against.

## Wire

```vyrn
protocol Wire { fn retryAfter(self, time: Duration) -> Live; fn resumable(self) -> Live }
```

A stream's policy. No `keepAlive`: a pull producer with nothing to say ends
rather than idling.

### `fn retryAfter(self, time: Duration) -> Live`

`retry: N` before the first frame. A producer cannot say "nothing yet",
so a feed that catches up ends and the client returns `time` later: this is
the poll interval.

### `fn resumable(self) -> Live`

`Last-Event-ID` becomes the producer's seed, so the feed resumes where the
client left off. Write the cursor as each frame's `id`. Without
it the seed is `0`.

## event

```vyrn
fn event(id: String, name: String, data: String) -> String
```

One SSE frame: `id:`, `event:`, the `data:` lines and the closing blank line.
An empty `id` or `name` writes no field. CR, LF and CRLF all end a line, so no
argument may end one: `data` splits at every break into further `data:`
lines, and `id` and `name` lose their CR, LF and NUL bytes, so an untrusted id
cannot inject an event, and a browser keeps the id: it drops one that holds a NUL.

## SocketRoute

```vyrn
type SocketRoute = { pattern: String, opens: Opens, closing: CloseCode, subproto: String, fragment: Int64, derived: String }
```

A mounted WebSocket; not a `Route`. `std/serve` asks a client that is silent
for 30 seconds for a sign of life.

## httpSocket

```vyrn
fn httpSocket(pattern: String, opens: consume Opens) -> SocketRoute
```

A WebSocket at `pattern`, which `opens` starts; `std/live`'s `ws` is the one
to call.

## Frames

```vyrn
protocol Frames { fn closeCode(self, code: CloseCode) -> SocketRoute; fn subprotocol(self, name: String) -> SocketRoute; fn maxFrame(self, size: Int64) -> SocketRoute }
```

A socket's policy.

## mount

```vyrn
fn mount(req: Request, groups: Array<Array<Route>>, live: Array<Live>, sockets: Array<SocketRoute>) -> Option<Response>
```

Resolves `req` against the mounted groups, in order; the first match wins.
A route that an earlier group, stream or socket already answers traps.
The audit runs once per process, so `vyrn serve` reports it at startup; an
app that changes its groups between requests is outside it. Streams and
sockets are separate lists, because Vyrn has no sum over two record types.

## http

```vyrn
fn http(module: String) -> Code
```

The REST projection of one procedure module: a placeholder-checked
constructor per procedure, under the base path its stem derives.

## mountedRows

```vyrn
fn mountedRows(groups: Array<Array<Route>>, live: Array<Live>, sockets: Array<SocketRoute>) -> String
```

Every `derived` row a `mount(..)` argument list carries, one per line, for
`vyrn routes`. The first word is the kind: `SSE`, `WS`, `*` for a subsystem,
or the HTTP method of a route, whose third word is its procedure.
