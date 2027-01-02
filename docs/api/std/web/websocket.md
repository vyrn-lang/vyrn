# std/web/websocket

Two-way WebSockets: a function that talks with one client, and topics that
carry a message to many.

```vyrn
import { Request } from "std/http"
import { WebSocket, publishTo } from "std/web/websocket"

fn chat(client: WebSocket, req: Request, ps: Map<String, String>) {
    client.subscribe("room")
    while let Some(m) = await client.receive() {
        publishTo("room", m)
    }
}
```

`ws("/chat", chat)` mounts it, `std/web/routes`'s `mount` answers the handshake,
and `std/web/server` runs the function in a task of its own for each client. The
socket closes when the function returns. Once the client is gone, `receive`
answers `None` and `send` answers false.

## TextMessage

```vyrn
type TextMessage = { text: String }
```

A message of text.

## BytesMessage

```vyrn
type BytesMessage = { bytes: Array<UInt8> }
```

A message of bytes.

## SocketMessage

```vyrn
type SocketMessage = TextMessage | BytesMessage
```

What one WebSocket message carries.

## Talk

```vyrn
type Talk = fn(WebSocket, Request, Map<String, String>)
```

The function that talks with one client: it gets the client, the request that
opened the socket and the bindings of its pattern.

## WebSocket

```vyrn
type WebSocket = { line: Handle<Line> }
```

One client's socket. A plain value: tasks may share it, and one that outlives
the socket finds it closed.

## WebSocket.receive

```vyrn
fn WebSocket.receive(self: WebSocket) -> Option<SocketMessage>
```

The next message, or `None` once the socket is closed and every message
that came is read. Waits until a message comes.

## WebSocket.send

```vyrn
fn WebSocket.send(self: WebSocket, m: SocketMessage) -> Bool
```

Sends `m`. Waits while the client is a megabyte behind. Answers whether
the socket is still open; a true says nothing of whether `m` arrived.

## WebSocket.sendText

```vyrn
fn WebSocket.sendText(self: WebSocket, s: String) -> Bool
```

`send` of the text `s`.

## WebSocket.close

```vyrn
fn WebSocket.close(self: WebSocket, code: CloseCode) -> Unit
```

Closes the socket with `code` once what was sent is written: 1000 for a
talk that is over, 1001 for a server that stops, 4000 to 4999 for a
meaning of the program's own. Does not wait. Messages that came and nobody
received are gone.

## WebSocket.subscribe

```vyrn
fn WebSocket.subscribe(self: WebSocket, topic: String) -> Unit
```

Hears every message `publishTo` sends to `topic` from here on.

## WebSocket.unsubscribe

```vyrn
fn WebSocket.unsubscribe(self: WebSocket, topic: String) -> Unit
```

Hears no more messages of `topic`.

## WebSocket.publish

```vyrn
fn WebSocket.publish(self: WebSocket, topic: String, m: SocketMessage) -> Int64
```

`publishTo` for every client that hears `topic` but this one.

## publishTo

```vyrn
fn publishTo(topic: String, m: SocketMessage) -> Int64
```

Sends `m` to every client that hears `topic`, and answers how many that are.
Does not wait: a client 16 megabytes behind is closed with 1013.

## hearers

```vyrn
fn hearers(topic: String) -> Int64
```

How many clients hear `topic`.

## openSocket

```vyrn
fn openSocket(talk: Talk, req: Request, ps: Map<String, String>) -> Unit
```

The running handler answers its request with a socket that runs `talk`: the
server writes the handler's response, the handshake, and then starts it.
`std/web/live-routes`'s `ws` is the one to call.

## asksSocket

```vyrn
fn asksSocket(task: Int64) -> Bool
```

Whether the handler that task `task` ran asked for a socket.

## dropOpening

```vyrn
fn dropOpening(task: Int64) -> Unit
```

Forgets the socket the handler of task `task` asked for, whose handshake is
not written.

## runTalk

```vyrn
fn runTalk(task: Int64, client: WebSocket) -> Unit
```

Runs the function the handler of task `task` gave for its socket `client`, in
a step of its own: a trap ends the whole step it comes in.

## socketBegin

```vyrn
fn socketBegin(most: Int64, masked: Bool) -> WebSocket
```

A socket whose handshake is written, with frames of at most `most` bytes.
`masked` says that a client is at the other end.

## socketEnd

```vyrn
fn socketEnd(client: WebSocket) -> Unit
```

Forgets the socket: everything that still names it finds it closed.

## socketGone

```vyrn
fn socketGone(client: WebSocket) -> Unit
```

The client is gone, and no frame reaches it.

## socketSays

```vyrn
fn socketSays(client: WebSocket) -> Option<Array<UInt8>>
```

The bytes to write next, or `None` once the socket is closed and all of them
were, its close frame last. Waits until there are bytes.

## socketHears

```vyrn
fn socketHears(client: WebSocket, b: consume Array<UInt8>) -> Bool
```

Takes the bytes `b` the client sent. An empty array means that it left. Answers
whether to read on. Waits while the program is a megabyte of messages behind.

## socketsBeat

```vyrn
fn socketsBeat() -> Int64
```

Asks every client that was silent since the last beat whether it is there.
One that did not answer the last question is gone. Answers how many sockets
are open.

## closeSockets

```vyrn
fn closeSockets(code: CloseCode) -> Unit
```

Closes every socket with `code`, once what was sent to it is written.
