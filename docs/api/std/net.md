# std/net

Sockets: TCP connections, listeners, Unix sockets, UDP datagrams and name
lookup, for protocols that std does not speak yet.

```vyrn
import { print } from "std/io"
import { Connection, NetError } from "std/net"

fn greet() -> Result<String, NetError> {
    let c = await Connection.open("127.0.0.1", 6379)?
    await c.write(bytes("PING\r\n"))?
    return Ok(String.fromBytesOr(await c.read(1024)?, ""))
}

fn main() -> Int64 {
    match await greet() {
        Ok(said) => print(said),
        Err(e) => print("no answer: \{e}"),
    }
    return 0
}
```

Each operation is a wait (language.md, Waiting): the host runs other tasks
until the socket is ready, and a socket that waits costs no thread. A
connection, a listener and a UDP socket each close when they are released.
A task that a `timeout` or a `race` cancels releases what it holds, so
`readWithin` is the read that gives up and keeps the connection.

A program that opens one needs the `socket` capability, which a page's
artifact lacks.

## HostNotFound

```vyrn
type HostNotFound = {  }
```

No address has that name.

## ConnectionRefused

```vyrn
type ConnectionRefused = {  }
```

Nothing listens at that address.

## ConnectionClosed

```vyrn
type ConnectionClosed = {  }
```

The other side closed the connection, or this program closed the socket.

## AddressInUse

```vyrn
type AddressInUse = {  }
```

Another program or listener has that address.

## AddressDenied

```vyrn
type AddressDenied = {  }
```

The system does not let this program use that address.

## NoRoute

```vyrn
type NoRoute = {  }
```

The network has no way there, or nothing answered in the system's time.

## NotTrusted

```vyrn
type NotTrusted = { why: String }
```

The other side is not who its certificate has to name (`std/tls`), and why.

## NetworkFault

```vyrn
type NetworkFault = { why: String }
```

Anything else, in the system's words.

## NetError

```vyrn
type NetError = HostNotFound | ConnectionRefused | ConnectionClosed | AddressInUse | AddressDenied | NoRoute | NotTrusted | NetworkFault
```

Why an operation on a socket failed.

## askSocket

```vyrn
fn askSocket(head: String, body: consume Array<UInt8>) -> Fields
```

Sends the operation whose fields `head` packs, with `body` as the last one,
and reads the reply. `std/serve` asks the operations a command's server has
beside a program's through it.

## netReply

```vyrn
fn netReply(f: consume Fields) -> Result<Fields, NetError>
```

The reply `f` of `askSocket`, or the error it says.

## takeSocket

```vyrn
fn takeSocket(c: consume Connection) -> Int64
```

The number of `c`'s socket, for `askSocket`. The caller closes it from here.

## lookupHost

```vyrn
fn lookupHost(host: String) -> Result<Array<String>, NetError>
```

The addresses of `host` as digits, such as `93.184.216.34` or `::1`, in the
order the system would try them. An address is its own.

## Connection

```vyrn
type Connection = { socket: Held, peerHost: String, peerPort: Int64 }
```

A connection to another program, over TCP or a Unix socket. `peerHost` and
`peerPort` are the other side's address; "" and 0 for a Unix socket's.

## Connection.open

```vyrn
fn Connection.open(host: String, port: Int64 where value >= 0 && value <= 65535) -> Result<Connection, NetError>
```

Connects to `port` of `host`, a name or an address. Each address of a
name is tried in turn; the error is the last one's.

## Connection.openPath

```vyrn
fn Connection.openPath(path: String) -> Result<Connection, NetError>
```

Connects to the Unix socket at `path`.

## Connection.read

```vyrn
fn Connection.read(self: Connection, most: Int64 where value > 0) -> Result<Array<UInt8>, NetError>
```

The next bytes that came, at most `most` of them: none once the other
side sends no more.

## Connection.readWithin

```vyrn
fn Connection.readWithin(self: Connection, ms: Int64, most: Int64 where value > 0) -> Result<Option<Array<UInt8>>, NetError>
```

