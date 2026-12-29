---
title: "Live updates"
description: "Send events from the server to the browser, and exchange messages over a WebSocket."
group: "The server"
order: 3
---

## Server-sent events {#sse}

For updates in one direction, from the server to the browser, use server-sent events. A feed is a [stream](/guide/streams.html) of text, and `sse` serves it at a path:

[ticker](../../guide/ticker.vyrn)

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

The browser connects again when a feed ends or the connection is lost. `retryAfter(2000)` sets the pause before that to two seconds. With `resumable()`, the `id` of the last received event is passed to `feed` as `since`. `tick` continues from there, and the browser receives each event once.

When the browser leaves, the stream is closed.

## WebSocket {#ws}

For messages in both directions, `ws` starts a function for each client. This chat sends each message to all clients:

[chatroom](../../guide/chatroom.vyrn)

`receive` waits for the next message and returns `None` after the client has left. The socket is closed when `chat` returns. `client.sendText("hi")` sends to one client, and `publishTo` to all that have subscribed to the topic.

```js
const chat = new WebSocket("ws://localhost:8080/chat")
chat.onmessage = e => console.log(e.data)
chat.onopen = () => chat.send("hello")
```

`EventSource` reconnects after a lost connection, and `WebSocket` does not. Use a WebSocket if the browser sends messages often. For single requests, a [typed call](/web/api.html#rpc) is enough. [std/websocket](/docs/std/websocket.html) describes the limits on message size and slow clients.
