# std/web/live-routes

Streams at a URL: `sse` mounts a feed as server-sent events, `ws` a function
that talks with each client as a WebSocket, for `std/web/routes`'s `mount`.

A module of its own, because a stream needs the server's half of `std/web/stream-answer`,
and with it the run queue: a program that has only routes loads neither.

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

Mounts `feed` as an event stream at `pattern`. Its policy is the methods of
`Live`.

## ws

```vyrn
fn ws(pattern: String, talk: consume Talk) -> SocketRoute
```

Mounts `talk` as a WebSocket at `pattern`: it runs in a task of its own for
each client (`std/web/websocket`). Its policy is the methods of `SocketRoute`.
