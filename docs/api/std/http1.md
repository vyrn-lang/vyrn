# std/http1

HTTP/1.1 and WebSocket messages as bytes: what `std/serve` reads off a
connection and writes to one.

A request is its line, its headers and `Content-Length` bytes of body; any
other body is refused with 501. Every response but a stream's announces its
length, so the next request may follow on its connection. A stream's end is
its connection's.

## NoReply

```vyrn
type NoReply = "badUrl" | "unreachable" | "untrusted" | "badResponse"
```

Why a request has no response, for `std/fetch` to say: its URL is none,
nothing answered or the answer broke off, the server is not who its
certificate has to name, or what came is no HTTP response.

## headLimit

```vyrn
fn headLimit() -> Int64
```

The most bytes a request's line and headers may take.

## RequestHead

```vyrn
type RequestHead = { method: String, path: String, headers: Map<String, String>, length: Int64, keeps: Bool }
```

The line and the headers of a request, how many bytes of body follow, and
whether its connection stays open for the next one.

## Refused

```vyrn
type Refused = { status: Int64, why: String, method: String, path: String }
```

Why a request reaches no handler: the status and the text that answer it,
and its method and path for the access line, `-` where it has none.

## malformed

```vyrn
fn malformed() -> Refused
```

The refusal of bytes that are no request.

## headEnd

```vyrn
fn headEnd(b: Array<UInt8>, from: Int64 where value >= 0) -> Option<Int64>
```

Where the blank line that ends a request's headers starts in `b`, looked for
from byte `from` on.

## headTooLarge

```vyrn
fn headTooLarge() -> Refused
```

The refusal of a head above `headLimit` (RFC 6585, section 5).

## parseHead

```vyrn
fn parseHead(text: String) -> Result<RequestHead, Refused>
```

The request line and headers `text` spells, without the blank line. Names
are lower-cased, and the values of a repeated name joined with `, ` (RFC
9110, section 5.3).

## reason

```vyrn
fn reason(status: Int64) -> String
```

The reason phrase of `status`, "" for one this module does not know.

## responseBytes

```vyrn
fn responseBytes(r: Response, method: String, keeps: Bool) -> Array<UInt8>
```

The bytes of the whole response `r` to a request of method `method`, which
says where its connection closes after it. A `HEAD` is answered with the
length of the body and no body (RFC 9110, section 9.3.2), and a 204 or a 304
with neither (sections 8.6 and 15.4.5).

## streamBytes

```vyrn
fn streamBytes(r: Response) -> Array<UInt8>
```

The bytes that open a stream: `r`'s headers, then its body, which a stream
of events starts with. No length: the stream ends with its connection. A
101's headers stand alone, because WebSocket frames follow them.

## CloseCode

```vyrn
type CloseCode = Int64 where value >= 1000 && value <= 1003 || value >= 1007 && value <= 1014 || value >= 3000 && value <= 4999
```

A code that a close frame may carry (RFC 6455, section 7.4): those the
protocol and its registry define, less the ones that only name a missing
frame, and 3000 to 4999 for libraries and programs.

## closeFrame

```vyrn
fn closeFrame(code: CloseCode) -> Array<UInt8>
```

The frame that closes a WebSocket with `code`.

## pongFrame

```vyrn
fn pongFrame(payload: Array<UInt8>) -> Array<UInt8>
```

The frame that answers a ping of `payload`.

## pingFrame

```vyrn
fn pingFrame() -> Array<UInt8>
```

The frame that asks a client whether it is still there.

## messageFrames

```vyrn
fn messageFrames(opcode: UInt8, whole: Array<UInt8>, limit: Int64) -> Array<UInt8>
```

The message `whole` as one frame of `opcode`, 1 for text and 2 for bytes, or
as frames of at most `limit` bytes where `limit` is above 0. A frame may
split a character: the whole message is what must be UTF-8.

## part

```vyrn
fn part(b: Array<UInt8>, start: Int64, end: Int64) -> Array<UInt8>
```

The bytes of `b` from `start` to the one before `end`.

## Frame

```vyrn
type Frame = { opcode: UInt8, last: Bool, payload: Array<UInt8>, end: Int64 }
```

A frame that came on a WebSocket: its opcode, whether it ends its
message, its payload unmasked, and the byte it ends before.

## messageLimit

```vyrn
fn messageLimit() -> Int64
```

The most bytes one message that comes may have.

## inbound

```vyrn
fn inbound(b: Array<UInt8>, from: Int64, masked: Bool) -> Result<Option<Frame>, Int64>
```

The frame of `b` that starts at `from`, `None` while not all of it came, or
the code that closes the socket after a frame RFC 6455 forbids: 1002, and
1009 for one above `messageLimit`. `masked` says that a client sent it.

## foreign

```vyrn
fn foreign(headers: Map<String, String>) -> Option<String>
```

Why a server that only this machine reaches refuses `head`, or `None`.

A page of any site can make its reader's browser send requests to
`localhost`: a form, a `fetch`, a WebSocket. So `Host` must name the
loopback address, and an `Origin` must name the same authority. A client
that sends no `Origin` is no page.
