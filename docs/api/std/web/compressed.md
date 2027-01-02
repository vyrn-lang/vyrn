# std/web/compressed

Compressed answers: `compressed` gives a response the coding its client
takes, zstd or gzip.

```vyrn
import { compressed } from "std/web/compressed"
import { Request, Response } from "std/http"

fn handle(req: Request) -> Response {
    return compressed(req, Response.text(200, "text/plain", "hello".repeat(1000)))
}
```

## compressed

```vyrn
fn compressed(req: Request, r: consume Response) -> Response
```

`r` with its body compressed if that helps: the client of `req` takes
zstd or gzip, the body is text of at least 1 KiB, no coding is stated yet, and
it is no part of a file (206).

Leave a page alone that repeats what the request sent beside a secret that stays the
same: its size then tells an attacker about the secret (BREACH). Such a page says
`Cache-Control: no-transform`. A token of `std/web/csrf` differs on each page.