`read`, or `None` where nothing came within `ms` milliseconds.

## Connection.readExactly

```vyrn
fn Connection.readExactly(self: Connection, n: Int64) -> Result<Array<UInt8>, NetError>
```

Exactly `n` bytes; `ConnectionClosed` where the other side ends before.

## Connection.write

```vyrn
fn Connection.write(self: Connection, b: Array<UInt8>) -> Result<Bool, NetError>
```

Sends `b` whole.

## Connection.finish

```vyrn
fn Connection.finish(self: Connection) -> Result<Bool, NetError>
```

Says that no more bytes follow. The other side's still come.

## Connection.directions

```vyrn
fn Connection.directions(consume self: Connection) -> Directions
```

The two directions as values of their own, so a task may read while
another writes.

## Directions

```vyrn
type Directions = { input: Input, output: Output }
```

The two directions of a connection that was split. The connection closes
when both are released.

## Input

```vyrn
type Input = { socket: Held }
```

What the other side sends.

## Output

```vyrn
type Output = { socket: Held }
```

What the other side gets. Its release says that no more bytes follow.

## Input.read

```vyrn
fn Input.read(self: Input, most: Int64 where value > 0) -> Result<Array<UInt8>, NetError>
```

`Connection.read`.

## Input.readWithin

```vyrn
fn Input.readWithin(self: Input, ms: Int64, most: Int64 where value > 0) -> Result<Option<Array<UInt8>>, NetError>
```

`read`, or `None` where nothing came within `ms` milliseconds.

## Input.readExactly

```vyrn
fn Input.readExactly(self: Input, n: Int64) -> Result<Array<UInt8>, NetError>
```

`Connection.readExactly`.

## Output.write

```vyrn
fn Output.write(self: Output, b: Array<UInt8>) -> Result<Bool, NetError>
```

`Connection.write`.

## Listener

```vyrn
type Listener = { socket: Held, port: Int64 }
```

What takes connections: a port of this machine or a Unix socket.

## Listener.open

```vyrn
fn Listener.open(host: String, port: Int64 where value >= 0 && value <= 65535) -> Result<Listener, NetError>
```

Listens on `port` of `host`: `127.0.0.1` reaches it from this machine
alone, `0.0.0.0` or `::` from the network. Port 0 takes a free one, which
`port` then names.

## Listener.openPath

```vyrn
fn Listener.openPath(path: String) -> Result<Listener, NetError>
```

Listens on a new Unix socket at `path`, which goes when the listener
closes. `AddressInUse` where a file is there, such as one that a program
that was killed left.

## Listener.accept

```vyrn
fn Listener.accept(self: Listener) -> Result<Connection, NetError>
```

The next connection, waited for.

## Datagram

```vyrn
type Datagram = { host: String, port: Int64, data: Array<UInt8> }
```

One message of UDP and the address it came from.

## Datagrams

```vyrn
type Datagrams = { socket: Held, port: Int64 }
```

A UDP socket. A datagram arrives whole or not at all, perhaps twice, and in
any order.

## Datagrams.open

```vyrn
fn Datagrams.open(host: String, port: Int64 where value >= 0 && value <= 65535) -> Result<Datagrams, NetError>
```

Takes `port` of this machine at the address `host`, or a free one for 0:
what a program that only asks passes, with `0.0.0.0`, or `::` where it
sends to IPv6 addresses.

## Datagrams.send

```vyrn
fn Datagrams.send(self: Datagrams, host: String, port: Int64, b: Array<UInt8>) -> Result<Bool, NetError>
```

Sends `b` to `port` at the address `host`, which `lookupHost` finds for a
name. `Ok` says that it left, not that it arrived.

## Datagrams.receive

```vyrn
fn Datagrams.receive(self: Datagrams) -> Result<Datagram, NetError>
```

The next datagram, waited for.

## Datagrams.receiveWithin

```vyrn
fn Datagrams.receiveWithin(self: Datagrams, ms: Int64) -> Result<Option<Datagram>, NetError>
```

`receive`, or `None` where nothing came within `ms` milliseconds.
