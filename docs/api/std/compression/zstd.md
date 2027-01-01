# std/compression/zstd

Zstandard compression (RFC 8878), which browsers, servers and the `zstd`
program read. It makes text smaller than gzip does. `compressed` of
std/web/compressed answers a request with it.

```vyrn
import { unzstd, zstd } from "std/compression/zstd"

fn main() -> Int64 {
    let small = zstd(bytes("hello ".repeat(1000)))
    let back = unzstd(small, 10000)
    return 0
}
```

## zstd

```vyrn
fn zstd(data: Array<UInt8>) -> Array<UInt8>
```

Compresses `data` to one frame with its size and its checksum.

## unzstd

```vyrn
fn unzstd(data: Array<UInt8>, most: Int64) -> Result<Array<UInt8>, InflateError>
```

Decompresses `data` to at most `most` bytes, its frames joined if it
has several. A few compressed bytes can hold many thousand times as many,
so choose `most` for data from outside. Data that needs a dictionary is
`Damaged`.

## xxh64

```vyrn
fn xxh64(data: Array<UInt8>, from: Int64) -> UInt64
```

The XXH64 hash of the bytes of `data` from `from` on, with the seed 0. It
finds damage, not an attack.
