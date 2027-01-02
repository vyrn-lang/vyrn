# std/tls

TLS on a connection of `std/sockets`: what a client says and hears is encrypted,
and the server is who its certificate names.

```vyrn
import { print } from "std/io"
import { NetError, Socket } from "std/sockets"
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
fn TlsConnection.open(host: String, port: Int64 where 0 <= value && value <= 65535) -> Result<TlsConnection, NetError>
```

Connects to `port` of `host` and speaks TLS from the first byte. The
certificate has to name `host` and lead to a public authority's root.

## TlsConnection.over

```vyrn
fn TlsConnection.over(c: consume Connection, host: String, roots: Option<String> = None) -> Result<TlsConnection, NetError>
```

Speaks TLS on `c` from here. The certificate has to name `host` and lead
to one of the PEM certificates `roots`, or to a public authority's root
if there are no `roots`. `NotTrusted` if it does not, or if `roots` holds
no certificate. A server's certificate that signed itself is refused as
its own root: sign it with an authority of your own, and pass that one's.
