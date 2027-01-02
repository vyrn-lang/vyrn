# std/web/server

An HTTP/1.1 server: `serve` listens and answers every request with a
function, in a native binary and under `vyrn run`, `vyrn serve` and
`vyrn dev` alike.

```vyrn
import { Request, Response } from "std/http"
import { Listen, serve } from "std/web/server"

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "hello from \{req.path}")
}

fn main() -> Int64 {
    return await serve(handle, Listen { host: "127.0.0.1", port: 8080 })
}
```

Each connection is a task, which runs the handler too, so a handler that
waits holds up no other connection. A connection stays open for the client's
next request. A trap in a handler answers 500 and ends that request alone;
what it held stays allocated.

Ctrl+C and SIGTERM stop the server: it takes no more requests, answers those
it has, and `serve` returns 0. A handler that waits after 10 seconds is
cancelled and answers 503. A second Ctrl+C ends the program at once.

A program that calls `serve` needs the `socket` and `process` capabilities,
which a page's artifact lacks.

## Listen

```vyrn
type Listen = { host: String, port: Int64 where 0 <= value && value <= 65535 }
```

Where to listen. `host` is an address of this machine: `127.0.0.1` reaches
it from this machine alone, `0.0.0.0` from the network. Port 0 takes a free
one, which the line on standard error names.

## Limits

```vyrn
type Limits = { body: Int64 where value >= 0, request: Duration, idle: Duration, stop: Duration }
```

What a server takes at most: the bytes of a request's body, and
how long a client may take to send a request, how long a connection
without a request stays open, and how long a server that was asked
to stop waits for its handlers.

A larger body is refused with 413 on its announced length, before a byte of
it is read. A connection that waits costs no thread.

## usualLimits

```vyrn
fn usualLimits() -> Limits
```

The limits of `serve`: 8 MiB of body, 30 seconds to send a request, 65 for an
idle connection, since a proxy in front often keeps one for 60, and 10 for the
stop.

## ServerStats

```vyrn
type ServerStats = { connections: Int64, active: Int64, answered: Map<Int64, Int64>, handled: Int64, time: Duration }
```

What the server did so far: the connections open now, the requests whose
handler runs now, how many requests each status answered, and how many
handlers ended and the time they took together. The time a handler
waits counts, and the time a stream runs does not.

## serverStats

```vyrn
fn serverStats() -> ServerStats
```

The numbers of this program's server. `std/metrics` writes them out.

## serve

```vyrn
fn serve(handler: consume fn(Request) -> Response, at: Listen) -> Int64
```

Listens at `at` and answers each request with `handler` until the program is
asked to stop, then returns 0. If it cannot listen, it says why on
standard error and returns 1. Both are exit codes.

## serveWithin

```vyrn
fn serveWithin(handler: consume fn(Request) -> Response, at: Listen, limits: Limits) -> Int64
```

`serve` with limits of the program's own, such as a larger body for uploads. A
limit of no time for a request or an idle connection is refused as an address
it cannot listen at is.

## serveArgs

```vyrn
fn serveArgs(handler: consume fn(Request) -> Response) -> Int64
```

`serve` with the settings of the command line: `--port N`, 8080 without it, `--host
ADDRESS`, `127.0.0.1` without it, and `--max-body BYTES`, 8 MiB without it. Any other
argument is refused with exit code 2, and `--help` lists the three. A program with a
`handle` and no `main` starts here.

## clientAddress

```vyrn
fn clientAddress() -> Option<ClientAddress>
```

The address and port of the client whose request the running handler or
socket answers, `None` in a task it started and outside a server. Behind a
proxy it is the proxy's: the header the proxy writes names the client then,
and is worth no more than the promise that nobody else reaches the server.
