# std/tls

TLS on a connection of `std/sockets`: what a client says and hears is encrypted,
and the server is who its certificate names.

```vyrn
import { print } from "std/io"
import { NetError, Socket } from "std/sockets"
import { stringFromBytes } from "std/text"
import { TlsConnection } from "std/tls"

fn greet() -> Result<Array<UInt8>, NetError> {
    let c = await TlsConnection.open("example.com", 443)?
    await c.write(bytes("HEAD / HTTP/1.0\r\nHost: example.com\r\n\r\n"))?
    let mut said: Array<UInt8> = []
    let mut more = await c.read(1024)?
    while more.length > 0 {
        said.append(more)
        more = await c.read(1024)?
    }
    return Ok(said)
}

fn main() -> Int64 {
    match await greet() {
        Ok(said) => print(stringFromBytes(said) ?? "the answer is not text"),
        Err(e) => print("no answer: \{e}"),
    }
    return 0
}
```

A read can end inside a character, so the text is made once all the bytes are there.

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
fn TlsConnection.open(host: String, port: Int64 where 0 <= value && value <= 65535) -> Result<TlsConnection, NetError>
```

Connects to `port` of `host` and speaks TLS from the first byte. The
certificate has to name `host` and lead to a public authority's root.

## TlsConnection.over

```vyrn
fn TlsConnection.over(c: consume Connection, host: String, roots: String) -> Result<TlsConnection, NetError>
```

Speaks TLS on `c` from here. The certificate has to name `host` and lead
to one of the PEM certificates `roots`, or to a public authority's root
if `roots` is "". `NotTrusted` if it does not.
