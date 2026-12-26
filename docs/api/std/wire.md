# std/wire

What the drivers of network databases share: an address, a connection that
TLS may encrypt, a buffer that messages are cut out of, and a pool.

## Wire.open

```vyrn
fn Wire.open(host: String, port: Int64) -> Result<Wire, NetError>
```

Connects to `port` of `host`, or to the Unix socket at `host` where that
is a path.

## Wire.encrypted

```vyrn
fn Wire.encrypted(consume self: Wire, host: String, roots: String) -> Result<Wire, NetError>
```

Speaks TLS from here, as `TlsConnection.over` does.

## Wire.isEncrypted

```vyrn
fn Wire.isEncrypted(self: Wire) -> Bool
```

## Wire.write

```vyrn
fn Wire.write(self: Wire, b: Array<UInt8>) -> Result<Bool, NetError>
```

## Wire.read

```vyrn
fn Wire.read(self: Wire) -> Result<Array<UInt8>, NetError>
```

## Inbox.empty

```vyrn
fn Inbox.empty() -> Inbox
```

## Inbox.need

```vyrn
fn Inbox.need(modify self: Inbox, wire: Wire, n: Int64) -> Result<Bool, NetError>
```

Waits until `n` bytes past `at` are there. What was read leaves the
buffer first, so no message moves while it is read.
