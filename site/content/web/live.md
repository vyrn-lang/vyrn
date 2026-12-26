---
title: "Live updates"
description: "Send events to the browser as they happen, over server-sent events or a WebSocket."
group: "The server"
order: 3
---

## Server-sent events {#sse}

A feed is a [stream](/guide/streams.html) of text. `sse` puts it at an address.

[ticker](../../guide/ticker.vyrn)

Start it with `vyrn serve site/guide/ticker.vyrn` and read it with `curl -N localhost:8080/ticks`:

```http
retry: 2000

id: 1
event: tick
data: {"n":1}
```

In the browser, no library is needed:

```js
const ticks = new EventSource("/ticks")
ticks.addEventListener("tick", e => console.log(JSON.parse(e.data)))
```

## After a break {#resume}

A feed ends when it has nothing more to say, and the browser connects again. `retryAfter(2000)` makes it wait two seconds. With `resumable()` it sends the last `id` it saw, and your function gets that number as `since`, so it continues there and repeats nothing.

When a reader leaves, the stream is closed and what it held is released.

## WebSocket {#ws}

`ws("/ticks", feed)` sends the same kind of stream over a WebSocket. The messages go one way, from the server to the browser. What the browser sends is not delivered to your program, so use a [typed call](/web/api.html#rpc) for that direction.

Server-sent events reconnect by themselves and pass through more proxies. Choose them unless a client needs a WebSocket.
