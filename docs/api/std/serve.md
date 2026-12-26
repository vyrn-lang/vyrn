# std/serve

An HTTP/1.1 server: `serve` listens and answers every request with a
function, in a native binary and under `vyrn run`, `vyrn serve` and
`vyrn dev` alike.

```vyrn
import { Request, Response } from "std/message"
import { Listen, serve } from "std/serve"

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "hello from \{req.path}")
}

fn main() -> Int64 {
    return await serve(handle, Listen { host: "127.0.0.1", port: 8080 })
}
```

Each connection is a task, so a handler that waits holds up no other
request. A connection stays open for the client's next request. A trap in a handler answers 500 and ends that request alone; what
it held stays allocated. A program that calls `serve` needs the `serve`
capability, which a page's artifact lacks.

## Listen

```vyrn
type Listen = { host: String, port: Int64 where value >= 0 && value <= 65535 }
```

Where to listen. `host` is an address of this machine: `127.0.0.1` reaches
it from this machine alone, `0.0.0.0` from the network. Port 0 takes a free
one, which the line on standard error names.

## serve

```vyrn
fn serve(handler: consume fn(Request) -> Response, at: Listen) -> Int64
```

Listens at `at` and answers each request with `handler`, for ever. Where it
cannot listen, it says why on standard error and returns 1, an exit code.

## serveArgs

```vyrn
fn serveArgs(handler: consume fn(Request) -> Response) -> Int64
```

`serve` where the command line says: `--port N`, 8080 without it, and
`--host ADDRESS`, `127.0.0.1` without it. A program with a `handle` and no
`main` starts here.
