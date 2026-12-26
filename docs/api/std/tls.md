# std/tls

TLS on a connection of `std/net`: what a client says and hears is encrypted,
and the server is who its certificate names.

```vyrn
import { print } from "std/io"
import { NetError } from "std/net"
import { TlsConnection } from "std/tls"

fn greet() -> Result<String, NetError> {
    let c = await TlsConnection.open("example.com", 443)?
    await c.write(bytes("HEAD / HTTP/1.0\r\nHost: example.com\r\n\r\n"))?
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

A protocol that starts in the clear, as PostgreSQL's does, asks for TLS on a
`Connection` and then hands it to `TlsConnection.over`. Nothing turns the
check of the certificate off; a server whose certificate no public authority
signed is trusted by its own roots, which `over` takes.

The versions are TLS 1.2 and 1.3. A program that opens one needs the `socket`
capability, which a page's artifact lacks.

## TlsConnection

```vyrn
type TlsConnection = { channel: Channel, peerHost: String, peerPort: Int64 }
```

A connection to a server that TLS encrypts. `peerHost` and `peerPort` are the
address of the `Connection` under it.

## TlsConnection.open

```vyrn
fn TlsConnection.open(host: String, port: Int64 where value >= 0 && value <= 65535) -> Result<TlsConnection, NetError>
```

Connects to `port` of `host` and speaks TLS from the first byte. The
certificate has to name `host` and lead to a public authority's root.

## TlsConnection.over

```vyrn
fn TlsConnection.over(c: consume Connection, host: String, roots: String) -> Result<TlsConnection, NetError>
```

Speaks TLS on `c` from here. The certificate has to name `host` and lead
to one of the PEM certificates `roots`, or to a public authority's root
where `roots` is "". `NotTrusted` where it does not.

## TlsConnection.read

```vyrn
fn TlsConnection.read(self: TlsConnection, most: Int64 where value > 0) -> Result<Array<UInt8>, NetError>
```

The next bytes that came, at most `most` of them: none once the other side
said that it sends no more. One that is cut off is `ConnectionClosed`.

## TlsConnection.readWithin

```vyrn
fn TlsConnection.readWithin(self: TlsConnection, ms: Int64, most: Int64 where value > 0) -> Result<Option<Array<UInt8>>, NetError>
```

`read`, or `None` where nothing came within `ms` milliseconds.

## TlsConnection.readExactly

```vyrn
fn TlsConnection.readExactly(self: TlsConnection, n: Int64) -> Result<Array<UInt8>, NetError>
```

Exactly `n` bytes; `ConnectionClosed` where the other side ends before.

## TlsConnection.write

```vyrn
fn TlsConnection.write(self: TlsConnection, b: Array<UInt8>) -> Result<Bool, NetError>
```

Sends `b` whole.

## TlsConnection.finish

```vyrn
fn TlsConnection.finish(self: TlsConnection) -> Result<Bool, NetError>
```

Says that no more bytes follow. The other side's still come.

## TlsConnection.directions

```vyrn
fn TlsConnection.directions(consume self: TlsConnection) -> TlsDirections
```

The two directions as values of their own, so a task may read while
another writes.

## TlsDirections

```vyrn
type TlsDirections = { input: TlsInput, output: TlsOutput }
```

The two directions of a TLS connection that was split. It closes when both
are released.

## TlsInput

```vyrn
type TlsInput = { channel: Channel }
```

What the other side sends.

## TlsOutput

```vyrn
type TlsOutput = { channel: Channel }
```

What the other side gets. Its release says that no more bytes follow.

## TlsInput.read

```vyrn
fn TlsInput.read(self: TlsInput, most: Int64 where value > 0) -> Result<Array<UInt8>, NetError>
```

`TlsConnection.read`.

## TlsInput.readWithin

```vyrn
fn TlsInput.readWithin(self: TlsInput, ms: Int64, most: Int64 where value > 0) -> Result<Option<Array<UInt8>>, NetError>
```

`read`, or `None` where nothing came within `ms` milliseconds.

## TlsInput.readExactly

```vyrn
fn TlsInput.readExactly(self: TlsInput, n: Int64) -> Result<Array<UInt8>, NetError>
```

`TlsConnection.readExactly`.

## TlsOutput.write

```vyrn
fn TlsOutput.write(self: TlsOutput, b: Array<UInt8>) -> Result<Bool, NetError>
```

`TlsConnection.write`.
