# std/live

Streams at a URL: `sse` mounts a feed as server-sent events, `ws` as a
WebSocket, for `std/http`'s `mount`.

A module of its own, because a stream needs the server's half of `std/answer`,
and with it the run queue: a program with routes alone loads neither.

## Feed

```vyrn
type Feed = fn(Request, Map<String, String>, Int64) -> Stream<String>
```

What a mounted stream runs: the request, the bindings, and the cursor, which
is the client's `Last-Event-ID` when the route is `resumable` and `0`
otherwise. It yields encoded frames (see `event`): a `Stream`'s `map` is
eager, so mapping records to frames would buffer the whole feed.

## sse

```vyrn
fn sse(pattern: String, feed: consume Feed) -> Live
```

Mounts `feed` as an event stream at `pattern`. Its policy is `std/http`'s
`Wire`.

## ws

```vyrn
fn ws(pattern: String, feed: consume Feed) -> Socket
```

Mounts `feed` as a WebSocket at `pattern`. Its policy is `std/http`'s
`Frames`.
