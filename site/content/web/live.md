---
title: "Live updates"
description: "Send events from the server to the browser, and exchange messages over a WebSocket."
group: "The server"
order: 3
---

## Server-sent events {#sse}

For updates in one direction, from the server to the browser, use server-sent events. A feed is a [stream](/guide/streams.html) of text, and `sse` serves it at a path:

[ticker](../../guide/ticker.vyrn)

1. `return None` Ends the stream after three events.
2. `event("\{n + 1}", "tick"` An event has an id, a name and data.
3. `since: Int64` The id of the last event this browser received.
4. `.resumable().retryAfter(Duration.seconds(2))` The browser connects again after two seconds and continues after that id.

Start it with `vyrn serve site/guide/ticker.vyrn`. The first event in the output is:

```console
$ curl -N localhost:8080/ticks
retry: 2000

id: 1
event: tick
data: {"n":1}
```

`EventSource` is part of every browser:

```js
const ticks = new EventSource("/ticks")
ticks.addEventListener("tick", e => console.log(JSON.parse(e.data)))
```

## After a break {#resume}

[The browser connects again, and receives each event once](../../pictures.von#resume)

The browser connects again when a feed ends or the connection is lost. It sends the id of the last event it received, and `tick` continues from there.

When the browser leaves, the stream is closed.

## WebSocket {#ws}

For messages in both directions, `ws` starts a function for each client. This chat sends each message to all clients:

[chatroom](../../guide/chatroom.vyrn)

1. `client.subscribe("room")` This client receives what is published to `room`.
2. `await client.receive()` Waits for the next message. It returns `None` after the client has left.
3. `publishTo("room", message)` Sends to all subscribers. `client.sendText("hi")` sends to one client.

The socket is closed when `chat` returns. In the browser:

```js
const chat = new WebSocket("ws://localhost:8080/chat")
chat.onmessage = e => console.log(e.data)
chat.onopen = () => chat.send("hello")
```

| | Server-sent events | WebSocket | [Typed call](/web/api.html#rpc) |
| --- | --- | --- | --- |
| Use it for | updates from the server | messages in both directions | single requests |
| After a lost connection | the browser connects again | your script connects again | the call returns `Failed` |

[std/web/websocket](/docs/std/web/websocket.html) describes the limits on message size and slow clients.
