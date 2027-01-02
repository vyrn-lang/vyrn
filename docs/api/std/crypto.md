# std/crypto

Hashes, signatures and random bytes for keys, tokens and other secrets.

```vyrn
import { hmac, randomBytes, timingSafeEqual, Hmac, Sha256 } from "std/crypto"

let KEY = randomBytes(32)

fn signed(message: String) -> Array<UInt8> {
    let mut mac: Hmac<Sha256> = hmac(KEY)
    mac.update(bytes(message))
    return mac.finish()
}

fn genuine(message: String, sent: Array<UInt8>) -> Bool {
    return timingSafeEqual(signed(message), sent)
}
```

To store a password, use `std/password`: a guesser computes a plain hash
too fast.

## randomBytes

```vyrn
fn randomBytes(n: Int64) -> Array<UInt8> effects random
```

`n` unpredictable bytes from the host's CSPRNG: a key, a salt or a session
id takes 16 or more. Each call answers other bytes, and `VYRN_FIXED_SEED`
does not fix them. A negative `n`, and a host with no random source, stop
the program.

## Hasher

```vyrn
protocol Hasher { fn start() -> Self; fn update(modify self, data: Array<UInt8>) -> Unit; fn finish(consume self) -> Array<UInt8> }
```

A hash function that takes its input in parts. `hmac` works with any
type that implements it.

### `fn start() -> Self`

The state before any input.

### `fn update(modify self, data: Array<UInt8>) -> Unit`

Takes `data` as the next part of the input.

### `fn finish(consume self) -> Array<UInt8>`

The hash of every part, in order.

## Hmac

```vyrn
type Hmac<H> = { inner: H, outer: H }
```

An HMAC (RFC 2104) with the hash `H`: only a holder of the key can make the
one of a message. Compare two with `timingSafeEqual`.

## hmac

```vyrn
fn hmac<H: Hasher>(key: Array<UInt8>) -> Hmac<H>
```

The HMAC under `key` before any input. `key` has any length, and one as long
as the hash gives its full strength.

## Hmac.update

```vyrn
fn Hmac.update<H: Hasher>(modify self: Hmac<H>, data: Array<UInt8>) -> Unit
```

Takes `data` as the next part of the message.

## Hmac.finish

```vyrn
fn Hmac.finish<H: Hasher>(consume self: Hmac<H>) -> Array<UInt8>
```

The HMAC of every part, in order.

## timingSafeEqual

```vyrn
fn timingSafeEqual(a: Array<UInt8>, b: Array<UInt8>) -> Bool
```

Whether `a` and `b` hold the same bytes, in a time that depends on their
lengths alone. A comparison that stops at the first byte that differs tells
an attacker by its time how much of a guess is right.

## Sha256

```vyrn
type Sha256 = { words: Words, held: Array<UInt8>, taken: Int64 }
```

SHA-256 (FIPS 180-4), 32 bytes: the chained words, the input's bytes that
fill no block yet, and how many bytes the input had.

## sha256

```vyrn
fn sha256(data: Array<UInt8>) -> Array<UInt8>
```

The SHA-256 of `data`.

## Sha1

```vyrn
type Sha1 = { held: Array<UInt8> }
```

SHA-1, 20 bytes, for an `Hmac` that a protocol fixes, such as the one of
one-time login codes. Different inputs with one SHA-1 are known, so never
sign a bare SHA-1 or name content by it. It holds its input until `finish`.
