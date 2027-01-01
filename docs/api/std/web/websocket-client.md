# std/web/websocket-client

A WebSocket client: `connectWebSocket` opens one, and what it answers is the
`WebSocket` of `std/web/websocket`, which `std/web/server` hands a server.

```vyrn
match await connectWebSocket("wss://example.com/feed", []) {
    Ok(feed) => {
        await feed.sendText("hello")
        while let Some(m) = await feed.receive() {
            show(m)
        }
    },
    Err(e) => print("no feed"),
}
```

A task reads the socket and one writes to it, so an open one keeps the
program running after `main` returns: `close` ends it. It runs over
`std/sockets`, so it is not for a page.

## connectWebSocket

```vyrn
fn connectWebSocket(url: String, headers: Array<Header>) -> Result<WebSocket, FetchError>
```

Opens a WebSocket to `url`, `ws://` or `wss://`, and waits for the handshake.
`headers` go with its request, such as an `Authorization` or a
`Sec-WebSocket-Protocol`.

A server that answers with anything but the WebSocket that was asked for is a
`BadResponse`: another protocol than `headers` offered, or an extension, for
this client speaks none. The other `Sec-WebSocket-` lines are its own.
Messages have the limits `std/web/websocket` states for a server.
